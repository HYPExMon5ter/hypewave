//! Third-party effects are opt-in. Only the helper loads their code. A plugin
//! gets the user's permissions, so process isolation is crash protection, not
//! a sandbox for untrusted software.
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    thread,
    time::Duration,
};
use vst3_host::{discovery, process_isolation::ProtocolChannel, AudioBuffers, Plugin, Vst3Host};

mod editor;
mod legacy;
pub(crate) use editor::EditorPort;
pub use editor::{Editor, EditorState};
pub use legacy::{parameter_editor_only, set_vst2_directory};

const WORKER: &str = "--hypewave-vst3";
const FRAMES: usize = 240;
const MAX_MISSES: u8 = 12;
const MAX_STATE: usize = 512 * 1024;
type Block = [[f32; 2]; FRAMES];
type Packet = (u64, Block);
type Failure = Arc<OnceLock<&'static str>>;

/// Enumerate names only. Loading or probing installed plugins at startup can
/// trigger license dialogs, crashes and unintended code execution.
pub fn discover() -> Vec<String> {
    let mut plugins = discover_vst3();
    legacy::discover(&mut plugins);
    plugins
}

fn discover_vst3() -> Vec<String> {
    candidates(&vst3_roots())
}

fn vst3_roots() -> Vec<PathBuf> {
    #[allow(unused_mut)]
    let mut roots = discovery::scan_standard_paths();
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(
            PathBuf::from(local)
                .join("Programs")
                .join("Common")
                .join("VST3"),
        );
    }
    roots
}

fn candidates(roots: &[PathBuf]) -> Vec<String> {
    let allowed: Vec<_> = roots.iter().filter_map(|r| r.canonicalize().ok()).collect();
    discovery::scan_directories(roots)
        .unwrap_or_default()
        .into_iter()
        .filter(|path| {
            path.is_absolute()
                && path.canonicalize().is_ok_and(|real| {
                    real.extension().is_some_and(|s| s == "vst3")
                        && allowed.iter().any(|root| real.starts_with(root))
                })
        })
        .filter_map(|p| p.into_os_string().into_string().ok())
        .collect()
}

/// Whether candidates(roots) lists `path`, decided from its own ancestors
/// instead of scanning every installed plugin.
fn listed(roots: &[PathBuf], path: &Path) -> bool {
    let vst3 = |p: &Path| p.extension().is_some_and(|s| s == "vst3");
    if !path.is_absolute() || !vst3(path) {
        return false;
    }
    let Ok(real) = path.canonicalize() else {
        return false;
    };
    let allowed = |root: &PathBuf| root.canonicalize().is_ok_and(|r| real.starts_with(r));
    // The folder that lists a plugin may link to a bundle kept in another one.
    vst3(&real)
        && roots.iter().any(allowed)
        && roots.iter().any(|root| {
            let Ok(below) = path.strip_prefix(root) else {
                return false;
            };
            // The scan descends through directories, never into bundles,
            // and spells each entry as its parent joined with its name.
            let mut current = root.clone();
            let mut parts = below.components().peekable();
            while let Some(part) = parts.next() {
                let std::path::Component::Normal(name) = part else {
                    return false;
                };
                current.push(name);
                if parts.peek().is_some() && (!current.is_dir() || vst3(&current)) {
                    return false;
                }
            }
            current.as_os_str() == path.as_os_str() && current != *root
        })
}

fn check_path(path: &str) -> Result<(), String> {
    let installed = if legacy::matches_format(path) {
        legacy::installed(path)
    } else {
        listed(&vst3_roots(), Path::new(path))
    };
    if !installed {
        return Err("Select an installed effect from Settings → Effects.".into());
    }
    Ok(())
}

