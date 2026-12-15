use super::{background, App, Studio};
use hypewave::{
    archive::Document,
    board::{Bank, Clip},
    wave,
};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
use tauri::{AppHandle, Manager};

fn board_path(handle: &AppHandle) -> Result<PathBuf, String> {
    let dir = handle.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("soundboard.hypewave"))
}
pub fn change<T>(
    app: &Studio,
    handle: &AppHandle,
    work: impl FnOnce(&mut Bank) -> Result<T, String>,
) -> Result<T, String> {
    let _write = app.file_lock.lock().map_err(|_| "File operation failed")?;
    let mut copy = app
        .sounds
        .lock()
        .map_err(|_| "Soundboard unavailable")?
        .clone();
    let result = work(&mut copy)?;
    Document {
        board: Some(copy.clone()),
        ..Default::default()
    }
    .save(&board_path(handle)?)?;
    *app.sounds.lock().map_err(|_| "Soundboard unavailable")? = copy;
    Ok(result)
}
#[tauri::command]
pub async fn load_board(state: App<'_>, handle: AppHandle) -> Result<Vec<Clip>, String> {
    let app = Arc::clone(&state);
    background(move || {
        let _write = app.file_lock.lock().map_err(|_| "File operation failed")?;
        let path = board_path(&handle)?;
        if !path.exists() {
            return Ok(vec![]);
        }
        let doc = Document::load(&path)?;
        let bank = doc.board.ok_or("No soundboard in saved file.")?;
        let clips = bank.clips().to_vec();
        *app.sounds.lock().map_err(|_| "Soundboard unavailable")? = bank;
        Ok(clips)
    })
    .await
}
#[tauri::command]
pub fn wave_available() -> bool {
    wave::installed().is_some()
}

#[tauri::command]
pub async fn export_file(
    state: App<'_>,
    mixer: Option<Value>,
    board: bool,
    overlap: bool,
) -> Result<bool, String> {
    let app = Arc::clone(&state);
    let kind = if board && mixer.is_some() {
        "Backup"
    } else if board {
        "Soundboard"
    } else {
        "Mixer"
    };
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("HYPEWave", &["hypewave"])
        .set_file_name(format!("HYPEWave {kind}.hypewave"))
        .save_file()
        .await
    else {
        return Ok(false);
    };
    background(move || {
        let board = if board {
            Some(
                app.sounds
                    .lock()
                    .map_err(|_| "Soundboard unavailable")?
                    .clone(),
            )
        } else {
            None
        };
        Document {
            mixer,
            board,
            overlap,
        }
        .save(file.path())?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn preview_file(state: App<'_>, kind: String) -> Result<Option<Value>, String> {
    let app = Arc::clone(&state);
    let local = kind == "wave";
    let file = if local {
        wave::installed().ok_or("No Wave Link 3 settings found. Choose Settings.json manually.")?
    } else {
        let picker = rfd::AsyncFileDialog::new();
        let picker = if kind == "json" {
            picker.add_filter("Wave Link 3 settings", &["json"])
        } else {
            picker.add_filter("HYPEWave", &["hypewave"])
        };
        let Some(file) = picker.pick_file().await else {
            return Ok(None);
        };
        file.path().to_owned()
    };
    background(move || {
        let (mixer, report, bank, overlap) = if local || kind == "json" {
            let (wave, bank) = wave::read(&file, local)?;
            let overlap = wave.overlap;
            (None, Some(wave), bank, overlap)
        } else {
            let doc = Document::load(&file)?;
            (doc.mixer, None, doc.board, doc.overlap)
        };
        let reply = json!({
            "profile": mixer,
            "wave": report,
            "pads": bank.as_ref().map(Bank::clips),
            "overlap": overlap
        });
        *app.pending.lock().map_err(|_| "Import unavailable")? = bank;
        Ok(Some(reply))
    })
    .await
}
#[tauri::command]
pub async fn finish_file(
    state: App<'_>,
    handle: AppHandle,
    action: String,
) -> Result<Vec<Clip>, String> {
    let app = Arc::clone(&state);
    background(move || {
        let mut staged = app.pending.lock().map_err(|_| "Import unavailable")?;
        if action == "cancel" || action == "keep" {
            staged.take();
            return Ok(vec![]);
        }
        let extra = staged.as_ref().ok_or("Choose the file again.")?;
        let clips = change(&app, &handle, |bank| {
            match action.as_str() {
                "append" => bank.append(extra)?,
                "replace" => *bank = extra.clone(),
                _ => return Err("Choose how to import this soundboard.".into()),
            }
            Ok(bank.clips().to_vec())
        })?;
        staged.take();
        Ok(clips)
    })
    .await
}
