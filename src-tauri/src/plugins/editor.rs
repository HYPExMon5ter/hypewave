//! A native editor belongs to its live plugin instance in the helper. Requests
//! ride on an existing block, so the mixer never waits for a window or reads
//! variable-size data. The only reply containing state is sent on close.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::time::Instant;
use vst3_host::PluginWindow;

const OPEN: &[u8; 4] = b"HGUI";
const OPEN_FIXED: &[u8; 4] = b"H100";
pub(super) const ALIVE: &[u8; 4] = b"HACK";
const END: &[u8; 4] = b"HEND";
const MAX_REPLY: usize = 4 * MAX_STATE.div_ceil(3) + 8192;
const CLOSED: &str =
    "The effect was removed or its worker stopped. Editor changes could not be saved.";

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct EditorState {
    /// Base64 VST3 component/controller snapshot. Keep the previous preset if
    /// the plugin can only report parameter gestures.
    pub state: Option<String>,
    pub parameters: Overrides,
}

type ResultBytes = Option<Vec<u8>>;
type Reply = mpsc::Sender<ResultBytes>;
pub struct Editor(mpsc::Receiver<ResultBytes>);

impl Editor {
    /// Wait away from the UI and audio threads. A plugin's own file dialog can
    /// hold its event loop for any length of time, so silence isn't a failure.
    /// A worker that dies or is removed drops the sender and ends the wait.
    pub fn wait(self) -> Result<EditorState, String> {
        let payload = loop {
            match self.0.recv() {
                Ok(Some(payload)) => break payload,
                Ok(None) => continue,
                Err(mpsc::RecvError) => return Err(CLOSED.into()),
            }
        };
        // Parse and validate off the real-time and transport threads.
        let state = serde_json::from_slice::<Result<EditorState, String>>(&payload)
            .map_err(|_| "Invalid VST3 editor response.")??;
        if state.parameters.len() > 128
            || state.parameters.values().any(|v| !(0.0..=1.0).contains(v))
            || state.state.as_ref().is_some_and(|s| {
                !STANDARD
                    .decode(s)
                    .is_ok_and(|b| (1..=MAX_STATE).contains(&b.len()))
            })
        {
            return Err("Invalid plugin settings returned by the editor.".into());
        }
        Ok(state)
    }
}

#[derive(Clone)]
pub(crate) struct EditorPort {
    busy: Arc<AtomicBool>,
    send: mpsc::SyncSender<(Reply, bool)>,
}

impl EditorPort {
    pub(crate) fn open(&self, auto_scale: bool) -> Result<Editor, String> {
        if self.busy.swap(true, Ordering::AcqRel) {
            return Err("This plugin editor is already open.".into());
        }
        let (send, receive) = mpsc::channel();
        if self.send.try_send((send, auto_scale)).is_err() {
            self.busy.store(false, Ordering::Release);
            return Err("The effect is unavailable. Reload it before opening its editor.".into());
        }
        Ok(Editor(receive))
    }
}

pub(super) struct Transport {
    busy: Arc<AtomicBool>,
    receive: mpsc::Receiver<(Reply, bool)>,
    active: Option<Reply>,
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.busy.store(false, Ordering::Release);
    }
}

pub(super) fn pair() -> (EditorPort, Transport) {
    let (send, receive) = mpsc::sync_channel(1);
    let busy = Arc::new(AtomicBool::new(false));
    (
        EditorPort {
            busy: busy.clone(),
            send,
        },
        Transport {
            busy,
            receive,
            active: None,
        },
    )
}

impl Transport {
    pub(super) fn request(&mut self, wire: &mut [u8; WIRE]) {
        if self.active.is_none() && self.busy.load(Ordering::Acquire) {
            if let Ok((reply, auto_scale)) = self.receive.try_recv() {
                self.active = Some(reply);
                wire[..4].copy_from_slice(if auto_scale { OPEN } else { OPEN_FIXED });
            }
        }
    }

    pub(super) fn receive(
        &mut self,
        wire: &mut [u8; WIRE],
        input: &mut impl Read,
    ) -> io::Result<()> {
        if let Some(reply) = &self.active {
            if &wire[..4] == ALIVE {
                let _ = reply.send(None);
                wire[..4].copy_from_slice(b"HFX3");
            } else if &wire[..4] == END {
                let mut length = [0u8; 4];
                input.read_exact(&mut length)?;
                let size = u32::from_le_bytes(length) as usize;
                if !(1..=MAX_REPLY).contains(&size) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let mut bytes = vec![0; size];
                input.read_exact(&mut bytes)?;
                self.busy.store(false, Ordering::Release);
                let _ = reply.send(Some(bytes));
                self.active = None;
                wire[..4].copy_from_slice(b"HFX3");
            }
        }
        Ok(())
    }
}