/// Call before starting the desktop UI, so portable builds use one executable.
pub fn run_worker_if_requested() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(WORKER)) {
        return;
    }
    let Some(path) = args.next().and_then(|s| s.into_string().ok()) else {
        std::process::exit(2);
    };
    // On Unix, reserve the original stdout pipe before any plugin code runs.
    // On Windows, verify a frame marker to detect plugins printing to stdout.
    let mut channel = ProtocolChannel::claim();
    legacy::configure_worker();
    let parameters = args.next().unwrap_or_default();
    let mode = args.next().unwrap_or_default();
    let result = check_path(&path).and_then(|_| {
        worker(
            Path::new(&path),
            io::stdin(),
            &mut channel,
            mode == "--restore" || mode == "--inspect-restore",
            mode == "--inspect" || mode == "--inspect-restore",
            &parameters.to_string_lossy(),
        )
    });
    if let Err(err) = result {
        let _ = writeln!(channel, "ERR {err}");
        let _ = channel.flush();
        std::process::exit(1);
    }
    std::process::exit(0);
}

// Small fixed-size binary frames avoid text serialization or memory mapping.
// The helper owns the plugin on its main thread. An editor session temporarily
// moves the audio pipe to a second thread so the plugin can pump native events.
const WIRE: usize = 4 + FRAMES * 2 * size_of::<f32>();

fn encode(block: &Block, wire: &mut [u8; WIRE]) {
    wire[..4].copy_from_slice(b"HFX3");
    for (bytes, sample) in wire[4..]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(block.iter().flatten())
    {
        bytes.copy_from_slice(&sample.to_le_bytes());
    }
}

