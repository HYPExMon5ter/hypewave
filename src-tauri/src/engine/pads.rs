//! Precompute frame offsets on the control thread. Rendering only visits playing pads.
use super::{Frame, Session};
use crate::board::{Bank, Clip, PadSettings, PlaybackMode};
use std::sync::{Arc, Mutex};

impl Clip {
    /// Render a single audition pass without sending a trigger into any mix.
    /// Reuse the live voice so trim, volume and fade behavior cannot diverge.
    pub fn preview(
        &self,
        master: f32,
    ) -> Result<impl Iterator<Item = crate::dsp::Block> + Send + 'static, String> {
        let mut voice = Voice::new(self.id, self.audio.clone(), &self.settings, master)?;
        voice.mode = PlaybackMode::Restart;
        let mut playing = true;
        Ok(std::iter::from_fn(move || {
            if !playing {
                return None;
            }
            let mut block = crate::dsp::SILENCE;
            playing = voice.render(&mut block);
            Some(block)
        }))
    }
}

/// Sounds that were handed to the mixer. Holding on to each one until nobody
/// else does keeps the audio thread from being the one that frees it.
#[derive(Default)]
pub(super) struct Sounds(Mutex<Vec<Arc<[Frame]>>>);

impl Sounds {
    fn keep(&self, sound: &Arc<[Frame]>) {
        let mut kept = self.0.lock().unwrap();
        if !kept.iter().any(|s| Arc::ptr_eq(s, sound)) {
            kept.push(sound.clone());
        }
    }
    pub(super) fn release(&self) {
        let mut kept = self.0.lock().unwrap();
        kept.retain(|sound| Arc::strong_count(sound) > 1);
    }
}

impl Session {
    pub(super) fn send_pad(&self, cmd: PadCommand) -> Result<(), String> {
        if let PadCommand::Trigger(voice, _) = &cmd {
            self.sounds.keep(&voice.data);
        }
        self.play
            .try_send(cmd)
            .map_err(|_| "Soundboard busy or stopped.".into())
    }
    pub fn play_clip(&self, clip: &Clip, overlap: bool, master: f32) -> Result<(), String> {
        self.send_pad(PadCommand::Trigger(
            Voice::new(clip.id, clip.audio.clone(), &clip.settings, master)?,
            overlap,
        ))
    }
    pub fn stop_clip(&self, id: u32) -> Result<(), String> {
        self.send_pad(PadCommand::Stop(id))
    }
    pub fn board_volume(&self, master: f32) -> Result<(), String> {
        if !(0.0..=1.0).contains(&master) {
            return Err("Invalid soundboard volume.".into());
        }
        self.send_pad(PadCommand::Volume(master))
    }
    /// Stop stale or edited voices. A removed loop must not keep playing forever.
    pub fn refresh_board(&self, old: &Bank, new: &Bank) -> Result<(), String> {
        let mut ids = [0; 32];
        let mut count = 0;
        for clip in old.clips() {
            if !new.clip(clip.id).is_ok_and(|c| {
                Arc::ptr_eq(&clip.audio, &c.audio) && clip.settings.sounds_like(&c.settings)
            }) {
                ids[count] = clip.id;
                count += 1;
            }
        }
        if count > 0 {
            self.send_pad(PadCommand::Remove(ids, count))?;
        }
        if old.settings.gain() != new.settings.gain() {
            self.board_volume(new.settings.gain())?;
        }
        Ok(())
    }
}

pub(super) enum PadCommand {
    Trigger(Voice, bool),
    Volume(f32),
    Stop(u32),
    Remove([u32; 32], usize),
    StopAll,
}
impl PadCommand {
    /// Voices fade out while the next block plays, so that no stop clicks.
    pub(super) fn apply(self, voices: &mut Vec<Voice>) {
        let playing = voices.iter_mut().filter(|v| !v.stopping);
        match self {
            Self::StopAll => playing.for_each(Voice::stop),
            Self::Stop(id) => playing.filter(|v| v.id == id).for_each(Voice::stop),
            Self::Remove(ids, count) => playing
                .filter(|v| ids[..count].contains(&v.id))
                .for_each(Voice::stop),
            Self::Volume(master) => playing.for_each(|v| v.target = v.volume * master),
            Self::Trigger(next, overlap) => {
                let (mut count, mut toggle) = (0, false);
                for voice in playing {
                    let same = voice.id == next.id;
                    toggle |=
                        same && matches!(next.mode, PlaybackMode::PlayStop | PlaybackMode::Loop);
                    if !overlap || same && next.mode != PlaybackMode::Multi {
                        voice.stop();
                    } else {
                        count += 1;
                    }
                }
                if !toggle && count < MAX_VOICES && voices.len() < voices.capacity() {
                    voices.push(next);
                }
            }
        }
    }
}

