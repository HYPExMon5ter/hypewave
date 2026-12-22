//! Third-party effects are opt-in. Only the helper loads their code. A plugin
//! gets the user's permissions, so process isolation is crash protection, not
//! a sandbox for untrusted software.
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use vst3_host::{discovery, process_isolation::ProtocolChannel, AudioBuffers, Plugin, Vst3Host};

mod editor;
mod legacy;
pub(crate) use editor::EditorPort;
pub use editor::{Editor, EditorState};
pub use legacy::{parameter_editor_only, set_vst2_directory};

const WORKER: &str = "--hypewave-vst3";
const FRAMES: usize = 240;
const BLOCK_US: u64 = 5_000;
/// Blocks replaced in a row before an effect counts as hung. A busy computer
/// can hold one up for a moment, so allow it a second.
const MAX_MISSES: u8 = 200;
/// Ten minutes of blocks. Lateness that repeats within this time gets a
/// longer delay, and a delay nobody needed for this long is taken back.
const SETTLED: u64 = 10 * 60 * 200;
const MAX_STATE: usize = 512 * 1024;
type Block = [[f32; 2]; FRAMES];
const SILENCE: Block = [[0.; 2]; FRAMES];
type Packet = (u64, Block);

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
    // An editor session pumps native UI on this thread. Keep audio priority
    // for block processing only. Get it before audio depends on this effect,
    // because a busy CPU can keep a normal thread waiting for a second.
    let mut realtime = Some(crate::realtime::Realtime::enter());
    output
        .write_all(b"READY\n")
        .and_then(|_| output.flush())
        .map_err(|e| e.to_string())?;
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
#[repr(u8)]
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

/// Blocks on their way through a chain, as the mixer sees them. It never
/// waits. A result that isn't back in time is replaced by the same block
/// without effects, and discarded by sequence number when it does arrive.
struct Pipeline {
    send: Producer<Packet>,
    recv: Consumer<Packet>,
    /// Recent input by sequence number, one slot per block of delay allowed.
    dry: Vec<Block>,
    seq: u64,
    /// Blocks between audio entering the chain and leaving it.
    delay: u64,
    /// Blocks replaced in a row.
    misses: u8,
    /// When a result last came back too late.
    late: Option<u64>,
    /// Blocks in a row that were back with time to spare for a shorter delay.
    spare: u64,
}

impl Pipeline {
    fn new(send: Producer<Packet>, recv: Consumer<Packet>, max_delay: usize) -> Self {
        Self {
            send,
            recv,
            dry: vec![SILENCE; max_delay],
            seq: 0,
            delay: 1,
            misses: 0,
            late: None,
            spare: 0,
        }
    }

    /// Returns the sequence number of a block that had to be replaced.
    fn render(&mut self, block: &mut Block) -> Option<u64> {
        let due = self.seq.checked_sub(self.delay);
        let slots = self.dry.len() as u64;
        let mut out = due.map_or(SILENCE, |due| self.dry[(due % slots) as usize]);
        self.dry[(self.seq % slots) as usize] = *block;
        // A full queue means the chain is stuck, and this block is lost too.
        let _ = self.send.push((self.seq, *block));
        *block = SILENCE;
        self.seq += 1;
        let due = due?;

        let (mut missed, mut late) = (true, false);
        while let Ok((seq, wet)) = self.recv.peek() {
            if *seq > due {
                break;
            }
            if *seq == due {
                out = *wet;
                missed = false;
            } else {
                late = true;
            }
            let _ = self.recv.pop();
        }
        if late {
            self.lengthen();
        }
        self.misses = if missed {
            self.misses.saturating_add(1)
        } else {
            0
        };
        let early = !missed && !self.recv.is_empty();
        self.spare = if early { self.spare + 1 } else { 0 };
        if self.delay > 1 && self.spare > SETTLED {
            self.shorten(&mut out);
        }
        *block = out;
        missed.then_some(due)
    }

    /// One late result can be a passing hiccup. When it happens again soon,
    /// give the chain another block of time.
    fn lengthen(&mut self) {
        if self.delay as usize == self.dry.len() {
            return;
        }
        if self.late.is_some_and(|last| self.seq - last < SETTLED) {
            self.late = None;
            self.delay += 1;
            self.misses = 0;
        } else {
            self.late = Some(self.seq);
        }
    }

