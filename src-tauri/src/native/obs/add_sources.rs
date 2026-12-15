//! Optional scene setup for OBS. Only create missing input captures. A newly
//! added source stays hidden until its native device and tracks read back.
use super::{
    client::{self, Obs},
    routing::{self, Assignment, Report},
    snapshot::{Property, Snapshot},
    Result,
};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Preview {
    pub scene: String,
    pub(super) scene_uuid: Option<String>,
    pub report: Report,
    pub missing: Vec<Assignment>,
}

fn kind(device_id: &str) -> Option<(&'static str, &str)> {
    let (backend, id) = device_id.split_once(':')?;
    if id.is_empty() || id.eq_ignore_ascii_case("default") {
        return None;
    }
    Some((
        match backend {
            "wasapi" => "wasapi_input_capture",
            "coreaudio" => "coreaudio_input_capture",
            "pulseaudio" | "pipewire" => "pulse_input_capture",
            _ => return None,
        },
        id,
    ))
}
pub(super) fn label(target: &Assignment) -> String {
    format!("HYPEWave · {}", target.mix)
}

fn scene(obs: &mut impl Obs) -> Result<(String, Option<String>)> {
    let values = obs.batch(&[("GetCurrentProgramScene", json!({}))])?;
    let Some(Some(value)) = values.first() else {
        return Err("Choose a scene in OBS first.".into());
    };
    let name = value["sceneName"]
        .as_str()
        .or_else(|| value["currentProgramSceneName"].as_str())
        .filter(|s| !s.trim().is_empty() && s.len() <= 1024)
        .ok_or("Choose a scene in OBS first.")?;
    let uuid = value["sceneUuid"]
        .as_str()
        .or_else(|| value["currentProgramSceneUuid"].as_str());
    Ok((name.into(), uuid.map(str::to_owned)))
}

pub(super) fn preview(obs: &mut impl Obs, report: &Report) -> Result<Preview> {
    let current = client::capture(obs)?;
    if report.targets.is_empty()
        || report.targets.len() > 2
        || current.collection.trim().is_empty()
        || routing::inspect(&current, report.targets.clone()) != *report
    {
        return Err(
            "Refresh OBS before adding new sources. The scene collection or audio changed.".into(),
        );
    }
    let (scene, scene_uuid) = scene(obs)?;
    let kinds = obs.batch(&[("GetInputKindList", json!({"unversioned":true}))])?;
    let kinds = kinds
        .first()
        .and_then(Option::as_ref)
        .and_then(|v| v["inputKinds"].as_array())
        .ok_or("OBS did not list its audio inputs. Use the manual steps.")?;
    let mut missing = vec![];
    for target in &report.targets {
        if routing::inspect(&current, vec![target.clone()])
            .blocked
            .is_empty()
        {
            continue;
        }
        let (capture, id) =
            kind(&target.device.id).ok_or("Use the manual steps for this device.")?;
        if !kinds.iter().any(|v| v == capture) {
            return Err("OBS does not offer this audio input type. Try the manual steps.".into());
        }
        let name = label(target);
        if name.len() > 250 || !crate::broadcast::known_input(&target.device) {
            return Err("Use the manual steps for a custom cable or a long mix name.".into());
        }
        if current.sources.iter().any(|s| {
            s.name == name
                || s.properties
                    .get(&Property::Device)
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.eq_ignore_ascii_case(id))
        }) || missing
            .iter()
            .any(|x| label(x) == name || x.device.id == target.device.id)
        {
            return Err(format!(
                "{} or its device is already in OBS. Check existing sources before adding another.",
                name
            ));
        }
        let mut new = target.clone();
        // Newly created inputs have no existing track preferences to preserve.
        new.managed = 0b111111;
        missing.push(new);
    }
    if missing.is_empty() {
        return Err("The sources are already in OBS. Refresh to check their tracks.".into());
    }
    Ok(Preview {
        scene,
        scene_uuid,
        report: report.clone(),
        missing,
    })
}

