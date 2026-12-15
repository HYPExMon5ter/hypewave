//! A backup can describe audio values, never arbitrary OBS requests or input settings.
use super::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) const MAX_SOURCES: usize = 128;
const MAX_BYTES: u64 = 1024 * 1024;
pub(super) const SLOTS: [&str; 6] = ["desktop1", "desktop2", "mic1", "mic2", "mic3", "mic4"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) enum Property {
    Device,
    Volume,
    Mute,
    Balance,
    Offset,
    Monitor,
    Tracks,
}
impl Property {
    pub const ALL: [Self; 7] = [
        Self::Device,
        Self::Volume,
        Self::Mute,
        Self::Balance,
        Self::Offset,
        Self::Monitor,
        Self::Tracks,
    ];
    pub fn spec(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Device => (
                "Device",
                "GetInputSettings",
                "SetInputSettings",
                "device_id",
            ),
            Self::Volume => (
                "Volume",
                "GetInputVolume",
                "SetInputVolume",
                "inputVolumeMul",
            ),
            Self::Mute => ("Mute", "GetInputMute", "SetInputMute", "inputMuted"),
            Self::Balance => (
                "Balance",
                "GetInputAudioBalance",
                "SetInputAudioBalance",
                "inputAudioBalance",
            ),
            Self::Offset => (
                "Sync offset",
                "GetInputAudioSyncOffset",
                "SetInputAudioSyncOffset",
                "inputAudioSyncOffset",
            ),
            Self::Monitor => (
                "Monitoring",
                "GetInputAudioMonitorType",
                "SetInputAudioMonitorType",
                "monitorType",
            ),
            Self::Tracks => (
                "Tracks",
                "GetInputAudioTracks",
                "SetInputAudioTracks",
                "inputAudioTracks",
            ),
        }
    }
    pub fn valid(self, v: &Value) -> bool {
        match self {
            Self::Device => v.as_str().is_some_and(valid_text),
            Self::Mute => v.is_boolean(),
            Self::Volume => v.as_f64().is_some_and(|n| (0.0..=20.0).contains(&n)),
            Self::Balance => v.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)),
            Self::Offset => v.as_i64().is_some_and(|n| (-950..=20000).contains(&n)),
            Self::Monitor => matches!(
                v.as_str(),
                Some(
                    "OBS_MONITORING_TYPE_NONE"
                        | "OBS_MONITORING_TYPE_MONITOR_ONLY"
                        | "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT"
                )
            ),
            Self::Tracks => v.as_object().is_some_and(|obj| {
                !obj.is_empty()
                    && obj.iter().all(|(key, value)| {
                        matches!(key.as_str(), "1" | "2" | "3" | "4" | "5" | "6")
                            && value.is_boolean()
                    })
            }),
        }
    }
    pub fn label(self, v: &Value) -> String {
        match self {
            Self::Volume => {
                let n = v.as_f64().unwrap_or_default();
                if n == 0. {
                    "−∞ dB".into()
                } else {
                    format!("{:.1} dB", 20. * n.log10())
                }
            }
            Self::Mute => {
                if v == true {
                    "Muted".into()
                } else {
                    "On".into()
                }
            }
            Self::Balance => format!("{:.0}%", v.as_f64().unwrap_or_default() * 100.),
            Self::Offset => format!("{v} ms"),
            Self::Monitor => match v.as_str() {
                Some("OBS_MONITORING_TYPE_MONITOR_ONLY") => "Monitor only",
                Some("OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT") => "Monitor and output",
                _ => "Off",
            }
            .into(),
            Self::Tracks => {
                let tracks = (1..=6)
                    .filter(|n| v[n.to_string()] == true)
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>();
                if tracks.is_empty() {
                    "None".into()
                } else {
                    tracks.join(", ")
                }
            }
            Self::Device => v.as_str().unwrap_or_default().to_string(),
        }
    }
}
fn valid_text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 1024 && !s.contains('\0')
}

