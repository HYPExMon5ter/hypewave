//! Native I/O. Each callback owns one side of a bounded, lock-free stereo queue.
//! Only the DSP thread touches the mix buffers. Device clocks may drift relative to one another.
use crate::{
    dsp::{Frame, FRAMES, RATE},
    realtime::raise_callback_thread,
    resample::{self, SHORTEST},
    Device,
};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use rtrb::{Consumer, Producer, RingBuffer};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc,
};

#[derive(Serialize, Default, Clone)]
pub struct Inventory {
    pub inputs: Vec<Device>,
    pub outputs: Vec<Device>,
    pub apps: Vec<Device>,
    pub warnings: Vec<String>,
}

fn device_key(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|i| i.to_string())
}

pub fn inventory() -> Inventory {
    let mut devices = hardware();
    devices.apps = crate::apps::list().unwrap_or_else(|e| {
        devices.warnings.push(format!("App audio unavailable: {e}"));
        Vec::new()
    });
    devices
}

/// Endpoint checks must not enumerate processes or poll app sessions.
pub fn hardware() -> Inventory {
    let host = cpal::default_host();
    let mut warnings = Vec::new();
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let default_in = host.default_input_device().as_ref().and_then(device_key);
    let default_out = host.default_output_device().as_ref().and_then(device_key);
    match host.devices() {
        Ok(devices) => {
            for d in devices {
                let (Some(id), Ok(desc)) = (device_key(&d), d.description()) else {
                    continue;
                };
                let mut name = desc.name().to_string();
                let (mut input, mut output) = (d.supports_input(), d.supports_output());
                if let Some((label, record, play)) = cable_endpoint(&id) {
                    name = label;
                    input &= record;
                    output &= play;
                }
                if input {
                    inputs.push(Device {
                        default: default_in.as_ref() == Some(&id),
                        name: name.clone(),
                        id: id.clone(),
                        game: false,
                    });
                }
                if output {
                    outputs.push(Device {
                        default: default_out.as_ref() == Some(&id),
                        name,
                        id,
                        game: false,
                    });
                }
            }
        }
        Err(e) => warnings.push(format!("Audio devices unavailable: {e}")),
    }
    for list in [&mut inputs, &mut outputs] {
        list.sort_by_key(|d| (!d.default, d.name.to_lowercase()));
    }
    Inventory {
        inputs,
        outputs,
        apps: Vec::new(),
        warnings,
    }
}

// PipeWire also enumerates a sink's monitor and the remap module's internal
// stream as inputs. All three can have the same label and arbitrary ordering.
// Only present the named source and playback sink for our own cable format.
fn cable_endpoint(id: &str) -> Option<(String, bool, bool)> {
    let (host, node) = id.split_once(':')?;
    if !matches!(host, "pipewire" | "pulseaudio") {
        return None;
    }
    let internal = node.starts_with("input.");
    let node = node.strip_prefix("input.").unwrap_or(node);
    let mut fields = node.strip_prefix("hypewave_cable_")?.split('_');
    let number = fields.next()?.parse::<usize>().ok()?;
    fields.next()?.parse::<u32>().ok()?;
    fields.next()?.parse::<u128>().ok()?;
    let kind = fields.next()?;
    if fields.next().is_some() || !matches!(kind, "source" | "sink" | "sink.monitor") {
        return None;
    }
    Some((
        format!("HYPEWave Cable {number}"),
        !internal && kind == "source",
        !internal && kind == "sink",
    ))
}

pub fn resolve(id: &str) -> Result<cpal::Device, String> {
    let key = id
        .parse::<cpal::DeviceId>()
        .map_err(|_| "Invalid audio device ID")?;
    cpal::default_host()
        .device_by_id(&key)
        .ok_or("Device disconnected. Refresh devices and select it again.".into())
}

