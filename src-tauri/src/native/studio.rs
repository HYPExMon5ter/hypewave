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
    virtuals::{CableStatus, Cables},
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
            .map(|&amp| (super::widgets::meter(amp) * 200.).round() as u8),
    );
    // Keep the channel and mix counts apart.
    steps.push(status.peaks.channels.len() as u8);
}

/// Whether two statuses agree on everything except their meter peaks.
fn same_details(a: &Status, b: &Status) -> bool {
    let Status {
        running,
        fault,
        peaks: _,
        dropped,
        underruns,
        glitches,
        clips,
        clip_progress,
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
        && *clip_progress == b.clip_progress
        && *plugin_faults == b.plugin_faults
        && *plugin_activity == b.plugin_activity
        && *app_faults == b.app_faults
        && *device_faults == b.device_faults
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
    /// Meter levels at display resolution, as of the last reported change.
    meters: Vec<u8>,
    audio: Arc<Audio>,
}
impl Studio {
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
        s.inventory = audio::inventory();
        s.w.profile.select_smart_output(&s.inventory);
        s.check_cables();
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
    /// Read the engine status. Returns whether anything a frame would show
    /// changed: any status detail, or a meter by at least one display step.
    /// Fluctuations below a step, and signals under the meter floor, do not
    /// redraw the window.
    pub fn poll(&mut self) -> bool {
        if self.simulated {
            return false;
        }
        let Ok(lock) = self.audio.session.try_lock() else {
            return false;
        };
        let now = lock.as_ref().map(Session::status).unwrap_or_default();
        drop(lock);
        let mut meters = Vec::with_capacity(self.meters.len());
        meter_steps(&now, &mut meters);
        let changed = meters != self.meters || !same_details(&now, &self.status);
        self.status = now;
        if changed {
            self.meters = meters;
        }
        changed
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
        self.poll();
        self.sync();
    }
    pub fn refresh(&mut self) {
        if self.simulated {
            return;
        }
        let before = self.p().offline(&self.inventory);
        self.inventory = audio::inventory();
        if self.w.profile.select_smart_output(&self.inventory)
            || !self.status.running
            || !self.status.device_faults.is_empty()
            || before
                .iter()
                .any(|name| !self.p().offline(&self.inventory).contains(name))
        {
            self.reconnect()
        } else {
            self.sync()
        }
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
                }
            }
        }
        std::mem::swap(&mut self.w.profile, &mut next);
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
    pub fn resize(&mut self, n: usize) -> Result<()> {
        if self.simulated {
            return Err("Cable attachment is disabled in the visual fixture.".into());
        }
        self.audio
            .session
            .lock()
            .map_err(|_| "Audio unavailable")?
            .take();
        let result = self
            .audio
            .cables
            .lock()
            .map_err(|_| "Virtual devices unavailable")?
            .set_count(n);
        self.check_cables();
        self.inventory = audio::inventory();
        self.reconnect();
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
