use super::{client::*, snapshot::*, Result};
use serde_json::{json, Value};

fn snapshot() -> Snapshot {
    let mut source = Source {
        name: "Mic".into(),
        kind: "wasapi_input_capture".into(),
        slot: Some("mic1".into()),
        device_label: Some("Studio mic".into()),
        ..Default::default()
    };
    source.properties.insert(Property::Volume, json!(0.5));
    source
        .properties
        .insert(Property::Device, json!("device-A"));
    source.properties.insert(Property::Mute, json!(false));
    Snapshot {
        obs_version: "32.0".into(),
        collection: "Live".into(),
        sources: vec![source],
    }
}
#[test]
fn restore_only_selects_unique_device_matches() {
    let saved = snapshot();
    let mut live = saved.clone();
    live.sources[0]
        .properties
        .insert(Property::Device, json!("wrong-id"));
    let unknown = diff(&saved, &live).unwrap();
    assert_eq!(unknown.skipped.len(), 1);
    assert!(unknown.changes.is_empty());
    live.sources[0]
        .devices
        .push(("new-id".into(), "Studio mic".into()));
    let plan = diff(&saved, &live).unwrap();
    assert_eq!(plan.changes.len(), 1);
    assert_eq!(
        plan.changes[0].request(),
        (
            "SetInputSettings",
            json!({"inputName":"Mic","overlay":true,"inputSettings":{"device_id":"new-id"}})
        )
    );
    live.sources[0]
        .devices
        .push(("duplicate".into(), "Studio mic".into()));
    assert!(diff(&saved, &live).unwrap().changes.is_empty());
    live.collection = "Other scene collection".into();
    assert!(diff(&saved, &live).is_err());
}

#[derive(Default)]
struct FakeObs {
    changed: bool,
    fail: bool,
    writes: Vec<(&'static str, Value)>,
}
impl Obs for FakeObs {
    fn batch(&mut self, requests: &[(&'static str, Value)]) -> Result<Vec<Option<Value>>> {
        requests.iter().map(|(name,data)|{
            Ok(Some(match *name {
                "GetVersion"=>json!({"obsVersion":"32.0"}),
                "GetSceneCollectionList"=>json!({"currentSceneCollectionName":"Live"}),
                "GetInputList"=>json!({"inputs":[{"inputName":"Mic","inputKind":"wasapi_input_capture"}]}),
                "GetSpecialInputs"=>json!({"mic1":"Mic"}),
                "GetInputVolume"=>json!({"inputVolumeMul":if self.changed {0.75}else{1.}}),
                "GetInputMute"=>json!({"inputMuted":false}),
                "GetSourceActive"=>json!({"videoActive":true}),
                "GetInputAudioBalance"=>json!({"inputAudioBalance":0.5}),
                "GetInputAudioSyncOffset"=>json!({"inputAudioSyncOffset":20}),
                "GetInputAudioTracks"=>json!({"inputAudioTracks":{"1":true,"2":false}}),
                "GetInputAudioMonitorType"=>json!({"monitorType":"OBS_MONITORING_TYPE_NONE"}),
                "GetInputSettings"=>json!({"inputSettings":{"device_id":"device-A","unrelated":"not audio"}}),
                "GetInputPropertiesListPropertyItems"=>json!({"propertyItems":[{"itemValue":"device-A","itemName":"Studio mic","itemEnabled":true}]}),
                "SetInputVolume"|"SetInputMute"=>{
                    self.writes.push((name,data.clone()));
                    if self.fail {return Ok(None);}
                    Value::Null
                }
                other=>return Err(format!("Unexpected OBS request {other}")),
            }))
        }).collect()
    }
}

#[test]
fn captures_only_audio_rechecks_before_applying_and_saves_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = FakeObs::default();
    let live = capture(&mut fake).unwrap();
    assert_eq!(live.sources[0].properties.len(), 7);
    let json = serde_json::to_string(&live).unwrap();
    assert!(!json.contains("unrelated") && !json.contains("not audio"));
    let mut saved = snapshot();
    saved.sources[0]
        .properties
        .insert(Property::Mute, json!(true));
    let plan = diff(&saved, &live).unwrap();
    assert_eq!(plan.changes.len(), 2);
    fake.changed = true;
    assert!(restore(&mut fake, dir.path(), &saved, &plan, &[true, false]).is_err());
    assert!(fake.writes.is_empty() && list(dir.path()).unwrap().is_empty());
    fake.changed = false;
    restore(&mut fake, dir.path(), &saved, &plan, &[true, false]).unwrap();
    assert_eq!(
        fake.writes,
        vec![(
            "SetInputVolume",
            json!({"inputName":"Mic","inputVolumeMul":0.5})
        )]
    );
    let entries = list(dir.path()).unwrap();
    assert_eq!(entries.len(), 1);
    let file = Backup::load(&entries[0].path).unwrap();
    assert_eq!(file.snapshot.sources[0].properties[&Property::Volume], 1.);
    assert_eq!(file.name, "Before restore");
    fake.fail = true;
    assert!(restore(&mut fake, dir.path(), &saved, &plan, &[true, true])
        .unwrap_err()
        .contains("0 of 2"));
}

#[test]
fn automatic_retention_keeps_manual_and_rejects_bad_values() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..14 {
        let mut file = Backup::new(snapshot(), &format!("Audio {i}"), i != 0);
        file.saved_at = i;
        file.store(dir.path()).unwrap();
    }
    let files = list(dir.path()).unwrap();
    assert_eq!(files.len(), 11);
    assert!(files.iter().any(|f| f.name == "Audio 0" && !f.automatic));
    assert!(files.iter().all(|f| !f.automatic || f.saved_at >= 4));
    for (prop, val) in [
        (Property::Device, json!("")),
        (Property::Volume, json!(23.)),
        (Property::Balance, json!(-0.2)),
        (Property::Offset, json!(50000)),
        (Property::Monitor, json!("invalid")),
        (Property::Mute, json!("false")),
        (Property::Tracks, json!({"7":true})),
    ] {
        let mut bad = snapshot();
        bad.sources[0].properties.insert(prop, val);
        assert!(diff(&bad, &snapshot()).is_err());
    }
}
