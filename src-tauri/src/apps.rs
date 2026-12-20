//! One process-specific, read-only audio tap per source. Never fall back to
//! desktop capture when the selected application disappears or denies access.

use crate::{audio::Feed, dsp::RATE, Device};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
    Arc,
};

#[cfg(target_os = "windows")]
#[path = "apps/windows.rs"]
mod platform;
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "apps/unix.rs"]
mod platform;

const FRAME_BYTES: usize = 2 * std::mem::size_of::<f32>();
const UNAVAILABLE: &str = "This app closed or changed. Play audio in it and select it again.";

struct Source {
    device: Device,
    target: platform::Target,
}

/// Asks a capture thread to finish. On Windows it also wakes a thread that
/// is waiting for audio, so an idle capture sleeps until there is work.
#[derive(Default)]
pub struct Stop {
    flag: AtomicBool,
    #[cfg(windows)]
    wake: platform::Wake,
}
impl Stop {
    pub fn request(&self) {
        self.flag.store(true, Ordering::Release);
        #[cfg(windows)]
        self.wake.signal();
    }
    pub fn requested(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

// The OS start time distinguishes a recycled PID from a paused application.
// Do not serialize executable paths or accept an arbitrary PID from the UI.
fn game_folder(path: &str) -> bool {
    let path = path.replace('\\', "/").to_lowercase();
    [
        "/steamapps/common/",
        "/epic games/",
        "/gog games/",
        "/xboxgames/",
        "/riot games/",
        "/ubisoft game launcher/games/",
        "/binaries/win64/",
    ]
    .iter()
    .any(|part| path.contains(part))
        && ![
            "launcher",
            "crashreport",
            "epicwebhelper",
            "riotclient",
            "uninstall",
        ]
        .iter()
        .any(|s| path.rsplit('/').next().unwrap_or("").contains(s))
}
fn descriptor(pid: u32, start: u64, label: &str) -> Option<Device> {
    if pid == 0 || pid == std::process::id() || start == 0 {
        return None;
    }
    let game = game_folder(label);
    let label = label.rsplit(['/', '\\']).next()?.trim();
    let label = label.strip_suffix(".exe").unwrap_or(label);
    let mut letters = label.chars();
    let first = letters.next()?;
    let name = format!("{}{}", first.to_uppercase(), letters.as_str());
    Some(Device {
        id: format!("app:{pid}:{start}:{label}"),
        name,
        default: false,
        game,
    })
}

fn arrange(mut apps: Vec<Device>) -> Vec<Device> {
    apps.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
    apps.dedup_by(|a, b| a.id == b.id);
    for group in apps.chunk_by_mut(|a, b| a.name.eq_ignore_ascii_case(&b.name)) {
        if group.len() > 1 {
            for app in group {
                if let Some(pid) = app.id.split(':').nth(1) {
                    app.name.push_str(&format!(" ({pid})"));
                }
            }
        }
    }
    apps
}

pub fn list() -> Result<Vec<Device>, String> {
    // CPAL can leave its calling thread in an STA. Session enumeration must
    // enter an MTA, including when Tauri reuses a background worker.
    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("Audio sessions".into())
            .spawn(list_current_thread)
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "Session discovery stopped".to_string())?
    }
    #[cfg(not(windows))]
    list_current_thread()
}

fn list_current_thread() -> Result<Vec<Device>, String> {
    Ok(arrange(
        platform::sources()?.into_iter().map(|s| s.device).collect(),
    ))
}

pub fn capture(
    id: &str,
    feed: Feed,
    stop: Arc<Stop>,
    ready: Sender<Result<(), String>>,
) -> Result<(), String> {
    #[cfg(windows)]
    let source = platform::lookup(id).ok_or(UNAVAILABLE)?;
    #[cfg(not(windows))]
    let source = platform::sources()?
        .into_iter()
        .find(|s| s.device.id == id)
        .ok_or(UNAVAILABLE)?;
    if stop.requested() {
        return Ok(());
    }
    platform::run(source.target, feed, stop, ready)
}

fn frames(bytes: &[u8]) -> impl ExactSizeIterator<Item = [f32; 2]> + '_ {
    bytes
        .as_chunks::<FRAME_BYTES>()
        .0
        .iter()
        .map(|&[a, b, c, d, e, f, g, h]| {
            [[a, b, c, d], [e, f, g, h]].map(|bytes| {
                let sample = f32::from_le_bytes(bytes);
                if sample.is_finite() {
                    sample
                } else {
                    0.0
                }
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_games_without_returning_install_paths() {
        let app = descriptor(
            std::process::id() + 1,
            42,
            r"D:\SteamLibrary\SteamApps\common\Unknown\Hero.exe",
        )
        .unwrap();
        assert!(app.game && !app.id.contains("Steam"));
        assert!(!game_folder(
            "/users/me/epic games/launcher/EpicGamesLauncher.exe"
        ));
        assert!(!game_folder("/users/me/files/meeting.exe"));
    }

    #[test]
    fn require_distinct_live_process_identity() {
        let pid = std::process::id().wrapping_add(1);
        let app = descriptor(pid, 8, r"C:\Example\music.exe").unwrap();
        assert_eq!(app.name, "Music");
        assert_eq!(app.id, format!("app:{pid}:8:music"));
        assert_ne!(app.id, descriptor(pid, 9, "music.exe").unwrap().id);
        assert_ne!(app.id, descriptor(pid, 8, "other.exe").unwrap().id);
        assert!(descriptor(std::process::id(), 8, "self").is_none());
        assert!(descriptor(0, 8, "system").is_none());
        assert!(descriptor(pid, 0, "unknown").is_none());
    }

    #[test]
    fn disambiguate_same_name_and_deduplicate_same_session() {
        let pid = std::process::id() + 1;
        let devices = arrange(vec![
            descriptor(pid, 2, "music").unwrap(),
            descriptor(pid + 1, 2, "browser").unwrap(),
            descriptor(pid + 2, 3, "music").unwrap(),
            descriptor(pid, 2, "music").unwrap(),
        ]);
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].name, "Browser");
        assert!(devices[1].name.starts_with("Music ("));
        assert_ne!(devices[1].name, devices[2].name);
    }

    #[test]
    fn decode_interleaved_stereo_and_silence_invalid_samples() {
        let bytes: Vec<u8> = [0.125f32, -0.75, f32::INFINITY, f32::NAN]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        assert_eq!(
            frames(&bytes).collect::<Vec<_>>(),
            [[0.125, -0.75], [0., 0.]]
        );
    }
}