pub(super) const MAX_VOICES: usize = 16;

pub(super) struct Voice {
    pub(super) id: u32,
    data: Arc<[Frame]>,
    start: usize,
    end: usize,
    next: usize,
    fade_in: usize,
    fade_out: usize,
    mode: PlaybackMode,
    volume: f32,
    gain: f32,
    /// The gain to reach by the end of the next block.
    target: f32,
    stopping: bool,
}
impl Voice {
    pub(super) fn new(
        id: u32,
        data: Arc<[Frame]>,
        s: &PadSettings,
        master: f32,
    ) -> Result<Self, String> {
        s.validate()?;
        if data.is_empty() || !(0.0..=1.0).contains(&master) {
            return Err("Check the sound and board volume.".into());
        }
        let start = ((s.start * data.len() as f32).round() as usize).min(data.len() - 1);
        let end = ((s.end * data.len() as f32).round() as usize).clamp(start + 1, data.len());
        let fade =
            |fraction: f32| ((fraction * data.len() as f32).round() as usize).min(end - start);
        Ok(Self {
            id,
            start,
            end,
            next: start,
            fade_in: fade(s.fade_in),
            fade_out: fade(s.fade_out),
            mode: s.mode,
            volume: s.volume,
            gain: s.volume * master,
            target: s.volume * master,
            stopping: false,
            data,
        })
    }
    pub(super) fn progress(&self) -> f32 {
        (self.next - self.start) as f32 / (self.end - self.start) as f32
    }
    fn stop(&mut self) {
        self.target = 0.;
        self.stopping = true;
    }
    /// Returns whether there is more to play.
    pub(super) fn render(&mut self, output: &mut [Frame]) -> bool {
        let step = (self.target - self.gain) / output.len() as f32;
        for (i, dst) in output.iter_mut().enumerate() {
            let mut gain = self.gain + step * (i + 1) as f32;
            if self.next - self.start < self.fade_in {
                gain *= (self.next - self.start) as f32 / self.fade_in as f32;
            }
            if self.end - self.next <= self.fade_out {
                gain *= (self.end - self.next - 1) as f32 / self.fade_out as f32;
            }
            let src = self.data[self.next];
            dst[0] += src[0] * gain;
            dst[1] += src[1] * gain;
            self.next += 1;
            if self.next == self.end {
                if self.mode != PlaybackMode::Loop {
                    return false;
                }
                self.next = self.start;
            }
        }
        self.gain = self.target;
        !self.stopping
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audition_trims_looped_pad_to_one_pass_and_applies_fades() {
        let mut clip = Clip::new(1, "test".into(), vec![[1., -1.]; 12]);
        clip.settings = PadSettings {
            start: 0.25,
            end: 0.75,
            fade_in: 0.16,
            fade_out: 0.16,
            mode: PlaybackMode::Loop,
            ..Default::default()
        };
        let mut preview = clip.preview(0.5).unwrap();
        let block = preview.next().unwrap();
        assert_eq!(block[0], [0.; 2]);
        assert_eq!(block[2], [0.5, -0.5]);
        assert!(block[5..].iter().all(|f| *f == [0.; 2]));
        assert!(preview.next().is_none());
    }

    fn trigger(id: u32, mode: PlaybackMode, overlap: bool) -> PadCommand {
        PadCommand::Trigger(
            Voice::new(
                id,
                vec![[1., -1.]; 8].into(),
                &PadSettings {
                    mode,
                    ..Default::default()
                },
                1.,
            )
            .unwrap(),
            overlap,
        )
    }
    #[test]
    fn trim_fades_stereo_levels_and_loop_across_a_block() {
        let mut v = Voice::new(
            1,
            vec![[1., -1.]; 12].into(),
            &PadSettings {
                start: 0.25,
                end: 0.75,
                fade_in: 2. / 12.,
                fade_out: 2. / 12.,
                volume: 0.5,
                mode: PlaybackMode::Loop,
                ..Default::default()
            },
            0.5,
        )
        .unwrap();
        let mut output = [[0.; 2]; 9];
        assert!(v.render(&mut output));
        assert_eq!(
            output.map(|x| x[0]),
            [0., 0.125, 0.25, 0.25, 0.125, 0., 0., 0.125, 0.25]
        );
        assert!(output.iter().all(|x| x[0] == -x[1]));
        assert_eq!(v.progress(), 0.5);
        v.mode = PlaybackMode::PlayStop;
        assert!(!v.render(&mut [[0.; 2]; 3]));
    }
    fn play(voices: &mut Vec<Voice>) -> [Frame; 4] {
        let mut output = [[0.; 2]; 4];
        voices.retain_mut(|v| v.render(&mut output));
        output
    }
    #[test]
    fn playback_modes_overlap_stop_and_mute() {
        use PlaybackMode::*;
        let mut voices = Vec::with_capacity(2 * MAX_VOICES);
        for mode in [PlayStop, Loop] {
            trigger(1, mode, true).apply(&mut voices);
            trigger(1, mode, true).apply(&mut voices);
            play(&mut voices);
            assert!(voices.is_empty());
        }
        trigger(1, Restart, true).apply(&mut voices);
        play(&mut voices);
        trigger(1, Restart, true).apply(&mut voices);
        assert_eq!(voices.len(), 2);
        play(&mut voices);
        assert_eq!(voices.len(), 1);
        assert_eq!(voices[0].progress(), 0.5);
        voices.clear();
        for _ in 0..20 {
            trigger(2, Multi, true).apply(&mut voices);
        }
        assert_eq!(voices.len(), MAX_VOICES);
        trigger(3, Loop, false).apply(&mut voices);
        assert_eq!(voices.len(), MAX_VOICES + 1);
        play(&mut voices);
        assert_eq!(voices.len(), 1);
        assert_eq!(voices[0].id, 3);
    }
    #[test]
    fn stops_and_volume_changes_fade_over_one_block() {
        let mut voices = Vec::with_capacity(2 * MAX_VOICES);
        trigger(1, PlaybackMode::Loop, true).apply(&mut voices);
        assert_eq!(play(&mut voices), [[1., -1.]; 4]);
        PadCommand::Volume(0.).apply(&mut voices);
        assert_eq!(play(&mut voices).map(|f| f[0]), [0.75, 0.5, 0.25, 0.]);
        assert_eq!(play(&mut voices), [[0.; 2]; 4]);
        PadCommand::Volume(1.).apply(&mut voices);
        assert_eq!(play(&mut voices).map(|f| f[1]), [-0.25, -0.5, -0.75, -1.]);
        PadCommand::Stop(2).apply(&mut voices);
        assert_eq!(play(&mut voices), [[1., -1.]; 4]);
        PadCommand::Stop(1).apply(&mut voices);
        // A volume change on its way out must not bring it back.
        PadCommand::Volume(1.).apply(&mut voices);
        assert_eq!(play(&mut voices).map(|f| f[0]), [0.75, 0.5, 0.25, 0.]);
        assert!(voices.is_empty());
    }
    #[test]
    fn a_sound_is_kept_until_the_mixer_lets_go_of_it() {
        let sounds = Sounds::default();
        let sound: Arc<[Frame]> = vec![[0.; 2]; 8].into();
        let playing = sound.clone();
        sounds.keep(&sound);
        sounds.keep(&sound);
        drop(sound);
        sounds.release();
        assert_eq!(Arc::strong_count(&playing), 2);
        drop(playing);
        sounds.release();
        assert!(sounds.0.lock().unwrap().is_empty());
    }
}