fn decode(wire: &[u8; WIRE], block: &mut Block) -> io::Result<()> {
    if &wire[..4] != b"HFX3" {
        return Err(io::ErrorKind::InvalidData.into());
    }
    for (bytes, sample) in wire[4..]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(block.iter_mut().flatten())
    {
        *sample = f32::from_le_bytes(*bytes);
        if !sample.is_finite() {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(())
}

fn worker(
    path: &Path,
    mut input: impl Read + Send,
    output: &mut (impl Write + Send),
    restore: bool,
    inspect: bool,
    parameters: &str,
) -> Result<(), String> {
    // The portable helper runs before the desktop framework. Native editor
    // dialogs and clipboard integrations expect a UI apartment of their own.
    #[cfg(windows)]
    let _apartment = editor::apartment()?;
    let mut preset = Vec::new();
    if restore {
        let mut size = [0u8; 4];
        input.read_exact(&mut size).map_err(|e| e.to_string())?;
        let size = u32::from_le_bytes(size) as usize;
        if !(1..=MAX_STATE).contains(&size) {
            return Err("Invalid plugin state size".into());
        }
        preset.resize(size, 0);
        input.read_exact(&mut preset).map_err(|e| e.to_string())?;
    }
    if path.to_str().is_some_and(legacy::matches_format) {
        return legacy::run(path, input, output, inspect, parameters, &mut preset);
    }
    let mut host = Vst3Host::builder()
        .sample_rate(48_000.0)
        .block_size(FRAMES)
        .build()
        .map_err(|e| e.to_string())?;
    let mut plugin = host.load_plugin(path).map_err(|e| e.to_string())?;
    if restore {
        plugin
            .load_state(&preset)
            .map_err(|e| format!("Cannot restore this plugin preset. {e}"))?;
    }
    // Some controllers (including Elgato Compressor) emit performEdit for a
    // factory default while loading. Before processing starts, drain those
    // notifications so they cannot undo the restored state or first override.
    plugin.service_host_requests().map_err(|e| e.to_string())?;
    plugin.get_parameter_changes();
    plugin.take_parameter_edits();
    if inspect {
        // Ask the controller to format the saved overlay without writing it
        // to the preset. Clear/reset must still show the original value.
        let applied: Overrides = serde_json::from_str(parameters).map_err(|e| e.to_string())?;
        let mut label_budget = 256;
        let params = plugin.get_parameters().map_err(|e| e.to_string())?;
        let rows: Vec<_> = params
            .iter()
            .take(1024)
            .map(|p| {
                let current = (0.0..=1.0).contains(&p.value).then_some(p.value);
                let display = current.and_then(|v| plugin.format_parameter(p.id, v).ok());
                let mut row = serde_json::json!({
                    "id":p.id,"name":p.name,"unit":p.unit,"default":p.default,"steps":p.step_count,
                    "readOnly":p.is_read_only, "current":current, "display":display
                });
                if let Some(&v) = applied.get(&p.id) {
                    if let Ok(label) = plugin.format_parameter(p.id, v) {
                        row["appliedDisplay"] = label.into();
                    }
                }
                // Cache small enumerations once, in this disposable probe.
                // Dragging and keyboard changes never call the plugin.
                if (1..=16).contains(&p.step_count)
                    && p.step_count < label_budget
                    && !p.is_read_only
                {
                    label_budget -= p.step_count + 1;
                    row["choices"] = (0..=p.step_count)
                        .map(|i| {
                            plugin
                                .format_parameter(p.id, f64::from(i) / f64::from(p.step_count))
                                .ok()
                                .filter(|s| !s.is_empty() && s.len() <= 96)
                        })
                        .collect::<Vec<_>>()
                        .into();
                }
                row
            })
            .collect();
        let data = serde_json::to_vec(&rows).map_err(|e| e.to_string())?;
        if data.len() > 524288 {
            return Err("Too many plugin parameters".into());
        }
        output
            .write_all(&data)
            .and_then(|_| output.flush())
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let layout = plugin.audio_bus_layout().map_err(|e| e.to_string())?;
    if [&layout.inputs, &layout.outputs].iter().any(|buses| {
        buses.first().is_none_or(|bus| bus.channel_count != 2)
            || buses.iter().skip(1).any(|bus| bus.active)
    }) {
        return Err("Choose an effect with one stereo input and one stereo output.".into());
    }

    let mut buffers = AudioBuffers::new(2, 2, FRAMES, 48_000.0);
    plugin.start_processing().map_err(|e| e.to_string())?;
    let mut overrides: Overrides = serde_json::from_str(parameters).map_err(|e| e.to_string())?;
    if !overrides.is_empty() {
        let available = plugin.get_parameters().map_err(|e| e.to_string())?;
        for (&id, &value) in &overrides {
            if !available.iter().any(|p| p.id == id && !p.is_read_only) {
                return Err(format!("VST3 parameter {id} is unavailable or read-only."));
            }
            plugin.set_parameter(id, value).map_err(|e| e.to_string())?;
        }
    }
    let plugin = Arc::new(Mutex::new(plugin));
    let mut reply = None;
    let mut block = [[0.0; 2]; FRAMES];
    let mut wire = [0u8; WIRE];
    output
        .write_all(b"READY\n")
        .and_then(|_| output.flush())
        .map_err(|e| e.to_string())?;
    // An editor session pumps native UI on this thread. Keep audio priority
    // for block processing only.
    let mut realtime = Some(crate::realtime::Realtime::enter());
    while input.read_exact(&mut wire).is_ok() {
        let open = editor::take_request(&mut wire);
        decode(&wire, &mut block).map_err(|e| e.to_string())?;
        render(&mut plugin.lock().unwrap(), &mut buffers, &mut block)?;
        encode(&block, &mut wire);
        editor::respond(output, &mut wire, reply.take()).map_err(|e| e.to_string())?;
        if let Some(auto_scale) = open {
            drop(realtime.take());
            reply = Some(editor::session(
                auto_scale,
                &plugin,
                &mut overrides,
                &mut buffers,
                &mut input,
                output,
            )?);
            realtime = Some(crate::realtime::Realtime::enter());
        }
    }
    let stopped = plugin.lock().unwrap().stop_processing();
    stopped.map_err(|e| e.to_string())
}

fn render(
    plugin: &mut Plugin,
    buffers: &mut AudioBuffers,
    block: &mut Block,
) -> Result<(), String> {
    buffers.clear();
    for (i, frame) in block.iter().enumerate() {
        buffers.inputs[0][i] = frame[0];
        buffers.inputs[1][i] = frame[1];
    }
    plugin.process_audio(buffers).map_err(|e| e.to_string())?;
    for (i, frame) in block.iter_mut().enumerate() {
        *frame = [buffers.outputs[0][i], buffers.outputs[1][i]];
    }
    Ok(())
}

// Compare only matching input/output blocks. A successful reply may be
// transparent, and dry fallback on a late reply is not a plugin response.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Activity {
    Waiting,
    Unchanged,
    Changed,
    Bypassed,
}

#[derive(Default)]
struct SignalCheck {
    signal: u8,
    change: u8,
}
impl SignalCheck {
    fn observe(&mut self, dry: &Block, wet: &Block) {
        // Hold short changes for 750 ms at 5 ms per block. Keep only
        // counters. Skip a scan while a recent difference is still visible.
        if self.change > 0 {
            return;
        }
        for (&before, &after) in dry.as_flattened().iter().zip(wet.as_flattened()) {
            if (after - before).abs() > 1e-5 {
                self.change = 150;
                self.signal = 150;
                return;
            }
            if before.abs() > 1e-5 {
                self.signal = 150;
            }
        }
    }
    fn advance(&mut self) {
        self.signal = self.signal.saturating_sub(1);
        self.change = self.change.saturating_sub(1);
    }
    fn activity(&self) -> Activity {
        if self.change > 0 {
            Activity::Changed
        } else if self.signal > 0 {
            Activity::Unchanged
        } else {
            Activity::Waiting
        }
    }
}

// Never wait for a plugin on the mixing thread. Each effect has at most
// two pending blocks. Late packets are discarded by sequence number.
struct Pipeline {
    send: Producer<Packet>,
    recv: Consumer<Packet>,
    dry: Block,
    seq: u64,
    misses: u8,
    failure: Failure,
    signal: SignalCheck,
}

impl Pipeline {
    fn render(&mut self, block: &mut Block) {
        let mut out = self.dry;
        self.dry = *block;
        self.signal.advance();
        if self.failure.get().is_none() {
            let mut missed = self.seq != 0;
            while let Ok((seq, wet)) = self.recv.pop() {
                if seq.wrapping_add(1) == self.seq {
                    self.signal.observe(&out, &wet);
                    out = wet;
                    missed = false;
                }
            }
            let full = self.send.push((self.seq, *block)).is_err();
            self.misses = if missed || full { self.misses + 1 } else { 0 };
            if self.misses >= MAX_MISSES {
                let _ = self
                    .failure
                    .set("Effect stopped responding. Using dry audio.");
            }
            self.seq = self.seq.wrapping_add(1);
        }
        *block = out;
    }
}

pub type Overrides = std::collections::BTreeMap<u32, f64>;

fn send_preset(output: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    output.write_all(&(bytes.len() as u32).to_le_bytes())?;
    output.write_all(bytes)
}

/// Inspect only the selected effect, in its own disposable helper.
pub fn parameters(path: &str) -> Result<serde_json::Value, String> {
    preset_parameters(path, None)
}

/// Ask the controller for preset values and its own display strings. Keep
/// manual overrides separate so clearing one shows the original preset value.
pub fn preset_parameters(path: &str, state: Option<&str>) -> Result<serde_json::Value, String> {
    editor_parameters(path, state, &Overrides::new())
}

fn encode_overrides(parameters: &Overrides) -> Result<String, String> {
    if parameters.len() > 128 || parameters.values().any(|v| !(0.0..=1.0).contains(v)) {
        return Err("Choose at most 128 normalized effect parameters.".into());
    }
    serde_json::to_string(parameters).map_err(|e| e.to_string())
}

pub fn editor_parameters(
    path: &str,
    state: Option<&str>,
    applied: &Overrides,
) -> Result<serde_json::Value, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    check_path(path)?;
    let preset = state
        .map(|state| {
            if state.len() > 4 * MAX_STATE.div_ceil(3) {
                return Err("Invalid plugin state size");
            }
            STANDARD
                .decode(state)
                .ok()
                .filter(|v| (1..=MAX_STATE).contains(&v.len()))
                .ok_or("Invalid plugin preset")
        })
        .transpose()?;
    let mode = if preset.is_some() {
        "--inspect-restore"
    } else {
        "--inspect"
    };
    let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    legacy::configure_child(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut process = Reap(
        cmd.args([WORKER, path, &encode_overrides(applied)?, mode])
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?,
    );
    let mut stdin = process.0.stdin.take().unwrap();
    let stdout = process.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        if let Some(bytes) = preset {
            if send_preset(&mut stdin, &bytes).is_err() {
                let _ = tx.send(Err("Could not send the preset for inspection"));
                return;
            }
        }
        drop(stdin);
        let result = serde_json::from_reader::<_, serde_json::Value>(stdout.take(524289))
            .map_err(|_| "Could not inspect this plugin");
        let _ = tx.send(result);
    });
    let data = rx
        .recv_timeout(Duration::from_secs(6))
        .map_err(|_| "Plugin inspection timed out")??;
    if !data.is_array() {
        return Err("Unexpected plugin response".into());
    }
    Ok(data)
}
pub struct Effect {
    name: String,
    pipeline: Pipeline,
    editor: EditorPort,
    transport: thread::Thread,
    stop: Arc<AtomicBool>,
    process: Option<Reap>,
}

