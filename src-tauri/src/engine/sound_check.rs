//! One explicit, in-memory recording. The audio thread never waits or allocates.
use crate::dsp::{Block, Frame, FRAMES, RATE};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

const LIMIT: usize = RATE as usize * 10;

#[derive(Default, Clone)]
pub struct SoundCheck(Arc<Tap>);

#[derive(Default)]
struct Tap {
    active: AtomicBool,
    capture: Mutex<Capture>,
}
#[derive(Default)]
struct Capture {
    channel: usize,
    mix: bool,
    data: Vec<Frame>,
}

impl SoundCheck {
    pub fn start(&self, channel: usize) -> Result<(), String> {
        self.begin(channel, false)
    }
    /// Capture the finished stereo program before per-device playback trims.
    /// Sharing the existing bounded tap keeps the idle audio path unchanged.
    pub fn start_mix(&self, mix: usize) -> Result<(), String> {
        self.begin(mix, true)
    }
    fn begin(&self, channel: usize, mix: bool) -> Result<(), String> {
        let mut guard = self
            .0
            .capture
            .lock()
            .map_err(|_| "Sound Check is unavailable.")?;
        *guard = Capture {
            channel,
            mix,
            data: Vec::with_capacity(LIMIT),
        };
        self.0.active.store(true, Ordering::Release);
        Ok(())
    }
    pub fn recording(&self) -> bool {
        self.0.active.load(Ordering::Acquire)
    }
    pub fn finish(&self) -> Result<Vec<Frame>, String> {
        self.0.active.store(false, Ordering::Release);
        let mut guard = self
            .0
            .capture
            .lock()
            .map_err(|_| "Sound Check is unavailable.")?;
        Ok(std::mem::take(&mut guard.data))
    }
    pub(super) fn capture(&self, inputs: &[Block], mixes: &[Block]) {
        if !self.recording() {
            return;
        }
        let Ok(mut write) = self.0.capture.try_lock() else {
            return;
        };
        if !self.recording() {
            return;
        }
        let source = if write.mix { mixes } else { inputs };
        if let Some(block) = source.get(write.channel) {
            if write.data.len() + FRAMES <= LIMIT {
                write.data.extend_from_slice(block);
                if write.data.len() < LIMIT {
                    return;
                }
            }
        }
        self.0.active.store(false, Ordering::Release);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recording_is_opt_in_bounded_and_channel_specific() {
        let tap = SoundCheck::default();
        let data = [[[0.1; 2]; FRAMES], [[0.2; 2]; FRAMES]];
        tap.capture(&data, &[]);
        assert!(tap.finish().unwrap().is_empty());
        tap.start(1).unwrap();
        for _ in 0..LIMIT / FRAMES + 5 {
            tap.capture(&data, &[])
        }
        assert!(!tap.recording());
        let take = tap.finish().unwrap();
        assert_eq!(take.len(), LIMIT);
        assert!(take.iter().all(|f| *f == [0.2; 2]));
        assert!(tap.finish().unwrap().is_empty());
        tap.start(0).unwrap();
        tap.capture(&data, &[]);
        assert_eq!(tap.finish().unwrap().len(), FRAMES);
    }

    #[test]
    fn mix_check_selects_post_mix_stereo_and_never_falls_back_to_a_mic() {
        let tap = SoundCheck::default();
        let inputs = [[[0.75; 2]; FRAMES]; 2];
        let outputs = [[[0.1; 2]; FRAMES], [[0.2, -0.3]; FRAMES]];
        tap.start_mix(1).unwrap();
        tap.capture(&inputs, &outputs);
        assert_eq!(tap.finish().unwrap(), vec![[0.2, -0.3]; FRAMES]);
        tap.start_mix(1).unwrap();
        tap.capture(&inputs, &outputs[..1]);
        assert!(!tap.recording());
        assert!(tap.finish().unwrap().is_empty());
    }
}
