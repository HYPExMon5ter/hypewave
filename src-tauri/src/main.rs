#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod control;
mod files;
use hypewave::{
    audio,
    board::{Bank, Clip},
    dsp::Levels,
    engine::{ChannelEdit, Plan, Session, Status},
    plugins,
    virtuals::{CableStatus, Cables},
};
use std::sync::{Arc, Mutex};
use tauri::{Manager, State};

#[derive(Default)]
struct Studio {
    mixer: Mutex<Option<Session>>,
    cables: Mutex<Cables>,
    sounds: Mutex<Bank>,
    pending: Mutex<Option<Bank>>,
    file_lock: Mutex<()>,
}
type App<'a> = State<'a, Arc<Studio>>;

async fn background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| format!("Background task stopped: {e}"))?
}

#[tauri::command]
async fn devices() -> Result<audio::Inventory, String> {
    background(|| Ok(audio::inventory())).await
}
#[tauri::command]
async fn audio_apps() -> Result<Vec<hypewave::Device>, String> {
    background(hypewave::apps::list).await
}
#[tauri::command]
fn sync_apps(state: App<'_>, routes: Vec<Vec<String>>) -> Result<(), String> {
    state
        .mixer
        .try_lock()
        .map_err(|_| "Mixer is busy")?
        .as_ref()
        .ok_or("Mixer stopped")?
        .sync_apps(routes)
}
#[tauri::command]
async fn start(state: App<'_>, plan: Plan) -> Result<(), String> {
    let app = Arc::clone(&state);
    background(move || {
        let mut mixer = app.mixer.lock().map_err(|_| "Mixer is unavailable")?;
        // A complete layout replaces the previous session, including
        // when the WebView reloads while the native window stays open.
        mixer.take();
        *mixer = Some(Session::start(plan)?);
        Ok(())
    })
    .await
}
#[tauri::command]
async fn stop(state: App<'_>) -> Result<(), String> {
    let app = Arc::clone(&state);
    background(move || {
        app.mixer.lock().map_err(|_| "Mixer is unavailable")?.take();
        Ok(())
    })
    .await
}
#[tauri::command]
async fn edit_channel(state: App<'_>, edit: ChannelEdit) -> Result<(), String> {
    let control = state
        .mixer
        .try_lock()
        .map_err(|_| "Mixer is busy")?
        .as_ref()
        .ok_or("Mixer stopped")?
        .input_control()?;
    background(move || control.edit(edit)).await
}
#[tauri::command]
async fn set_outputs(state: App<'_>, outputs: Vec<Vec<String>>) -> Result<(), String> {
    // Never hold the session lock while opening or closing a device. The UI
    // can still poll, stop, change levels and trigger pads during the switch.
    let control = state
        .mixer
        .try_lock()
        .map_err(|_| "Mixer is busy")?
        .as_ref()
        .ok_or("Mixer stopped")?
        .output_control()?;
    background(move || control.set(outputs)).await
}
#[tauri::command]
fn update(state: App<'_>, levels: Levels) -> Result<(), String> {
    state
        .mixer
        .try_lock()
        .map_err(|_| "Mixer is busy")?
        .as_ref()
        .ok_or("Mixer stopped")?
        .update(levels)
}
#[tauri::command]
async fn status(state: App<'_>) -> Result<Status, String> {
    // The interface stops audio when a status check fails, so wait for a
    // concurrent edit instead of reporting it as a fault.
    let app = Arc::clone(&state);
    background(move || {
        let session = app.mixer.lock().map_err(|_| "Mixer is unavailable")?;
        Ok(session.as_ref().map(Session::status).unwrap_or_default())
    })
    .await
}
#[tauri::command]
async fn list_plugins() -> Result<Vec<String>, String> {
    background(|| Ok(plugins::discover())).await
}
#[tauri::command]
async fn plugin_parameters(path: String) -> Result<serde_json::Value, String> {
    background(move || plugins::parameters(&path)).await
}
#[tauri::command]
async fn cables(state: App<'_>, count: Option<usize>) -> Result<CableStatus, String> {
    let app = Arc::clone(&state);
    background(move || {
        let _exclusive = if count.is_some() {
            let guard = app.mixer.lock().map_err(|_| "Mixer is unavailable")?;
            if guard.as_ref().is_some_and(|s| s.status().running) {
                return Err("Stop before changing virtual devices.".into());
            }
            Some(guard)
        } else {
            None
        };
        let mut cables = app
            .cables
            .lock()
            .map_err(|_| "Virtual devices unavailable")?;
        if let Some(n) = count {
            cables.set_count(n)?;
        }
        Ok(cables.status())
    })
    .await
}
#[cfg(windows)]
#[tauri::command]
async fn install_usbip(
    state: App<'_>,
    progress: tauri::ipc::Channel<hypewave::virtuals::SetupProgress>,
) -> Result<hypewave::virtuals::SetupOutcome, String> {
    let app = Arc::clone(&state);
    background(move || {
        // No paths, versions, URLs or launch arguments come from the WebView.
        // Do not hold either audio lock over network requests or the UAC prompt.
        hypewave::virtuals::install_usbip(
            || {
                let status = app
                    .cables
                    .lock()
                    .map_err(|_| "Virtual devices unavailable")?
                    .status();
                status.installer.ok_or_else(|| {
                    if status.supported {
                        "USBip is already installed.".to_owned()
                    } else {
                        status.message
                    }
                })
            },
            |step| {
                progress
                    .send(step)
                    .map_err(|_| "The setup window closed.".to_owned())
            },
        )
    })
    .await
}
#[tauri::command]
async fn pick_sound(state: App<'_>, handle: tauri::AppHandle) -> Result<Option<Clip>, String> {
    let app = Arc::clone(&state);
    let file = rfd::AsyncFileDialog::new()
        .add_filter("Audio", &["wav", "mp3", "flac", "ogg"])
        .pick_file()
        .await;
    background(move || {
        file.map(|f| files::change(&app, &handle, |bank| bank.add(f.path())))
            .transpose()
    })
    .await
}
#[tauri::command]
async fn remove_sound(state: App<'_>, handle: tauri::AppHandle, id: u32) -> Result<(), String> {
    let app = Arc::clone(&state);
    background(move || {
        files::change(&app, &handle, |bank| {
            bank.remove(id);
            Ok(())
        })
    })
    .await
}
#[tauri::command]
fn play_sound(state: App<'_>, id: Option<u32>, overlap: bool) -> Result<(), String> {
    let sound = if let Some(id) = id {
        Some((
            id,
            state
                .sounds
                .try_lock()
                .map_err(|_| "Soundboard busy")?
                .get(id)?,
            overlap,
        ))
    } else {
        None
    };
    state
        .mixer
        .try_lock()
        .map_err(|_| "Mixer busy")?
        .as_ref()
        .ok_or("Audio is unavailable. Check the mixer and retry.")?
        .play(sound)
}

fn main() {
    plugins::run_worker_if_requested();
    let context = tauri::generate_context!();
    control::run_if_requested(&context.config().identifier);
    tauri::Builder::default()
        .manage(Arc::new(Studio::default()))
        .manage(control::Control::default())
        .invoke_handler(tauri::generate_handler![
            control::agent_access,
            control::agent_reply,
            files::load_board,
            files::wave_available,
            files::preview_file,
            files::finish_file,
            files::export_file,
            devices,
            audio_apps,
            sync_apps,
            start,
            stop,
            update,
            set_outputs,
            edit_channel,
            status,
            list_plugins,
            plugin_parameters,
            cables,
            #[cfg(windows)]
            install_usbip,
            pick_sound,
            remove_sound,
            play_sound
        ])
        .build(context)
        .expect("Cannot start HYPEWave")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                let state = app.state::<Arc<Studio>>();
                if let Ok(mut s) = state.mixer.lock() {
                    s.take();
                }
                if let Ok(mut c) = state.cables.lock() {
                    let _ = c.set_count(0);
                };
            }
        });
}
