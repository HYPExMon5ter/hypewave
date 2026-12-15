//! Only the cable sources and numbered tracks in the reviewed plan can change.
//! OBS source properties are shared across scenes in the current collection.
use super::{
    client::{self, Obs},
    snapshot::{Backup, Change, Property, Snapshot, Source},
    Device, Path, Result,
};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Assignment {
    pub mix: String,
    pub device: Device,
    pub tracks: u8,
    pub managed: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Report {
    pub targets: Vec<Assignment>,
    pub collection: String,
    pub matched: Vec<String>,
    pub blocked: Vec<String>,
    pub warnings: Vec<String>,
    pub changes: Vec<Change>,
    bindings: Vec<(String, Option<String>, String, Value)>,
}

fn matches_input(device: &Device, source: &Source) -> bool {
    if !matches!(
        source.kind.as_str(),
        "wasapi_input_capture"
            | "coreaudio_input_capture"
            | "pulse_input_capture"
            | "alsa_input_capture"
    ) {
        return false;
    }
    let Some(id) = source
        .properties
        .get(&Property::Device)
        .and_then(Value::as_str)
    else {
        return false;
    };
    if id.eq_ignore_ascii_case("default") || id.is_empty() {
        return false;
    }
    // CPAL serializes the backend followed by ':' and the native device ID.
    // Do not match by a friendly name, which users can duplicate or change.
    let key = device
        .id
        .split_once(':')
        .map_or(device.id.as_str(), |(_, key)| key);
    let same = if source.kind == "wasapi_input_capture" {
        key.eq_ignore_ascii_case(id)
    } else {
        key == id
    };
    same && source.devices.iter().filter(|(v, _)| v == id).count() == 1
}

fn on_output(s: &Source) -> bool {
    s.properties.get(&Property::Mute) != Some(&Value::Bool(true))
        && s.properties.get(&Property::Volume).and_then(Value::as_f64) != Some(0.)
        && s.properties.get(&Property::Monitor).and_then(Value::as_str)
            != Some("OBS_MONITORING_TYPE_MONITOR_ONLY")
}

pub(super) fn inspect(live: &Snapshot, targets: Vec<Assignment>) -> Report {
    let mut report = Report {
        collection: live.collection.clone(),
        targets,
        matched: vec![],
        blocked: vec![],
        warnings: vec![],
        changes: vec![],
        bindings: vec![],
    };
    for target in &report.targets {
        let device = &target.device;
        let mut found = live.sources.iter().filter(|s| matches_input(device, s));
        let Some(s) = found.next() else {
            report.blocked.push(format!("Missing {}. Preview new sources below or add an Audio Input Capture by hand and refresh. Pick the named device instead of Default.",device.name));
            continue;
        };
        let name = &s.name;
        if found.next().is_some() || report.bindings.iter().any(|b| &b.0 == name) {
            report.blocked.push(format!(
                "{} appears more than once. Use a single source for this cable and refresh.",
                device.name
            ));
            continue;
        }
        let Some(before) = s
            .properties
            .get(&Property::Tracks)
            .filter(|v| (1..=6).all(|n| v[n.to_string()].is_boolean()))
        else {
            report.blocked.push(format!("OBS did not report all six tracks for {name}. Use Advanced Audio Properties in OBS."));
            continue;
        };
        report
            .bindings
            .push((name.clone(), s.uuid.clone(), s.kind.clone(), before.clone()));
        if s.in_program == Some(false) {
            report.warnings.push(format!("{name} is outside the current program. Show it in Sources or add the existing source to your active scene."));
        }
        if !on_output(s) {
            report.warnings.push(format!(
                "Check {name} in OBS. Unmute it, raise its volume and turn off Monitor Only."
            ));
        }
        let mut after = before.clone();
        for n in 1..=6 {
            let bit = 1 << (n - 1);
            if target.managed & bit != 0 {
                after[n.to_string()] = Value::Bool(target.tracks & bit != 0);
            }
        }
        let tracks = Property::Tracks;
        let label = if before == &after {
            format!("{} · tracks {} match", name, tracks.label(before))
        } else {
            let description = format!(
                "{} · tracks {} → {}",
                name,
                tracks.label(before),
                tracks.label(&after)
            );
            report.changes.push(Change {
                name: name.clone(),
                uuid: s.uuid.clone(),
                property: tracks,
                before: before.clone(),
                after,
                description: description.clone(),
            });
            description
        };
        report.matched.push(format!("{}  ·  {label}", device.name));
    }
    for source in &live.sources {
        if source.slot.is_some()
            && on_output(source)
            && !report.bindings.iter().any(|b| b.0 == source.name)
        {
            report.warnings.push(format!(
                "{} is also on. Check for duplicate sound in OBS.",
                source.name
            ));
        }
    }
    report
}

impl Report {
    pub fn ready(&self) -> bool {
        self.blocked.is_empty()
            && !self.changes.is_empty()
            && self.bindings.len() == self.targets.len()
    }
}

pub(super) fn check_idle(obs: &mut impl Obs) -> Result<()> {
    let requests = [
        ("GetStreamStatus", json!({})),
        ("GetRecordStatus", json!({})),
        ("GetReplayBufferStatus", json!({})),
    ];
    let statuses = obs.batch(&requests)?;
    if statuses.len() != requests.len()
        || statuses.iter().any(|status| {
            !status
                .as_ref()
                .is_some_and(|s| s["outputActive"] == false && s["outputReconnecting"] != true)
        })
    {
        return Err("Check that streaming, recording and Replay Buffer are stopped in OBS. Refresh before applying tracks.".into());
    }
    Ok(())
}

pub(super) fn apply(obs: &mut impl Obs, dir: &Path, preview: &Report) -> Result<Snapshot> {
    if !preview.ready() {
        return Err("Refresh OBS and review the cable sources first.".into());
    }
    let current = client::capture(obs)?;
    if inspect(&current, preview.targets.clone()) != *preview {
        return Err(
            "The OBS sources changed. Refresh OBS and review the new track settings.".into(),
        );
    }
    check_idle(obs)?;
    Backup::new(current, "Before stream setup", false).store(dir)?;
    // OBS v5 preserves omitted keys. Never write a track outside this plan.
    let requests = preview
        .changes
        .iter()
        .map(|change| {
            let (name, mut data) = change.request();
            if let Some(tracks) = data["inputAudioTracks"].as_object_mut() {
                tracks.retain(|key, v| *v != change.before[key]);
            }
            (name, data)
        })
        .collect::<Vec<_>>();
    let uncertain="OBS may have changed some tracks. Refresh OBS and check Advanced Audio Properties. The previous settings are in OBS audio backups.";
    let result = obs.batch(&requests).map_err(|_| uncertain)?;
    let updated = client::capture(obs).map_err(|_| uncertain)?;
    let check = inspect(&updated, preview.targets.clone());
    let same_inputs = check.collection == preview.collection
        && check.bindings.len() == preview.bindings.len()
        && check.bindings.iter().zip(&preview.bindings).all(|(a, b)| {
            a.0 == b.0
                && a.1 == b.1
                && a.2 == b.2
                && &a.3
                    == preview
                        .changes
                        .iter()
                        .find(|c| c.name == b.0)
                        .map_or(&b.3, |c| &c.after)
        });
    if !same_inputs
        || !check.blocked.is_empty()
        || !check.changes.is_empty()
        || result.len() != requests.len()
        || result.iter().any(Option::is_none)
    {
        return Err(uncertain.into());
    }
    Ok(updated)
}