impl Effect {
    pub(crate) fn editor_port(&self) -> EditorPort {
        self.editor.clone()
    }

    /// Load on a control thread. Only accept paths selected from discover().
    pub fn open(path: &str) -> Result<Self, String> {
        Self::restore(path, None)
    }
    pub fn restore(path: &str, preset: Option<Vec<u8>>) -> Result<Self, String> {
        Self::configured(path, preset, &Overrides::default())
    }
    pub fn configured(
        path: &str,
        preset: Option<Vec<u8>>,
        parameters: &Overrides,
    ) -> Result<Self, String> {
        let encoded = encode_overrides(parameters)?;
        if preset
            .as_ref()
            .is_some_and(|b| !(1..=MAX_STATE).contains(&b.len()))
        {
            return Err("Invalid plugin state size".into());
        }
        check_path(path)?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut cmd = Command::new(exe);
        legacy::configure_child(&mut cmd);
        cmd.arg(WORKER).arg(path).arg(encoded);
        if preset.is_some() {
            cmd.arg("--restore");
        }
        let name = Path::new(path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        Self::launch(cmd, preset, &name).map_err(|e| format!("Cannot start {name}. {e}"))
    }

    fn launch(mut cmd: Command, preset: Option<Vec<u8>>, name: &str) -> io::Result<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut process = Reap(
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?,
        );
        let mut input = process.0.stdin.take().unwrap();
        let mut output = process.0.stdout.take().unwrap();
        let (send, mut requests) = RingBuffer::<Packet>::new(2);
        // Both queued requests and the one being processed can finish before
        // the mixer reads again. Keep room for all three.
        let (mut results, recv) = RingBuffer::<Packet>::new(3);
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let failure = Failure::default();
        let failed = Arc::clone(&failure);
        let (ready, loaded) = mpsc::sync_channel(1);
        let (editor, mut commands) = editor::pair();
        let transport = thread::Builder::new()
            .name("vst3-pipe".into())
            .spawn(move || {
                if let Some(bytes) = preset {
                    if send_preset(&mut input, &bytes).is_err() {
                        let _ = ready.send(Err(io::Error::other("Could not send effect settings")));
                        return;
                    }
                }
                let status = handshake(&mut output);
                let ok = status.is_ok();
                if ready.send(status).is_err() || !ok {
                    return;
                }
                let mut wire = [0u8; WIRE];
                let _realtime = crate::realtime::Realtime::enter();
                while !stopping.load(Ordering::Acquire) {
                    let Ok((seq, mut block)) = requests.pop() else {
                        thread::park();
                        continue;
                    };
                    encode(&block, &mut wire);
                    commands.request(&mut wire);
                    if input.write_all(&wire).is_err() || output.read_exact(&mut wire).is_err() {
                        let _ = failed.set("Plugin worker closed unexpectedly. Using dry audio.");
                        return;
                    }
                    if commands.receive(&mut wire, &mut output).is_err() || &wire[..4] != b"HFX3" {
                        let _ =
                            failed.set("Invalid response from the plugin worker. Using dry audio.");
                        return;
                    }
                    if decode(&wire, &mut block).is_err() {
                        let _ = failed.set("Effect returned invalid audio. Using dry audio.");
                        return;
                    }
                    let _ = results.push((seq, block));
                }
            })?;
        loaded
            .recv_timeout(Duration::from_secs(8))
            .map_err(io::Error::other)??;
        reaper().inspect_err(|_| {
            // If the OS cannot start a reaper, do not leak an idle pipe thread.
            stop.store(true, Ordering::Release);
            transport.thread().unpark();
        })?;
        Ok(Self {
            name: name.to_owned(),
            editor,
            pipeline: Pipeline {
                send,
                recv,
                dry: [[0.0; 2]; FRAMES],
                seq: 0,
                misses: 0,
                failure,
                signal: SignalCheck::default(),
            },
            transport: transport.thread().clone(),
            process: Some(process),
            stop,
        })
    }

