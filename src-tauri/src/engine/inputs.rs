//! Live channel edits. Build resources on the command worker, move them at
//! a block boundary, and return the old captures and plugins for teardown.
use super::*;
use crate::{
    automatic,
    dsp::Strip,
    plugins::{Chain, Effect},
};
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ChannelEdit {
    Add {
        strip: Strip,
    },
    Remove {
        index: usize,
    },
    Sources {
        index: usize,
        sources: Vec<String>,
    },
    Effects {
        index: usize,
        plugin: Option<String>,
        inserts: Vec<Insert>,
    },
}

#[derive(Clone, Default)]
struct Spec {
    sources: HashMap<String, Endpoint>,
    effects: usize,
    editors: Vec<crate::plugins::EditorPort>,
}

struct Layout {
    channels: Vec<Spec>,
    automatic: automatic::Registry,
}

pub struct InputControl {
    pub peers: crate::peers::Port,
    layout: Mutex<Layout>,
    changing: Mutex<()>,
    mixes: usize,
    health: Health,
    stop: Arc<AtomicBool>,
    send: mpsc::SyncSender<Change>,
}

pub(super) struct Inputs {
    pub(super) peers: crate::peers::Port,
    channels: Vec<Lane>,
    ports: automatic::Ports,
    receive: mpsc::Receiver<Change>,
}

#[derive(Default)]
struct Lane {
    sources: Vec<(String, Source)>,
    chain: Option<Chain>,
    load_fault: Option<String>,
}

impl Lane {
    fn effects(&self) -> &[Effect] {
        self.chain.as_ref().map_or(&[], Chain::effects)
    }
}

enum Source {
    Tone,
    Board,
    Device {
        reader: Reader,
        _stream: cpal::Stream,
    },
    App {
        reader: Reader,
        _tap: Tap,
    },
}

