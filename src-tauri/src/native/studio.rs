//! Slow opens and transactional edits run on the executor. The native mixer
//! thread never calls into GPUI. Fader moves only send bounded level snapshots.
use super::{
    detection,
    profile::*,
    storage::{self, BoardAction, Preview, Workspace},
};
use hypewave::{
    audio::{self, Inventory},
    board::Bank,
    engine::{ChannelEdit, Session, Status},
    plugins,
    virtuals::{self, CableStatus, Cables},
    Device,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

/// Meter positions in steps of half a percent of the bar.
fn meter_steps(status: &Status, steps: &mut Vec<u8>) {
    let peaks = status.peaks.channels.iter().chain(&status.peaks.mixes);
    steps.extend(
        peaks
            .flatten()
            .map(|&amp| (super::meters::meter(amp) * 200.).round() as u8),
    );
    // Keep the channel and mix counts apart.
    steps.push(status.peaks.channels.len() as u8);
}

/// What moved or changed since the last look at the engine.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Change {
    /// A meter, by at least one display step.
    pub levels: bool,
    /// The position in a sound that is playing.
    pub progress: bool,
    pub details: bool,
}

/// Whether two statuses agree on everything that doesn't move by itself.
fn same_details(a: &Status, b: &Status) -> bool {
    let Status {
        running,
        fault,
        peaks: _,
        dropped,
        underruns,
        glitches,
        clips,
        clip_progress: _,
        plugin_faults,
        plugin_activity,
        app_faults,
        device_faults,
    } = a;
    *running == b.running
        && *fault == b.fault
        && *dropped == b.dropped
        && *underruns == b.underruns
        && *glitches == b.glitches
        && *clips == b.clips
        && *plugin_faults == b.plugin_faults
        && *plugin_activity == b.plugin_activity
        && *app_faults == b.app_faults
        && *device_faults == b.device_faults
}

/// Whether the system lists both ends of cables 1 to `attached` and no longer
/// lists the ones just released, up to `before`.
fn cables_listed(inv: &Inventory, attached: usize, before: usize) -> bool {
    use super::broadcast::native_cable;
    (1..=attached.max(before)).all(|n| {
        let listed = |list: &[Device]| {
            list.iter()
                .any(|d| native_cable(&d.name) == u8::try_from(n).ok())
        };
        let want = n <= attached;
        listed(&inv.outputs) == want && listed(&inv.inputs) == want
    })
}