    /// One 5 ms block of latency, including during automatic dry bypass.
    pub fn process(&mut self, block: &mut [[f32; 2]]) {
        if let Ok(block) = block.try_into() {
            self.pipeline.render(block);
        } else {
            let _ = self
                .pipeline
                .failure
                .set("Unexpected block length. Using dry audio.");
        }
        if self.pipeline.failure.get().is_some() {
            self.close();
        } else {
            self.transport.unpark();
        }
    }

    pub fn activity(&self) -> Activity {
        if self.pipeline.failure.get().is_some() {
            Activity::Bypassed
        } else {
            self.pipeline.signal.activity()
        }
    }
    pub fn failure(&self) -> Option<String> {
        self.pipeline
            .failure
            .get()
            .map(|message| format!("{} · {}", self.name, message))
    }

    fn close(&mut self) {
        if let Some(process) = self.process.take() {
            self.stop.store(true, Ordering::Release);
            self.transport.unpark();
            // Killing a hung child and reaping its OS handle must not block
            // audio. The reaper is running for as long as any effect exists.
            if let Some(reaper) = REAPER.get() {
                CLOSING.fetch_add(1, Ordering::AcqRel);
                if reaper.send(process).is_err() {
                    CLOSING.fetch_sub(1, Ordering::AcqRel);
                }
            }
        }
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        self.close();
    }
}