struct Tap {
    stop: Arc<crate::apps::Stop>,
    worker: Option<JoinHandle<()>>,
}
impl Drop for Tap {
    fn drop(&mut self) {
        self.stop.request();
        let until = Instant::now() + Duration::from_millis(250);
        if let Some(worker) = self.worker.take() {
            while !worker.is_finished() && Instant::now() < until {
                thread::sleep(Duration::from_millis(2));
            }
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

impl Source {
    fn open(id: &str, devices: &Devices, health: &Health) -> Result<(Self, Endpoint), String> {
        let local = Health {
            failed: Default::default(),
            ..health.clone()
        };
        let mut endpoint = Endpoint {
            failed: local.failed.clone(),
            warning: String::new(),
        };
        let source = match id {
            "tone" => Self::Tone,
            "board" => Self::Board,
            _ if id.starts_with("app:") => {
                let name = id.splitn(4, ':').nth(3).unwrap_or("App");
                endpoint.warning =
                    format!("{name} stopped. Refresh and reselect the app to reconnect.");
                let (feed, reader) = audio::app_pipe(&local);
                let (ready, started) = mpsc::channel();
                let running = Arc::new(crate::apps::Stop::default());
                let stop = running.clone();
                let key = id.to_owned();
                let worker = thread::Builder::new()
                    .name("HYPEWave app".into())
                    .spawn(move || {
                        let outcome =
                            crate::apps::capture(&key, feed, running.clone(), ready.clone());
                        if !running.requested() {
                            local.failed.store(true, Ordering::Release);
                            let _ = ready.send(Err(outcome
                                .err()
                                .unwrap_or_else(|| "The app stopped.".into())));
                        }
                    })
                    .map_err(|e| e.to_string())?;
                let tap = Tap {
                    stop,
                    worker: Some(worker),
                };
                started
                    .recv_timeout(Duration::from_secs(6))
                    .map_err(|_| "Could not open app audio in time.")??;
                Self::App { reader, _tap: tap }
            }
            _ => {
                endpoint.warning = "Input disconnected. Refresh and choose another input.".into();
                let (reader, stream) = audio::input(devices, id, &local)?;
                Self::Device {
                    reader,
                    _stream: stream,
                }
            }
        };
        Ok((source, endpoint))
    }
}

/// Each effect loads in its own helper process. Start them together, so a
/// chain waits for its slowest plugin instead of the sum of all of them.
/// Report the first failure in chain order, as a serial load would.
fn load_chain(
    inserts: &[Insert],
    plugin: Option<&str>,
    stop: &AtomicBool,
) -> Result<Option<Chain>, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    if inserts.is_empty() && plugin.is_none() {
        return Ok(None);
    }
    let states = inserts
        .iter()
        .map(|ins| {
            ins.state
                .as_ref()
                .map(|s| {
                    STANDARD
                        .decode(s.as_bytes())
                        .map_err(|_| "Invalid plugin preset")
                })
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()?;
    if stop.load(Ordering::Acquire) {
        return Err("Mixer stopped".into());
    }
    let loaded: Vec<Result<Effect, String>> = thread::scope(|scope| {
        let configured = inserts.iter().zip(states).map(|(ins, state)| {
            scope.spawn(move || {
                Effect::configured(&ins.path, state, &ins.parameters)
                    .map_err(|e| plugin_error(&ins.path, e))
            })
        });
        let opened = plugin
            .map(|path| scope.spawn(move || Effect::open(path).map_err(|e| plugin_error(path, e))));
        let jobs: Vec<_> = configured.chain(opened).collect();
        jobs.into_iter()
            .map(|job| {
                job.join()
                    .unwrap_or_else(|_| Err("Effect loading stopped unexpectedly.".into()))
            })
            .collect()
    });
    let effects = loaded.into_iter().collect::<Result<Vec<_>, _>>()?;
    if stop.load(Ordering::Acquire) {
        return Err("Mixer stopped".into());
    }
    Ok(Chain::new(effects))
}

fn plugin_error(path: &str, message: String) -> String {
    let name = std::path::Path::new(path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    if name.is_empty() || message.contains(name.as_ref()) {
        message
    } else {
        format!("{name} · {message}")
    }
}

enum Edit {
    Add(Strip),
    Remove(usize),
    Sources {
        index: usize,
        keep: HashSet<String>,
        next: Vec<(String, Source)>,
    },
    Effects {
        index: usize,
        next: Option<Chain>,
    },
}

struct Change {
    edit: Edit,
    auto: automatic::Retarget,
    confirmed: mpsc::SyncSender<Lane>,
}

impl InputControl {
    pub(super) fn open(
        plan: &Plan,
        devices: &Devices,
        health: &Health,
        stop: &Arc<AtomicBool>,
    ) -> Result<(Arc<Self>, Inputs), String> {
        let (send, receive) = mpsc::sync_channel(1);
        let (automatic, ports) = automatic::pair(
            plan.inputs
                .iter()
                .flat_map(|i| i.sources.iter().cloned())
                .collect(),
            health.clone(),
        );
        let mut layout = Layout {
            channels: Vec::with_capacity(32),
            automatic,
        };
        let mut channels = Vec::with_capacity(32);
        // Load every channel's effects at once. Helpers start in parallel.
        let chains: Vec<_> = thread::scope(|scope| {
            let jobs: Vec<_> = plan
                .inputs
                .iter()
                .map(|input| {
                    let dry = input.inserts.is_empty() && input.plugin.is_none();
                    (!dry).then(|| {
                        scope.spawn(|| load_chain(&input.inserts, input.plugin.as_deref(), stop))
                    })
                })
                .collect();
            jobs.into_iter()
                .map(|job| match job {
                    None => Ok(None),
                    Some(job) => job
                        .join()
                        .unwrap_or_else(|_| Err("Effect loading stopped unexpectedly.".into())),
                })
                .collect()
        });
        for (input, loaded) in plan.inputs.iter().zip(chains) {
            // A missing saved effect or capture must not disable unrelated
            // channels at launch. Live replacements remain transactional.
            let (chain, load_fault) = match loaded {
                Ok(chain) => (chain, None),
                Err(e) => (
                    None,
                    Some(format!("Effect chain unavailable. Using dry audio. {e}")),
                ),
            };
            let mut spec = Spec {
                effects: input.inserts.len() + usize::from(input.plugin.is_some()),
                editors: chain.as_ref().map(Chain::editor_ports).unwrap_or_default(),
                ..Default::default()
            };
            let mut sources = Vec::with_capacity(input.sources.len());
            for id in &input.sources {
                if stop.load(Ordering::Acquire) {
                    return Err("Mixer stopped".into());
                }
                let endpoint = match Source::open(id, devices, health) {
                    Ok((source, endpoint)) => {
                        sources.push((id.clone(), source));
                        endpoint
                    }
                    Err(e) => Endpoint::unavailable(&e),
                };
                spec.sources.insert(id.clone(), endpoint);
            }
            layout.channels.push(spec);
            channels.push(Lane {
                sources,
                chain,
                load_fault,
            });
        }
        let peers = crate::peers::Port::new(plan.inputs.len(), plan.outputs.len(), stop);
        let control = Arc::new(Self {
            peers: peers.clone(),
            layout: Mutex::new(layout),
            changing: Mutex::new(()),
            send,
            mixes: plan.outputs.len(),
            health: health.clone(),
            stop: stop.clone(),
        });
        Ok((
            control,
            Inputs {
                peers,
                channels,
                ports,
                receive,
            },
        ))
    }

    pub(super) fn update(
        &self,
        pending: &Mutex<super::Mailbox>,
        mut levels: Levels,
    ) -> Result<(), String> {
        let layout = self.layout.lock().unwrap();
        levels.validate(layout.channels.len(), self.mixes)?;
        levels.channels.reserve(32 - levels.channels.len());
        if self.stop.load(Ordering::Acquire) {
            return Err("Mixer stopped".into());
        }
        let replaced = pending.lock().unwrap().post(levels);
        drop(replaced);
        Ok(())
    }
    pub(super) fn sync_apps(&self, routes: Vec<Vec<String>>) -> Result<(), String> {
        let mut layout = self.layout.lock().unwrap();
        if routes.len() != layout.channels.len() {
            return Err("The channel layout changed.".into());
        }
        layout.automatic.sync(routes)
    }
    pub(super) fn warnings(&self, state: &mut Status) {
        let layout = self.layout.lock().unwrap();
        state.app_faults = layout.automatic.errors();
        for (i, channel) in layout.channels.iter().enumerate() {
            for e in channel
                .sources
                .values()
                .filter(|e| e.failed.load(Ordering::Acquire))
            {
                state
                    .device_faults
                    .push(format!("Channel {} · {}", i + 1, e.warning));
            }
        }
    }

    /// Open an active insert on its existing isolated worker. The returned
    /// handle waits for the editor to close without holding either mixer lock.
    pub fn edit_plugin(&self, index: usize, slot: usize) -> Result<crate::plugins::Editor, String> {
        self.edit_plugin_with_scale(index, slot, true)
    }

    pub fn edit_plugin_with_scale(
        &self,
        index: usize,
        slot: usize,
        auto_scale: bool,
    ) -> Result<crate::plugins::Editor, String> {
        let _guard = exclusive(&self.changing).ok_or("Another channel change is in progress.")?;
        if self.stop.load(Ordering::Acquire) {
            return Err("Mixer stopped".into());
        }
        let layout = self.layout.lock().unwrap();
        let channel = layout.channels.get(index).ok_or("Unknown channel.")?;
        channel
            .editors
            .get(slot)
            .ok_or("This effect is not active. Check the channel's plugin status.")?
            .open(auto_scale)
    }

    pub fn edit(&self, request: ChannelEdit) -> Result<(), String> {
        self.change(request, false)
    }

    /// Open sources that failed, came back or joined the plan, and close
    /// those that left it. The others and all effects keep running. A source
    /// that still can't be opened only counts as failed.
    pub fn recover(&self, inputs: &[Input]) -> Result<(), String> {
        for (index, input) in inputs.iter().enumerate() {
            let settled = {
                let layout = self.layout.lock().unwrap();
                let spec = layout.channels.get(index).ok_or("Unknown channel.")?;
                let works = |id| {
                    let endpoint: Option<&Endpoint> = spec.sources.get(id);
                    endpoint.is_some_and(|e| !e.failed.load(Ordering::Acquire))
                };
                spec.sources.len() == input.sources.len() && input.sources.iter().all(works)
            };
            if !settled {
                let sources = input.sources.clone();
                self.change(ChannelEdit::Sources { index, sources }, true)?;
            }
        }
        Ok(())
    }

    fn change(&self, request: ChannelEdit, lenient: bool) -> Result<(), String> {
        let _guard = exclusive(&self.changing).ok_or("Another channel change is in progress.")?;
        if self.stop.load(Ordering::Acquire) {
            return Err("Mixer stopped".into());
        }
        let mut specs = self.layout.lock().unwrap().channels.clone();
        let mut removed = None;
        let edit = match request {
            ChannelEdit::Add { strip } => {
                if specs.len() >= 32 {
                    return Err("Choose at most 32 channels.".into());
                }
                Levels {
                    channels: vec![strip.clone()],
                    masters: vec![strip.level; self.mixes],
                }
                .validate(1, self.mixes)?;
                specs.push(Spec::default());
                Edit::Add(strip)
            }
            ChannelEdit::Remove { index } => {
                if index >= specs.len() || specs.len() == 1 {
                    return Err("Keep at least one channel in the mixer.".into());
                }
                specs.remove(index);
                removed = Some(index);
                Edit::Remove(index)
            }
            ChannelEdit::Sources { index, sources } => {
                let mut used: HashSet<_> = specs
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != index)
                    .flat_map(|(_, s)| s.sources.keys().cloned())
                    .collect();
                for id in &sources {
                    if id.is_empty() || !used.insert(id.clone()) {
                        return Err("Each audio source can belong to only one channel.".into());
                    }
                }
                if used.len() > 48 {
                    return Err("Choose at most 48 audio sources.".into());
                }
                let spec = specs.get_mut(index).ok_or("Unknown channel.")?;
                let mut previous = std::mem::take(&mut spec.sources);
                let mut keep = HashSet::new();
                let mut next = Vec::with_capacity(sources.len());
                let devices = Devices::default();
                for id in sources {
                    if self.stop.load(Ordering::Acquire) {
                        return Err("Mixer stopped".into());
                    }
                    let endpoint = match previous.remove(&id) {
                        Some(existing) if !existing.failed.load(Ordering::Acquire) => {
                            keep.insert(id.clone());
                            existing
                        }
                        _ => match Source::open(&id, &devices, &self.health) {
                            Ok((source, endpoint)) => {
                                next.push((id.clone(), source));
                                endpoint
                            }
                            Err(e) if lenient => Endpoint::unavailable(&e),
                            Err(e) => return Err(e),
                        },
                    };
                    spec.sources.insert(id, endpoint);
                }
                Edit::Sources { index, keep, next }
            }
            ChannelEdit::Effects {
                index,
                plugin,
                inserts,
            } => {
                specs.get_mut(index).ok_or("Unknown channel.")?.effects =
                    inserts.len() + usize::from(plugin.is_some());
                if specs.iter().map(|s| s.effects).sum::<usize>() > 32 {
                    return Err("Choose at most 32 plugin instances.".into());
                }
                let next = load_chain(&inserts, plugin.as_deref(), &self.stop)?;
                specs[index].editors = next.as_ref().map(Chain::editor_ports).unwrap_or_default();
                Edit::Effects { index, next }
            }
        };
        if self.stop.load(Ordering::Acquire) {
            return Err("Mixer stopped".into());
        }
        // Serialize only the handoff with level updates and auto-detection.
        // Opening devices and plugins above can take seconds.
        let manual = specs
            .iter()
            .flat_map(|s| s.sources.keys().cloned())
            .collect();
        let mut layout = self.layout.lock().unwrap();
        let auto = layout.automatic.prepare_edit(&manual, removed);
        let (confirmed, confirmation) = mpsc::sync_channel(1);
        self.send
            .try_send(Change {
                edit,
                auto,
                confirmed,
            })
            .map_err(|_| "Mixer stopped")?;
        let retired = confirmation
            .recv()
            .map_err(|_| "Mixer stopped before applying the edit.")?;
        layout.automatic.finish_edit(manual);
        layout.channels = specs;
        drop(layout);
        drop(retired);
        Ok(())
    }
}

impl Inputs {
    pub(super) fn begin(
        &mut self,
        mixer: &mut Mixer,
        levels: &mut Levels,
        blocks: &mut Vec<Block>,
    ) -> bool {
        let Ok(change) = self.receive.try_recv() else {
            return false;
        };
        let mut retired = Lane::default();
        match change.edit {
            Edit::Add(strip) => {
                self.channels.push(Lane::default());
                levels.channels.push(strip);
                blocks.push(SILENCE);
                mixer.append_channel();
            }
            Edit::Remove(index) => {
                retired = self.channels.remove(index);
                levels.remove_channel(index);
                blocks.pop();
                mixer.remove_channel(index);
            }
            Edit::Sources {
                index,
                keep,
                mut next,
            } => {
                let sources = &mut self.channels[index].sources;
                for i in (0..sources.len()).rev() {
                    if keep.contains(&sources[i].0) {
                        next.push(sources.swap_remove(i));
                    }
                }
                retired.sources = std::mem::replace(sources, next);
            }
            Edit::Effects { index, next } => {
                retired.load_fault = self.channels[index].load_fault.take();
                retired.chain = std::mem::replace(&mut self.channels[index].chain, next);
            }
        }
        change.auto.apply();
        self.peers.resize(blocks.len());
        let _ = change.confirmed.try_send(retired);
        true
    }

    pub(super) fn render(
        &mut self,
        blocks: &mut [Block],
        phase: &mut f32,
        voices: &mut Vec<Voice>,
    ) {
        blocks.fill(SILENCE);
        self.ports.render(blocks);
        self.peers.read(blocks);
        let mut has_board = false;
        for (lane, block) in self.channels.iter_mut().zip(blocks) {
            for (_, source) in &mut lane.sources {
                match source {
                    Source::Device { reader, .. } | Source::App { reader, .. } => {
                        reader.add_into(block);
                    }
                    Source::Tone => {
                        for dst in &mut *block {
                            let sample = phase.sin() * 0.04;
                            *phase = (*phase + 440. * std::f32::consts::TAU / RATE as f32)
                                % std::f32::consts::TAU;
                            dst[0] += sample;
                            dst[1] += sample;
                        }
                    }
                    Source::Board => {
                        has_board = true;
                        voices.retain_mut(|v| v.render(block));
                    }
                }
            }
            if let Some(chain) = &mut lane.chain {
                chain.process(block);
            }
        }
        // Without a channel to play in, sounds must not wait for one.
        if !has_board {
            voices.clear();
        }
    }
    pub(super) fn activity(&self, meters: &mut Vec<Vec<crate::plugins::Activity>>) {
        meters.resize_with(self.channels.len(), Vec::new);
        for (row, lane) in meters.iter_mut().zip(&self.channels) {
            row.clear();
            row.extend(lane.effects().iter().map(Effect::activity));
        }
    }
    pub(super) fn faults(&self, messages: &mut Vec<Option<String>>) {
        messages.resize(self.channels.len(), None);
        for (message, lane) in messages.iter_mut().zip(&self.channels) {
            if message.is_none() {
                *message = lane
                    .load_fault
                    .clone()
                    .or_else(|| lane.effects().iter().find_map(Effect::failure));
            }
        }
    }
}
