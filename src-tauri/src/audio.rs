//! Native I/O. Each callback owns one side of a bounded, lock-free stereo queue.
//! Only the DSP thread touches the mix buffers. Device clocks may drift relative to one another.
use crate::{
    dsp::{Frame, RATE},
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
    step: f64,
    ratio: f64,
    position: f64,
    pair: [Frame; 2],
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
    let packet = Arc::new(AtomicUsize::new(crate::dsp::FRAMES));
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
            position: 0.,
            pair: [[0.; 2]; 2],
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
        extra_reserve: 3 * crate::dsp::FRAMES,
        ..reader
    };
    (feed, reader)
}
impl Reader {
    pub(crate) fn reserve_network_blocks(&mut self, blocks: usize) {
        self.extra_reserve = blocks * crate::dsp::FRAMES;
    }
    pub fn begin(&mut self, frames: usize) {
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
                // The two cached interpolation samples also predate the jump.
                self.primed = false;
                self.ratio = self.step;
            }
        }
        if !self.primed {
            // Cover a full producer period, this read, interpolation lookahead,
            // and 3.3 ms of scheduling jitter. A partial first block avoids
            // rounding startup latency up to another full device period.
            let fill = packet + need + self.target / 3 + self.extra_reserve + 2;
            if count < 2 {
                return;
            }
            self.pre_roll = (fill.saturating_sub(count) as f64 / self.step).ceil() as usize;
            self.pair = [self.queue.pop().unwrap(), self.queue.pop().unwrap()];
            self.position = 0.;
            self.primed = true;
        }
        // Rate-match over time instead of accumulating delay on independent hardware clocks.
        let center =
            (need + self.extra_reserve) as f64 + 0.5 * packet as f64 + 0.75 * self.target as f64;
        let error = (count as f64 - center) / self.target as f64;
        let desired = self.step * (1. + error * 0.001);
        let smoothing = (0.05 * need as f64 / self.target as f64).min(0.5);
        self.ratio = (self.ratio + (desired - self.ratio) * smoothing)
            .clamp(self.step * 0.997, self.step * 1.003);
    }
    /// Mix the next `dst.len()` frames into `dst`, as repeated
    /// `read_frame` calls would. Silent stretches cost no per-frame work.
    pub fn add_into(&mut self, dst: &mut [Frame]) {
        let mut rest = dst;
        while !rest.is_empty() {
            if !self.primed {
                return;
            }
            if self.pre_roll > 0 {
                let n = self.pre_roll.min(rest.len());
                self.pre_roll -= n;
                rest = &mut rest[n..];
                continue;
            }
            let [l, r] = self.read_frame();
            rest[0][0] += l;
            rest[0][1] += r;
            rest = &mut rest[1..];
        }
    }

    #[inline]
    pub fn read_frame(&mut self) -> Frame {
        if !self.primed {
            return [0.; 2];
        }
        if self.pre_roll > 0 {
            self.pre_roll -= 1;
            return [0.; 2];
        }
        while self.position >= 1. {
            self.pair[0] = self.pair[1];
            match self.queue.pop() {
                Ok(f) => self.pair[1] = f,
                Err(_) => {
                    self.primed = false;
                    self.health.underruns.fetch_add(1, Ordering::Relaxed);
                    return [0.; 2];
                }
            }
            self.position -= 1.;
        }
        let [a, b] = self.pair;
        let t = self.position as f32;
        self.position += self.ratio;
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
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
        // Branch on the layout once per packet, not once per frame.
        move |data: &[T], _| match channels {
            1 => feed.write(data.iter().map(|x| [x.to_sample::<f32>(); 2])),
            2 => feed.write(
                data.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|[l, r]| [l.to_sample::<f32>(), r.to_sample::<f32>()]),
            ),
            _ => feed.write(
                data.chunks_exact(channels)
                    .map(|sample| [sample[0].to_sample::<f32>(), sample[1].to_sample::<f32>()]),
            ),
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
            reader.begin(data.len() / channels);
            // Branch on the layout once per packet, not once per frame.
            match channels {
                1 => data.iter_mut().for_each(|dst| {
                    let [l, r] = reader.read_frame();
                    *dst = T::from_sample((l + r) * 0.5);
                }),
                2 => data.as_chunks_mut::<2>().0.iter_mut().for_each(|dst| {
                    let [l, r] = reader.read_frame();
                    *dst = [T::from_sample(l), T::from_sample(r)];
                }),
                _ => data.chunks_exact_mut(channels).for_each(|dst| {
                    let [l, r] = reader.read_frame();
                    dst[0] = T::from_sample(l);
                    dst[1] = T::from_sample(r);
                    dst[2..].fill(T::EQUILIBRIUM);
                }),
            }
        },
        move |e| health.stream_error(e),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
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
                reader.begin(240);
                for _ in 0..240 {
                    let sample = reader.read_frame();
                    if tick >= 5 {
                        assert_eq!(sample, value, "{rate} Hz at block {tick}");
                    }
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
                for tick in 0..(dst as usize * 12 / request) {
                    let now = (tick * request) as f64 / dst as f64;
                    while next <= now {
                        writer.write(std::iter::repeat_n([0.25, -0.125], burst));
                        next += period;
                    }
                    reader.begin(request);
                    for _ in 0..request {
                        let frame = reader.read_frame();
                        if now >= 1.0 && frame != [0.25, -0.125] {
                            gaps += 1;
                        }
                    }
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
                        reader.begin(request);
                        for _ in 0..request {
                            if reader.read_frame() != [0.25, -0.125] && now >= 1.0 {
                                gaps += 1;
                            }
                        }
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
        reader.begin(240);
        for _ in 0..240 {
            assert_eq!(reader.read_frame(), [0.2; 2]);
        }
        for _ in 0..4800 {
            writer.push([-0.3; 2]);
        }
        reader.begin(240);
        assert_eq!(
            reader.read_frame(),
            [-0.3; 2],
            "jump past old lookahead as well as queued frames"
        );
        assert!(health.lost.load(Ordering::Relaxed) > 0);
    }
    #[test]
    fn rate_conversion_keeps_stereo_and_recovers_after_starvation() {
        for rate in [44100, 48000, 96000] {
            let (mut tx, mut rx) = pipe(rate, 48000, &Health::default());
            assert_eq!(rx.read_frame(), [0.; 2]);
            for _ in 0..2 {
                for _ in 0..rate / 50 {
                    tx.push([0.4, -0.2]);
                }
                rx.begin(240);
                for _ in 0..720 {
                    assert_eq!(rx.read_frame(), [0.4, -0.2]);
                }
                for _ in 0..500 {
                    rx.read_frame();
                }
                assert_eq!(rx.read_frame(), [0.; 2]);
            }
        }
    }
}
