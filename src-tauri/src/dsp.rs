use serde::{Deserialize, Serialize};

pub const RATE: u32 = 48_000;
pub const FRAMES: usize = 240;
pub type Frame = [f32; 2];
pub type Block = [Frame; FRAMES];
pub const SILENCE: Block = [[0.; 2]; FRAMES];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub gain: f32,
    pub mute: bool,
}
impl Level {
    fn target(self) -> f32 {
        if self.mute {
            0.0
        } else {
            self.gain
        }
    }
    fn valid(self) -> bool {
        (0.0..=1.5).contains(&self.gain)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Effects {
    pub high_pass: bool,
    pub gate: Option<f32>,
    pub compressor: bool,
    pub bass: f32,
    pub treble: f32,
}

/// Compiled from stable channel IDs when the control plane updates levels.
#[derive(Clone, Copy)]
pub struct Duck {
    pub triggers: u32,
    pub threshold: f32,
    pub gain: f32,
    pub attack: f32,
    pub release: f32,
}
impl Duck {
    fn active(self, peaks: &[Frame]) -> bool {
        let mut keys = self.triggers;
        while keys != 0 {
            let i = keys.trailing_zeros() as usize;
            if peaks
                .get(i)
                .is_some_and(|p| p[0].max(p[1]) >= self.threshold)
            {
                return true;
            }
            keys &= keys - 1;
        }
        false
    }
}

#[derive(Deserialize, Clone)]
pub struct Strip {
    #[serde(skip)]
    pub ducking: [Option<Duck>; 5],
    pub level: Level,
    pub sends: Vec<Option<Level>>,
    pub effects: Effects,
}
#[derive(Deserialize, Clone)]
pub struct Levels {
    pub channels: Vec<Strip>,
    pub masters: Vec<Level>,
}

impl Levels {
    pub(crate) fn remove_channel(&mut self, index: usize) {
        self.channels.remove(index);
        let low = (1u32 << index) - 1;
        for channel in &mut self.channels {
            for rule in channel.ducking.iter_mut().flatten() {
                rule.triggers = (rule.triggers & low) | ((rule.triggers >> 1) & !low);
            }
        }
    }
    pub fn validate(&self, channels: usize, mixes: usize) -> Result<(), String> {
        if channels != self.channels.len()
            || mixes != self.masters.len()
            || !(1..=5).contains(&mixes)
            || !(1..=32).contains(&channels)
            || !self.masters.iter().all(|v| v.valid())
        {
            return Err("Invalid channel or mix configuration".into());
        }
        for s in &self.channels {
            if !s.level.valid()
                || s.sends.len() != mixes
                || !s.sends.iter().flatten().all(|v| v.valid())
                || !(-12.0..=12.0).contains(&s.effects.bass)
                || !(-12.0..=12.0).contains(&s.effects.treble)
                || s.effects
                    .gate
                    .is_some_and(|v| !(-75.0..=-12.0).contains(&v))
            {
                return Err("Invalid send or effect setting".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Peaks {
    pub channels: Vec<Frame>,
    pub mixes: Vec<Frame>,
}

/// Interleaved stereo samples of one block.
type Samples = [f32; 2 * FRAMES];
/// Independent accumulators per vector lane. Even lanes hold the left
/// channel and odd lanes the right, so reductions need no reassociation.
const LANES: usize = 8;

// One-pole filters at 80, 200 and 4500 Hz.
const DC: f32 = 0.010418;
const LOW: f32 = 0.02584;
const MID: f32 = 0.44515;
// Per-frame envelope release, and gate open and close rates.
const RELEASE: f32 = 0.99974;
const OPEN: f32 = 0.02;
const CLOSE: f32 = 0.001;
/// How far an open or closing gate travels over a whole block.
const OPEN_BLOCK: f32 = power(1. - OPEN as f64, FRAMES) as f32;
const CLOSE_BLOCK: f32 = power(1. - CLOSE as f64, FRAMES) as f32;

const fn power(base: f64, n: usize) -> f64 {
    let mut value = 1.;
    let mut i = 0;
    while i < n {
        value *= base;
        i += 1;
    }
    value
}

/// The state a geometric recurrence `y = keep * y + scale * x` reaches after
/// one block, written as a dot product over the block. Lets settled channels
/// keep their filter and envelope tails warm without a serial per-frame loop.
struct Response {
    carry: f32,
    weights: Samples,
}
impl Response {
    const fn new(scale: f64, keep: f64) -> Self {
        let mut weights = [0.; 2 * FRAMES];
        let mut factor = scale;
        let mut k = FRAMES;
        while k > 0 {
            k -= 1;
            // Contributions below the normal range are inaudible and would
            // only add slow subnormal arithmetic.
            let w = factor as f32;
            let w = if w < f32::MIN_POSITIVE { 0. } else { w };
            weights[2 * k] = w;
            weights[2 * k + 1] = w;
            factor *= keep;
        }
        let carry = power(keep, FRAMES) as f32;
        Self {
            carry: if carry < f32::MIN_POSITIVE { 0. } else { carry },
            weights,
        }
    }
    const fn filter(rate: f32) -> Self {
        Self::new(rate as f64, 1. - rate as f64)
    }
}
static DC_RESPONSE: Response = Response::filter(DC);
static LOW_RESPONSE: Response = Response::filter(LOW);
static MID_RESPONSE: Response = Response::filter(MID);
static RELEASE_RESPONSE: Response = Response::new(1., RELEASE as f64);

/// Ramp positions `i / FRAMES` for frames `1..=FRAMES`.
const RAMP: [f32; FRAMES] = {
    let mut ramp = [0.; FRAMES];
    let mut i = 0;
    while i < FRAMES {
        ramp[i] = (i + 1) as f32 / FRAMES as f32;
        i += 1;
    }
    ramp
};

fn linear(db: f32) -> f32 {
    if db == 0. {
        1.
    } else {
        10f32.powf(db / 20.0)
    }
}
/// The larger value without NaN bookkeeping. Returns `b` when `a` is NaN.
#[inline(always)]
fn fmax(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}
fn lanes(samples: &Samples) -> &[[f32; LANES]] {
    samples.as_chunks::<LANES>().0
}
fn finite(samples: &Samples) -> bool {
    // `x * 0` is a signed zero for every finite value and NaN otherwise.
    let mut acc = [0u32; LANES];
    for chunk in lanes(samples) {
        for (a, x) in acc.iter_mut().zip(chunk) {
            *a |= (x * 0.).to_bits();
        }
    }
    acc.iter().all(|a| a & 0x7fff_ffff == 0)
}
#[cold]
fn sanitize(samples: &mut Samples) {
    for x in samples {
        if !x.is_finite() {
            *x = 0.;
        }
    }
}
fn zero(samples: &Samples) -> bool {
    let mut acc = [0u32; LANES];
    for chunk in lanes(samples) {
        for (a, x) in acc.iter_mut().zip(chunk) {
            *a |= x.to_bits() & 0x7fff_ffff;
        }
    }
    acc == [0; LANES]
}
/// Per-channel peak magnitude of finite samples.
fn peak(samples: &Samples) -> Frame {
    let mut acc = [0f32; LANES];
    for chunk in lanes(samples) {
        for (a, x) in acc.iter_mut().zip(chunk) {
            *a = fmax(x.abs(), *a);
        }
    }
    let fold = |lane: usize| {
        acc.iter()
            .skip(lane)
            .step_by(2)
            .fold(0f32, |p, &a| fmax(a, p))
    };
    [fold(0), fold(1)]
}

#[derive(Default)]
struct Filter {
    dc: Frame,
    low: Frame,
    mid: Frame,
    envelope: f32,
    gate_gain: f32,
}

/// Filter state held in registers for the length of one block.
#[derive(Clone, Copy)]
struct Poles {
    dc: f32,
    low: f32,
    mid: f32,
}
impl Poles {
    #[inline(always)]
    fn step<const HIGH_PASS: bool, const TONE: bool>(
        &mut self,
        x: &mut f32,
        bass: f32,
        treble: f32,
    ) {
        self.dc += DC * (*x - self.dc);
        if HIGH_PASS {
            *x -= self.dc;
        }
        self.low += LOW * (*x - self.low);
        self.mid += MID * (*x - self.mid);
        if TONE {
            *x += bass * self.low + treble * (*x - self.mid);
        }
    }
}

/// Linked stereo envelope follower and gate, one frame at a time.
struct Detector<const GATE: bool> {
    envelope: f32,
    gate: f32,
    threshold: f32,
}
impl<const GATE: bool> Detector<GATE> {
    #[inline(always)]
    fn step(&mut self, l: f32, r: f32) -> f32 {
        // A linked stereo detector keeps the image centered.
        let peak = l.abs().max(r.abs());
        self.envelope = fmax(peak, self.envelope * RELEASE);
        if GATE {
            self.gate += if self.envelope >= self.threshold {
                (1. - self.gate) * OPEN
            } else {
                -self.gate * CLOSE
            };
        }
        self.envelope
    }
}

impl Filter {
    // Only bypass work after the signal and all filter tails have settled.
    // Keep the gate envelope advancing, including while the gate is off.
    fn silent(&mut self, block: &Block, fx: &Effects) -> bool {
        const FLOOR: f32 = 1e-18;
        if self.envelope >= FLOOR
            || self
                .dc
                .iter()
                .chain(&self.low)
                .chain(&self.mid)
                .any(|v| v.abs() >= FLOOR)
            || !zero(block.as_flattened().try_into().unwrap())
        {
            return false;
        }
        let gate_gain = if fx.gate.is_some() {
            self.gate_gain * CLOSE_BLOCK
        } else {
            1. - (1. - self.gate_gain) * OPEN_BLOCK
        };
        *self = Self {
            gate_gain: if gate_gain < FLOOR { 0. } else { gate_gain },
            ..Self::default()
        };
        true
    }

    fn apply(&mut self, block: &mut Block, fx: &Effects) {
        let samples: &mut Samples = block.as_flattened_mut().try_into().unwrap();
        if !finite(samples) {
            sanitize(samples);
        }
        let bass = linear(fx.bass) - 1.;
        let treble = linear(fx.treble) - 1.;
        let tone = bass != 0. || treble != 0.;
        if !fx.high_pass && !tone {
            // The filters leave the block unchanged. Keep their state warm.
            self.advance_filters(samples);
        }
        let threshold = fx.gate.map(linear);
        let mut envelopes = [0f32; FRAMES];
        let mut gains = [1f32; FRAMES];
        let mut scan = Scan {
            filter: self,
            samples,
            bass,
            treble,
            threshold: threshold.unwrap_or(0.),
            envelopes: &mut envelopes,
            gains: &mut gains,
        };
        // Monomorphize the fused per-frame loop for each active combination,
        // so no per-sample branch remains and independent chains overlap.
        macro_rules! dynamics {
            ($f:literal, $hp:literal, $tone:literal) => {
                match (threshold.is_some(), fx.compressor) {
                    (false, false) => scan.run::<$f, $hp, $tone, false, false>(),
                    (false, true) => scan.run::<$f, $hp, $tone, true, false>(),
                    (true, _) => scan.run::<$f, $hp, $tone, true, true>(),
                }
            };
        }
        match (fx.high_pass, tone) {
            (false, false) => dynamics!(false, false, false),
            (false, true) => dynamics!(true, false, true),
            (true, false) => dynamics!(true, true, false),
            (true, true) => dynamics!(true, true, true),
        }
        if threshold.is_none() && !fx.compressor {
            self.advance_envelope(block.as_flattened().try_into().unwrap());
            return;
        }
        if threshold.is_none() {
            self.gate_gain = 1. - (1. - self.gate_gain) * OPEN_BLOCK;
        }
        if fx.compressor {
            // Positive ratio raised to 3/4 without per-sample logarithms.
            // Below the knee the ratio is exactly one and leaves the gain as is.
            for (gain, e) in gains.iter_mut().zip(&envelopes) {
                let ratio = 0.20 / e.max(0.20);
                *gain *= (ratio * ratio.sqrt()).sqrt();
            }
        }
        for (frame, gain) in block.iter_mut().zip(&gains) {
            frame[0] *= gain;
            frame[1] *= gain;
        }
    }

    fn advance_filters(&mut self, samples: &Samples) {
        let mut acc = [[0f32; LANES]; 3];
        let weights = [&DC_RESPONSE, &LOW_RESPONSE, &MID_RESPONSE].map(|r| lanes(&r.weights));
        for (i, chunk) in lanes(samples).iter().enumerate() {
            for (acc, weights) in acc.iter_mut().zip(&weights) {
                for ((a, x), w) in acc.iter_mut().zip(chunk).zip(&weights[i]) {
                    *a += w * x;
                }
            }
        }
        let states = [&mut self.dc, &mut self.low, &mut self.mid];
        let responses = [&DC_RESPONSE, &LOW_RESPONSE, &MID_RESPONSE];
        for ((state, acc), response) in states.into_iter().zip(&acc).zip(responses) {
            for (k, y) in state.iter_mut().enumerate() {
                let input: f32 = acc.iter().skip(k).step_by(2).sum();
                *y = response.carry * *y + input;
            }
        }
    }

    /// The envelope and an idle gate after a block without dynamics.
    fn advance_envelope(&mut self, samples: &Samples) {
        let mut acc = [0f32; LANES];
        for (chunk, weights) in lanes(samples).iter().zip(lanes(&RELEASE_RESPONSE.weights)) {
            for ((a, x), w) in acc.iter_mut().zip(chunk).zip(weights) {
                *a = fmax(x.abs() * w, *a);
            }
        }
        let peak = acc.into_iter().fold(0f32, fmax);
        self.envelope = fmax(peak, self.envelope * RELEASE_RESPONSE.carry);
        self.gate_gain = 1. - (1. - self.gate_gain) * OPEN_BLOCK;
    }
}

/// One fused pass over a block: the filters, then the detector on their output.
struct Scan<'a> {
    filter: &'a mut Filter,
    samples: &'a mut Samples,
    bass: f32,
    treble: f32,
    threshold: f32,
    envelopes: &'a mut [f32; FRAMES],
    gains: &'a mut [f32; FRAMES],
}
impl Scan<'_> {
    fn run<
        const FILTER: bool,
        const HIGH_PASS: bool,
        const TONE: bool,
        const DYNAMICS: bool,
        const GATE: bool,
    >(
        &mut self,
    ) {
        if !FILTER && !DYNAMICS {
            return;
        }
        let f = &mut *self.filter;
        let [mut left, mut right] = [0, 1].map(|k| Poles {
            dc: f.dc[k],
            low: f.low[k],
            mid: f.mid[k],
        });
        let mut detector = Detector::<GATE> {
            envelope: f.envelope,
            gate: f.gate_gain,
            threshold: self.threshold,
        };
        let frames = self.samples.as_chunks_mut::<2>().0;
        for (([l, r], e), g) in frames
            .iter_mut()
            .zip(self.envelopes.iter_mut())
            .zip(self.gains.iter_mut())
        {
            if FILTER {
                left.step::<HIGH_PASS, TONE>(l, self.bass, self.treble);
                right.step::<HIGH_PASS, TONE>(r, self.bass, self.treble);
            }
            if DYNAMICS {
                *e = detector.step(*l, *r);
                if GATE {
                    *g = detector.gate;
                }
            }
        }
        if FILTER {
            f.dc = [left.dc, right.dc];
            f.low = [left.low, right.low];
            f.mid = [left.mid, right.mid];
        }
        if DYNAMICS {
            f.envelope = detector.envelope;
            f.gate_gain = detector.gate;
        }
    }
}

// Smooth volume changes over a block. Closing a route takes effect on its
// first frame, so a simultaneous new sound cannot enter an excluded mix.
#[derive(Default)]
struct Fader(f32);
impl Fader {
    fn apply<const CLAMP: bool>(&mut self, block: &mut Block, target: f32) -> Frame {
        let start = std::mem::replace(&mut self.0, target);
        if target == 0. {
            *block = SILENCE;
            return [0.; 2];
        }
        if start != target {
            for (frame, position) in block.iter_mut().zip(RAMP) {
                let gain = start + (target - start) * position;
                frame[0] *= gain;
                frame[1] *= gain;
            }
        } else if target != 1. {
            for v in block.as_flattened_mut() {
                *v *= target;
            }
        }
        let samples: &mut Samples = block.as_flattened_mut().try_into().unwrap();
        if !finite(samples) {
            sanitize(samples);
        }
        if CLAMP {
            for v in samples.iter_mut() {
                *v = v.clamp(-1., 1.);
            }
        }
        peak(samples)
    }

    /// Mix into `output`, or overwrite it when it holds nothing yet this block.
    fn send<const ADD: bool>(&mut self, block: &Block, output: &mut Block, target: f32) {
        let start = std::mem::replace(&mut self.0, target);
        #[inline(always)]
        fn put<const ADD: bool>(dst: &mut f32, value: f32) {
            if ADD {
                *dst += value
            } else {
                *dst = value
            }
        }
        if start != target {
            for ((dst, src), position) in output.iter_mut().zip(block).zip(RAMP) {
                let amp = start + (target - start) * position;
                put::<ADD>(&mut dst[0], src[0] * amp);
                put::<ADD>(&mut dst[1], src[1] * amp);
            }
            return;
        }
        let pairs = output
            .as_flattened_mut()
            .iter_mut()
            .zip(block.as_flattened());
        if target == 1. {
            pairs.for_each(|(dst, src)| put::<ADD>(dst, *src));
        } else {
            pairs.for_each(|(dst, src)| put::<ADD>(dst, *src * target));
        }
    }
}

#[derive(Default)]
struct Channel {
    level: Fader,
    reduction: [f32; 5],
    sends: [Fader; 5],
    filter: Filter,
}
pub struct Mixer {
    strips: Vec<Channel>,
    master: [Fader; 5],
    /// Mixes whose output buffer may hold audio from the previous block.
    dirty: u8,
    pub outputs: Vec<Block>,
    pub peaks: Peaks,
}
impl Mixer {
    pub(crate) fn append_channel(&mut self) {
        self.strips.push(Channel::default());
        self.peaks.channels.push([0.; 2]);
    }

    pub(crate) fn remove_channel(&mut self, index: usize) {
        self.strips.remove(index);
        self.peaks.channels.remove(index);
    }

    pub fn new(channels: usize, mixes: usize) -> Self {
        let mut strips = Vec::with_capacity(32);
        strips.resize_with(channels, Channel::default);
        let mut channel_peaks = Vec::with_capacity(32);
        channel_peaks.resize(channels, [0.; 2]);
        Self {
            strips,
            master: Default::default(),
            dirty: 0,
            outputs: vec![SILENCE; mixes],
            peaks: Peaks {
                channels: channel_peaks,
                mixes: vec![[0.; 2]; mixes],
            },
        }
    }

    pub fn render(&mut self, inputs: &mut [Block], levels: &Levels) {
        // Resolve all sidechains from this block, independent of channel order.
        let mut silent = [false; 32];
        for (i, ((strip, c), block)) in self
            .strips
            .iter_mut()
            .zip(&levels.channels)
            .zip(inputs.iter_mut())
            .enumerate()
        {
            if strip.filter.silent(block, &c.effects) {
                // A fader move during silence must still settle before the
                // next transient. Never fade in a pad just because it was idle.
                self.peaks.channels[i] = [0.; 2];
                strip.level.0 = c.level.target();
                silent[i] = true;
                continue;
            }
            strip.filter.apply(block, &c.effects);
            self.peaks.channels[i] = strip.level.apply::<false>(block, c.level.target());
        }
        // Mixes that received a contribution this block. The first one
        // overwrites the buffer, so mixes nobody feeds are never touched.
        let mut fed = 0u8;
        for (i, ((strip, c), block)) in self
            .strips
            .iter_mut()
            .zip(&levels.channels)
            .zip(inputs.iter())
            .enumerate()
        {
            for (j, (out, send)) in self.outputs.iter_mut().zip(&c.sends).enumerate() {
                let reduction = &mut strip.reduction[j];
                if let Some(rule) = c.ducking[j] {
                    let (target, rate) = if rule.active(&self.peaks.channels) {
                        (1. - rule.gain, rule.attack)
                    } else {
                        (0., rule.release)
                    };
                    *reduction += (target - *reduction) * rate;
                    if (*reduction - target).abs() < 0.00001 {
                        *reduction = target;
                    }
                } else {
                    *reduction = 0.;
                }
                let gain = send.map_or(0., Level::target) * (1. - *reduction);
                let bit = 1 << j;
                if silent[i] || gain == 0. {
                    strip.sends[j].0 = gain;
                } else if fed & bit == 0 {
                    fed |= bit;
                    strip.sends[j].send::<false>(block, out, gain);
                } else {
                    strip.sends[j].send::<true>(block, out, gain);
                }
            }
        }
        for (j, (out, fader)) in self.outputs.iter_mut().zip(&levels.masters).enumerate() {
            let bit = 1 << j;
            if fed & bit != 0 {
                self.peaks.mixes[j] = self.master[j].apply::<true>(out, fader.target());
            } else {
                // A mix nobody feeds is silent. Settle its fader for the next note.
                self.master[j].0 = fader.target();
                self.peaks.mixes[j] = [0.; 2];
                if self.dirty & bit != 0 {
                    *out = SILENCE;
                }
            }
        }
        self.dirty = fed;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub fn unity() -> Level {
        Level {
            gain: 1.,
            mute: false,
        }
    }
    pub fn levels() -> Levels {
        Levels {
            channels: vec![Strip {
                ducking: [None; 5],
                level: unity(),
                effects: Effects::default(),
                sends: vec![Some(unity()), None],
            }],
            masters: vec![unity(); 2],
        }
    }
    #[test]
    fn sidechains_ignore_order_follow_removal_and_only_affect_the_selected_send() {
        let mut l = levels();
        l.channels[0].sends[1] = Some(unity());
        for _ in 0..2 {
            l.channels.push(Strip {
                sends: vec![None; 2],
                ..l.channels[0].clone()
            });
        }
        let duck = Duck {
            triggers: 4,
            threshold: 0.1,
            gain: 0.25,
            attack: 1.,
            release: 0.5,
        };
        l.channels[0].ducking[1] = Some(duck);
        let mut m = Mixer::new(3, 2);
        let music = [[0.5; 2]; FRAMES];
        let speech = [[0.2; 2]; FRAMES];
        m.render(&mut [music, SILENCE, speech], &l);
        assert_eq!(m.outputs[0][FRAMES - 1][0], 0.5);
        assert_eq!(m.outputs[1][FRAMES - 1][0], 0.125);
        l.remove_channel(1);
        m.remove_channel(1);
        m.render(&mut [music, speech], &l);
        assert_eq!(m.outputs[1][FRAMES - 1][0], 0.125);
        l.channels[1].level.mute = true;
        m.render(&mut [music, speech], &l);
        assert_eq!(m.outputs[1][FRAMES - 1][0], 0.3125);
    }
    #[test]
    fn destinations_are_independent_and_live_mutes_settle() {
        let mut l = levels();
        let mut m = Mixer::new(1, 2);
        let mut run = |l: &Levels| {
            m.render(&mut [[[0.8, -0.4]; FRAMES]], l);
            [m.outputs[0][FRAMES - 1], m.outputs[1][FRAMES - 1]]
        };
        assert_eq!(run(&l), [[0.8, -0.4], [0., 0.]]);
        l.channels[0].sends[1] = Some(Level {
            gain: 0.5,
            mute: false,
        });
        l.channels[0].sends[0].as_mut().unwrap().mute = true;
        assert_eq!(run(&l), [[0., 0.], [0.4, -0.2]]);
        l.channels[0].level.mute = true;
        assert_eq!(run(&l), [[0.; 2]; 2]);
    }
    #[test]
    fn removing_or_muting_a_route_excludes_the_entire_next_block() {
        let mut mixer = Mixer::new(1, 2);
        let mut active = levels();
        active.channels[0].sends[1] = Some(unity());
        for action in 0..5 {
            mixer.render(&mut [[[0.25; 2]; FRAMES]], &active);
            let mut closed = active.clone();
            match action {
                0 => closed.channels[0].sends[1] = None,
                1 => closed.channels[0].sends[1].as_mut().unwrap().mute = true,
                2 => closed.masters[1].mute = true,
                3 => closed.channels[0].sends[1].as_mut().unwrap().gain = 0.,
                _ => closed.channels[0].level.mute = true,
            }
            mixer.render(&mut [[[0.5; 2]; FRAMES]], &closed);
            assert_eq!(mixer.outputs[1], SILENCE);
            assert_eq!(mixer.peaks.mixes[1], [0.; 2]);
            assert_eq!(
                mixer.outputs[0],
                if action == 4 {
                    SILENCE
                } else {
                    [[0.5; 2]; FRAMES]
                }
            );
        }
    }
    #[test]
    fn mix_sums_and_clamps_with_invalid_input_silenced() {
        let mut l = levels();
        l.channels.push(l.channels[0].clone());
        let mut m = Mixer::new(2, 2);
        m.render(&mut [[[0.9, f32::NAN]; FRAMES]; 2], &l);
        assert_eq!(m.outputs[0][FRAMES - 1], [1., 0.]);
        l.channels[1].level.gain = f32::NAN;
        assert!(l.validate(2, 2).is_err());
    }
    #[test]
    fn silence_preserves_filter_tails_and_applies_fader_moves_before_next_note() {
        let mut config = levels();
        let mut m = Mixer::new(1, 2);
        m.render(&mut [SILENCE], &config);
        config.channels[0].sends.reverse();
        config.channels[0].level.gain = 0.5;
        m.render(&mut [SILENCE], &config);
        m.render(&mut [[[0.5, -0.25]; FRAMES]], &config);
        assert_eq!(m.outputs[1][0], [0.25, -0.125]);
        assert_eq!(m.outputs[0], SILENCE);
        config.channels[0].effects.high_pass = true;
        m.render(&mut [SILENCE], &config);
        assert!(
            m.outputs[1][0][0].abs() > 0.1,
            "bypass must preserve filter state"
        );
        for _ in 0..800 {
            m.render(&mut [SILENCE], &config);
        }
        assert_eq!(m.outputs[1], SILENCE);
        assert_eq!(m.peaks.channels[0], [0., 0.]);
    }
    /// The original serial per-frame filter, kept as the numerical reference.
    fn reference(f: &mut Filter, block: &mut Block, fx: &Effects) {
        let linear = |db: f32| 10f32.powf(db / 20.0);
        let bass = linear(fx.bass) - 1.;
        let treble = linear(fx.treble) - 1.;
        let threshold = fx.gate.map(linear);
        for frame in block {
            for (k, x) in frame.iter_mut().enumerate() {
                if !x.is_finite() {
                    *x = 0.;
                }
                f.dc[k] += 0.010418 * (*x - f.dc[k]);
                if fx.high_pass {
                    *x -= f.dc[k];
                }
                f.low[k] += 0.02584 * (*x - f.low[k]);
                f.mid[k] += 0.44515 * (*x - f.mid[k]);
                *x += bass * f.low[k] + treble * (*x - f.mid[k]);
            }
            let peak = frame[0].abs().max(frame[1].abs());
            f.envelope = peak.max(f.envelope * 0.99974);
            let open = threshold.is_none_or(|t| f.envelope >= t);
            f.gate_gain += if open {
                (1. - f.gate_gain) * 0.02
            } else {
                -f.gate_gain * 0.001
            };
            let mut gain = if threshold.is_some() { f.gate_gain } else { 1. };
            if fx.compressor && f.envelope > 0.20 {
                let ratio = 0.20 / f.envelope;
                gain *= (ratio * ratio.sqrt()).sqrt();
            }
            frame[0] *= gain;
            frame[1] *= gain;
        }
    }
    #[test]
    fn block_kernels_match_the_serial_reference() {
        // Rounding may differ from the serial form. Allow -120 dBFS absolute.
        let close = |a: f32, b: f32| (a - b).abs() <= 1e-6 + 2e-5 * a.abs().max(b.abs());
        for case in 0..32u32 {
            let fx = Effects {
                high_pass: case & 1 != 0,
                gate: (case & 2 != 0).then_some(-30.),
                compressor: case & 4 != 0,
                bass: if case & 8 != 0 { 6. } else { 0. },
                treble: if case & 16 != 0 { -4. } else { 0. },
            };
            let (mut fast, mut slow) = (Filter::default(), Filter::default());
            let mut seed = 0x1234_5678u32;
            for n in 0..200 {
                let mut block = std::array::from_fn::<_, FRAMES, _>(|i| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let noise = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
                    let tone = (i as f32 * 0.05).sin() * 0.6;
                    // Loud, quiet, then silent passages exercise every state.
                    let scale = [1., 0.02, 0.][n / 70 % 3];
                    [(tone + noise) * scale, (tone - 0.3 * noise) * scale]
                });
                if n == 3 {
                    block[7] = [f32::NAN, f32::INFINITY];
                }
                let mut expected = block;
                fast.apply(&mut block, &fx);
                reference(&mut slow, &mut expected, &fx);
                for (a, b) in block.as_flattened().iter().zip(expected.as_flattened()) {
                    assert!(close(*a, *b), "case {case} block {n}: {a} vs {b}");
                }
                let state = |f: &Filter| [f.dc, f.low, f.mid, [f.envelope, f.gate_gain]].concat();
                for (a, b) in state(&fast).into_iter().zip(state(&slow)) {
                    assert!(close(a, b), "case {case} block {n} state: {a} vs {b}");
                }
            }
        }
    }
    #[test]
    fn compressor_matches_reference_curve_and_linked_stereo() {
        let fx = Effects {
            compressor: true,
            ..Default::default()
        };
        for i in 0..1024 {
            let sample = i as f32 / 256.;
            let mut block = [[sample, -0.4 * sample]; FRAMES];
            Filter::default().apply(&mut block, &fx);
            let expected = if sample > 0.2 {
                sample * (0.2 / sample).powf(0.75)
            } else {
                sample
            };
            for frame in block {
                assert!((frame[0] - expected).abs() < 0.000001);
                assert!((frame[1] + 0.4 * expected).abs() < 0.000001);
            }
        }
    }
    #[test]
    fn gate_high_pass_and_compression_work() {
        let mut f = Filter::default();
        let mut b = [[0.001; 2]; FRAMES];
        f.apply(
            &mut b,
            &Effects {
                gate: Some(-40.),
                ..Effects::default()
            },
        );
        assert_eq!(b, SILENCE);
        b.fill([0.8; 2]);
        f.apply(
            &mut b,
            &Effects {
                compressor: true,
                ..Effects::default()
            },
        );
        assert!(b[0][0] < 0.4);
        b.fill([0.8; 2]);
        f.apply(
            &mut b,
            &Effects {
                high_pass: true,
                ..Effects::default()
            },
        );
        assert!(b[FRAMES - 1][0].abs() < 0.01);
    }
}
