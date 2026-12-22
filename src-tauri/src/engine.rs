use crate::audio::{self, Devices, Feed, Health, Reader};
use crate::dsp::{Block, Frame, Levels, Mixer, Peaks, FRAMES, RATE, SILENCE};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex, MutexGuard,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
mod inputs;
mod sound_check;
pub use sound_check::SoundCheck;
mod outputs;
mod pads;
pub use inputs::{ChannelEdit, InputControl};
pub use outputs::OutputControl;
use pads::{PadCommand, Sounds, Voice, MAX_VOICES};

#[derive(Clone, Deserialize)]
pub struct Input {
    pub sources: Vec<String>,
    pub plugin: Option<String>,
    #[serde(default)]
    pub inserts: Vec<Insert>,
}
#[derive(Clone, Deserialize)]
pub struct Insert {
    pub path: String,
    pub state: Option<String>,
    #[serde(default)]
    pub parameters: crate::plugins::Overrides,
}
#[derive(Clone, Deserialize)]
pub struct Plan {
    pub inputs: Vec<Input>,
    pub outputs: Vec<Vec<String>>,
    pub levels: Levels,
}
impl Plan {
    pub fn validate(&self) -> Result<(), String> {
        if self
            .inputs
            .iter()
            .map(|i| i.inserts.len() + usize::from(i.plugin.is_some()))
            .sum::<usize>()
            > 32
        {
            return Err("Choose at most 32 plugin instances.".into());
        }
        self.levels
            .validate(self.inputs.len(), self.outputs.len())?;
        let mut used = HashSet::new();
        for id in self.inputs.iter().flat_map(|i| &i.sources) {
            if id.is_empty() || !used.insert(id) {
                return Err("Each audio source can belong to only one channel.".into());
            }
        }
        if used.len() > 48 {
            return Err("Choose at most 48 sources.".into());
        }
        outputs::validate(&self.outputs, self.levels.masters.len())
    }
}

#[derive(Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub running: bool,
    pub fault: Option<String>,
    pub peaks: Peaks,
    pub dropped: u64,
    pub underruns: u64,
    pub glitches: u64,
    pub clips: Vec<u32>,
    pub clip_progress: Vec<(u32, f32)>,
    pub plugin_faults: Vec<Option<String>>,
    pub plugin_activity: Vec<Vec<crate::plugins::Activity>>,
    pub app_faults: Vec<String>,
    pub device_faults: Vec<String>,
}
// Each endpoint has a separate failure flag. Keep error formatting and
// polling out of the renderer, and share only the session-wide loss count.
#[derive(Clone)]
struct Endpoint {
    failed: Arc<AtomicBool>,
    warning: String,
}
impl Endpoint {
    fn unavailable(error: &str) -> Self {
        Self {
            failed: Arc::new(AtomicBool::new(true)),
            warning: format!("Input unavailable. {error}"),
        }
    }
}

/// Allow one change at a time. A change that panicked never reached the
/// mixer, so it must not keep out the next one.
fn exclusive(changing: &Mutex<()>) -> Option<MutexGuard<'_, ()>> {
    changing.clear_poison();
    changing.try_lock().ok()
}

