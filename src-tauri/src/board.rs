use crate::dsp::{Frame, RATE};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::Path,
    sync::{Arc, OnceLock},
};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions,
    io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum PlaybackMode {
    PlayStop,
    Loop,
    // Version 1 workspaces retriggered a pad when pressed twice.
    #[default]
    Restart,
    Multi,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct PadSettings {
    pub mode: PlaybackMode,
    pub volume: f32,
    pub start: f32,
    pub end: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub category: Option<String>,
    pub emoji: String,
    pub color: usize,
    pub hotkey: Option<String>,
}
impl Default for PadSettings {
    fn default() -> Self {
        Self {
            mode: PlaybackMode::Restart,
            volume: 1.,
            start: 0.,
            end: 1.,
            fade_in: 0.,
            fade_out: 0.,
            category: None,
            emoji: String::new(),
            color: 6,
            hotkey: None,
        }
    }
}
impl PadSettings {
    /// Whether playback is the same. The rest only changes how a pad looks.
    pub(crate) fn sounds_like(&self, other: &Self) -> bool {
        let key = |s: &Self| (s.mode, s.volume, s.start, s.end, s.fade_in, s.fade_out);
        key(self) == key(other)
    }
    pub fn validate(&self) -> Result<(), String> {
        if ![
            self.volume,
            self.start,
            self.end,
            self.fade_in,
            self.fade_out,
        ]
        .iter()
        .all(|v| (0.0..=1.0).contains(v))
            || self.start >= self.end
        {
            return Err("Check volume, fades and the start and end of the sound.".into());
        }
        if self.color >= 8
            || self.emoji.len() > 64
            || self
                .hotkey
                .as_ref()
                .is_some_and(|k| k.is_empty() || k.len() > 64)
        {
            return Err("Check the pad color, artwork and shortcut.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Category {
    pub name: String,
    pub collapsed: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct BoardSettings {
    pub volume: f32,
    pub muted: bool,
    pub categories: Vec<Category>,
    pub uncategorized_collapsed: bool,
}
impl Default for BoardSettings {
    fn default() -> Self {
        Self {
            volume: 1.,
            muted: false,
            categories: vec![],
            uncategorized_collapsed: false,
        }
    }
}
impl BoardSettings {
    pub fn gain(&self) -> f32 {
        if self.muted {
            0.
        } else {
            self.volume
        }
    }
}

#[derive(Serialize, Clone)]
pub struct Clip {
    pub id: u32,
    pub name: String,
    pub seconds: f32,
    pub settings: PadSettings,
    #[serde(skip)]
    pub audio: Arc<[Frame]>,
    #[serde(skip)]
    pub waveform: Arc<[f32]>,
    /// Content name of `audio` in the local library, computed at most once.
    /// Clones share it, as they share the audio itself.
    #[serde(skip)]
    pub(crate) digest: Arc<OnceLock<String>>,
}
impl Clip {
    pub(crate) fn new(id: u32, name: String, frames: Vec<Frame>) -> Self {
        Self::from_audio(id, name, frames.into())
    }
    pub(crate) fn from_audio(id: u32, name: String, audio: Arc<[Frame]>) -> Self {
        // Compute once during decode, never rescan PCM while dragging a handle.
        let waveform = audio
            .chunks(audio.len().div_ceil(128).max(1))
            .map(|bin| {
                bin.iter()
                    .flatten()
                    .fold(0f32, |peak, sample| peak.max(sample.abs()))
            })
            .collect();
        Self {
            id,
            name,
            waveform,
            seconds: audio.len() as f32 / RATE as f32,
            settings: PadSettings::default(),
            audio,
            digest: Arc::default(),
        }
    }
    pub fn duration(&self) -> f32 {
        self.seconds * (self.settings.end - self.settings.start)
    }
}

pub fn decode(path: &Path, id: u32) -> Result<Clip, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?
        .format;
    let track = format
        .default_track()
        .ok_or("This file has no playable track.")?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let mut frames = Vec::new();
    // Reserve the whole sound once when the container states its length.
    if let (Some(n), Some(rate)) = (track.codec_params.n_frames, track.codec_params.sample_rate) {
        let estimate = (n as f64 * RATE as f64 / rate.max(1) as f64).ceil() as usize;
        frames.reserve(estimate.min(RATE as usize * 60) + 1);
    }
    let mut pos = 0f64;
    let mut step = 1f64;
    let mut previous = None;
    // One interleaving buffer for the whole file, grown only for a larger packet.
    let mut samples: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // One malformed packet is skipped. The decoder stays usable.
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        };
        let spec = *decoded.spec();
        if spec.rate == 0 || spec.channels.count() == 0 {
            return Err("Invalid sound format.".into());
        }
        step = spec.rate as f64 / RATE as f64;
        let needed = decoded.capacity() * spec.channels.count();
        let samples = match &mut samples {
            Some(buffer) if buffer.capacity() >= needed => buffer,
            slot => slot.insert(SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)),
        };
        samples.copy_interleaved_ref(decoded);
        // `pos` is the next output time, measured from the previous input
        // frame. Each input frame closes the interval that starts there.
        for s in samples.samples().chunks_exact(spec.channels.count()) {
            let frame = [s[0], s.get(1).copied().unwrap_or(s[0])];
            let Some(last) = previous.replace(frame) else {
                continue;
            };
            while pos < 1. {
                frames.push([
                    last[0] + (frame[0] - last[0]) * pos as f32,
                    last[1] + (frame[1] - last[1]) * pos as f32,
                ]);
                pos += step;
                if frames.len() > RATE as usize * 60 {
                    return Err("Choose a sound no longer than one minute.".into());
                }
            }
            pos -= 1.;
        }
    }
    // The final frame lasts one input period. Hold it for the output times
    // that fall inside that period, so the sound keeps its full length.
    if let Some(last) = previous {
        while pos < 1. {
            frames.push(last);
            pos += step;
        }
    }
    if frames.is_empty() {
        return Err("The sound contains no samples.".into());
    }
    Ok(Clip::new(
        id,
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        frames,
    ))
}

#[derive(Default, Clone)]
pub struct Bank {
    pub(crate) clips: Vec<Clip>,
    pub(crate) next: u32,
    pub settings: BoardSettings,
}
impl Bank {
    #[cfg(feature = "visual-test")]
    pub fn sample_board() -> Self {
        let mut bank = Self::default();
        for name in ["Reactions", "Transitions"] {
            bank.settings.categories.push(Category {
                name: name.to_owned(),
                collapsed: false,
            });
        }
        for (i, (name, emoji, color, mode)) in [
            ("Applause", "👏", 2, PlaybackMode::PlayStop),
            ("Air horn", "📣", 0, PlaybackMode::Restart),
            ("Drum roll", "🥁", 6, PlaybackMode::Loop),
            ("Crowd cheer", "🎉", 3, PlaybackMode::Multi),
            ("Bell", "🔔", 7, PlaybackMode::Restart),
            ("Next round", "🎮", 4, PlaybackMode::PlayStop),
            ("Break", "☕", 1, PlaybackMode::Loop),
            ("Showtime", "🎬", 5, PlaybackMode::Restart),
        ]
        .into_iter()
        .enumerate()
        {
            bank.next += 1;
            let data = (0..RATE as usize + i * 3120)
                .map(|n| [(n as f32 * 0.0001).sin() * 0.25; 2])
                .collect();
            let mut clip = Clip::new(bank.next, name.to_owned(), data);
            clip.settings = PadSettings {
                color,
                mode,
                emoji: emoji.to_owned(),
                category: Some(bank.settings.categories[i / 5].name.clone()),
                ..Default::default()
            };
            bank.clips.push(clip);
        }
        bank
    }
    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }
    pub fn clip(&self, id: u32) -> Result<&Clip, String> {
        self.clips
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| "Sound is no longer loaded.".into())
    }
    pub fn validate(&self) -> Result<(), String> {
        let categories = &self.settings.categories;
        if categories.len() > 64 || !(0.0..=1.0).contains(&self.settings.volume) {
            return Err("Check the board volume and keep up to 64 categories.".into());
        }
        for (i, cat) in categories.iter().enumerate() {
            if cat.name.trim().is_empty()
                || cat.name.len() > 128
                || categories[..i]
                    .iter()
                    .any(|c| c.name.eq_ignore_ascii_case(&cat.name))
            {
                return Err("Give each category a unique, short name.".into());
            }
        }
        for (i, clip) in self.clips.iter().enumerate() {
            clip.settings.validate()?;
            if clip.name.len() > 1024
                || clip
                    .settings
                    .category
                    .as_ref()
                    .is_some_and(|s| !categories.iter().any(|c| c.name == *s))
            {
                return Err("Check the pad name and category.".into());
            }
            if clip.settings.hotkey.is_some()
                && self.clips[..i]
                    .iter()
                    .any(|c| c.settings.hotkey == clip.settings.hotkey)
            {
                return Err("Another sound already uses that shortcut.".into());
            }
        }
        if self.clips.len() > 32
            || self.clips.iter().map(|c| c.audio.len()).sum::<usize>() > RATE as usize * 300
        {
            return Err("The board supports 32 pads and five minutes of audio.".into());
        }
        Ok(())
    }
    pub fn update(&mut self, clip: Clip) -> Result<(), String> {
        let index = self
            .clips
            .iter()
            .position(|c| c.id == clip.id)
            .ok_or("Sound is no longer loaded.")?;
        let previous = std::mem::replace(&mut self.clips[index], clip);
        if let Err(error) = self.validate() {
            self.clips[index] = previous;
            return Err(error);
        }
        Ok(())
    }
    pub fn change_category(&mut self, old: &str, name: Option<&str>) {
        if let Some(i) = self.settings.categories.iter().position(|c| c.name == old) {
            if let Some(name) = name {
                self.settings.categories[i].name = name.into();
            } else {
                self.settings.categories.remove(i);
            }
            for clip in &mut self.clips {
                if clip.settings.category.as_deref() == Some(old) {
                    clip.settings.category = name.map(String::from);
                }
            }
        }
    }
    pub fn move_pad(&mut self, id: u32, category: Option<String>, target: Option<u32>) {
        if target == Some(id) {
            return;
        }
        if let Some(from) = self.clips.iter().position(|c| c.id == id) {
            let mut pad = self.clips.remove(from);
            pad.settings.category = category;
            let to = self
                .clips
                .iter()
                .position(|c| Some(c.id) == target)
                .unwrap_or(self.clips.len());
            self.clips.insert(to, pad);
        }
    }
    pub fn append(&mut self, other: &Bank) -> Result<(), String> {
        if self.clips.len() + other.clips.len() > 32
            || self
                .clips
                .iter()
                .chain(&other.clips)
                .map(|c| c.audio.len())
                .sum::<usize>()
                > RATE as usize * 300
        {
            return Err("The combined board exceeds 32 pads or five minutes of audio.".into());
        }
        let mut merged = self.clone();
        for category in &other.settings.categories {
            if !merged
                .settings
                .categories
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(&category.name))
            {
                merged.settings.categories.push(category.clone());
            }
        }
        for mut clip in other.clips.iter().cloned() {
            merged.next += 1;
            clip.id = merged.next;
            if let Some(label) = &clip.settings.category {
                clip.settings.category = merged
                    .settings
                    .categories
                    .iter()
                    .find(|c| c.name.eq_ignore_ascii_case(label))
                    .map(|c| c.name.clone());
            }
            if merged
                .clips
                .iter()
                .any(|c| c.settings.hotkey == clip.settings.hotkey)
            {
                clip.settings.hotkey = None;
            }
            merged.clips.push(clip);
        }
        merged.validate()?;
        *self = merged;
        Ok(())
    }
    pub fn add(&mut self, path: &Path) -> Result<Clip, String> {
        if self.clips.len() >= 32 {
            return Err("Remove a sound first. The soundboard supports 32 pads.".into());
        }
        self.next += 1;
        let sound = decode(path, self.next)?;
        if self.clips.iter().map(|c| c.audio.len()).sum::<usize>() + sound.audio.len()
            > RATE as usize * 300
        {
            return Err("The soundboard holds five minutes of audio.".into());
        }
        self.clips.push(sound.clone());
        Ok(sound)
    }
    pub fn remove(&mut self, id: u32) {
        self.clips.retain(|c| c.id != id)
    }
    pub fn get(&self, id: u32) -> Result<Arc<[Frame]>, String> {
        Ok(self.clip(id)?.audio.clone())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) fn write_wav(path: &Path) {
        let mut data = b"RIFF".to_vec();
        data.extend(516u32.to_le_bytes());
        data.extend(b"WAVEfmt ");
        data.extend(16u32.to_le_bytes());
        data.extend([1, 0, 1, 0]);
        data.extend(24000u32.to_le_bytes());
        data.extend(48000u32.to_le_bytes());
        data.extend([2, 0, 16, 0]);
        data.extend(b"data");
        data.extend(480u32.to_le_bytes());
        for _ in 0..240 {
            data.extend(8192i16.to_le_bytes());
        }
        std::fs::write(path, data).unwrap();
    }
    #[test]
    fn reads_mono_pcm_duplicates_channels_and_converts_rate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sound.wav");
        write_wav(&path);
        let mut b = Bank::default();
        let clip = b.add(&path);
        std::fs::remove_file(path).unwrap();
        let clip = clip.unwrap();
        assert_eq!(clip.audio.len(), 480);
        assert_eq!(clip.audio[32], [0.25; 2]);
        b.remove(clip.id);
        assert!(b.get(clip.id).is_err());
    }
    #[test]
    fn native_rate_sounds_decode_sample_for_sample() {
        let samples = [4096i16, 8192, 16384, -16384];
        let mut data = b"RIFF".to_vec();
        data.extend((36 + 2 * samples.len() as u32).to_le_bytes());
        data.extend(b"WAVEfmt ");
        data.extend(16u32.to_le_bytes());
        data.extend([1, 0, 1, 0]);
        data.extend(48000u32.to_le_bytes());
        data.extend(96000u32.to_le_bytes());
        data.extend([2, 0, 16, 0]);
        data.extend(b"data");
        data.extend((2 * samples.len() as u32).to_le_bytes());
        for s in samples {
            data.extend(s.to_le_bytes());
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("exact.wav");
        std::fs::write(&path, data).unwrap();
        let clip = decode(&path, 1).unwrap();
        let left: Vec<f32> = clip.audio.iter().map(|f| f[0]).collect();
        assert_eq!(left, [0.125, 0.25, 0.5, -0.5]);
    }
    #[test]
    fn board_move_rename_and_remove_do_not_modify_shared_samples() {
        let mut bank = Bank::default();
        bank.settings.categories.push(Category {
            name: "FX".into(),
            collapsed: false,
        });
        for i in 1..=3 {
            bank.clips
                .push(Clip::new(i, format!("Sound {i}"), vec![[0.25, 0.125]; 48]));
        }
        let original = bank.clone();
        bank.move_pad(3, Some("FX".into()), Some(1));
        assert_eq!(
            bank.clips.iter().map(|c| c.id).collect::<Vec<_>>(),
            [3, 1, 2]
        );
        bank.change_category("FX", Some("Bells"));
        assert_eq!(
            bank.clip(3).unwrap().settings.category.as_deref(),
            Some("Bells")
        );
        bank.change_category("Bells", None);
        assert!(bank.settings.categories.is_empty());
        assert!(bank.clip(3).unwrap().settings.category.is_none());
        assert!(Arc::ptr_eq(
            &original.get(3).unwrap(),
            &bank.get(3).unwrap()
        ));
        let mut bad = bank.clip(3).unwrap().clone();
        bad.settings.start = 1.;
        assert!(bank.update(bad).is_err());
        assert_eq!(bank.clip(3).unwrap().settings.start, 0.);
        bank.validate().unwrap();
    }
}
