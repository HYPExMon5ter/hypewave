use super::*;
use std::collections::HashSet;
use wasapi::{
    AudioClient, DeviceEnumerator, Direction, SampleType, SessionState, StreamMode, WaveFormat,
};
use windows::{
    core::{Owned, PWSTR},
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{
            CreateEventW, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, SetEvent,
            WaitForMultipleObjects, WaitForSingleObject, INFINITE, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        },
    },
};

struct Com;

impl Com {
    fn enter() -> Result<Self, String> {
        wasapi::initialize_mta()
            .ok()
            .map_err(|e| format!("Audio session discovery failed. {e}"))?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: enter succeeded on this thread. WASAPI objects have already dropped.
        unsafe { wasapi::deinitialize() }
    }
}

/// A manual-reset event that `Stop::request` sets. Stored as an address,
/// because a HANDLE is neither Send nor Sync. Without one, capture falls back
/// to checking for a stop request every 25 ms.
pub(super) struct Wake(Option<usize>);
impl Default for Wake {
    fn default() -> Self {
        // SAFETY: no security attributes or name. The handle is owned here.
        let event = unsafe { CreateEventW(None, true, false, None) };
        Self(event.ok().map(|h| h.0 as usize))
    }
}
impl Wake {
    fn handle(&self) -> Option<HANDLE> {
        self.0.map(|raw| HANDLE(raw as _))
    }
    pub(super) fn signal(&self) {
        if let Some(event) = self.handle() {
            // SAFETY: the event stays open until this Wake drops.
            let _ = unsafe { SetEvent(event) };
        }
    }
}
impl Drop for Wake {
    fn drop(&mut self) {
        if let Some(event) = self.handle() {
            // SAFETY: this Wake created the event and is its only owner.
            let _ = unsafe { CloseHandle(event) };
        }
    }
}

pub(super) struct Target {
    pid: u32,
    process: Owned<HANDLE>,
}