#[cfg(test)]
fn endpoint(list: &mut Vec<Endpoint>, health: &Health, warning: String) -> Health {
    let local = Health {
        failed: Default::default(),
        lost: health.lost.clone(),
        underruns: health.underruns.clone(),
        glitches: health.glitches.clone(),
    };
    list.push(Endpoint {
        failed: local.failed.clone(),
        warning,
    });
    local
}
type Play = Option<(u32, Arc<[Frame]>, bool)>;
/// Level snapshots on their way to the mixer thread. The mixer hands back
/// each snapshot it replaces, and the next update frees it on the control
/// side, so moving a fader never frees memory on the audio thread.
#[derive(Default)]
pub(crate) struct Mailbox {
    next: Option<Levels>,
    retired: Option<Levels>,
}
impl Mailbox {
    /// Queue a snapshot. Returns what the caller should drop after unlocking.
    fn post(&mut self, levels: Levels) -> [Option<Levels>; 2] {
        // The mixer only retires a snapshot after taking a new one, and every
        // new one clears this slot first. So the mixer always finds it empty.
        [self.next.replace(levels), self.retired.take()]
    }
}
const MAX_PAD_COMMANDS: usize = 16;
pub struct Session {
    pub sound_check: SoundCheck,
    input_control: Option<Arc<InputControl>>,
    output_control: Option<Arc<OutputControl>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    levels: Arc<Mutex<Mailbox>>,
    play: mpsc::SyncSender<PadCommand>,
    sounds: Sounds,
    status: Arc<Mutex<Status>>,
}
impl Session {
    pub fn start(plan: Plan) -> Result<Session, String> {
        Self::start_with_device_levels(plan, BTreeMap::new())
    }
    /// Supply endpoint trims before the first block, including saved mutes.
    pub fn start_with_device_levels(
        plan: Plan,
        devices: BTreeMap<String, crate::dsp::Level>,
    ) -> Result<Session, String> {
        plan.validate()?;
        let (tx, rx) = mpsc::sync_channel(MAX_PAD_COMMANDS);
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(Status::default()));
        let levels = Arc::new(Mutex::new(Mailbox::default()));
        let health = Health::default();
        let sound_check = SoundCheck::default();
        let mut session = Session {
            sound_check: sound_check.clone(),
            input_control: None,
            output_control: None,
            stop: stop.clone(),
            join: None,
            levels: levels.clone(),
            play: tx,
            sounds: Sounds::default(),
            status: status.clone(),
        };
        let (ready, started) = mpsc::channel();
        session.join = Some(
            thread::Builder::new()
                .name("HYPEWave mixer".into())
                .spawn(move || {
                    let audio = Graph::open(&plan, &stop, health, &devices);
                    let result = audio.and_then(|(mut g, inputs, outputs)| {
                        if stop.load(Ordering::Acquire) {
                            return Err("Start cancelled".to_string());
                        }
                        status.lock().unwrap().running = true;
                        ready
                            .send(Ok((inputs, outputs)))
                            .map_err(|_| "Start cancelled".to_string())?;
                        g.run(plan.levels, &levels, &stop, rx, &status, &sound_check)
                    });
                    stop.store(true, Ordering::Release);
                    let mut last = status.lock().unwrap();
                    last.running = false;
                    last.fault = result.err();
                    if let Some(error) = last.fault.clone() {
                        let _ = ready.send(Err(error));
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        let (inputs, outputs) = started
            .recv_timeout(Duration::from_secs(25))
            .map_err(|_| {
                "Audio startup timed out or the mixer stopped. Check devices and try again."
            })??;
        session.input_control = Some(inputs);
        session.output_control = Some(outputs);
        Ok(session)
    }
    pub fn output_control(&self) -> Result<Arc<OutputControl>, String> {
        self.output_control
            .clone()
            .ok_or_else(|| "Mixer is starting.".into())
    }
    pub fn input_control(&self) -> Result<Arc<InputControl>, String> {
        self.input_control
            .clone()
            .ok_or_else(|| "Mixer is starting.".into())
    }
    pub fn update(&self, levels: Levels) -> Result<(), String> {
        self.input_control()?.update(&self.levels, levels)
    }
    pub fn play(&self, cmd: Play) -> Result<(), String> {
        self.send_pad(match cmd {
            Some((id, data, overlap)) => {
                PadCommand::Trigger(Voice::new(id, data, &Default::default(), 1.)?, overlap)
            }
            None => PadCommand::StopAll,
        })
    }
    pub fn sync_apps(&self, routes: Vec<Vec<String>>) -> Result<(), String> {
        self.input_control()?.sync_apps(routes)
    }
    pub fn status(&self) -> Status {
        self.sounds.release();
        let mut status = self.status.lock().unwrap();
        if status.running && self.join.as_ref().is_some_and(|j| j.is_finished()) {
            status.running = false;
            status.fault = Some("The audio worker exited unexpectedly.".into());
        }
        let mut result = status.clone();
        status.peaks.channels.fill([0.; 2]);
        status.peaks.mixes.fill([0.; 2]);
        drop(status);
        if let Some(inputs) = &self.input_control {
            inputs.warnings(&mut result);
        }
        if let Some(outputs) = &self.output_control {
            outputs.warnings(&mut result.device_faults);
        }
        result
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(j) = self.join.take() {
            // An OS may stall inside device activation. No late activation can publish audio.
            for _ in 0..100 {
                if j.is_finished() {
                    let _ = j.join();
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

struct Graph {
    health: Health,
    // Rust drops fields in declaration order. Stop rendering before closing
    // capture so PulseAudio can finish outstanding writes to a monitored sink.
    outputs: outputs::Outputs,
    inputs: inputs::Inputs,
}
impl Graph {
    fn open(
        plan: &Plan,
        stop: &Arc<AtomicBool>,
        health: Health,
        levels: &BTreeMap<String, crate::dsp::Level>,
    ) -> Result<(Self, Arc<InputControl>, Arc<OutputControl>), String> {
        let devices = Devices::default();
        let (input_control, inputs) = InputControl::open(plan, &devices, &health, stop)?;
        let (output_control, outputs) =
            OutputControl::open(&plan.outputs, &devices, &health, stop, levels)?;
        Ok((
            Self {
                health,
                outputs,
                inputs,
            },
            input_control,
            output_control,
        ))
    }
    fn run(
        &mut self,
        mut levels: Levels,
        pending: &Mutex<Mailbox>,
        stop: &AtomicBool,
        rx: mpsc::Receiver<PadCommand>,
        status: &Mutex<Status>,
        sound_check: &SoundCheck,
    ) -> Result<(), String> {
        let _realtime = crate::realtime::Realtime::enter();
        let mut mixer = Mixer::new(levels.channels.len(), levels.masters.len());
        let mut blocks: Vec<Block> = Vec::with_capacity(32);
        blocks.resize(levels.channels.len(), SILENCE);
        levels.channels.reserve(32 - levels.channels.len());
        let mut changed = false;
        // Twice as many, because voices take a block to fade out.
        let mut voices = Vec::<Voice>::with_capacity(2 * MAX_VOICES);
        let mut commands = Vec::with_capacity(MAX_PAD_COMMANDS);
        let mut phase = 0f32;
        let mut now = Instant::now();
        let period = Duration::from_micros(FRAMES as u64 * 1_000_000 / RATE as u64);
        let mut ticks = 0u32;
        while !stop.load(Ordering::Acquire) {
            self.outputs.begin();
            if let Ok(mut slot) = pending.try_lock() {
                if let Some(new) = slot.next.take() {
                    slot.retired = Some(std::mem::replace(&mut levels, new));
                }
                changed |= self.inputs.begin(&mut mixer, &mut levels, &mut blocks);
                // Snapshot plays under the same guard as the preceding route
                // changes. On contention, defer both until the next block.
                commands.extend(rx.try_iter().take(MAX_PAD_COMMANDS));
            }
            for cmd in commands.drain(..) {
                cmd.apply(&mut voices);
            }
            self.inputs.render(&mut blocks, &mut phase, &mut voices);
            mixer.render(&mut blocks, &levels);
            self.inputs.peers.write(&mixer.outputs, &levels);
            sound_check.capture(&blocks, &mixer.outputs);
            self.outputs.write(&mixer.outputs);
            if let Ok(mut state) = status.try_lock() {
                if changed {
                    state.peaks.channels.clear();
                    state.plugin_faults.clear();
                    self.inputs.faults(&mut state.plugin_faults);
                    self.inputs.activity(&mut state.plugin_activity);
                    changed = false;
                }
                hold_peaks(&mut state.peaks.channels, &mixer.peaks.channels);
                hold_peaks(&mut state.peaks.mixes, &mixer.peaks.mixes);
                if ticks.is_multiple_of(6) {
                    state.clips.clear();
                    state.clips.extend(voices.iter().map(|v| v.id));
                    state.clip_progress.clear();
                    state
                        .clip_progress
                        .extend(voices.iter().map(|v| (v.id, v.progress())));
                    state.dropped = self.health.lost.load(Ordering::Relaxed);
                    state.underruns = self.health.underruns.load(Ordering::Relaxed);
                    state.glitches = self.health.glitches.load(Ordering::Relaxed);
                    self.inputs.faults(&mut state.plugin_faults);
                    self.inputs.activity(&mut state.plugin_activity);
                }
            }
            ticks = ticks.wrapping_add(1);
            now += period;
            if now.elapsed() > period * 4 {
                now = Instant::now();
            }
            // park_timeout on Windows can round a 5 ms deadline up to a
            // whole scheduler tick. Catch-up bursts then starve both the
            // device and the effect workers. Sleep against the absolute
            // deadline so overruns do not accumulate into clock drift.
            let remaining = now.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                thread::sleep(remaining);
            }
        }
        Ok(())
    }
}
fn hold_peaks(hold: &mut Vec<Frame>, next: &[Frame]) {
    hold.resize(next.len(), [0.; 2]);
    for (a, b) in hold.iter_mut().zip(next) {
        a[0] = a[0].max(b[0]);
        a[1] = a[1].max(b[1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan(source: &str) -> Plan {
        Plan {
            inputs: vec![Input {
                sources: vec![source.into()],
                plugin: None,
                inserts: vec![],
            }],
            outputs: vec![vec![], vec![]],
            levels: crate::dsp::tests::levels(),
        }
    }
    #[test]
    fn live_channel_changes_preserve_the_other_sends_and_rollback_failures() {
        let p = plan("board");
        let mut second = p.levels.channels[0].clone();
        second.sends.reverse();
        let s = Session::start(p.clone()).unwrap();
        let inputs = s.input_control().unwrap();
        s.play(Some((7, vec![[0.2; 2]; 96_000].into(), false)))
            .unwrap();
        assert!(inputs.edit(ChannelEdit::Remove { index: 0 }).is_err());
        inputs
            .edit(ChannelEdit::Add {
                strip: second.clone(),
            })
            .unwrap();
        assert!(s.update(p.levels.clone()).is_err());
        assert!(s.sync_apps(vec![vec![]]).is_err());
        let sources = |index, ids: &[&str]| ChannelEdit::Sources {
            index,
            sources: ids.iter().map(|id| id.to_string()).collect(),
        };
        inputs.edit(sources(1, &["tone"])).unwrap();
        assert!(inputs.edit(sources(1, &["board"])).is_err());
        assert!(inputs.edit(sources(1, &["tone", "tone"])).is_err());
        assert!(inputs.edit(sources(1, &["invalid-input"])).is_err());
        assert!(inputs
            .edit(ChannelEdit::Effects {
                index: 1,
                plugin: Some("nonexistent.vst3".into()),
                inserts: vec![]
            })
            .is_err());
        thread::sleep(Duration::from_millis(80));
        let both = s.status();
        assert!(both.running && both.peaks.mixes[0][0] > 0.19 && both.peaks.mixes[1][0] > 0.035);
        assert_eq!(both.clips, [7]);
        inputs.edit(ChannelEdit::Remove { index: 0 }).unwrap();
        s.sync_apps(vec![vec![]]).unwrap();
        s.status();
        thread::sleep(Duration::from_millis(80));
        let status = s.status();
        assert!(status.running && status.clips.is_empty());
        assert_eq!(status.peaks.channels.len(), 1);
        assert_eq!(status.peaks.mixes[0], [0.; 2]);
        assert!(status.peaks.mixes[1][1] > 0.035);
        inputs.edit(sources(0, &[])).unwrap();
        s.status();
        thread::sleep(Duration::from_millis(50));
        assert_eq!(s.status().peaks.mixes, [[0.; 2]; 2]);
        drop(s);
        assert!(inputs.edit(ChannelEdit::Add { strip: second }).is_err());
    }

    #[test]
    fn repeated_live_edits_handle_pending_faders_and_enforce_limits() {
        let p = plan("tone");
        let s = Session::start(p.clone()).unwrap();
        let inputs = s.input_control().unwrap();
        let strip = p.levels.channels[0].clone();
        let mut levels = p.levels;
        for _ in 1..32 {
            s.update(levels.clone()).unwrap();
            inputs
                .edit(ChannelEdit::Add {
                    strip: strip.clone(),
                })
                .unwrap();
            levels.channels.push(strip.clone());
        }
        assert!(inputs.edit(ChannelEdit::Add { strip }).is_err());
        for i in (1..32).rev() {
            s.update(levels.clone()).unwrap();
            inputs.edit(ChannelEdit::Remove { index: i }).unwrap();
            levels.channels.pop();
        }
        s.update(levels).unwrap();
        thread::sleep(Duration::from_millis(50));
        let status = s.status();
        assert!(
            status.running
                && status.peaks.channels.len() == 1
                && status.peaks.channels[0][0] > 0.035
        );
    }

    #[test]
    fn tone_routes_and_mutes_without_hardware() {
        let mut plan = plan("tone");
        let s = Session::start(plan.clone()).unwrap();
        thread::sleep(Duration::from_millis(85));
        let first = s.status();
        assert!(first.running && first.peaks.mixes[0][0] > 0.035);
        assert_eq!(first.peaks.mixes[1], [0.; 2]);
        plan.levels.channels[0].sends.reverse();
        s.update(plan.levels).unwrap();
        thread::sleep(Duration::from_millis(60));
        s.status();
        thread::sleep(Duration::from_millis(60));
        let switched = s.status();
        assert_eq!(switched.peaks.mixes[0], [0.; 2]);
        assert!(switched.peaks.mixes[1][1] > 0.035);
    }
    #[test]
    fn replaced_levels_are_handed_back_for_the_control_side_to_free() {
        let p = plan("tone");
        let s = Session::start(p.clone()).unwrap();
        s.update(p.levels.clone()).unwrap();
        thread::sleep(Duration::from_millis(40));
        {
            let mailbox = s.levels.lock().unwrap();
            assert!(mailbox.next.is_none() && mailbox.retired.is_some());
        }
        let mut mailbox = Mailbox {
            next: None,
            retired: Some(p.levels.clone()),
        };
        let [next, retired] = mailbox.post(p.levels);
        assert!(next.is_none() && retired.is_some() && mailbox.retired.is_none());
    }
    #[test]
    fn board_can_play_and_stop_in_memory() {
        let s = Session::start(plan("board")).unwrap();
        s.play(Some((42, vec![[0.125; 2]; 48000].into(), false)))
            .unwrap();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(s.status().clips, vec![42]);
        s.play(None).unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(s.status().clips.is_empty());
    }
    #[test]
    fn disconnect_keeps_remaining_routes_and_meters_alive() {
        let stop = Arc::new(AtomicBool::new(false));
        let mut endpoints = vec![];
        let (mut graph, _inputs, _control) =
            Graph::open(&plan("tone"), &stop, Health::default(), &BTreeMap::new()).unwrap();
        graph.outputs.begin();
        let input = endpoint(&mut endpoints, &graph.health, "Mic".into());
        let personal = endpoint(&mut endpoints, &graph.health, "Headphones".into());
        let stream = endpoint(&mut endpoints, &graph.health, "Live".into());
        let (mut capture, mut mic) = audio::pipe(RATE, RATE, &input);
        let (phones, mut monitor) = audio::pipe(RATE, RATE, &personal);
        let (live, mut returned) = audio::pipe(RATE, RATE, &stream);
        graph.outputs.attach_test(0, phones);
        graph.outputs.attach_test(1, live);
        let sound = [[0.21, -0.14]; FRAMES];
        for _ in 0..4 {
            capture.write(sound.into_iter());
            graph.outputs.write(&[sound, sound]);
        }
        for reader in [&mut mic, &mut monitor, &mut returned] {
            assert_eq!(reader.take(FRAMES), sound);
        }
        input.failed.store(true, Ordering::Release);
        personal.failed.store(true, Ordering::Release);
        graph.outputs.begin();
        for reader in [&mut mic, &mut monitor] {
            assert_eq!(reader.take(FRAMES), SILENCE);
        }
        assert_eq!(returned.take(FRAMES), sound);
        let issues: Vec<_> = endpoints
            .iter()
            .filter(|e| e.failed.load(Ordering::Acquire))
            .map(|e| e.warning.as_str())
            .collect();
        assert_eq!(issues, ["Mic", "Headphones"]);
        stream.failed.store(true, Ordering::Release);
        graph.outputs.begin();
        graph.outputs.write(&[sound, sound]);
        assert_eq!(returned.take(FRAMES), SILENCE);
    }
    #[test]
    fn startup_with_missing_devices_and_plugin_keeps_working_channels_live() {
        let mut p = plan("tone");
        p.inputs[0].sources.push("invalid-input".into());
        p.inputs[0].plugin = Some("Missing.vst3".into());
        p.outputs[0].push("invalid-output".into());
        let session = Session::start(p).unwrap();
        thread::sleep(Duration::from_millis(75));
        let s = session.status();
        assert!(s.running && s.peaks.mixes[0][0] > 0.035);
        assert_eq!(s.device_faults.len(), 2);
        assert!(s.plugin_faults[0].as_ref().unwrap().contains("dry audio"));
        let control = session.input_control().unwrap();
        control
            .edit(ChannelEdit::Effects {
                index: 0,
                plugin: None,
                inserts: vec![],
            })
            .unwrap();
        control
            .edit(ChannelEdit::Sources {
                index: 0,
                sources: vec!["tone".into()],
            })
            .unwrap();
        session
            .output_control()
            .unwrap()
            .set(vec![vec![], vec![]])
            .unwrap();
        thread::sleep(Duration::from_millis(50));
        let s = session.status();
        assert!(s.running && s.device_faults.is_empty() && s.plugin_faults == [None]);
    }
    #[test]
    fn changes_go_on_after_one_panicked() {
        let changing = Mutex::new(());
        let first = exclusive(&changing);
        assert!(first.is_some() && exclusive(&changing).is_none());
        drop(first);
        let failed = thread::scope(|s| {
            let change = s.spawn(|| {
                let _changing = exclusive(&changing);
                std::panic::resume_unwind(Box::new("Lost a device"));
            });
            change.join().is_err()
        });
        assert!(failed && changing.is_poisoned());
        assert!(exclusive(&changing).is_some());
    }
    #[test]
    fn recovery_leaves_everything_that_works_running() {
        let mut p = plan("board");
        p.inputs[0].sources.push("lost-mic".into());
        p.outputs[0].push("lost-phones".into());
        let s = Session::start(p.clone()).unwrap();
        s.play(Some((7, vec![[0.2; 2]; 96_000].into(), false)))
            .unwrap();
        let (inputs, outputs) = (s.input_control().unwrap(), s.output_control().unwrap());
        let recover = |plan: &Plan| {
            outputs.recover(&plan.outputs, &BTreeMap::new()).unwrap();
            inputs.recover(&plan.inputs).unwrap();
            thread::sleep(Duration::from_millis(80));
            s.status()
        };
        // Both are still missing.
        let status = recover(&p);
        assert_eq!(status.device_faults.len(), 2);
        assert_eq!(status.clips, [7]);
        // They leave the plan, and another source joins it.
        p.outputs[0].clear();
        p.inputs[0].sources = vec!["board".into(), "tone".into()];
        let status = recover(&p);
        assert!(status.running && status.device_faults.is_empty());
        assert_eq!(status.clips, [7]);
        assert!(status.peaks.mixes[0][0] > 0.23);
    }
    #[test]
    fn rapid_restart_and_fader_bursts_converge_to_last_route() {
        for _ in 0..10 {
            let mut p = plan("tone");
            let session = Session::start(p.clone()).unwrap();
            for _ in 0..501 {
                p.levels.channels[0].sends.reverse();
                session.update(p.levels.clone()).unwrap();
            }
            let mut invalid = p.levels.clone();
            invalid.masters[1].gain = f32::NAN;
            assert!(session.update(invalid).is_err());
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                thread::sleep(Duration::from_millis(12));
                let status = session.status();
                assert!(status.running && status.fault.is_none());
                if status.peaks.mixes.len() == 2
                    && status.peaks.mixes[0] == [0.; 2]
                    && status.peaks.mixes[1][1] > 0.035
                {
                    break;
                }
                assert!(Instant::now() < deadline);
            }
        }
    }
    #[test]
    fn reject_duplicate_routes_before_opening_hardware() {
        let mut p = plan("tone");
        p.outputs = vec![vec!["same".into()]; 2];
        assert!(p.validate().is_err());
        p.outputs = vec![vec![]; 2];
        p.inputs[0].sources.push("tone".into());
        assert!(p.validate().is_err());
    }
}