// Use the existing command marker. A preference change needs no audio restart.
pub(super) fn take_request(wire: &mut [u8; WIRE]) -> Option<bool> {
    let scale = &wire[..4] == OPEN;
    if !scale && &wire[..4] != OPEN_FIXED {
        return None;
    }
    wire[..4].copy_from_slice(b"HFX3");
    Some(scale)
}

pub(super) fn respond(
    output: &mut impl Write,
    wire: &mut [u8; WIRE],
    reply: ResultBytes,
) -> io::Result<()> {
    if let Some(bytes) = reply {
        wire[..4].copy_from_slice(END);
        output.write_all(wire)?;
        output.write_all(&(bytes.len() as u32).to_le_bytes())?;
        output.write_all(&bytes)?;
    } else {
        output.write_all(wire)?;
    }
    output.flush()
}

#[derive(Default)]
struct SessionStatus {
    stop: AtomicBool,
    heartbeat: AtomicBool,
    attached: AtomicBool,
    rendered: std::sync::atomic::AtomicUsize,
}

// The UI takes this mutex briefly to service host requests. Allow a normal
// in-flight control update to finish but never wait out a blocked GUI or
// exceed the 5 ms mixer deadline. Painting itself never holds the mutex.
fn render_guard<'a>(
    plugin: &'a Mutex<Plugin>,
    status: &SessionStatus,
) -> Option<std::sync::MutexGuard<'a, Plugin>> {
    if let Ok(guard) = plugin.try_lock() {
        return Some(guard);
    }
    if !status.attached.load(Ordering::Acquire) {
        return None;
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1) {
        thread::yield_now();
        if let Ok(guard) = plugin.try_lock() {
            return Some(guard);
        }
    }
    None
}

pub(super) fn session(
    auto_scale: bool,
    plugin: &Arc<Mutex<Plugin>>,
    overrides: &mut Overrides,
    buffers: &mut AudioBuffers,
    input: &mut (impl Read + Send),
    output: &mut (impl Write + Send),
) -> Result<Vec<u8>, String> {
    let status = SessionStatus::default();
    thread::scope(|scope| {
        // The plugin's loading thread owns its native event loop. A temporary
        // audio thread continues rendering while the plugin draws, presents a
        // modal dialog, or the user drags its window.
        let audio = scope.spawn(|| -> Result<(), String> {
            let _realtime = crate::realtime::Realtime::enter();
            let mut wire = [0u8; WIRE];
            let mut block = [[0.0; 2]; FRAMES];
            while !status.stop.load(Ordering::Acquire) {
                if let Err(error) = input.read_exact(&mut wire) {
                    return match error.kind() {
                        io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe => Ok(()),
                        _ => Err(error.to_string()),
                    };
                }
                decode(&wire, &mut block).map_err(|e| e.to_string())?;
                if let Some(mut instance) = render_guard(plugin, &status) {
                    render(&mut instance, buffers, &mut block)?;
                    status.rendered.fetch_add(1, Ordering::Release);
                }
                encode(&block, &mut wire);
                if status.heartbeat.swap(false, Ordering::AcqRel) {
                    wire[..4].copy_from_slice(ALIVE);
                }
                respond(output, &mut wire, None).map_err(|e| e.to_string())?;
            }
            Ok(())
        });
        let result = edit(auto_scale, plugin, overrides, &status, || {
            audio.is_finished()
        });
        let reply = serde_json::to_vec(&result);
        status.stop.store(true, Ordering::Release);
        audio.join().map_err(|_| "VST3 audio worker stopped")??;
        reply.map_err(|e| e.to_string())
    })
}

fn collect_edits(plugin: &mut Plugin, changes: &mut Overrides) -> Result<(), String> {
    plugin.service_host_requests().map_err(|e| e.to_string())?;
    plugin.take_host_notifications();
    plugin.take_data_exchange_blocks();
    plugin.get_parameter_changes();
    for event in plugin.take_parameter_edits() {
        if let Some(value) = event.value.filter(|v| (0.0..=1.0).contains(v)) {
            changes.insert(event.id, value);
        }
    }
    Ok(())
}