const PARTIAL:&str="OBS could not confirm setup. Some new HYPEWave sources may be hidden or incomplete. Check Sources in the selected scene, remove any incomplete additions and refresh OBS.";

fn check_items(obs: &mut impl Obs, p: &Preview, ids: &[i64], enabled: bool) -> Result<()> {
    if scene(obs)? != (p.scene.clone(), p.scene_uuid.clone()) {
        return Err(PARTIAL.into());
    }
    let data = obs.batch(&[("GetSceneItemList", json!({"sceneName":p.scene}))])?;
    let items = data
        .first()
        .and_then(Option::as_ref)
        .and_then(|r| r["sceneItems"].as_array())
        .ok_or(PARTIAL)?;
    for (target, id) in p.missing.iter().zip(ids) {
        if !items.iter().any(|item| {
            item["sceneItemId"] == *id
                && item["sourceName"] == label(target)
                && item["sceneItemEnabled"] == enabled
        }) {
            return Err(PARTIAL.into());
        }
    }
    Ok(())
}

fn check_tracks(obs: &mut impl Obs, p: &Preview) -> Result<(Snapshot, Report)> {
    let live = client::capture(obs)?;
    let check = routing::inspect(&live, p.missing.clone());
    if check.collection != p.report.collection
        || !check.blocked.is_empty()
        || p.missing.iter().any(|target| {
            let (_, id) = kind(&target.device.id).unwrap();
            !live.sources.iter().any(|s| {
                s.name == label(target)
                    && s.properties.get(&Property::Device).and_then(Value::as_str) == Some(id)
            })
        })
    {
        return Err(PARTIAL.into());
    }
    Ok((live, check))
}

pub(super) fn add(obs: &mut impl Obs, expected: &Preview) -> Result<Snapshot> {
    if preview(obs, &expected.report)? != *expected {
        return Err("The OBS scene changed. Preview these sources again.".into());
    }
    routing::check_idle(obs)?;
    create_disabled_then_enable(obs, expected).map_err(|_| PARTIAL.into())
}

fn create_disabled_then_enable(obs: &mut impl Obs, p: &Preview) -> Result<Snapshot> {
    let mut ids = Vec::new();
    for target in &p.missing {
        let (input_kind, id) = kind(&target.device.id).ok_or(PARTIAL)?;
        let response = obs.batch(&[(
            "CreateInput",
            json!({
                "sceneName":p.scene,"inputName":label(target),"inputKind":input_kind,
                "inputSettings":{"device_id":id},"sceneItemEnabled":false
            }),
        )])?;
        let item = response
            .first()
            .and_then(Option::as_ref)
            .and_then(|item| item["sceneItemId"].as_i64())
            .filter(|&i| i >= 0)
            .ok_or(PARTIAL)?;
        ids.push(item);
    }
    check_items(obs, p, &ids, false)?;
    let (_, check) = check_tracks(obs, p)?;
    if !check.changes.is_empty() {
        let tracks = check
            .changes
            .iter()
            .map(|c| c.request())
            .collect::<Vec<_>>();
        let result = obs.batch(&tracks)?;
        if result.len() != tracks.len()
            || result.iter().any(Option::is_none)
            || !check_tracks(obs, p)?.1.changes.is_empty()
        {
            return Err(PARTIAL.into());
        }
    }
    check_items(obs, p, &ids, false)?;
    routing::check_idle(obs)?;
    let enable = ids
        .iter()
        .map(|id| {
            (
                "SetSceneItemEnabled",
                json!({
                    "sceneName":p.scene,"sceneItemId":id,"sceneItemEnabled":true,
                }),
            )
        })
        .collect::<Vec<_>>();
    let result = obs.batch(&enable)?;
    if result.len() != enable.len() || result.iter().any(Option::is_none) {
        return Err(PARTIAL.into());
    }
    check_items(obs, p, &ids, true)?;
    let (updated, check) = check_tracks(obs, p)?;
    if !check.changes.is_empty() {
        return Err(PARTIAL.into());
    }
    Ok(updated)
}