static REAPER: OnceLock<mpsc::Sender<Reap>> = OnceLock::new();
/// Helpers handed to the reaper that haven't ended yet.
static CLOSING: AtomicUsize = AtomicUsize::new(0);

/// Wait for closed helpers to end before the app exits. Otherwise a plugin
/// that hangs while closing outlives the reaper and keeps running.
pub fn finish(patience: Duration) {
    let deadline = std::time::Instant::now() + patience;
    while CLOSING.load(Ordering::Acquire) > 0 && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
}

/// One thread reaps every closed helper, instead of one idle thread each.
fn reaper() -> io::Result<&'static mpsc::Sender<Reap>> {
    if let Some(reaper) = REAPER.get() {
        return Ok(reaper);
    }
    let (send, receive) = mpsc::channel();
    thread::Builder::new()
        .name("vst3-reaper".into())
        .spawn(move || reap(receive))?;
    // A concurrent first launch may win. The losing thread then sees its
    // channel close and exits.
    Ok(REAPER.get_or_init(|| send))
}

// On normal shutdown give each helper 200 ms to see EOF and stop the VST.
fn reap(receive: mpsc::Receiver<Reap>) {
    use mpsc::RecvTimeoutError::Disconnected;
    let poll = Duration::from_millis(10);
    let mut pending: Vec<(Reap, std::time::Instant)> = Vec::new();
    loop {
        let next = if pending.is_empty() {
            receive.recv().map_err(|_| Disconnected)
        } else {
            receive.recv_timeout(poll)
        };
        match next {
            Ok(process) => pending.push((process, std::time::Instant::now() + poll * 20)),
            Err(Disconnected) if pending.is_empty() => return,
            Err(Disconnected) => thread::sleep(poll),
            Err(_) => {}
        }
        let now = std::time::Instant::now();
        let before = pending.len();
        pending.retain_mut(|(process, deadline)| match process.0.try_wait() {
            Ok(None) => now < *deadline,
            Ok(Some(status)) => {
                if !status.success() {
                    let _ = writeln!(io::stderr(), "HYPEWave plugin worker ended with {status}.");
                }
                false
            }
            Err(_) => false,
        });
        CLOSING.fetch_sub(before - pending.len(), Ordering::AcqRel);
    }
}