#[derive(Clone, Copy, Debug)]
pub enum Edit {
    Layout,
    Add,
    Remove(usize),
    Sources(usize),
    Effects(usize),
    Outputs,
    Levels,
}
#[derive(Default)]
struct Audio {
    session: Mutex<Option<Session>>,
    cables: Mutex<Cables>,
}
#[derive(Clone, Default)]
pub struct Studio {
    pub w: Workspace,
    #[cfg(windows)]
    pub login: Option<Result<bool>>,
    pub inventory: Inventory,
    pub detected: Vec<Vec<Device>>,
    pub omitted: usize,
    pub bank: Bank,
    pub plugins: Vec<String>,
    pub plugins_refreshed: bool,
    pub cables: Option<CableStatus>,
    pub status: Status,
    pub last: Option<Profile>,
    pub dir: Option<PathBuf>,
    pub simulated: bool,
    pub warning: String,
    /// IDs of devices in use that the device list lacked when audio last
    /// opened, so the mixer is not playing to or reading from them.
    pub unopened: Vec<String>,
    /// Meter levels at display resolution.
    meters: Vec<u8>,
    audio: Arc<Audio>,
}
impl Studio {
    /// Read everything saved and start the audio. Cables from last session
    /// take seconds to appear, so `restore_cables` connects them separately.
    pub fn load(dir: PathBuf) -> Self {
        let mut s = Self {
            dir: Some(dir.clone()),
            ..Self::default()
        };
        match Workspace::load(&dir) {
            Ok(w) => s.w = w,
            Err(e) => {
                // Preserve the bad document for recovery before allowing fresh edits.
                let backup = dir.join(format!("unreadable-{}.json", uuid::Uuid::new_v4().simple()));
                let mut advice = if super::backups::keep_latest(&dir) {
                    "To restore your latest backup, open Settings, then Backups."
                } else {
                    "A copy was kept in the data folder."
                };
                if std::fs::copy(dir.join("native-workspace.json"), backup).is_err() {
                    s.dir = None;
                    advice = "Changes will not be saved in this session.";
                }
                s.warning = format!("Could not read your saved mixer. {advice} {e}");
            }
        }
        #[cfg(windows)]
        {
            s.login = Some(super::preferences::startup::read());
        }
        plugins::set_vst2_directory(s.w.vst2_directory.clone());
        match storage::load_board(&dir) {
            Ok(b) => s.bank = b,
            Err(e) => {
                super::backups::keep_latest(&dir);
                let message = match storage::recover_board(&dir, s.p().overlap) {
                    Ok((bank, kept)) => {
                        let count = bank.clips().len();
                        s.bank = bank;
                        format!(
                            "Part of your soundboard could not be read. {count} sound(s) were recovered and the original was kept in {}.",
                            kept.display()
                        )
                    }
                    Err(recovery) => {
                        s.dir = None;
                        format!("Could not read your soundboard. Changes will not be saved in this session. {e} {recovery}")
                    }
                };
                if !s.warning.is_empty() {
                    s.warning.push(' ');
                }
                s.warning.push_str(&message);
            }
        }
        s.check_cables();
        s.inventory = audio::inventory();
        if s.w.cables > 0 {
            // A cable listed now was left behind by a crash and will soon be
            // gone. Routes wait for the ones this session connects.
            s.forget_cables(0);
            if let Some(status) = s.cables.clone().filter(|c| !c.supported) {
                // Without USBip there is nothing to retry. Stop asking every
                // launch.
                s.w.cables = 0;
                s.warn_about_cables(&status.message);
            }
        }
        s.w.profile.rebind_cables(&s.inventory);
        s.w.profile.select_smart_output(&s.inventory);
        s.reconnect();
        if s.w.known_plugins.is_some() {
            s.discover();
        }
        s
    }
    pub fn p(&self) -> &Profile {
        &self.w.profile
    }
    pub fn peer_port(&self) -> Result<hypewave::peers::Port> {
        self.audio
            .session
            .lock()
            .map_err(|_| "Mixer unavailable")?
            .as_ref()
            .ok_or("The mixer is unavailable.")?
            .input_control()
            .map(|ctl| ctl.peers.clone())
    }
    pub fn sources(&self) -> Vec<Device> {
        self.inventory
            .inputs
            .iter()
            .chain(&self.inventory.apps)
            .cloned()
            .chain([board(), tone()])
            .collect()
    }
    /// Read the engine status. Fluctuations below a display step, and signals
    /// under the meter floor, are no change.
    pub fn poll(&mut self) -> Change {
        if self.simulated {
            return Change::default();
        }
        let Ok(lock) = self.audio.session.try_lock() else {
            return Change::default();
        };
        let now = lock.as_ref().map(Session::status).unwrap_or_default();
        drop(lock);
        let mut meters = Vec::with_capacity(self.meters.len());
        meter_steps(&now, &mut meters);
        let change = Change {
            levels: meters != self.meters,
            progress: now.clip_progress != self.status.clip_progress,
            details: !same_details(&now, &self.status),
        };
        self.status = now;
        self.meters = meters;
        change
    }
    pub fn shutdown(&self) {
        if let Ok(mut session) = self.audio.session.lock() {
            session.take();
        }
        if let Ok(mut cables) = self.audio.cables.lock() {
            let _ = cables.set_count(0);
        }
        hypewave::plugins::finish(std::time::Duration::from_millis(500));
    }
    fn start(&self, p: &Profile) -> Result<()> {
        if self.simulated {
            return Ok(());
        }
        let plan = p.plan(Some(&self.inventory));
        plan.validate()?;
        let mut guard = self.audio.session.lock().map_err(|_| "Audio unavailable")?;
        guard.take();
        *guard = Some(Session::start_with_device_levels(
            plan,
            p.device_levels.clone(),
        )?);
        Ok(())
    }
    pub fn reconnect(&mut self) {
        if let Err(e) = self.start(self.p()) {
            self.warning = format!("Audio unavailable. {e}")
        }
        self.note_unopened();
        self.poll();
        self.sync();
    }
    fn note_unopened(&mut self) {
        self.unopened = self
            .p()
            .missing(&self.inventory)
            .into_iter()
            .map(str::to_owned)
            .collect();
    }
    /// Whether a device the mixer could not open is now listed.
    pub fn returned(&self, listed: &Inventory) -> bool {
        self.unopened.iter().any(|id| {
            listed
                .inputs
                .iter()
                .chain(&listed.outputs)
                .any(|d| &d.id == id)
        })
    }
    /// Look for devices and apps again. Devices that failed or came back are
    /// opened while everything that works keeps playing.
    pub fn refresh(&mut self) {
        if self.simulated {
            return;
        }
        self.inventory = audio::inventory();
        self.w.profile.rebind_cables(&self.inventory);
        self.w.profile.select_smart_output(&self.inventory);
        self.poll();
        if !self.status.running {
            return self.reconnect();
        }
        if let Err(e) = self.recover() {
            self.warning = format!("Audio unavailable. {e}")
        }
        self.note_unopened();
        self.poll();
        self.sync()
    }
    fn recover(&self) -> Result<()> {
        let plan = self.p().plan(Some(&self.inventory));
        let guard = self.audio.session.lock().map_err(|_| "Mixer unavailable")?;
        let live = guard.as_ref().ok_or("Audio is reconnecting.")?;
        let (inputs, outputs) = (live.input_control()?, live.output_control()?);
        // Opening a device can take a while. Let the meters move meanwhile.
        drop(guard);
        outputs.recover(&plan.outputs, &self.p().device_levels)?;
        inputs.recover(&plan.inputs)
    }
    pub fn sync(&mut self) {
        let (routes, omitted) = detection::detect(self.p(), &self.inventory.apps);
        self.omitted = omitted;
        if !self.simulated {
            let next = routes
                .iter()
                .map(|list| list.iter().map(|d| d.id.clone()).collect())
                .collect();
            if let Ok(lock) = self.audio.session.try_lock() {
                if let Some(session) = lock.as_ref() {
                    if let Err(e) = session.sync_apps(next) {
                        self.warning = e;
                        return;
                    }
                }
            }
        }
        self.detected = routes
    }
    pub fn set_device_level(&mut self, id: &str, value: hypewave::dsp::Level) -> Result<()> {
        if !(0.0..=1.0).contains(&value.gain) {
            return Err("Output volume must be between 0% and 100%.".into());
        }
        if self.p().device_levels.len() >= 512 && !self.p().device_levels.contains_key(id) {
            return Err("Too many saved output volumes.".into());
        }
        if !self.simulated && self.status.running && available(&self.inventory, id, true) {
            let ctl = self
                .audio
                .session
                .try_lock()
                .map_err(|_| "Reconnecting audio")?
                .as_ref()
                .ok_or("Audio is unavailable.")?
                .output_control()?;
            ctl.level(id, value)?;
        }
        if value == level(1.) {
            self.w.profile.device_levels.remove(id);
        } else if let Some(saved) = self.w.profile.device_levels.get_mut(id) {
            *saved = value;
        } else {
            self.w.profile.device_levels.insert(id.to_owned(), value);
        }
        Ok(())
    }
    pub fn output_failed(&self, id: &str) -> bool {
        !self.simulated
            && self.audio.session.try_lock().is_ok_and(|session| {
                session
                    .as_ref()
                    .and_then(|s| s.output_control().ok())
                    .is_some_and(|ctl| ctl.failed(id))
            })
    }
    pub fn sound_check(&self) -> Result<hypewave::engine::SoundCheck> {
        let session = self
            .audio
            .session
            .try_lock()
            .map_err(|_| "Audio is reconnecting.")?;
        Ok(session
            .as_ref()
            .ok_or("No running audio session.")?
            .sound_check
            .clone())
    }
    pub fn levels(&self) -> Result<()> {
        if self.simulated || !self.status.running {
            return Ok(());
        }
        let guard = self
            .audio
            .session
            .try_lock()
            .map_err(|_| "Reconnecting audio")?;
        guard
            .as_ref()
            .ok_or("Audio is unavailable.")?
            .update(self.p().levels())
    }
    pub fn open_editor(&self, i: usize, j: usize) -> Result<hypewave::plugins::Editor> {
        if self.simulated {
            return Err("Native plugin editors require a live audio session.".into());
        }
        let slot = self.p().channels[i].active_slot(j)?;
        let control = self
            .audio
            .session
            .lock()
            .map_err(|_| "Audio lock unavailable.")?
            .as_ref()
            .ok_or("Audio is unavailable.")?
            .input_control()?;
        control.edit_plugin_with_scale(i, slot, !self.w.fixed_editor_scale)
    }
    pub fn apply(&mut self, mut next: Profile, change: Edit) -> Result<()> {
        next.restrict_plugins(&self.w.blocked_plugins);
        next.validate()?;
        let mut resolve = false;
        if self.simulated {
            // Render fixtures never open devices, plugins, or the system audio graph.
        } else if matches!(change, Edit::Layout) || !self.status.running {
            if let Err(e) = self.start(&next) {
                if self.status.running {
                    self.start(self.p()).map_err(|restore| {
                        format!("{e} Previous audio also needs attention. {restore}")
                    })?;
                }
                return Err(e);
            }
            resolve = true;
        } else {
            let plan = next.plan(Some(&self.inventory));
            let guard = self.audio.session.lock().map_err(|_| "Mixer unavailable")?;
            let live = guard.as_ref().ok_or("Audio is reconnecting.")?;
            match change {
                Edit::Layout => unreachable!(),
                Edit::Levels => live.update(plan.levels)?,
                Edit::Outputs => {
                    let ctl = live.output_control()?;
                    drop(guard);
                    ctl.set_with_levels(plan.outputs, &next.device_levels)?;
                }
                other => {
                    let edit = match other {
                        Edit::Add => ChannelEdit::Add {
                            strip: next.channels.last().unwrap().strip(),
                        },
                        Edit::Remove(index) => ChannelEdit::Remove { index },
                        Edit::Sources(index) => ChannelEdit::Sources {
                            index,
                            sources: plan.inputs[index].sources.clone(),
                        },
                        Edit::Effects(index) => {
                            let input = &plan.inputs[index];
                            ChannelEdit::Effects {
                                index,
                                plugin: input.plugin.clone(),
                                inserts: input.inserts.clone(),
                            }
                        }
                        _ => unreachable!(),
                    };
                    let ctl = live.input_control()?;
                    drop(guard);
                    ctl.edit(edit)?;
                    // A new channel starts without sources in the engine.
                    // Open any it was created with, such as the soundboard.
                    if let Edit::Add = other {
                        let index = plan.inputs.len() - 1;
                        let sources = plan.inputs[index].sources.clone();
                        if !sources.is_empty() {
                            if let Err(e) = ctl.edit(ChannelEdit::Sources { index, sources }) {
                                let _ = ctl.edit(ChannelEdit::Remove { index });
                                return Err(e);
                            }
                        }
                    }
                }
            }
        }
        std::mem::swap(&mut self.w.profile, &mut next);
        if !self.simulated {
            self.note_unopened();
        }
        if resolve {
            self.poll();
        }
        self.sync();
        Ok(())
    }
    pub fn replace(&mut self, next: Profile) -> Result<()> {
        let old = self.p().clone();
        self.apply(next, Edit::Layout)?;
        self.last = Some(old);
        self.w.setup_done = true;
        Ok(())
    }
    pub fn play(&self, id: Option<u32>) -> Result<()> {
        if let Some(id) = id {
            self.play_draft(self.bank.clip(id)?)
        } else {
            self.board_session(|session| session.play(None))
        }
    }
    pub fn play_draft(&self, clip: &hypewave::board::Clip) -> Result<()> {
        if !self.p().sources().any(|d| d.id == "board") {
            return Err("Add Soundboard as a source in a channel first.".into());
        }
        self.board_session(|session| {
            session.play_clip(clip, self.p().overlap, self.bank.settings.gain())
        })
    }
    pub fn board_session(&self, f: impl FnOnce(&Session) -> Result<()>) -> Result<()> {
        if self.simulated {
            return Ok(());
        }
        let live = self
            .audio
            .session
            .try_lock()
            .map_err(|_| "Reconnecting audio")?;
        f(live.as_ref().ok_or("Audio unavailable. Refresh devices.")?)
    }
    pub fn change_board(&mut self, bank: Bank, overlap: bool) -> Result<()> {
        bank.validate()?;
        if !self.simulated {
            storage::save_board(
                self.dir
                    .as_deref()
                    .ok_or("Cannot save the soundboard. Check the data directory.")?,
                &bank,
                overlap,
            )?;
            // The atomic archive is committed. Keep memory consistent even if
            // audio stopped while the file was being written.
            let refreshed = self
                .audio
                .session
                .lock()
                .map_err(|_| "Mixer unavailable".to_owned())
                .and_then(|guard| match guard.as_ref() {
                    Some(session) => session.refresh_board(&self.bank, &bank),
                    None => Ok(()),
                });
            if let Err(e) = refreshed {
                self.warning = format!("Board saved. Stop any previously playing sounds. {e}");
            }
        }
        self.bank = bank;
        self.w.profile.overlap = overlap;
        Ok(())
    }
    pub fn import(
        &mut self,
        preview: Preview,
        include: bool,
        how: BoardAction,
        link: bool,
        trust_effects: bool,
    ) -> Result<()> {
        let mut bank = self.bank.clone();
        let overlap = match how {
            BoardAction::Keep => self.p().overlap,
            BoardAction::Append => {
                bank.append(preview.bank.as_ref().ok_or("No pads in this file.")?)?;
                self.p().overlap
            }
            BoardAction::Replace => {
                bank = preview.bank.ok_or("No pads in this file.")?;
                preview.overlap
            }
        };
        let old = self.w.clone();
        let previous = self.last.clone();
        if include {
            let mut next = preview.profile.ok_or("No mixer in this file.")?;
            next.overlap = overlap;
            next.auto.enabled = link;
            if !trust_effects {
                for effect in next.channels.iter_mut().flat_map(|c| &mut c.inserts) {
                    effect.bypass = true;
                }
            }
            self.replace(next)?;
        } else if how == BoardAction::Keep {
            return Err("Select a mixer or soundboard to import.".into());
        }
        if how != BoardAction::Keep {
            if let Err(e) = self.change_board(bank, overlap) {
                if include {
                    self.apply(old.profile.clone(), Edit::Layout)?;
                    self.w = old;
                    self.last = previous;
                }
                return Err(e);
            }
        }
        self.w.setup_done = true;
        if preview.wave {
            self.w.wave_answered = true;
        }
        Ok(())
    }
    pub fn check_cables(&mut self) {
        if !self.simulated {
            self.cables = self.audio.cables.lock().ok().map(|c| c.status())
        }
    }
    /// Attach the cables saved last session. Slow, and touches nothing else,
    /// so the mixer can be in use meanwhile. `open_cables` finishes the job.
    pub fn restore_cables(&self) -> Result<()> {
        self.connect_cables(self.w.cables)
    }
    /// Start using the cables that `restore_cables` attached. The saved count
    /// stays after a failure, so the next launch tries again.
    pub fn open_cables(&mut self, restored: Result<()>) {
        if let Err(e) = restored {
            self.warn_about_cables(&e)
        }
        self.check_cables();
        self.refresh()
    }
    fn warn_about_cables(&mut self, problem: &str) {
        if !self.warning.is_empty() {
            self.warning.push(' ');
        }
        self.warning.push_str(&format!(
            "Could not reconnect your virtual cables. {}. Open Virtual devices to try again.",
            problem.trim_end_matches('.')
        ));
    }
    /// Treat the cables after the first `keep` as gone.
    fn forget_cables(&mut self, keep: usize) {
        use super::broadcast::native_cable;
        let stays = |d: &Device| native_cable(&d.name).is_none_or(|n| usize::from(n) <= keep);
        self.inventory.inputs.retain(stays);
        self.inventory.outputs.retain(stays);
    }
    /// Attach or release cables, then wait until the system lists exactly
    /// the attached ones. Windows adds a cable's endpoints a moment after
    /// USB/IP reports the attachment, and installs it first the very first
    /// time, which took 12 seconds in testing. As each cable appears Windows
    /// may make it a default device, so give the earlier defaults back while
    /// waiting.
    fn connect_cables(&self, n: usize) -> Result<()> {
        use std::time::{Duration, Instant};
        let mut cables = self
            .audio
            .cables
            .lock()
            .map_err(|_| "Virtual devices unavailable")?;
        let before = cables.status().count;
        let defaults = virtuals::Defaults::save();
        let result = cables.set_count(n);
        let attached = cables.status().count;
        drop(cables);
        let deadline = Instant::now() + Duration::from_secs(30);
        let listed = loop {
            let listed = cables_listed(&audio::hardware(), attached, before);
            if let Err(e) = defaults.restore() {
                eprintln!("Could not restore the default audio devices: {e}");
            }
            if listed || Instant::now() >= deadline {
                break listed;
            }
            std::thread::sleep(Duration::from_millis(250));
        };
        if !listed {
            return result.and(Err(
                "The system is still adding the cables. Choose Refresh devices in a moment.".into(),
            ));
        }
        result
    }
    /// Change the number of cables while everything else keeps playing.
    pub fn resize(&mut self, n: usize) -> Result<()> {
        if self.simulated {
            return Err("Cable attachment is disabled in the visual fixture.".into());
        }
        // Close the cables that go before they do. An audio server could move
        // their sound to the speakers. This only fails if the mixer stopped,
        // and then the refresh below starts it again.
        self.forget_cables(n);
        let _ = self.recover();
        let result = self.connect_cables(n);
        self.check_cables();
        self.w.cables = self.cables.as_ref().map_or(0, |c| c.count);
        self.refresh();
        if n > 0 && result.is_ok() {
            self.w.finish_cables = false
        }
        result
    }
    #[cfg(windows)]
    pub fn setup_usbip(
        &self,
        progress: impl Fn(hypewave::virtuals::SetupProgress) -> Result<()>,
    ) -> Result<hypewave::virtuals::SetupOutcome> {
        if self.simulated {
            return Err("Installation is disabled in the visual fixture.".into());
        }
        hypewave::virtuals::install_usbip(
            || {
                let status = self
                    .audio
                    .cables
                    .lock()
                    .map_err(|_| "Virtual devices unavailable")?
                    .status();
                status.installer.ok_or(status.message)
            },
            progress,
        )
    }
    pub fn discover(&mut self) {
        if !self.simulated {
            self.plugins = plugins::discover();
            self.plugins_refreshed = true;
        }
    }
    pub fn output(&mut self, mix: usize, d: Option<Device>) -> Result<()> {
        let mut next = self.p().clone();
        if mix >= next.mixes.len() {
            return Err("No such mix".into());
        }
        next.listen = mix;
        if let Some(device) = &d {
            for output in &mut next.mixes {
                output.devices.retain(|a| a.id != device.id);
            }
        }
        next.smart_switch_enabled = false;
        next.monitor = d;
        self.apply(next, Edit::Outputs)
    }
    pub fn assigned(&mut self, output: bool, i: usize, d: Device, attach: bool) -> Result<()> {
        let mut p = self.p().clone();
        let bus = p.bus_mut(output, i);
        bus.devices.retain(|dev| dev.id != d.id);
        if attach {
            bus.devices.push(d)
        }
        self.apply(
            p,
            if output {
                Edit::Outputs
            } else {
                Edit::Sources(i)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cable(id: &str, name: &str) -> Device {
        device(id, name)
    }
    fn attached(n: usize) -> Inventory {
        let mut inv = Inventory::default();
        for k in 1..=n {
            inv.outputs.push(cable(
                &format!("out{k}"),
                &format!("Speakers (HYPEWave Cable {k})"),
            ));
            inv.inputs.push(cable(
                &format!("in{k}"),
                &format!("Line (HYPEWave Cable {k})"),
            ));
        }
        inv
    }

    #[test]
    fn waits_for_both_ends_of_new_cables_and_for_released_ones_to_go() {
        assert!(cables_listed(&attached(0), 0, 0));
        assert!(cables_listed(&attached(2), 2, 0));
        assert!(!cables_listed(&attached(1), 2, 0));
        let mut half = attached(2);
        half.inputs.pop();
        assert!(!cables_listed(&half, 2, 0));
        assert!(!cables_listed(&attached(2), 1, 2));
        assert!(cables_listed(&attached(1), 1, 2));
        // A stale cable from an earlier count is not waited on.
        assert!(cables_listed(&attached(3), 1, 1));
    }

    #[test]
    fn forgetting_cables_keeps_lower_numbers_and_other_devices() {
        let mut s = Studio {
            inventory: attached(3),
            ..Default::default()
        };
        s.inventory.outputs.push(device("phones", "Headphones"));
        s.inventory.inputs.push(device("mic", "Mic"));
        s.forget_cables(1);
        let ids = |list: &[Device]| list.iter().map(|d| d.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&s.inventory.outputs), ["out1", "phones"]);
        assert_eq!(ids(&s.inventory.inputs), ["in1", "mic"]);
    }

    #[test]
    fn saved_routes_follow_a_cable_whose_endpoint_changed() {
        let mut p = Profile::new(Layout::Default);
        let old_out = cable("old-out", "Speakers (HYPEWave Cable 2)");
        // Earlier versions made the recording end a microphone.
        let old_in = cable("old-in", "Microphone (HYPEWave Cable 1)");
        let gone = cable("gone", "Speakers (HYPEWave Cable 4)");
        p.mixes[1].devices.push(old_out.clone());
        p.mixes[2].devices.push(gone.clone());
        p.channels[0].bus.devices.push(old_in);
        p.device_levels.insert(old_out.id.clone(), level(0.5));
        let mut inv = attached(2);
        // A device that kept its ID is left alone.
        let kept = inv.outputs[0].clone();
        p.mixes[0].devices.push(kept.clone());
        p.rebind_cables(&inv);
        assert_eq!(p.mixes[0].devices.last(), Some(&kept));
        assert_eq!(p.mixes[1].devices.last(), Some(&inv.outputs[1]));
        assert_eq!(p.channels[0].bus.devices.last(), Some(&inv.inputs[0]));
        // No cable 4 is attached, so that route stays offline.
        assert_eq!(p.mixes[2].devices.last(), Some(&gone));
        assert_eq!(p.device_level("out2"), level(0.5));
        assert!(!p.device_levels.contains_key("old-out"));
        p.validate().unwrap();

        // Two endpoints claiming the same cable number are ambiguous.
        let mut q = Profile::new(Layout::Default);
        q.mixes[1].devices.push(old_out);
        inv.outputs.push(cable("dup", "HYPEWave Cable 2"));
        q.rebind_cables(&inv);
        assert_eq!(q.mixes[1].devices.last().unwrap().id, "old-out");
    }

    #[test]
    fn missing_devices_ignore_apps_and_include_the_monitor() {
        let mut p = Profile::new(Layout::Default);
        p.channels[0].bus.devices.push(device("mic", "Mic"));
        p.channels[1]
            .bus
            .devices
            .push(device("app:1:2:game", "Game"));
        p.mixes[1]
            .devices
            .push(cable("out1", "Speakers (HYPEWave Cable 1)"));
        p.monitor = Some(device("phones", "Headphones"));
        let mut inv = attached(1);
        assert_eq!(p.missing(&inv), ["mic", "phones"]);
        let mut s = Studio::default();
        s.w.profile = p;
        s.inventory = attached(1);
        s.note_unopened();
        assert_eq!(s.unopened, ["mic", "phones"]);
        assert!(!s.returned(&attached(2)));
        inv.inputs.push(device("mic", "Mic"));
        assert!(s.returned(&inv));
        inv.outputs.push(device("phones", "Headphones"));
        assert!(s.p().missing(&inv).is_empty());
    }

    #[test]
    fn losing_a_device_does_not_restart_the_mixer() {
        let mut s = Studio::default();
        let mut p = Profile::new(Layout::Board);
        p.monitor = Some(device("phones", "Headphones"));
        s.inventory.outputs = vec![device("phones", "Headphones")];
        s.apply(p, Edit::Layout).unwrap();
        s.board_session(|session| session.play(Some((7, vec![[0.2; 2]; 96_000].into(), false))))
            .unwrap();
        s.poll();
        assert_eq!(s.status.device_faults.len(), 1);
        assert!(s.unopened.is_empty());

        s.inventory = Inventory::default();
        s.recover().unwrap();
        s.note_unopened();
        std::thread::sleep(std::time::Duration::from_millis(80));
        s.poll();
        assert!(s.status.running && s.status.device_faults.is_empty());
        assert_eq!(s.status.clips, [7]);
        assert_eq!(s.unopened, ["phones"]);
    }

    /// The last session had two cables and crashed. The playback side of its
    /// first one is still there.
    #[cfg(target_os = "linux")]
    fn leave_a_cable_behind() {
        use std::env::var;
        let server = format!("unix:{}/pulse/native", var("XDG_RUNTIME_DIR").unwrap());
        assert!(server.contains("hypewave-test-"));
        assert_eq!(var("PULSE_SERVER").unwrap(), server);
        let left = std::process::Command::new(var("HYPEWAVE_TEST_PACTL").unwrap())
            .args(["--server", &server, "load-module", "module-null-sink"])
            .arg("sink_name=hypewave_cable_1_4194304_1_sink")
            .arg("sink_properties='device.description=\"HYPEWave Cable 1\"'")
            .output();
        assert!(left.unwrap().status.success());
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    #[ignore = "connects two real cables, with USBip on Windows or scripts/test-linux-audio.sh on Linux"]
    fn real_cables_come_and_go_while_the_mixer_plays() {
        use std::{thread::sleep, time::Duration};
        #[cfg(target_os = "linux")]
        leave_a_cable_behind();

        // The soundboard feeds both mixes. Each mix plays to a cable, and a
        // channel listens to its other side. All of them were saved with IDs
        // that no longer exist. No process can have this number.
        let end = |n: usize, side: &str| {
            device(
                &format!("pulseaudio:hypewave_cable_{n}_4194304_1_{side}"),
                &format!("HYPEWave Cable {n}"),
            )
        };
        let mut p = Profile::new(Layout::Board);
        for n in 1..=2 {
            p.mixes[n - 1].devices.push(end(n, "sink"));
            p.add(false);
            p.channels[n].bus.devices.push(end(n, "source"));
        }
        let dir = tempfile::tempdir().unwrap();
        let saved = Workspace {
            profile: p,
            cables: 2,
            ..Default::default()
        };
        saved.save(dir.path()).unwrap();

        let mut s = Studio::load(dir.path().into());
        // Restarting the mixer would end this sound.
        let tone = |n: usize| [((n % 48) as f32 * std::f32::consts::TAU / 48.).sin() * 0.2; 2];
        let sound = (0..120 * 48_000).map(tone).collect();
        s.board_session(|session| session.play(Some((7, sound, false))))
            .unwrap();
        let check = |s: &mut Studio, connected: usize| {
            sleep(Duration::from_millis(500));
            s.poll();
            sleep(Duration::from_millis(100));
            s.poll();
            assert!(s.status.running);
            assert_eq!(s.status.clips, [7]);
            assert_eq!(s.status.device_faults, [""; 0]);
            assert_eq!(s.warning, "");
            for (n, peak) in s.status.peaks.channels.iter().enumerate().skip(1) {
                assert_eq!(peak[0] > 0.05, n <= connected, "Cable {n} of {connected}");
            }
            assert_eq!(s.unopened.len(), 4 - 2 * connected);
        };
        check(&mut s, 0);
        let restored = s.restore_cables();
        s.open_cables(restored);
        check(&mut s, 2);
        for n in [1, 2, 0] {
            s.resize(n).unwrap();
            assert_eq!(s.w.cables, n);
            check(&mut s, n);
        }
        s.shutdown();
    }

    #[test]
    fn a_new_soundboard_channel_plays_pads_in_the_running_mixer() {
        let mut s = Studio::default();
        let mut p = Profile::new(Layout::Default);
        for c in &mut p.channels {
            c.bus.devices.clear();
        }
        s.apply(p.clone(), Edit::Layout).unwrap();
        let gains = vec![1.; p.mixes.len()];
        p.channels
            .push(Channel::new("Soundboard", "effects", &gains));
        s.apply(p, Edit::Add).unwrap();
        s.board_session(|session| session.play(Some((7, vec![[0.25; 2]; 48_000].into(), false))))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        s.poll();
        assert!(s.status.running && s.status.peaks.mixes[0][0] > 0.2);
    }
}