fn source(pid: u32) -> Option<Source> {
    let mut start = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let mut path = [0u16; 4096];
    let mut len = path.len() as u32;
    // SAFETY: take sole ownership of the returned handle. All output pointers
    // refer to live, separate buffers, and len is the buffer size in UTF-16 units.
    let process = unsafe {
        let process = Owned::new(
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
            .ok()?,
        );
        GetProcessTimes(*process, &mut start, &mut exit, &mut kernel, &mut user).ok()?;
        QueryFullProcessImageNameW(
            *process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
        process
    };
    let label = String::from_utf16_lossy(&path[..len as usize]);
    let generation = (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime);
    Some(Source {
        device: descriptor(pid, generation, &label)?,
        target: Target { pid, process },
    })
}

/// The live process an app ID names, without enumerating audio sessions.
/// The rebuilt ID must match exactly: same PID, start time and executable.
pub(super) fn lookup(id: &str) -> Option<Source> {
    let pid = id.strip_prefix("app:")?.split(':').next()?.parse().ok()?;
    source(pid).filter(|s| s.device.id == id)
}

pub(super) fn sources() -> Result<Vec<Source>, String> {
    let _com = Com::enter()?;
    let outputs = DeviceEnumerator::new()
        .and_then(|e| e.get_device_collection(Direction::Render))
        .map_err(|e| format!("Could not list playback devices. {e}"))?;
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    let mut error = None;
    let mut inspected = false;
    for output in &outputs {
        let sessions = output
            .and_then(|d| d.get_iaudiosessionmanager())
            .and_then(|m| m.get_audiosessionenumerator());
        let sessions = match sessions {
            Ok(sessions) => sessions,
            Err(e) => {
                // An endpoint can be unplugged while listing the others.
                error = Some(e);
                continue;
            }
        };
        inspected = true;
        for session in (&sessions).into_iter().flatten() {
            if !matches!(
                session.get_state(),
                Ok(SessionState::Active | SessionState::Inactive)
            ) {
                continue;
            }
            let Ok(pid) = session.get_process_id() else {
                continue;
            };
            if pid == 0 || pid == std::process::id() || !seen.insert(pid) {
                continue;
            }
            if let Some(app) = source(pid) {
                apps.push(app);
            }
        }
    }
    if !inspected {
        if let Some(error) = error {
            return Err(format!("Could not inspect playback sessions. {error}"));
        }
    }
    Ok(apps)
}

pub(super) fn run(
    target: Target,
    mut feed: Feed,
    stop: Arc<Stop>,
    ready: Sender<Result<(), String>>,
) -> Result<(), String> {
    let _com = Com::enter()?;
    // Probe the real process-loopback API. Some Windows 10 releases expose
    // it before Microsoft's documented build floor. Never substitute a mix.
    let mut client = AudioClient::new_application_loopback_client(target.pid, true)
        .map_err(|e| format!("Windows could not capture this app. Try routing it through a virtual cable instead. {e}"))?;
    let format = WaveFormat::new(32, 32, SampleType::Float, RATE as usize, 2, None);
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        buffer_duration_hns: 0,
    };
    client
        .initialize_client(&format, Direction::Capture, mode, None)
        .map_err(audio_error)?;
    let event = client.set_get_eventhandle().map_err(audio_error)?;
    let capture = client.get_audiocaptureclient().map_err(audio_error)?;
    let wake = stop.wake.handle();
    let all = [*target.process, event.as_handle(), wake.unwrap_or_default()];
    let (handles, timeout) = if wake.is_some() {
        (&all[..], INFINITE)
    } else {
        (&all[..2], 25)
    };
    // SAFETY: target retains the original process handle throughout activation.
    if unsafe { WaitForSingleObject(handles[0], 0) } != WAIT_TIMEOUT {
        return Err(UNAVAILABLE.into());
    }
    if stop.requested() {
        return Ok(());
    }

    // GetBufferSize is unreliable on virtual loopback clients. Read the
    // packet size instead, reusing the same storage on every notification.
    let mut bytes = vec![0u8; 4096 * FRAME_BYTES];
    client.start_stream().map_err(audio_error)?;
    let _realtime = crate::realtime::Realtime::enter();
    if ready.send(Ok(())).is_err() {
        return Ok(());
    }
    while !stop.requested() {
        // SAFETY: all owners live through this loop. Process exit takes
        // priority over audio, and idle applications need not send packets.
        // A stop request sets the last event.
        let state = unsafe { WaitForMultipleObjects(handles, false, timeout) };
        if state == WAIT_OBJECT_0 {
            return Err(UNAVAILABLE.into());
        }
        if state == WAIT_TIMEOUT || state.0 == WAIT_OBJECT_0.0 + 2 {
            continue;
        }
        if state.0 != WAIT_OBJECT_0.0 + 1 {
            return Err("Lost the Windows audio event.".into());
        }
        while !stop.requested() {
            let n = capture
                .get_next_packet_size()
                .map_err(audio_error)?
                .unwrap_or(0) as usize;
            if n == 0 {
                break;
            }
            if n > RATE as usize {
                return Err("Unexpected audio packet size.".into());
            }
            if bytes.len() < n * FRAME_BYTES {
                bytes.resize(n * FRAME_BYTES, 0);
            }
            let (read, info) = capture.read_from_device(&mut bytes).map_err(audio_error)?;
            if read == 0 {
                break;
            }
            // A silent packet carries no samples worth decoding.
            if info.flags.silent {
                feed.write(std::iter::repeat_n([0.; 2], read as usize));
            } else {
                feed.write(frames(&bytes[..read as usize * FRAME_BYTES]));
            }
        }
    }
    client.stop_stream().map_err(audio_error)
}

fn audio_error(e: wasapi::WasapiError) -> String {
    format!("Could not read app audio. {e}")
}
