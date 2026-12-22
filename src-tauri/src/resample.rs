//! Sample rate conversion for devices, apps and imported sounds.
use crate::dsp::{Frame, FRAMES, RATE};
use rtrb::Consumer;
use rubato::{
    audioadapter_buffers::direct::InterleavedSlice, Async, FixedAsync, Resampler,
    SincInterpolationParameters, SincInterpolationType, Slip, WindowFunction,
};

/// The shortest piece of a live stream that can be converted.
pub(crate) const SHORTEST: usize = 4;

/// A windowed sinc filter, flat up to 20 kHz between 44.1 and 48 kHz. The step
/// is the number of input frames per output frame.
fn sinc(step: f64) -> Async<f32> {
    let parameters = SincInterpolationParameters {
        // A lower output rate needs a lower cutoff, and with it more taps.
        sinc_len: (32. * step.max(1.)) as usize,
        f_cutoff: Some(1.),
        oversampling_factor: 256,
        interpolation: SincInterpolationType::Linear,
        window: WindowFunction::BlackmanHarris,
    };
    // Real clocks stay well within one percent of their nominal rate.
    Async::new_sinc(1. / step, 1.01, &parameters, FRAMES, 2, FixedAsync::Output)
        .expect("sample rates are positive")
}

/// Convert a complete sound to the mixer's rate.
pub(crate) fn sound(frames: Vec<Frame>, rate: u32) -> Result<Vec<Frame>, String> {
    if rate == RATE || frames.is_empty() {
        return Ok(frames);
    }
    let mut converter = sinc(rate as f64 / RATE as f64);
    let mut out = vec![[0.; 2]; converter.process_all_needed_output_len(frames.len())];
    let room = out.len();
    let from = InterleavedSlice::new(frames.as_flattened(), 2, frames.len());
    let to = InterleavedSlice::new_mut(out.as_flattened_mut(), 2, room);
    let (from, mut to) = (from.map_err(message)?, to.map_err(message)?);
    let (_, length) = converter
        .process_all_into_buffer(&from, &mut to, frames.len(), None)
        .map_err(message)?;
    out.truncate(length);
    Ok(out)
}

fn message(e: impl std::fmt::Display) -> String {
    format!("Cannot convert this sound. {e}")
}

/// Converts a live stream whose clock drifts against the one that reads it.
/// Allocates everything up front, for use on audio threads.
pub(crate) struct Live {
    converter: Box<dyn Resampler<f32>>,
    input: Vec<Frame>,
}

impl Live {
    pub(crate) fn new(step: f64) -> Self {
        let converter: Box<dyn Resampler<f32>> = if step == 1. {
            // Equal rates pass through untouched. Once the clocks are a whole
            // frame apart, a short fade adds or drops one.
            Box::new(Slip::new(FRAMES, 2, FixedAsync::Output).expect("a block has enough frames"))
        } else {
            Box::new(sinc(step))
        };
        let input = vec![[0.; 2]; converter.input_frames_max()];
        Self { converter, input }
    }

    pub(crate) fn reset(&mut self) {
        self.converter.reset();
    }

    /// Fill between `SHORTEST` and `FRAMES` output frames, at the rate that the
    /// clocks currently run at. Returns whether the queue had enough for that.
    /// Silence takes the place of what is missing.
    pub(crate) fn render(
        &mut self,
        queue: &mut Consumer<Frame>,
        step: f64,
        out: &mut [Frame],
    ) -> bool {
        if let Some(converter) = self.converter.as_resizable() {
            let _ = converter.set_chunk_size(out.len());
        }
        if let Some(converter) = self.converter.as_adjustable() {
            let _ = converter.set_resample_ratio(1. / step, false);
        }
        let need = self.converter.input_frames_next();
        let ready = queue.slots().min(need);
        let input = &mut self.input[..need];
        if let Ok(chunk) = queue.read_chunk(ready) {
            let (first, second) = chunk.as_slices();
            input[..first.len()].copy_from_slice(first);
            input[first.len()..ready].copy_from_slice(second);
            chunk.commit_all();
        }
        input[ready..].fill([0.; 2]);
        let frames = out.len();
        let from = InterleavedSlice::new(input.as_flattened(), 2, need);
        let to = InterleavedSlice::new_mut(out.as_flattened_mut(), 2, frames);
        if let (Ok(from), Ok(mut to)) = (from, to) {
            let _ = self.converter.process_into_buffer(&from, &mut to, None);
        }
        ready == need
    }
}