#[derive(Clone, Default)]
pub struct Health {
    pub failed: Arc<AtomicBool>,
    pub lost: Arc<AtomicU64>,
    pub underruns: Arc<AtomicU64>,
    pub glitches: Arc<AtomicU64>,
}
impl Health {
    fn stream_error(&self, error: cpal::Error) {
        // WASAPI also calls the error handler for recoverable discontinuities.
        if error.kind() == cpal::ErrorKind::Xrun {
            self.glitches.fetch_add(1, Ordering::Relaxed);
        } else {
            self.failed.store(true, Ordering::Release);
        }
    }
}

pub struct Feed {
    queue: Producer<Frame>,
    health: Health,
    packet: Arc<AtomicUsize>,
}
impl Feed {
    pub(crate) fn failed(&self) -> bool {
        self.health.failed.load(Ordering::Acquire)
    }
    // Publish complete packets with a single cursor update. The reader uses
    // the real device period to distinguish normal bursts from a stalled mix.
    pub fn write(&mut self, frames: impl ExactSizeIterator<Item = Frame>) {
        let count = frames.len();
        if count == 0 || self.failed() {
            return;
        }
        self.packet.store(count, Ordering::Relaxed);
        let space = self.queue.slots().min(count);
        let sent = self
            .queue
            .write_chunk_uninit(space)
            .map_or(0, |chunk| chunk.fill_from_iter(frames));
        if sent < count {
            self.health
                .lost
                .fetch_add((count - sent) as u64, Ordering::Relaxed);
        }
    }