pub(super) fn supports_devices(kind: &str) -> bool {
    matches!(
        kind,
        "wasapi_input_capture"
            | "wasapi_output_capture"
            | "pulse_input_capture"
            | "pulse_output_capture"
            | "coreaudio_input_capture"
            | "coreaudio_output_capture"
            | "alsa_input_capture"
    )
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Source {
    pub name: String,
    pub kind: String,
    pub uuid: Option<String>,
    pub slot: Option<String>,
    pub properties: BTreeMap<Property, Value>,
    pub device_label: Option<String>,
    /// Live hint only. Switching scenes should never be part of a restore.
    #[serde(skip)]
    pub in_program: Option<bool>,
    // Only a freshly queried OBS device list may authorize a reassignment.
    #[serde(skip)]
    pub devices: Vec<(String, String)>,
}
impl Source {
    fn matching_device(&self, saved: &Self, requested: &Value) -> Option<Value> {
        if self.devices.iter().any(|(id, _)| requested == id) {
            return Some(requested.clone());
        }
        let label = saved.device_label.as_ref()?;
        let mut candidates = self.devices.iter().filter(|(_, name)| name == label);
        let (id, _) = candidates.next()?;
        candidates.next().is_none().then(|| json!(id))
    }
    fn display(&self, field: Property, value: &Value) -> String {
        if field == Property::Device {
            if let Some((_, label)) = self.devices.iter().find(|(id, _)| value == id) {
                return label.clone();
            }
        }
        field.label(value)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    pub obs_version: String,
    pub collection: String,
    pub sources: Vec<Source>,
}
impl Snapshot {
    /// Whether a backup of either would hold the same settings. Live hints,
    /// such as the active scene, are not part of a backup.
    pub fn same_settings(&self, other: &Self) -> bool {
        serde_json::to_value(self).ok() == serde_json::to_value(other).ok()
    }
    pub fn validate(&self) -> Result<()> {
        if self.sources.is_empty()
            || self.sources.len() > MAX_SOURCES
            || !valid_text(&self.obs_version)
            || self.collection.len() > 1024
        {
            return Err("Expected an OBS audio backup with 1–128 sources.".into());
        }
        let mut names = HashSet::new();
        let mut slots = HashSet::new();
        let mut uuids = HashSet::new();
        for source in &self.sources {
            if !valid_text(&source.name)
                || !valid_text(&source.kind)
                || !names.insert(&source.name)
                || source
                    .uuid
                    .as_ref()
                    .is_some_and(|id| !valid_text(id) || !uuids.insert(id))
                || source
                    .slot
                    .as_ref()
                    .is_some_and(|slot| !SLOTS.contains(&slot.as_str()) || !slots.insert(slot))
                || source
                    .device_label
                    .as_deref()
                    .is_some_and(|s| !valid_text(s))
                || source.properties.is_empty()
                || source.properties.iter().any(|(k, v)| {
                    !k.valid(v) || (*k == Property::Device && !supports_devices(&source.kind))
                })
            {
                return Err(
                    "The OBS audio backup has invalid or duplicate source settings.".into(),
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Change {
    pub name: String,
    pub uuid: Option<String>,
    pub property: Property,
    pub before: Value,
    pub after: Value,
    pub description: String,
}
impl Change {
    pub fn request(&self) -> (&'static str, Value) {
        let (_, _, method, key) = self.property.spec();
        let mut body = if let Some(uuid) = &self.uuid {
            json!({"inputUuid":uuid})
        } else {
            json!({"inputName":self.name})
        };
        if self.property == Property::Device {
            body["inputSettings"] = json!({"device_id":self.after});
            body["overlay"] = json!(true);
        } else {
            body[key] = self.after.clone();
        }
        (method, body)
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
pub(super) struct Plan {
    pub changes: Vec<Change>,
    pub skipped: Vec<String>,
}
pub(super) fn diff(saved: &Snapshot, live: &Snapshot) -> Result<Plan> {
    saved.validate()?;
    live.validate()?;
    if saved.collection != live.collection {
        return Err("Switch to the saved OBS scene collection before restoring.".into());
    }
    let mut plan = Plan::default();
    for old in &saved.sources {
        let mut matched = live.sources.iter().filter(|s| {
            s.kind == old.kind
                && match &old.slot {
                    Some(slot) => s.slot.as_ref() == Some(slot),
                    None => {
                        s.slot.is_none()
                            && if old.uuid.is_some() && s.uuid.is_some() {
                                old.uuid == s.uuid
                            } else {
                                old.name == s.name
                            }
                    }
                }
        });
        let Some(current) = matched.next() else {
            plan.skipped
                .push(format!("{} · Missing or disabled in OBS", old.name));
            continue;
        };
        if matched.next().is_some() {
            plan.skipped
                .push(format!("{} · More than one matching input", old.name));
            continue;
        }
        for (&key, value) in &old.properties {
            let (label, ..) = key.spec();
            let Some(before) = current.properties.get(&key) else {
                plan.skipped
                    .push(format!("{} · {label} unavailable", current.name));
                continue;
            };
            if before == value {
                continue;
            }
            let after = if key == Property::Device {
                let Some(id) = current.matching_device(old, value) else {
                    plan.skipped.push(format!(
                        "{} · No unique match for the saved device",
                        current.name
                    ));
                    continue;
                };
                id
            } else {
                value.clone()
            };
            if *before == after
                || (matches!(key, Property::Volume | Property::Balance)
                    && (before.as_f64().unwrap() - after.as_f64().unwrap()).abs() < 0.0001)
            {
                continue;
            }
            let description = format!(
                "{label} · {} → {}",
                current.display(key, before),
                current.display(key, &after)
            );
            plan.changes.push(Change {
                name: current.name.clone(),
                uuid: current.uuid.clone(),
                property: key,
                before: before.clone(),
                after,
                description,
            });
        }
    }
    Ok(plan)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Backup {
    version: u8,
    pub saved_at: u64,
    pub name: String,
    pub automatic: bool,
    pub snapshot: Snapshot,
}
#[derive(Clone)]
pub(super) struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub saved_at: u64,
    pub automatic: bool,
    pub count: usize,
}
pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl Backup {
    pub fn new(snapshot: Snapshot, name: &str, automatic: bool) -> Self {
        Self {
            version: 1,
            saved_at: now(),
            name: name.to_string(),
            automatic,
            snapshot,
        }
    }
    fn validate(&self) -> Result<()> {
        if self.version != 1 || !valid_text(&self.name) || self.name.len() > 128 {
            return Err("Use an OBS audio backup with a short name.".into());
        }
        self.snapshot.validate()
    }
    pub fn load(path: &Path) -> Result<Self> {
        let mut data = Vec::new();
        fs::File::open(path)
            .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut data))
            .map_err(|e| e.to_string())?;
        if data.len() as u64 > MAX_BYTES {
            return Err("This OBS audio backup exceeds 1 MiB.".into());
        }
        let doc: Self = serde_json::from_slice(&data)
            .map_err(|_| "Expected a HYPEWave OBS audio backup.".to_string())?;
        doc.validate()?;
        Ok(doc)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if data.len() as u64 > MAX_BYTES {
            return Err("This OBS audio backup exceeds 1 MiB.".into());
        }
        let parent = path.parent().ok_or("Choose a backup folder.")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        file.write_all(&data)
            .and_then(|_| file.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        file.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn store(&self, dir: &Path) -> Result<()> {
        self.save(&dir.join(format!(
            "obs-{}-{}.json",
            self.saved_at,
            uuid::Uuid::new_v4()
        )))?;
        // Keep recent automatic snapshots, never prune manual or pre-restore backups.
        if self.automatic {
            for entry in list(dir)?.into_iter().filter(|e| e.automatic).skip(10) {
                fs::remove_file(entry.path).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}
pub(super) fn list(dir: &Path) -> Result<Vec<Entry>> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut result = vec![];
    for file in fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        let path = file.path();
        if !file.file_type().is_ok_and(|ty| ty.is_file())
            || !file.file_name().to_string_lossy().starts_with("obs-")
            || path.extension().is_none_or(|e| e != "json")
        {
            continue;
        }
        if let Ok(doc) = Backup::load(&path) {
            result.push(Entry {
                path,
                name: doc.name,
                saved_at: doc.saved_at,
                automatic: doc.automatic,
                count: doc.snapshot.sources.len(),
            });
        }
    }
    result.sort_by_key(|e| std::cmp::Reverse(e.saved_at));
    Ok(result)
}