fn edit(
    _auto_scale: bool,
    plugin: &Arc<Mutex<Plugin>>,
    overrides: &mut Overrides,
    status: &SessionStatus,
    disconnected: impl Fn() -> bool,
) -> Result<EditorState, String> {
    #[cfg(target_os = "macos")]
    let app = platform::start()?;
    let (link, name) = {
        let mut instance = plugin.lock().unwrap();
        if !instance.has_editor() {
            return Err("This effect does not provide a native editor.".into());
        }
        // Only gestures from this edit session are new manual settings.
        instance.take_parameter_edits();
        (
            instance
                .control_link()
                .ok_or("No native VST3 controller is available.")?,
            instance.info().name.clone(),
        )
    };
    let mut window = PluginWindow::with_link(plugin.clone(), Some((link.clone(), name)));
    #[cfg(windows)]
    window.set_auto_scale(_auto_scale);
    window.open().map_err(|e| {
        format!(
            "Cannot open the native editor. {}.",
            e.to_string().trim_end_matches('.')
        )
    })?;
    let mut changes = Overrides::new();
    let mut last_beat = Instant::now();
    status.attached.store(true, Ordering::Release);
    while !disconnected() {
        #[cfg(windows)]
        if !platform::pump() {
            break;
        }
        #[cfg(target_os = "macos")]
        platform::pump(&app);
        link.service();
        link.service_run_loop();
        if let Ok(mut instance) = plugin.try_lock() {
            collect_edits(&mut instance, &mut changes)?;
        }
        window
            .service_platform_events()
            .map_err(|e| e.to_string())?;
        if window.closed_by_user() {
            break;
        }
        if last_beat.elapsed() >= Duration::from_secs(2) {
            status.heartbeat.store(true, Ordering::Release);
            last_beat = Instant::now();
        }
        thread::sleep(Duration::from_millis(12));
    }
    status.attached.store(false, Ordering::Release);
    {
        // With a ControlLink the window detaches without taking the plugin
        // mutex itself. Serialize teardown against native analysis buffers.
        let _guard = plugin.lock().unwrap();
        drop(window);
    }
    // Wait for a full block after any in-flight one, including a gesture
    // emitted as the view detached, before asking the DSP for its snapshot.
    let before = status.rendered.load(Ordering::Acquire);
    let closing = Instant::now();
    while status.rendered.load(Ordering::Acquire).wrapping_sub(before) < 2 {
        if disconnected() || closing.elapsed() > Duration::from_millis(500) {
            return Err(CLOSED.into());
        }
        thread::sleep(Duration::from_millis(1));
    }
    link.service();
    let mut instance = plugin.lock().unwrap();
    collect_edits(&mut instance, &mut changes)?;
    let bytes = instance
        .save_state()
        .ok()
        .filter(|b| (1..=MAX_STATE).contains(&b.len()));
    // A plugin may report meter feedback or internal IDs as gestures. Persist
    // only controls the next worker can accept as writable overrides.
    if !changes.is_empty() {
        let controls = instance.get_parameters().unwrap_or_default();
        changes.retain(|id, _| controls.iter().any(|p| p.id == *id && !p.is_read_only));
    }
    if bytes.is_none() && changes.is_empty() {
        return Err("The plugin did not return a usable preset or parameter edits. Save a preset in the plugin or use the parameter controls.".into());
    }
    // A native preset change may replace older manual values without a
    // gesture per parameter. Never replay stale overrides on the next load.
    let mut next = overrides.clone();
    for (&id, value) in next.iter_mut() {
        if let Ok(current) = instance.get_parameter(id) {
            if (0.0..=1.0).contains(&current) {
                *value = current;
            }
        }
    }
    drop(instance);
    next.extend(changes);
    if next.len() > 128 {
        if bytes.is_none() {
            return Err("Too many parameter edits to save without a plugin preset.".into());
        }
        // A complete native state also stores the parameter values.
        next.clear();
    }
    *overrides = next.clone();
    Ok(EditorState {
        state: bytes.map(|bytes| STANDARD.encode(bytes)),
        parameters: next,
    })
}

#[cfg(windows)]
pub(super) fn apartment() -> Result<impl Drop, String> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: paired on the same worker thread after plugin teardown.
            unsafe { CoUninitialize() }
        }
    }
    // SAFETY: this dedicated main thread owns the native message loop.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }
        .map_err(|e| format!("Cannot initialize the plugin’s UI thread. {e}"))?;
    Ok(Apartment)
}