    pub fn push(&mut self, frame: Frame) {
        if self.queue.push(frame).is_err() {
            self.health.lost.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub struct Reader {
    queue: Consumer<Frame>,
    health: Health,
    /// Queued frames per output frame, at the nominal rates.
    step: f64,
    /// The same, adjusted to how fast both clocks actually run.
    ratio: f64,
    converter: resample::Live,
    output: Vec<Frame>,
    primed: bool,
    target: usize,
    pre_roll: usize,
    extra_reserve: usize,
    packet: Arc<AtomicUsize>,
}

pub fn pipe(input_rate: u32, output_rate: u32, health: &Health) -> (Feed, Reader) {
    let capacity = (input_rate as usize / 4).max(4096);
    let (queue, consumer) = RingBuffer::new(capacity);
    let step = input_rate as f64 / output_rate as f64;
    let packet = Arc::new(AtomicUsize::new(FRAMES));
    (
        Feed {
            queue,
            packet: packet.clone(),
            health: health.clone(),
        },
        Reader {
            queue: consumer,
            health: health.clone(),
            step,
            ratio: step,
            converter: resample::Live::new(step),
            output: vec![[0.; 2]; FRAMES],
            primed: false,
            target: input_rate as usize / 100,
            pre_roll: 0,
            extra_reserve: 0,
            packet,
        },
    )
}

pub(crate) fn app_pipe(health: &Health) -> (Feed, Reader) {
    let (feed, reader) = pipe(RATE, RATE, health);
    // Linux process capture can split a single server period into several
    // 5 ms reads followed by a gap. Reserve three additional render blocks for
    // this path only. Device monitoring and sound pads keep the shorter path.
    #[cfg(target_os = "linux")]
    let reader = Reader {
        extra_reserve: 3 * FRAMES,
        ..reader
    };
    (feed, reader)
}
impl Reader {
    pub(crate) fn reserve_network_blocks(&mut self, blocks: usize) {
        self.extra_reserve = blocks * FRAMES;
    }

    fn begin(&mut self, frames: usize) {
        if self.health.failed.load(Ordering::Acquire) {
            self.primed = false;
            return;
        }
        let mut count = self.queue.slots();
        let need = (frames as f64 * self.step).ceil() as usize;
        let target = self.target.max(need);
        let packet = self.packet.load(Ordering::Relaxed);
        // A requested reserve is latency the listener chose, not a backlog.
        let backlog = count > target * 5 + packet + self.extra_reserve;
        if backlog {
            let skip = count - target - packet.max(need) - self.extra_reserve;
            if let Ok(chunk) = self.queue.read_chunk(skip) {
                chunk.commit_all();
                self.health.lost.fetch_add(skip as u64, Ordering::Relaxed);
                count -= skip;
                // The converter's own history also predates the jump.
                self.primed = false;
                self.ratio = self.step;
            }
        }
        // On average, half a packet is waiting. The rest is room for jitter.
        let center = need + self.extra_reserve + packet / 2 + self.target * 3 / 4;
        if !self.primed {
            // Cover a full producer period, this read, two frames of lookahead,
            // and 3.3 ms of scheduling jitter. A partial first block avoids
            // rounding startup latency up to another full device period.
            let fill = packet + need + self.target / 3 + self.extra_reserve + 2;
            // Starting below the center would only make up for it later.
            let fill = fill.max(center);
            if count == 0 {
                return;
            }
            self.pre_roll = (fill.saturating_sub(count) as f64 / self.step).ceil() as usize;
            self.converter.reset();
            self.primed = true;
        }
        // Rate-match over time instead of accumulating delay on independent hardware clocks.
        let error = (count as f64 - center as f64) / self.target as f64;
        let desired = self.step * (1. + error * 0.001);
        let smoothing = (0.05 * need as f64 / self.target as f64).min(0.5);
        self.ratio = (self.ratio + (desired - self.ratio) * smoothing)
            .clamp(self.step * 0.997, self.step * 1.003);
    }

    /// The next `frames` frames, or nothing during silence.
    pub fn read(&mut self, frames: usize) -> Option<&[Frame]> {
        self.begin(frames);
        if !self.primed {
            return None;
        }
        // Grows at most once, on the first request of a device.
        if self.output.len() < frames {
            self.output.resize(frames, [0.; 2]);
        }
        let mut silent = self.pre_roll.min(frames);
        self.pre_roll -= silent;
        if frames - silent < SHORTEST {
            silent = frames;
        }
        let (quiet, mut rest) = self.output[..frames].split_at_mut(silent);
        quiet.fill([0.; 2]);
        while !rest.is_empty() {
            // Split evenly. A short remainder could not be converted.
            let pieces = rest.len().div_ceil(FRAMES);
            let (piece, next) = rest.split_at_mut(rest.len().div_ceil(pieces));
            rest = next;
            if !self.converter.render(&mut self.queue, self.ratio, piece) {
                self.primed = false;
                self.health.underruns.fetch_add(1, Ordering::Relaxed);
                rest.fill([0.; 2]);
                break;
            }
        }
        Some(&self.output[..frames])
    }

    /// Mix the next frames into `dst`.
    pub fn add_into(&mut self, dst: &mut [Frame]) {
        let audio = self.read(dst.len()).unwrap_or_default();
        for (dst, [l, r]) in dst.iter_mut().zip(audio) {
            dst[0] += l;
            dst[1] += r;
        }
    }

    #[cfg(test)]
    pub(crate) fn take(&mut self, frames: usize) -> Vec<Frame> {
        let audio = self.read(frames).map(<[Frame]>::to_vec);
        audio.unwrap_or_else(|| vec![[0.; 2]; frames])
    }
}

fn stream_config(device: &cpal::Device, cfg: &cpal::SupportedStreamConfig) -> StreamConfig {
    let config = cfg.config();
    // PulseAudio defaults can request seconds of audio at a time, far
    // exceeding a low-latency FIFO. Use a longer period on playback so a
    // delayed wakeup does not repeatedly starve the server.
    #[cfg(target_os = "linux")]
    if matches!(
        device.id().map(|id| id.host()),
        Ok(cpal::HostId::PulseAudio)
    ) {
        return StreamConfig {
            buffer_size: cpal::BufferSize::Fixed(
                cfg.sample_rate() / if device.supports_output() { 50 } else { 100 },
            ),
            ..config
        };
    }
    let _ = device;
    config
}
macro_rules! dispatch {
    ($cfg:ident, $f:ident, $device:expr, $($arg:expr),*) => {{
        let config=stream_config($device,&$cfg);
        macro_rules! open { ($sample:ty) => {$f::<$sample>(config,$device,$($arg),*)}; }
        match $cfg.sample_format(){
            SampleFormat::F32=>open!(f32),
            SampleFormat::F64=>open!(f64),
            SampleFormat::I16=>open!(i16),
            SampleFormat::I24=>open!(cpal::I24),
            SampleFormat::I32=>open!(i32),
            SampleFormat::U16=>open!(u16),
            SampleFormat::U8=>open!(u8),
            other=>return Err(format!("Unsupported sample format {other:?}")),
        }.map_err(|e|e.to_string())?
    }};
}

fn capture_pipe(id: &str, rate: u32, health: &Health) -> (Feed, Reader) {
    let (feed, mut reader) = pipe(rate, RATE, health);
    // A PulseAudio remapped cable can deliver two 10 ms fragments together.
    // Reserve one extra 5 ms block at the input rate just for these sources.
    if id.starts_with("pulseaudio:") && matches!(cable_endpoint(id), Some((_, true, _))) {
        reader.extra_reserve = rate as usize / 200;
    }
    (feed, reader)
}

pub fn input(id: &str, health: &Health) -> Result<(Reader, Stream), String> {
    let device = resolve(id)?;
    let cfg = device.default_input_config().map_err(|e| e.to_string())?;
    let (feed, reader) = capture_pipe(id, cfg.sample_rate(), health);
    let stream = dispatch!(cfg, open_input, &device, feed, health.clone());
    stream.play().map_err(|e| e.to_string())?;
    Ok((reader, stream))
}
fn open_input<T: SizedSample>(
    cfg: StreamConfig,
    device: &cpal::Device,
    mut feed: Feed,
    health: Health,
) -> Result<Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let channels = cfg.channels as usize;
    device.build_input_stream(
        cfg,
        move |data: &[T], _| {
            raise_callback_thread();
            // Branch on the layout once per packet, not once per frame.
            match channels {
                1 => feed.write(data.iter().map(|x| [x.to_sample::<f32>(); 2])),
                2 => feed.write(
                    data.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|[l, r]| [l.to_sample::<f32>(), r.to_sample::<f32>()]),
                ),
                _ => feed
                    .write(data.chunks_exact(channels).map(|sample| {
                        [sample[0].to_sample::<f32>(), sample[1].to_sample::<f32>()]
                    })),
            }
        },
        move |e| health.stream_error(e),
        None,
    )
}

pub fn output(id: &str, health: &Health) -> Result<(Feed, Stream), String> {
    let device = resolve(id)?;
    let cfg = device.default_output_config().map_err(|e| e.to_string())?;
    let (feed, reader) = pipe(RATE, cfg.sample_rate(), health);
    let stream = dispatch!(cfg, open_output, &device, reader, health.clone());
    stream.play().map_err(|e| e.to_string())?;
    Ok((feed, stream))
}
fn open_output<T: SizedSample + FromSample<f32>>(
    cfg: StreamConfig,
    device: &cpal::Device,
    mut reader: Reader,
    health: Health,
) -> Result<Stream, cpal::Error> {
    let channels = cfg.channels as usize;
    device.build_output_stream(
        cfg,
        move |data: &mut [T], _| {
            raise_callback_thread();
            let Some(audio) = reader.read(data.len() / channels) else {
                data.fill(T::EQUILIBRIUM);
                return;
            };
            // Branch on the layout once per packet, not once per frame.
            match channels {
                1 => {
                    for (dst, &[l, r]) in data.iter_mut().zip(audio) {
                        *dst = T::from_sample((l + r) * 0.5);
                    }
                }
                2 => {
                    for (dst, &[l, r]) in data.as_chunks_mut::<2>().0.iter_mut().zip(audio) {
                        *dst = [T::from_sample(l), T::from_sample(r)];
                    }
                }
                _ => {
                    for (dst, &[l, r]) in data.chunks_exact_mut(channels).zip(audio) {
                        dst[0] = T::from_sample(l);
                        dst[1] = T::from_sample(r);
                        dst[2..].fill(T::EQUILIBRIUM);
                    }
                }
            }
        },
        move |e| health.stream_error(e),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Constant audio is exact between equal rates. A real conversion ripples
    /// by less than -60 dB.
    fn plays(block: &[Frame], [l, r]: Frame) -> bool {
        let near = |a: f32, b: f32| (a - b).abs() <= 0.0005;
        block.iter().all(|f| near(f[0], l) && near(f[1], r))
    }

    #[test]
    fn pulse_cable_handles_paired_capture_packets_without_padding_other_devices() {
        for id in [
            "pulseaudio:mic",
            "pulseaudio:hypewave_cable_1_22_333_sink.monitor",
            "pipewire:hypewave_cable_1_22_333_source",
            "wasapi:mic",
        ] {
            assert_eq!(
                capture_pipe(id, RATE, &Health::default()).1.extra_reserve,
                0
            );
        }
        for rate in [44_100, RATE, 96_000] {
            let health = Health::default();
            let (mut writer, mut reader) =
                capture_pipe("pulseaudio:hypewave_cable_1_22_333_source", rate, &health);
            let packet = rate as usize / 100;
            let value = [0.5, -0.25];
            for tick in 0..400 {
                // Deliver two 10 ms fragments together every fourth period.
                // The next pair of periods returns to normal spacing.
                let n = match tick % 8 {
                    4 => 2,
                    0 | 6 => 1,
                    _ => 0,
                };
                for _ in 0..n {
                    writer.write(std::iter::repeat_n(value, packet));
                }
                let block = reader.take(240);
                if tick >= 5 {
                    assert!(plays(&block, value), "{rate} Hz at block {tick}");
                }
            }
            assert_eq!(health.lost.load(Ordering::Relaxed), 0);
            assert_eq!(health.underruns.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn only_the_public_cable_ends_are_selectable() {
        let pair = "hypewave_cable_3_82_128437";
        for (prefix, kind, input, output) in [
            ("pipewire:", "source", true, false),
            ("pipewire:", "sink", false, true),
            ("pipewire:input.", "source", false, false),
            ("pulseaudio:", "sink.monitor", false, false),
        ] {
            assert_eq!(
                cable_endpoint(&format!("{prefix}{pair}_{kind}")),
                Some(("HYPEWave Cable 3".to_string(), input, output))
            );
        }
        for other in [
            "pipewire:external_sink",
            "pulseaudio:hypewave_cable_1_sink",
            "wasapi:hypewave_cable_3_82_128437_sink",
        ] {
            assert!(cable_endpoint(other).is_none());
        }
    }
    #[test]
    fn a_recoverable_device_glitch_does_not_disconnect_a_stream() {
        let health = Health::default();
        health.stream_error(cpal::ErrorKind::Xrun.into());
        assert!(!health.failed.load(Ordering::Acquire));
        assert_eq!(health.glitches.load(Ordering::Relaxed), 1);
        health.stream_error(cpal::ErrorKind::StreamInvalidated.into());
        assert!(health.failed.load(Ordering::Acquire));
    }
    // Advance independent virtual hardware clocks in callback-sized bursts.
    // The producer can run a little faster or slower than its nominal rate.
    // No sleeps, devices or wall-clock deadlines enter these assertions.
    #[test]
    fn independent_clocks_with_different_packet_sizes_keep_both_sides_running() {
        let mut failures = Vec::new();
        for (src, dst, burst, request) in [
            (44100, 48000, 128, 240),
            (44100, 48000, 512, 240),
            (48000, 48000, 480, 240),
            (48000, 48000, 1024, 240),
            (48000, 48000, 2048, 240),
            (96000, 48000, 1024, 240),
            (48000, 44100, 240, 512),
            (48000, 96000, 240, 1024),
            (48000, 48000, 240, 480),
            (48000, 48000, 240, 1024),
        ] {
            for ppm in [-200, 200] {
                let health = Health::default();
                let (mut writer, mut reader) = pipe(src, dst, &health);
                let mut next = 0.0;
                let period = burst as f64 / (src as f64 * (1.0 + ppm as f64 / 1e6));
                let mut gaps = 0;
                for tick in 0..(dst as usize * 5 / request) {
                    let now = (tick * request) as f64 / dst as f64;
                    while next <= now {
                        writer.write(std::iter::repeat_n([0.25, -0.125], burst));
                        next += period;
                    }
                    let whole = plays(&reader.take(request), [0.25, -0.125]);
                    gaps += usize::from(now >= 1.0 && !whole);
                }
                let lost = health.lost.load(Ordering::Relaxed);
                let empty = health.underruns.load(Ordering::Relaxed);
                if gaps != 0 || lost != 0 || empty != 0 {
                    failures.push((src, dst, burst, request, ppm, gaps, lost, empty));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "source, target, burst, read, ppm, gaps, lost, underruns: {failures:?}"
        );
    }

    #[test]
    #[ignore = "extended virtual-clock soak. Run in release mode"]
    fn jittered_device_soak() {
        let mut failed = Vec::new();
        let mut cases = 0;
        for (src, dst) in [
            (32000, 48000),
            (44100, 48000),
            (48000, 48000),
            (96000, 48000),
            (48000, 44100),
            (48000, 96000),
        ] {
            for period in [64, 256, 480, 512, 1024, 2048, 4096] {
                let (burst, request) = if dst == 48000 {
                    (period, 240)
                } else {
                    (240, period)
                };
                for ppm in [-300, 300] {
                    cases += 1;
                    let health = Health::default();
                    let (mut writer, mut reader) = pipe(src, dst, &health);
                    let interval = burst as f64 / (src as f64 * (1.0 + ppm as f64 / 1e6));
                    let mut sent = 0;
                    let mut gaps = 0;
                    for tick in 0..(dst as usize * 30 / request) {
                        let now = (tick * request) as f64 / dst as f64;
                        // A bounded, repeatable delay in the capture callback.
                        while sent as f64 * interval + (sent * 37 % 17) as f64 * 0.00010 <= now {
                            writer.write(std::iter::repeat_n([0.25, -0.125], burst));
                            sent += 1;
                        }
                        let whole = plays(&reader.take(request), [0.25, -0.125]);
                        gaps += usize::from(now >= 1.0 && !whole);
                    }
                    let lost = health.lost.load(Ordering::Relaxed);
                    let empty = health.underruns.load(Ordering::Relaxed);
                    if gaps != 0 || lost != 0 || empty != 0 {
                        failed.push((src, dst, period, ppm, gaps, lost, empty));
                    }
                }
            }
        }
        println!(
            "{cases} runs x 30 simulated seconds, {} with gaps",
            failed.len()
        );
        assert!(failed.is_empty(), "{failed:?}");
    }
    #[test]
    fn batched_frames_wrap_without_tearing_and_count_only_excess() {
        let health = Health::default();
        let (mut feed, mut reader) = pipe(48000, 48000, &health);
        let frame = |i: usize| [i as f32, -(i as f32)];
        feed.write((0..11990).map(frame));
        reader.queue.read_chunk(11980).unwrap().commit_all();
        feed.write((11990..24000).map(frame));
        assert_eq!(health.lost.load(Ordering::Relaxed), 20);
        for i in 11980..23980 {
            assert_eq!(reader.queue.pop().unwrap(), frame(i));
        }
        assert!(reader.queue.pop().is_err());
    }

    #[test]
    fn consumer_stall_does_not_replay_stale_samples_on_recovery() {
        let health = Health::default();
        let (mut writer, mut reader) = pipe(48000, 48000, &health);
        for _ in 0..720 {
            writer.push([0.2; 2]);
        }
        assert_eq!(reader.take(240), [[0.2; 2]; 240]);
        for _ in 0..4800 {
            writer.push([-0.3; 2]);
        }
        assert_eq!(reader.take(240), [[-0.3; 2]; 240]);
        assert!(health.lost.load(Ordering::Relaxed) > 0);
    }
    #[test]
    fn rate_conversion_keeps_stereo_and_recovers_after_starvation() {
        for rate in [44100, 48000, 96000] {
            let health = Health::default();
            let (mut tx, mut rx) = pipe(rate, 48000, &health);
            assert_eq!(rx.take(240), [[0.; 2]; 240]);
            for round in 1..=2 {
                for _ in 0..rate / 50 {
                    tx.push([0.4, -0.2]);
                }
                let audio = rx.take(240);
                assert!(plays(&audio[40..], [0.4, -0.2]), "{rate} Hz");
                assert!(plays(&rx.take(480), [0.4, -0.2]), "{rate} Hz");
                assert_eq!(rx.take(480)[479], [0.; 2]);
                assert_eq!(rx.take(240), [[0.; 2]; 240]);
                assert_eq!(health.underruns.load(Ordering::Relaxed), round);
            }
        }
    }

    #[test]
    fn matching_clocks_pass_samples_through_untouched() {
        let (mut tx, mut rx) = pipe(48000, 48000, &Health::default());
        let mut sent = (0..).map(|i| [(i as f32 * 0.7).sin(), (i as f32 * 1.3).cos()]);
        let mut heard = Vec::new();
        for _ in 0..200 {
            tx.write(sent.by_ref().take(240).collect::<Vec<_>>().into_iter());
            heard.extend(rx.take(240));
        }
        let start = heard.iter().position(|f| *f != [0.; 2]).unwrap();
        let expected = (0..).map(|i| [(i as f32 * 0.7).sin(), (i as f32 * 1.3).cos()]);
        assert!(heard.len() - start > 47_000);
        assert!(heard[start..]
            .iter()
            .copied()
            .zip(expected)
            .all(|(a, b)| a == b));
    }

    // Real clocks are a few frames per second apart. Following them must
    // neither dull the treble nor click.
    #[test]
    fn drifting_clocks_keep_a_treble_tone_clean() {
        for (rate, ppm) in [(48_000, 100), (48_000, -100), (44_100, 100), (96_000, -100)] {
            let (mut tx, mut rx) = pipe(rate, 48_000, &Health::default());
            let tone = |i: usize| {
                let x = (i as f64 * 15_000. / rate as f64).fract() * std::f64::consts::TAU;
                [x.sin() as f32 * 0.5; 2]
            };
            let (mut sent, mut heard) = (0, Vec::new());
            for block in 1..=1_600 {
                let clock = block as f64 * rate as f64 / 200. * (1. + ppm as f64 / 1e6);
                tx.write((sent..clock as usize).map(tone));
                sent = clock as usize;
                heard.extend(rx.take(240));
            }
            // Judge short windows, so that every single correction counts.
            for window in heard[48_000..].as_chunks::<480>().0 {
                let power = window.iter().map(|f| f[0] * f[0]).sum::<f32>() / 480.;
                let level = 10. * (power / 0.125).log10();
                assert!(
                    (-1.5..0.2).contains(&level),
                    "{rate} Hz, {ppm} ppm: {level} dB"
                );
            }
        }
    }
}