    /// Skip ahead by one block, faded and in a quiet moment, so that nobody
    /// hears it.
    fn shorten(&mut self, out: &mut Block) {
        if out.as_flattened().iter().any(|s| s.abs() > 0.01) {
            return;
        }
        if let Ok((_, next)) = self.recv.pop() {
            for (i, (from, to)) in out.iter_mut().zip(next).enumerate() {
                let mix = (i + 1) as f32 / FRAMES as f32;
                *from = std::array::from_fn(|c| from[c] + (to[c] - from[c]) * mix);
            }
            self.delay -= 1;
            self.spare = 0;
        }
    }
}

/// What an effect's thread shares with the mixer.
#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    failure: OnceLock<&'static str>,
    activity: AtomicU8,
    /// One past the last block handed on.
    passed: AtomicU64,
}

/// An effect's place in its chain.
struct Link {
    requests: Consumer<Packet>,
    results: Producer<Packet>,
    next: Option<thread::Thread>,
}

/// Run one effect's blocks and hand them straight to the next effect. Once
/// the effect fails, keep passing audio through for the rest of the chain.
fn relay(
    mut link: Link,
    shared: &Shared,
    exchange: impl FnMut(&Block) -> Result<Block, &'static str>,
) {
    let mut exchange = Some(exchange);
    let mut signal = SignalCheck::default();
    while !shared.stop.load(Ordering::Acquire) {
        let Ok((seq, mut block)) = link.requests.pop() else {
            thread::park();
            continue;
        };
        match exchange.as_mut().map(|exchange| exchange(&block)) {
            Some(Ok(wet)) => {
                signal.advance();
                signal.observe(&block, &wet);
                shared
                    .activity
                    .store(signal.activity() as u8, Ordering::Relaxed);
                block = wet;
            }
            Some(Err(reason)) => {
                let _ = shared.failure.set(reason);
                // Close the helper's pipes and any open editor session.
                exchange = None;
            }
            None => {}
        }
        let _ = link.results.push((seq, block));
        shared.passed.store(seq + 1, Ordering::Release);
        if let Some(next) = &link.next {
            next.unpark();
        }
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

/// One loaded effect in its own helper process. Join effects into a `Chain`
/// to run audio through them.
pub struct Effect {
    name: String,
    editor: EditorPort,
    shared: Arc<Shared>,
    link: mpsc::Sender<Link>,
    transport: thread::Thread,
    process: Option<Reap>,
}

impl Effect {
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
        let shared = Arc::new(Shared::default());
        let (link, linked) = mpsc::channel();
        let (ready, loaded) = mpsc::sync_channel(1);
        let (editor, mut commands) = editor::pair();
        let worker = Arc::clone(&shared);
        let transport = thread::Builder::new()
            .name("vst3-pipe".into())
            .spawn(move || {
                // Like the helper, get this before the effect counts as ready.
                let _realtime = crate::realtime::Realtime::enter();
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
                // An effect dropped before it joins a chain ends here.
                let Ok(link) = linked.recv() else {
                    return;
                };
                let mut wire = [0u8; WIRE];
                relay(link, &worker, move |dry| {
                    encode(dry, &mut wire);
                    commands.request(&mut wire);
                    if input.write_all(&wire).is_err() || output.read_exact(&mut wire).is_err() {
                        return Err("Plugin worker closed unexpectedly. Using dry audio.");
                    }
                    if commands.receive(&mut wire, &mut output).is_err() || &wire[..4] != b"HFX3" {
                        return Err("Invalid response from the plugin worker. Using dry audio.");
                    }
                    let mut wet = SILENCE;
                    decode(&wire, &mut wet)
                        .map_err(|_| "Effect returned invalid audio. Using dry audio.")?;
                    Ok(wet)
                });
            })?;
        loaded
            .recv_timeout(Duration::from_secs(8))
            .map_err(io::Error::other)??;
        // Without a reaper, returning drops the link and ends the thread.
        reaper()?;
        Ok(Self {
            name: name.to_owned(),
            editor,
            shared,
            link,
            transport: transport.thread().clone(),
            process: Some(process),
        })
    }

    pub fn activity(&self) -> Activity {
        if self.shared.failure.get().is_some() {
            return Activity::Bypassed;
        }
        let activity = self.shared.activity.load(Ordering::Relaxed);
        [Activity::Unchanged, Activity::Changed]
            .into_iter()
            .find(|a| *a as u8 == activity)
            .unwrap_or(Activity::Waiting)
    }

    pub fn failure(&self) -> Option<String> {
        self.shared
            .failure
            .get()
            .map(|message| format!("{} · {}", self.name, message))
    }

    /// Killing a hung child and reaping its OS handle must not block audio.
    /// The reaper is running for as long as any effect exists.
    fn end_helper(&mut self) {
        if let (Some(process), Some(reaper)) = (self.process.take(), REAPER.get()) {
            CLOSING.fetch_add(1, Ordering::AcqRel);
            if reaper.send(process).is_err() {
                CLOSING.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.transport.unpark();
        self.end_helper();
    }
}

/// A channel's effects in order. Each one runs in its own process, and hands
/// its audio straight to the next. So a whole chain adds a single 5 ms block
/// of latency, and more only while its effects can't keep up with that.
pub struct Chain {
    effects: Vec<Effect>,
    pipeline: Pipeline,
}

impl Chain {
    /// Returns nothing without effects, because audio then needs no detour.
    /// Blocks until the effects are ready to keep up with the mixer.
    pub fn new(effects: Vec<Effect>) -> Option<Self> {
        if effects.is_empty() {
            return None;
        }
        // At worst every effect uses a full block of time. Allow a single
        // effect a second one, so that it can ride out slow moments too.
        let max_delay = effects.len().max(2);
        let room = max_delay + 2;
        let (send, mut requests) = RingBuffer::new(room);
        for (i, effect) in effects.iter().enumerate() {
            let (results, following) = RingBuffer::new(room);
            let _ = effect.link.send(Link {
                requests: std::mem::replace(&mut requests, following),
                results,
                next: effects.get(i + 1).map(|e| e.transport.clone()),
            });
        }
        let mut chain = Self {
            effects,
            pipeline: Pipeline::new(send, requests, max_delay),
        };
        chain.warm_up();
        Some(chain)
    }

    /// The first blocks through a plugin can take far longer than the rest.
    /// Get them over with before audio depends on the chain, and learn how
    /// much time it needs. The mixer deals with an effect that hangs here.
    fn warm_up(&mut self) {
        // Stand in for the mixer, so that a busy CPU doesn't distort the times.
        let _realtime = crate::realtime::Realtime::enter();
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut fastest = Duration::MAX;
        for _ in 0..10 {
            let sent = Instant::now();
            self.process(&mut SILENCE.clone());
            while self.pipeline.recv.is_empty() {
                if Instant::now() > deadline {
                    return;
                }
                thread::sleep(Duration::from_micros(200));
            }
            fastest = fastest.min(sent.elapsed());
        }
        let blocks = fastest.as_micros() as u64 / BLOCK_US;
        self.pipeline.delay = (blocks + 1).min(self.pipeline.dry.len() as u64);
    }

    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }

    pub(crate) fn editor_ports(&self) -> Vec<EditorPort> {
        self.effects.iter().map(|e| e.editor.clone()).collect()
    }

    pub fn process(&mut self, block: &mut Block) {
        let missed = self.pipeline.render(block);
        self.effects[0].transport.unpark();
        // Whichever effect still has the missing block holds up the rest. If
        // that one already failed, its helper is just being ended. The others
        // then need time to catch up before they can be at fault.
        if let Some(effect) = missed.and_then(|missed| {
            let holds = |e: &&Effect| e.shared.passed.load(Ordering::Acquire) <= missed;
            self.effects.iter().find(holds)
        }) {
            let failure = &effect.shared.failure;
            if failure.get().is_some() || self.pipeline.misses >= MAX_MISSES {
                let _ = failure.set("Effect stopped responding. Using dry audio.");
                self.pipeline.misses = 0;
            }
        }
        for effect in &mut self.effects {
            if effect.shared.failure.get().is_some() {
                effect.end_helper();
            }
        }
    }
}

static REAPER: OnceLock<mpsc::Sender<Reap>> = OnceLock::new();
/// Helpers handed to the reaper that haven't ended yet.
static CLOSING: AtomicUsize = AtomicUsize::new(0);

/// Wait for closed helpers to end before the app exits. Otherwise a plugin
/// that hangs while closing outlives the reaper and keeps running.
pub fn finish(patience: Duration) {
    let deadline = Instant::now() + patience;
    while CLOSING.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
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
    let mut pending: Vec<(Reap, Instant)> = Vec::new();
    loop {
        let next = if pending.is_empty() {
            receive.recv().map_err(|_| Disconnected)
        } else {
            receive.recv_timeout(poll)
        };
        match next {
            Ok(process) => pending.push((process, Instant::now() + poll * 20)),
            Err(Disconnected) if pending.is_empty() => return,
            Err(Disconnected) => thread::sleep(poll),
            Err(_) => {}
        }
        let now = Instant::now();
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

    fn pipeline(max_delay: usize) -> (Pipeline, Consumer<Packet>, Producer<Packet>) {
        let (send, sent) = RingBuffer::new(max_delay + 2);
        let (replies, recv) = RingBuffer::new(max_delay + 2);
        (Pipeline::new(send, recv, max_delay), sent, replies)
    }

    fn render(fx: &mut Pipeline, value: f32) -> (f32, Option<u64>) {
        let mut block = [[value; 2]; FRAMES];
        let missed = fx.render(&mut block);
        (block[0][0], missed)
    }

    #[test]
    fn signal_check_distinguishes_matching_samples_from_silence() {
        let mut signal = SignalCheck::default();
        let tone = [[0.25; 2]; FRAMES];
        signal.observe(&SILENCE, &SILENCE);
        assert_eq!(signal.activity(), Activity::Waiting);
        signal.observe(&tone, &tone);
        assert_eq!(signal.activity(), Activity::Unchanged);
        signal.observe(&tone, &[[0.05; 2]; FRAMES]);
        assert_eq!(signal.activity(), Activity::Changed);
        for _ in 0..150 {
            signal.advance();
            signal.observe(&SILENCE, &SILENCE);
        }
        assert_eq!(signal.activity(), Activity::Waiting);
    }

    #[test]
    fn late_effects_never_replace_a_different_block() {
        let (mut fx, mut requests, mut replies) = pipeline(2);
        assert_eq!(render(&mut fx, 0.1), (0., None));
        let (first, _) = requests.pop().unwrap();
        assert_eq!(render(&mut fx, 0.2), (0.1, Some(0)));
        replies.push((first, [[0.9; 2]; FRAMES])).unwrap();
        let (second, _) = requests.pop().unwrap();
        replies.push((second, [[0.4; 2]; FRAMES])).unwrap();
        assert_eq!(render(&mut fx, 0.3), (0.4, None));
    }

    #[test]
    fn wedged_helper_keeps_dry_audio_without_blocking() {
        let (mut fx, _requests, _replies) = pipeline(4);
        assert_eq!(render(&mut fx, 0.), (0., None));
        for n in 1..=20 {
            let expected = (n - 1) as f32;
            assert_eq!(render(&mut fx, n as f32), (expected, Some(n - 1)));
        }
        assert_eq!((fx.misses, fx.delay), (20, 1));
    }

    #[test]
    fn repeated_lateness_adds_a_block_and_a_quiet_moment_takes_it_back() {
        let (mut fx, mut requests, mut replies) = pipeline(3);
        let reply = |requests: &mut Consumer<Packet>, replies: &mut Producer<Packet>| {
            let (seq, block) = requests.pop().unwrap();
            replies.push((seq, block.map(|f| f.map(|s| -s)))).unwrap();
        };
        // Every result needs a little more than one block of time.
        render(&mut fx, 0.);
        let mut missed = 0;
        for n in 1..40 {
            let (out, miss) = render(&mut fx, n as f32);
            missed += usize::from(miss.is_some());
            if n > 3 {
                assert_eq!((out, miss), (2. - n as f32, None));
            }
            reply(&mut requests, &mut replies);
        }
        assert_eq!((fx.delay, missed), (2, 3));

        // From here on, results are back within one block.
        reply(&mut requests, &mut replies);
        let mut next = |fx: &mut Pipeline, value| {
            let out = render(fx, value);
            reply(&mut requests, &mut replies);
            out
        };
        fx.spare = SETTLED;
        assert_eq!(next(&mut fx, 0.5), (-38., None));
        assert_eq!(next(&mut fx, 0.004), (-39., None));
        assert_eq!(next(&mut fx, 0.002), (-0.5, None));
        assert_eq!(fx.delay, 2, "loud audio must not skip");
        let mut faded = [[0.001; 2]; FRAMES];
        assert_eq!(fx.render(&mut faded), None);
        assert_eq!(fx.delay, 1);
        assert!(faded.is_sorted_by(|a, b| a[0] <= b[0]));
        assert_eq!(faded[FRAMES - 1], [-0.002; 2]);
        assert!(faded[0][0] < -0.0039);
        reply(&mut requests, &mut replies);
        assert_eq!(render(&mut fx, 0.), (-0.001, None));
        assert_eq!(fx.delay, 1);
    }

    /// An effect on a thread of its own, but without a helper process.
    fn fake(
        name: &str,
        exchange: impl FnMut(&Block) -> Result<Block, &'static str> + Send + 'static,
    ) -> Effect {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        let (link, linked) = mpsc::channel();
        let (ready, loaded) = mpsc::channel();
        let transport = thread::spawn(move || {
            let _realtime = crate::realtime::Realtime::enter();
            let _ = ready.send(());
            if let Ok(link) = linked.recv() {
                relay(link, &worker, exchange);
            }
        });
        loaded.recv().unwrap();
        Effect {
            name: name.into(),
            editor: editor::pair().0,
            shared,
            link,
            transport: transport.thread().clone(),
            process: None,
        }
    }

    fn half(block: &Block) -> Result<Block, &'static str> {
        Ok(block.map(|frame| frame.map(|s| s * 0.5)))
    }

    /// Render a block and give the effects all the time they need for it.
    fn play(chain: &mut Chain, value: f32) -> f32 {
        let mut block = [[value; 2]; FRAMES];
        chain.process(&mut block);
        wait_for(chain.effects.last().unwrap(), chain.pipeline.seq);
        assert!(block.iter().all(|frame| *frame == block[0]));
        block[0][0]
    }

    fn wait_for(effect: &Effect, blocks: u64) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while effect.shared.passed.load(Ordering::Acquire) < blocks {
            assert!(Instant::now() < deadline, "{} is stuck", effect.name);
            thread::yield_now();
        }
    }

    #[test]
    fn a_whole_chain_delays_audio_by_one_block() {
        assert!(Chain::new(Vec::new()).is_none());
        let mut chain = Chain::new((0..6).map(|_| fake("Half", half)).collect()).unwrap();
        for n in 0..50 {
            let expected = (n as f32 - 1.).max(0.) / 64.;
            assert_eq!(play(&mut chain, n as f32), expected);
        }
        for effect in chain.effects() {
            assert_eq!(effect.activity(), Activity::Changed);
            assert_eq!(effect.failure(), None);
        }
    }

    #[test]
    fn a_failed_effect_leaves_the_rest_of_the_chain_working() {
        let fails = |block: &Block| {
            if block[0][0] == 8. {
                return Err("Broken.");
            }
            half(block)
        };
        let effects = vec![fake("A", half), fake("B", fails), fake("C", half)];
        let mut chain = Chain::new(effects).unwrap();
        for (value, expected) in [(8., 0.), (16., 1.), (24., 4.), (32., 6.), (0., 8.)] {
            assert_eq!(play(&mut chain, value), expected);
        }
        let failures: Vec<_> = chain.effects().iter().map(Effect::failure).collect();
        assert_eq!(failures, [None, Some("B · Broken.".into()), None]);
        assert_eq!(chain.effects()[1].activity(), Activity::Bypassed);
    }

    #[test]
    fn a_hung_effect_is_bypassed_without_blaming_the_others() {
        let (hang, hung) = mpsc::channel();
        let (end, ended) = mpsc::channel::<()>();
        let hangs = move |block: &Block| {
            if block[0][0] == 0.5 {
                let _ = hang.send(());
                let _ = ended.recv();
                return Err("Plugin worker closed unexpectedly.");
            }
            half(block)
        };
        let failures = |chain: &Chain| -> Vec<String> {
            let effects = chain.effects().iter();
            effects.filter_map(Effect::failure).collect()
        };
        let effects = vec![fake("A", half), fake("B", hangs), fake("C", half)];
        let mut chain = Chain::new(effects).unwrap();
        wait_for(&chain.effects[2], chain.pipeline.seq);
        // Its helper takes a while to end. Audio continues without effects.
        for n in 1..=MAX_MISSES as usize + 50 {
            let mut block = [[n as f32; 2]; FRAMES];
            chain.process(&mut block);
            assert_eq!(block[0][0], (n - 1) as f32);
            wait_for(&chain.effects[0], chain.pipeline.seq);
            if n == 1 {
                hung.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            assert_eq!(failures(&chain).len(), usize::from(n > MAX_MISSES as usize));
        }
        // It still passes on the block it held and those that queued up behind.
        // That is one more than fits in the next queue at once.
        let held = chain.effects[1].shared.passed.load(Ordering::Acquire);
        let queued = chain.pipeline.send.buffer().capacity() as u64;
        end.send(()).unwrap();
        wait_for(&chain.effects[1], held + queued + 1);
        wait_for(&chain.effects[2], held + queued);
        for _ in 0..20 {
            play(&mut chain, 1.);
        }
        assert_eq!(play(&mut chain, 1.), 0.25);
        let expected = ["B · Effect stopped responding. Using dry audio."];
        assert_eq!(failures(&chain), expected);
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