struct Reap(Child);
impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn handshake(input: &mut impl Read) -> io::Result<()> {
    use std::io::BufRead;
    let mut message = String::new();
    io::BufReader::new(input.take(512)).read_line(&mut message)?;
    match message.as_str() {
        "READY\n" => Ok(()),
        message => Err(io::Error::other(
            message
                .strip_prefix("ERR ")
                .unwrap_or("Plugin failed to initialize.")
                .trim()
                .to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipeline() -> (Pipeline, Consumer<Packet>, Producer<Packet>) {
        let (send, input) = RingBuffer::new(2);
        let (output, recv) = RingBuffer::new(2);
        (
            Pipeline {
                send,
                recv,
                dry: [[0.0; 2]; FRAMES],
                seq: 0,
                misses: 0,
                failure: Failure::default(),
                signal: SignalCheck::default(),
            },
            input,
            output,
        )
    }

    #[test]
    fn signal_check_distinguishes_matching_samples_from_silence_and_late_replies() {
        let (mut fx, mut sent, mut replies) = pipeline();
        let mut tone = [[0.25; 2]; FRAMES];
        fx.render(&mut tone);
        assert_eq!(fx.signal.activity(), Activity::Waiting);
        let first = sent.pop().unwrap();
        replies.push(first).unwrap();
        fx.render(&mut [[0.125; 2]; FRAMES]);
        assert_eq!(fx.signal.activity(), Activity::Unchanged);
        let (second, _) = sent.pop().unwrap();
        replies.push((second, [[0.05; 2]; FRAMES])).unwrap();
        fx.render(&mut [[0.; 2]; FRAMES]);
        assert_eq!(fx.signal.activity(), Activity::Changed);
        for _ in 0..152 {
            replies.push(sent.pop().unwrap()).unwrap();
            fx.render(&mut [[0.; 2]; FRAMES]);
        }
        assert_eq!(fx.signal.activity(), Activity::Waiting);
        replies.push((second, [[0.9; 2]; FRAMES])).unwrap();
        fx.render(&mut [[0.; 2]; FRAMES]);
        assert_eq!(fx.signal.activity(), Activity::Waiting);
    }
    #[test]
    fn late_effects_never_replace_a_different_block() {
        let (mut fx, mut requests, mut replies) = pipeline();
        let mut block = [[0.1; 2]; FRAMES];
        fx.render(&mut block);
        assert_eq!(block[0], [0.0; 2]);
        let (seq, _) = requests.pop().unwrap();
        block.fill([0.2; 2]);
        fx.render(&mut block);
        assert_eq!(block[0], [0.1; 2]);
        replies.push((seq, [[0.9; 2]; FRAMES])).unwrap();
        let (seq, _) = requests.pop().unwrap();
        replies.push((seq, [[0.4; 2]; FRAMES])).unwrap();
        block.fill([0.3; 2]);
        fx.render(&mut block);
        assert_eq!(block[0], [0.4; 2]);
        assert!(fx.failure.get().is_none());
    }

    #[test]
    fn wedged_helper_keeps_dry_audio_without_blocking() {
        let (mut fx, _requests, _replies) = pipeline();
        for n in 1..=MAX_MISSES + 4 {
            let mut block = [[n as f32; 2]; FRAMES];
            fx.render(&mut block);
            assert_eq!(block[0], [(n - 1) as f32; 2]);
        }
        assert!(fx.failure.get().is_some());
    }

    #[test]
    fn protocol_preserves_stereo_and_rejects_invalid_audio() {
        let mut wire = [0u8; WIRE];
        let mut block = [[0.0; 2]; FRAMES];
        assert!(decode(&wire, &mut block).is_err());
        let expected = [[0.12, -0.67]; FRAMES];
        encode(&expected, &mut wire);
        decode(&wire, &mut block).unwrap();
        assert_eq!(block, expected);
        wire[4..8].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(decode(&wire, &mut block).is_err());
    }

    #[test]
    fn direct_path_check_accepts_exactly_the_scanned_plugins() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let dir = |p: PathBuf| {
            std::fs::create_dir_all(&p).unwrap();
            p
        };
        let vendor = dir(root.path().join("Vendor"));
        let bundle = dir(vendor.join("Gain.vst3"));
        let nested = dir(bundle.join("Contents").join("Inner.vst3"));
        std::fs::write(vendor.join("Single.vst3"), b"no code").unwrap();
        std::fs::write(vendor.join("Notes.txt"), b"no code").unwrap();
        let foreign = dir(outside.path().join("Foreign.vst3"));
        let roots = vec![root.path().to_path_buf()];
        let scanned = candidates(&roots);
        assert_eq!(scanned.len(), 2);
        for path in &scanned {
            assert!(listed(&roots, Path::new(path)), "{path}");
        }
        let dotted = format!(
            "{}{}.{1}Gain.vst3",
            vendor.display(),
            std::path::MAIN_SEPARATOR
        );
        for path in [
            nested,
            foreign,
            vendor.join("Notes.txt"),
            vendor.join("Missing.vst3"),
            PathBuf::from(dotted),
            root.path().to_path_buf(),
            PathBuf::from("Gain.vst3"),
        ] {
            assert!(!listed(&roots, &path), "{path:?}");
            assert!(!scanned.iter().any(|p| Some(p.as_str()) == path.to_str()));
        }
    }

    #[cfg(unix)]
    #[test]
    fn direct_path_check_accepts_a_link_into_another_plugin_folder() {
        let home = tempfile::tempdir().unwrap();
        let (linked, kept) = (home.path().join("linked"), home.path().join("kept"));
        std::fs::create_dir_all(&linked).unwrap();
        std::fs::create_dir_all(kept.join("Gain.vst3")).unwrap();
        let link = linked.join("Gain.vst3");
        std::os::unix::fs::symlink(kept.join("Gain.vst3"), &link).unwrap();
        assert!(listed(&[linked.clone(), kept], &link));
        assert!(!listed(&[linked], &link));
    }

    #[test]
    fn malformed_startup_messages_do_not_confirm_a_load() {
        assert!(handshake(&mut b"READY\n".as_slice()).is_ok());
        for wrong in [
            "",
            "ready",
            "READY",
            "garbage\nREADY\n",
            "ERR Wrong channels\n",
        ] {
            assert!(handshake(&mut wrong.as_bytes()).is_err());
        }
    }
}
