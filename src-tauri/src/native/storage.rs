use super::{detection::bare, profile::*};
use hypewave::{
    archive::Document, audio::Inventory, board::Bank, dsp::Level, library, wave, Device,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub updates: super::updates::Preferences,
    pub broadcast: Option<super::broadcast::Saved>,
    pub blocked_plugins: Vec<String>,
    /// Local trust decision. Portable profiles never supply a scan directory.
    pub vst2_directory: Option<PathBuf>,
    pub profile: Profile,
    pub setup_done: bool,
    pub graphite: bool,
    pub fixed_editor_scale: bool,
    pub known_plugins: Option<std::collections::BTreeSet<String>>,
    pub start_minimized: bool,
    pub wave_answered: bool,
    pub agent: bool,
    pub usage: Option<bool>,
    pub usage_id: Option<String>,
    pub cable_dismissed: bool,
    pub finish_cables: bool,
    /// Virtual cables to connect when HYPEWave opens.
    pub cables: usize,
}
pub fn data_dir() -> Result<PathBuf> {
    dirs::data_dir()
        .map(|p| p.join(super::ID))
        .ok_or_else(|| "No application data directory.".into())
}
pub struct AlreadyRunning;
/// Claim the data folder for this process. A copy that is still closing gets a
/// moment to finish. A folder that cannot be locked never prevents a start.
pub fn claim() -> std::result::Result<Option<fs::File>, AlreadyRunning> {
    data_dir().map_or(Ok(None), |dir| claim_dir(&dir, Duration::from_secs(3)))
}
fn claim_dir(
    dir: &Path,
    patience: Duration,
) -> std::result::Result<Option<fs::File>, AlreadyRunning> {
    let Ok(file) = fs::create_dir_all(dir).and_then(|_| {
        fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("running.lock"))
    }) else {
        return Ok(None);
    };
    let deadline = Instant::now() + patience;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(fs::TryLockError::Error(_)) => return Ok(None),
            Err(fs::TryLockError::WouldBlock) if Instant::now() >= deadline => {
                return Err(AlreadyRunning)
            }
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}
#[test]
fn only_one_copy_claims_the_data_folder() {
    let dir = tempfile::tempdir().unwrap();
    let first = claim_dir(dir.path(), Duration::ZERO);
    assert!(matches!(first, Ok(Some(_))));
    assert!(claim_dir(dir.path(), Duration::ZERO).is_err());
    drop(first);
    assert!(matches!(claim_dir(dir.path(), Duration::ZERO), Ok(Some(_))));
}
pub fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
impl Workspace {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("native-workspace.json");
        if !path.exists() {
            return Ok(Self::default());
        }
        let mut data: Self =
            serde_json::from_slice(&fs::read(path).map_err(error)?).map_err(error)?;
        for c in &mut data.profile.channels {
            c.plugin = None
        }
        data.profile.restrict_plugins(&data.blocked_plugins);
        data.profile.validate()?;
        Ok(data)
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir).map_err(error)?;
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(error)?;
        // The serializer emits many small writes. Batch them into a few syscalls.
        let mut out = std::io::BufWriter::with_capacity(64 * 1024, file.as_file_mut());
        serde_json::to_writer(&mut out, self).map_err(error)?;
        out.flush().map_err(error)?;
        drop(out);
        // The rename must never commit before the data it names.
        file.as_file().sync_all().map_err(error)?;
        file.persist(dir.join("native-workspace.json"))
            .map_err(error)?;
        Ok(())
    }
}
pub fn load_board(dir: &Path) -> Result<Bank> {
    if library::exists(dir) {
        return library::load(dir);
    }
    // Boards saved before the library are read once and migrate on the next save.
    match legacy_board(dir) {
        Some(path) => Document::load(&path)?
            .board
            .ok_or("Missing soundboard in saved document.".into()),
        None => Ok(Bank::default()),
    }
}
fn legacy_board(dir: &Path) -> Option<PathBuf> {
    ["native-soundboard.hypewave", "soundboard.hypewave"]
        .iter()
        .map(|file| dir.join(file))
        .find(|path| path.is_file())
}
/// Continue after `load_board` failed. The unreadable original is never
/// changed: it is set aside under the returned name.
pub fn recover_board(dir: &Path, overlap: bool) -> Result<(Bank, PathBuf)> {
    if library::exists(dir) {
        return library::salvage(dir, overlap);
    }
    let path = legacy_board(dir).ok_or("No saved soundboard to recover.")?;
    let kept = path.with_extension(format!("damaged-{}", uuid::Uuid::new_v4().simple()));
    save_board(dir, &Bank::default(), overlap)?;
    fs::rename(&path, &kept).map_err(error)?;
    Ok((Bank::default(), kept))
}
/// Settings edits rewrite a small index. Audio files are written once.
pub fn save_board(dir: &Path, bank: &Bank, overlap: bool) -> Result<()> {
    fs::create_dir_all(dir).map_err(error)?;
    library::save(dir, bank, overlap)
}
pub fn portable(p: &Profile) -> Result<serde_json::Value> {
    let mut copy = p.clone();
    for c in &mut copy.channels {
        c.pin();
        for fx in &mut c.inserts {
            fx.path = None
        }
        let mut links = std::mem::take(&mut c.linked);
        c.bus.devices.retain(|d| {
            if !d.id.starts_with("app:") {
                return true;
            }
            let name = bare(&d.name).to_owned();
            if !links.contains(&name) {
                links.push(name)
            }
            if !copy.auto.enabled {
                copy.auto.linked_only = true
            }
            false
        });
        c.linked = links;
    }
    let mut value = serde_json::to_value(copy).map_err(error)?;
    value.as_object_mut().unwrap().remove("overlap");
    Ok(value)
}
#[derive(Clone, Copy, PartialEq)]
pub enum Import {
    Backup,
    Installed,
    Wave,
}
#[derive(Clone, Copy, PartialEq)]
pub enum BoardAction {
    Keep,
    Append,
    Replace,
}
#[derive(Clone)]
pub struct Preview {
    pub profile: Option<Profile>,
    pub bank: Option<Bank>,
    pub overlap: bool,
    pub warnings: Vec<String>,
    pub wave: bool,
}
pub fn preview(kind: Import, file: &Path, inv: &Inventory, plugins: &[String]) -> Result<Preview> {
    let mut warnings = vec![];
    let (mut profile, bank, overlap) = if kind == Import::Backup {
        let doc = Document::load(file)?;
        let p = doc
            .mixer
            .map(serde_json::from_value::<Profile>)
            .transpose()
            .map_err(|e| format!("Invalid mixer. {e}"))?;
        (p, doc.board, doc.overlap)
    } else {
        let (report, bank) = wave::read(file, kind == Import::Installed)?;
        let overlap = report.overlap;
        (Some(translate(report, inv, &mut warnings)?), bank, overlap)
    };
    if profile.is_none() && bank.is_none() {
        return Err("This file contains no mixer or soundboard.".into());
    }
    if let Some(p) = &mut profile {
        for c in &mut p.channels {
            c.plugin = None;
            for fx in &mut c.inserts {
                // Resolve by a unique installed filename only. An imported path is never executed.
                let mut matches = plugins
                    .iter()
                    .filter(|path| label(path).eq_ignore_ascii_case(&fx.file));
                fx.path = matches.next().cloned().filter(|_| matches.next().is_none());
                if fx.path.is_none() && fx.reason.is_none() {
                    fx.reason = Some("Missing plugin".into())
                }
                if fx.path.is_some()
                    && matches!(
                        fx.reason.as_deref(),
                        Some(
                            "Missing VST3"
                                | "VST3 unavailable"
                                | "Missing plugin"
                                | "Plugin unavailable"
                        )
                    )
                {
                    fx.reason = None
                }
                if let Some(reason) = &fx.reason {
                    warnings.push(format!("{} · {reason}", fx.name))
                }
            }
        }
        p.validate()?;
        for missing in p.offline(inv) {
            warnings.push(format!("Offline · {missing}"))
        }
        if p.sources().any(|d| d.id == "tone") {
            warnings.push("Applying this mixer starts a continuous test tone.".into())
        }
        if p.channels.iter().any(|c| c.inserts.iter().any(Fx::active)) {
            warnings.push("Only enable installed effects from settings you trust.".into())
        }
    }
    Ok(Preview {
        profile,
        bank,
        overlap,
        warnings,
        wave: kind != Import::Backup,
    })
}
fn kind(name: &str, fallback: &'static str) -> &'static str {
    let n = name.to_lowercase();
    for (keys, k) in [
        ("mic|wave:", "mic"),
        ("game|gaming", "game"),
        ("browser|web", "browser"),
        ("music|spotify", "music"),
        ("chat|voice", "chat"),
        ("sfx|soundboard", "effects"),
        ("personal|monitor", "personal"),
        ("stream|live", "stream"),
        ("discord", "group"),
        ("system", "system"),
    ] {
        if keys.split('|').any(|kw| n.contains(kw)) {
            return k;
        }
    }
    fallback
}
#[derive(Deserialize)]
struct WaveBus {
    name: String,
    level: Level,
    outputs: Vec<WaveOutput>,
}
#[derive(Deserialize)]
struct WaveOutput {
    name: String,
    level: Level,
}
#[derive(Deserialize)]
struct WaveChannel {
    name: String,
    level: Level,
    device: Option<String>,
    hardware: bool,
    board: bool,
    sends: Vec<Option<Level>>,
    inserts: Vec<Fx>,
    apps: Vec<String>,
}
fn translate(report: wave::Report, inv: &Inventory, warnings: &mut Vec<String>) -> Result<Profile> {
    let mut p = Profile {
        channels: vec![],
        mixes: vec![],
        ..Default::default()
    };
    let mut used = HashSet::new();
    let mut find = |list: &[Device], name: &str| {
        let mut iter = list
            .iter()
            .filter(|d| d.name.eq_ignore_ascii_case(name) && !used.contains(&d.id));
        let d = iter.next()?.clone();
        if iter.next().is_some() {
            return None;
        }
        used.insert(d.id.clone());
        Some(d)
    };
    for raw in report.mixes {
        let m: WaveBus = serde_json::from_value(raw).map_err(error)?;
        let mut bus = Bus::new(&m.name, kind(&m.name, "group"));
        bus.level = m.level;
        for o in m.outputs {
            if let Some(d) = find(&inv.outputs, &o.name) {
                // A monitor can move between mixes. Its trim follows the
                // endpoint, independently from the master on the original mix.
                let mut value = o.level;
                if value.gain > 1. {
                    value.gain = 1.;
                    warnings.push(format!("{} output volume was limited to 100%.", d.name));
                }
                if value != level(1.) {
                    p.device_levels.insert(d.id.clone(), value);
                }
                bus.devices.push(d);
            } else {
                warnings.push(format!("Choose an output for {} · {}", m.name, o.name))
            }
        }
        p.mixes.push(bus);
    }
    for raw in report.channels {
        let c: WaveChannel = serde_json::from_value(raw).map_err(error)?;
        let mut ch = Channel::new(
            &c.name,
            if c.hardware {
                "mic"
            } else {
                kind(&c.name, "other")
            },
            &[],
        );
        ch.bus.level = c.level;
        ch.sends = c.sends;
        ch.inserts = c.inserts;
        ch.linked = c.apps;
        p.auto.linked_only |= !ch.linked.is_empty();
        ch.bus.devices.clear();
        if c.board {
            ch.bus.devices.push(board())
        }
        if c.hardware {
            let d = c.device.unwrap_or_default();
            if let Some(mic) = [c.name.clone(), format!("{} ({})", d, c.name), d]
                .into_iter()
                .find_map(|s| find(&inv.inputs, &s))
            {
                ch.bus.devices.push(mic)
            } else {
                warnings.push(format!("Choose the input for {}.", c.name))
            }
        }
        p.channels.push(ch);
    }
    if let Some(i) = p
        .mixes
        .iter()
        .position(|m| m.kind == "personal" && !m.devices.is_empty())
    {
        p.listen = i;
        p.monitor = Some(p.mixes[i].devices.remove(0))
    }
    warnings.extend(report.warnings);
    Ok(p)
}
/// A deferred save can still be queued when the last window closes.
/// Serialize writes and never allow an older task to replace the final state.
#[derive(Default, Clone)]
pub struct Writer(std::sync::Arc<std::sync::Mutex<u64>>);
impl Writer {
    pub fn save(&self, n: u64, w: &Workspace, dir: &Path) -> Result<()> {
        let mut last = self.0.lock().map_err(|_| "Settings writer unavailable")?;
        if *last >= n {
            return Ok(());
        }
        w.save(dir)?;
        *last = n;
        Ok(())
    }
}
#[test]
fn legacy_board_migrates_to_the_library_on_the_next_save() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let file = fs::File::create(dir.path().join("native-soundboard.hypewave")).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("manifest.json", options).unwrap();
    zip.write_all(br#"{"version":1,"board":{"overlap":true,"pads":["Tone","Bell"]}}"#)
        .unwrap();
    for (i, value) in [0.25f32, -0.5].into_iter().enumerate() {
        zip.start_file(format!("audio/{i}.f32"), options).unwrap();
        for _ in 0..960 {
            zip.write_all(&value.to_le_bytes()).unwrap();
            zip.write_all(&(-value).to_le_bytes()).unwrap();
        }
    }
    zip.finish().unwrap();
    let mut bank = load_board(dir.path()).unwrap();
    assert_eq!(bank.clips().len(), 2);
    assert!(!library::exists(dir.path()));
    bank.settings.volume = 0.4;
    save_board(dir.path(), &bank, true).unwrap();
    assert!(library::exists(dir.path()));
    let migrated = load_board(dir.path()).unwrap();
    assert_eq!(migrated.settings, bank.settings);
    for (a, b) in migrated.clips().iter().zip(bank.clips()) {
        assert_eq!((a.id, &a.name, &a.settings), (b.id, &b.name, &b.settings));
        assert_eq!(a.audio, b.audio);
    }
}
#[test]
fn delayed_save_cannot_overwrite_close() {
    let dir = tempfile::tempdir().unwrap();
    let writer = Writer::default();
    let mut w = Workspace::default();
    let earlier = w.clone();
    w.profile.compact = true;
    writer.save(2, &w, dir.path()).unwrap();
    writer.save(1, &earlier, dir.path()).unwrap();
    assert!(Workspace::load(dir.path()).unwrap().profile.compact)
}