#[cfg(windows)]
mod platform {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, WM_QUIT,
    };

    pub(super) fn pump() -> bool {
        let mut message = MSG::default();
        // SAFETY: the message is initialized on the HWND's owning thread and
        // is dispatched only after PeekMessageW dequeues it successfully.
        unsafe {
            for _ in 0..128 {
                if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
                if message.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        true
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::{
        rc::{autoreleasepool, Retained},
        MainThreadMarker,
    };
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSEventMask};
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode};

    pub(super) fn start() -> Result<Retained<NSApplication>, String> {
        let mtm = MainThreadMarker::new().ok_or("AppKit requires the main thread.")?;
        let app = NSApplication::sharedApplication(mtm);
        static LAUNCHED: std::sync::Once = std::sync::Once::new();
        LAUNCHED.call_once(|| {
            app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
            app.finishLaunching();
        });
        Ok(app)
    }

    pub(super) fn pump(app: &NSApplication) {
        autoreleasepool(|_| {
            let past = NSDate::distantPast();
            for _ in 0..128 {
                // SAFETY: Foundation provides a process-lifetime run loop mode.
                let mode = unsafe { NSDefaultRunLoopMode };
                let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                    NSEventMask::Any,
                    Some(&past),
                    mode,
                    true,
                ) else {
                    break;
                };
                app.sendEvent(&event);
            }
            app.updateWindows();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_scale_editor_request_preserves_audio() {
        let (port, mut transport) = pair();
        let _editor = port.open(false).unwrap();
        let mut wire = [0; WIRE];
        encode(&[[0.375, -0.75]; FRAMES], &mut wire);
        let before = wire;
        transport.request(&mut wire);
        assert_eq!(take_request(&mut wire), Some(false));
        assert_eq!(wire, before);
    }
    fn respond_once(result: Result<EditorState, String>) -> Result<EditorState, String> {
        let (port, mut transport) = pair();
        let editor = port.open(true).unwrap();
        assert!(port.open(true).is_err());
        let mut wire = [0; WIRE];
        let block = [[0.25, -0.5]; FRAMES];
        encode(&block, &mut wire);
        transport.request(&mut wire);
        assert_eq!(take_request(&mut wire), Some(true));
        assert_eq!(take_request(&mut wire), None);
        wire[..4].copy_from_slice(ALIVE);
        transport.receive(&mut wire, &mut io::empty()).unwrap();
        let mut output = Vec::new();
        respond(
            &mut output,
            &mut wire,
            Some(serde_json::to_vec(&result).unwrap()),
        )
        .unwrap();
        let mut input = output.as_slice();
        input.read_exact(&mut wire).unwrap();
        transport.receive(&mut wire, &mut input).unwrap();
        let mut decoded = [[0.0, 0.0]; FRAMES];
        decode(&wire, &mut decoded).unwrap();
        assert_eq!(decoded, block);
        assert!(input.is_empty() && port.open(true).is_ok());
        editor.wait()
    }

    #[test]
    fn editor_replies_preserve_audio_and_release_the_slot() {
        let bytes = vec![123; MAX_STATE];
        let saved = respond_once(Ok(EditorState {
            state: Some(STANDARD.encode(&bytes)),
            parameters: [(3, 0.125), (u32::MAX, 1.0)].into(),
        }))
        .unwrap();
        assert_eq!(STANDARD.decode(saved.state.unwrap()).unwrap(), bytes);
        assert_eq!(saved.parameters[&3], 0.125);
        assert_eq!(respond_once(Err("No view".into())).unwrap_err(), "No view");
    }

    #[test]
    fn editor_rejects_invalid_settings_and_oversized_responses() {
        for state in [
            EditorState {
                state: Some("%".into()),
                parameters: Overrides::new(),
            },
            EditorState {
                state: None,
                parameters: [(7, 1.01)].into(),
            },
            EditorState {
                state: None,
                parameters: (0..129).map(|i| (i, 0.0)).collect(),
            },
        ] {
            assert!(respond_once(Ok(state)).is_err());
        }
        let (port, mut transport) = pair();
        let editor = port.open(true).unwrap();
        let mut wire = [0; WIRE];
        transport.request(&mut wire);
        wire[..4].copy_from_slice(END);
        assert!(transport
            .receive(&mut wire, &mut u32::MAX.to_le_bytes().as_slice())
            .is_err());
        drop(transport);
        assert_eq!(editor.wait().unwrap_err(), CLOSED);
    }

    #[test]
    fn closing_an_effect_releases_queued_and_active_waiters() {
        for dispatched in [false, true] {
            let (port, mut transport) = pair();
            let editor = port.open(true).unwrap();
            if dispatched {
                transport.request(&mut [0u8; WIRE]);
            }
            drop(transport);
            assert_eq!(editor.wait().unwrap_err(), CLOSED);
            assert!(port.open(true).is_err());
        }
    }
}
