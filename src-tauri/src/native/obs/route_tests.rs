//! Isolated OBS v5 interop. The test server binds a random port on loopback
//! and owns all the sources. It never discovers or contacts the user's OBS.
use super::{
    client::{self, Obs},
    routing::{apply, inspect, Assignment},
    snapshot::{self, Property},
    Result,
};
use crate::profile::device;
use serde_json::{json, Value};

fn assignments() -> Vec<Assignment> {
    (1..=2)
        .map(|i| Assignment {
            mix: format!("Mix {i}"),
            device: device(
                &format!("wasapi:in-{i}"),
                &format!("Microphone (HYPEWave Cable {i})"),
            ),
            tracks: i,
            managed: 3,
        })
        .collect()
}

struct Fixture {
    active: &'static str,
    tracks: [Value; 2],
    fail: Option<usize>,
    ignore: bool,
    writes: Vec<Value>,
}
impl Default for Fixture {
    fn default() -> Self {
        Self {
            active: "",
            tracks: std::array::from_fn(
                |_| json!({"1":true,"2":true,"3":false,"4":true,"5":false,"6":true}),
            ),
            fail: None,
            ignore: false,
            writes: vec![],
        }
    }
}
impl Fixture {
    fn answer(&mut self, method: &str, data: &Value) -> Result<Option<Value>> {
        let i = usize::from(data["inputName"] == "Replay" || data["inputUuid"] == "replay-id");
        Ok(Some(match method {
            "GetVersion" => json!({"obsVersion":"33.0.3"}),
            "GetInputList" => json!({"inputs":[
                {"inputKind":"wasapi_input_capture","inputName":"Live","inputUuid":"live-id"},
                {"inputKind":"wasapi_input_capture","inputName":"Replay","inputUuid":"replay-id"}
            ]}),
            "GetSceneCollectionList" => json!({"currentSceneCollectionName":"Fixture"}),
            "GetSpecialInputs" => json!({}),
            "GetInputVolume" => json!({"inputVolumeMul":1.}),
            "GetInputMute" => json!({"inputMuted":false}),
            "GetSourceActive" => json!({"videoActive":true}),
            "GetInputAudioBalance" => json!({"inputAudioBalance":0.5}),
            "GetInputAudioSyncOffset" => json!({"inputAudioSyncOffset":0}),
            "GetInputAudioMonitorType" => json!({"monitorType":"OBS_MONITORING_TYPE_NONE"}),
            "GetInputAudioTracks" => json!({"inputAudioTracks":self.tracks[i]}),
            "GetInputSettings" => json!({"inputSettings":{"device_id":format!("in-{}",i+1)}}),
            "GetInputPropertiesListPropertyItems" => json!({"propertyItems":[
                {"itemName":"Microphone (HYPEWave Cable 1)","itemValue":"in-1","itemEnabled":true},
                {"itemName":"Microphone (HYPEWave Cable 2)","itemValue":"in-2","itemEnabled":true}
            ]}),
            "GetRecordStatus" | "GetStreamStatus" | "GetReplayBufferStatus" => {
                if self.active == "unknown" {
                    return Ok(None);
                }
                json!({"outputActive":self.active==method,"outputReconnecting":self.active=="reconnecting"})
            }
            "SetInputAudioTracks" => {
                self.writes.push(data.clone());
                if self.fail == Some(i) {
                    return Ok(None);
                }
                if !self.ignore {
                    for (key, v) in data["inputAudioTracks"].as_object().unwrap() {
                        self.tracks[i][key] = v.clone();
                    }
                }
                Value::Null
            }
            _ => return Err(format!("Unexpected request {method}")),
        }))
    }
}

impl Obs for Fixture {
    fn batch(&mut self, requests: &[(&'static str, Value)]) -> Result<Vec<Option<Value>>> {
        requests
            .iter()
            .map(|(method, data)| self.answer(method, data))
            .collect()
    }
}

#[test]
fn require_unique_native_input_and_complete_track_state() {
    let good = client::capture(&mut Fixture::default()).unwrap();
    assert!(inspect(&good, assignments()).ready());
    for case in [
        "duplicate",
        "wrong-device",
        "no-list",
        "disabled",
        "default",
        "output",
        "partial",
        "missing",
    ] {
        let mut live = good.clone();
        let s = &mut live.sources[0];
        match case {
            "duplicate" => {
                let mut other = s.clone();
                other.name = "Duplicate source".into();
                live.sources.push(other);
            }
            "wrong-device" => {
                s.properties.insert(Property::Device, json!("in-3"));
                s.devices
                    .push(("in-3".into(), s.device_label.clone().unwrap()));
            }
            "no-list" => s.devices.clear(),
            "disabled" => s.devices.retain(|d| d.0 != "in-1"),
            "default" => {
                s.properties.insert(Property::Device, json!("default"));
            }
            "output" => s.kind = "wasapi_output_capture".into(),
            "partial" => {
                s.properties
                    .insert(Property::Tracks, json!({"1":true,"2":true}));
            }
            _ => live.sources.clear(),
        }
        let report = inspect(&live, assignments());
        assert!(!report.ready() && !report.blocked.is_empty(), "{case}");
    }
    let mut live = good;
    live.sources[1].in_program = Some(false);
    live.sources[0]
        .properties
        .insert(Property::Mute, json!(true));
    let mut global = live.sources[1].clone();
    global.kind = "wasapi_output_capture".into();
    global.name = "Desktop Audio".into();
    global.slot = Some("desktop1".into());
    live.sources.push(global);
    assert_eq!(inspect(&live, assignments()).warnings.len(), 3);
}

#[test]
fn wont_apply_during_broadcast_recording_replay_unknown_or_stale_preview() {
    let mut obs = Fixture::default();
    let folder = tempfile::tempdir().unwrap();
    let plan = inspect(&client::capture(&mut obs).unwrap(), assignments());
    for state in [
        "GetStreamStatus",
        "GetRecordStatus",
        "GetReplayBufferStatus",
        "unknown",
        "reconnecting",
    ] {
        obs.active = state;
        assert!(apply(&mut obs, folder.path(), &plan)
            .unwrap_err()
            .contains("stopped"));
    }
    obs.active = "";
    obs.tracks[0]["4"] = json!(false);
    assert!(apply(&mut obs, folder.path(), &plan)
        .unwrap_err()
        .contains("changed"));
    assert!(obs.writes.is_empty());
    assert!(snapshot::list(folder.path()).unwrap().is_empty());
}

#[test]
fn partial_or_unconfirmed_tracks_keep_recovery_copy_and_do_not_retry() {
    for ignore in [true, false] {
        let mut obs = Fixture {
            fail: (!ignore).then_some(1),
            ignore,
            ..Default::default()
        };
        let folder = tempfile::tempdir().unwrap();
        let plan = inspect(&client::capture(&mut obs).unwrap(), assignments());
        assert!(apply(&mut obs, folder.path(), &plan)
            .unwrap_err()
            .contains("may have changed"));
        assert_eq!(obs.writes.len(), 2);
        assert_eq!(snapshot::list(folder.path()).unwrap().len(), 1);
    }
}

#[test]
fn an_unwritable_backup_stops_assignment_before_any_obs_change() {
    let mut obs = Fixture::default();
    let file = tempfile::NamedTempFile::new().unwrap();
    let plan = inspect(&client::capture(&mut obs).unwrap(), assignments());
    assert!(apply(&mut obs, file.path(), &plan).is_err());
    assert!(obs.writes.is_empty());
}

#[test]
fn obs_v5_loopback_applies_only_differences_verifies_and_restores() {
    use std::{net::TcpListener, time::Duration};
    use tungstenite::Message;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let worker = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.set_nodelay(true).unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        let message = |v: Value| Message::text(v.to_string());
        socket
            .send(message(json!({"op":0,"d":{"rpcVersion":1}})))
            .unwrap();
        let init: Value = serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(init["op"], 1);
        assert_eq!(init["d"]["eventSubscriptions"], 0);
        socket
            .send(message(json!({"op":2,"d":{"negotiatedRpcVersion":1}})))
            .unwrap();
        let mut fixture = Fixture::default();
        while let Ok(next) = socket.read() {
            let request: Value = serde_json::from_str(next.to_text().unwrap()).unwrap();
            assert_eq!(request["op"], 8);
            let mut replies = Vec::new();
            for job in request["d"]["requests"].as_array().unwrap() {
                let method = job["requestType"].as_str().unwrap();
                let data = fixture
                    .answer(method, &job["requestData"])
                    .unwrap()
                    .unwrap();
                let status = if method == "GetReplayBufferStatus" {
                    json!({"result":false,"code":604,"comment":"Replay buffer is not available."})
                } else {
                    json!({"result":true,"code":100})
                };
                replies
                    .push(json!({"requestType":method,"requestStatus":status,"responseData":data}));
            }
            socket
                .send(message(
                    json!({"op":9,"d":{"requestId":request["d"]["requestId"],"results":replies}}),
                ))
                .unwrap();
        }
        fixture
    });
    let mut link = client::Connection::connect(port, String::new()).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let before = client::capture(&mut link).unwrap();
    let plan = inspect(&before, assignments());
    let current = apply(&mut link, folder.path(), &plan).unwrap();
    let after = inspect(&current, assignments());
    assert!(after.blocked.is_empty() && after.changes.is_empty() && !after.ready());
    let entries = snapshot::list(folder.path()).unwrap();
    assert_eq!(entries.len(), 1);
    let backup = snapshot::Backup::load(&entries[0].path).unwrap();
    assert_eq!(backup.name, "Before stream setup");
    let diff = snapshot::diff(&backup.snapshot, &current).unwrap();
    assert_eq!(diff.changes.len(), 2);
    client::restore(
        &mut link,
        folder.path(),
        &backup.snapshot,
        &diff,
        &[true, true],
    )
    .unwrap();
    assert_eq!(client::capture(&mut link).unwrap(), before);
    drop(link);
    let fixture = worker.join().unwrap();
    assert_eq!(fixture.writes.len(), 4);
    assert_eq!(
        fixture.writes[0],
        json!({"inputUuid":"live-id","inputAudioTracks":{"2":false}})
    );
    assert_eq!(
        fixture.writes[1],
        json!({"inputUuid":"replay-id","inputAudioTracks":{"1":false}})
    );
}
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires scripts/test-linux-streaming.sh with a private network namespace and dedicated OBS"]
fn isolated_obs_records_live_and_clean_feeds() {
    use hypewave::dsp;
    use std::{env, fs, thread::sleep, time::Duration};
    let tmp = env::var("HYPEWAVE_OBS_TEST").unwrap();
    assert!(tmp
        .strip_prefix("/tmp/hypewave-test-obs-")
        .is_some_and(|id| id.len() == 8 && id.bytes().all(|v| v.is_ascii_alphanumeric())));
    assert_eq!(env::var("HOME").unwrap(), tmp);
    assert_eq!(
        env::var("PULSE_SERVER").unwrap(),
        format!("unix:{tmp}/pulse/native")
    );
    assert_ne!(
        fs::read_link("/proc/self/ns/net")
            .unwrap()
            .to_string_lossy(),
        env::var("HYPEWAVE_ORIGINAL_NETNS").unwrap()
    );
    let interfaces = fs::read_to_string("/proc/net/dev").unwrap();
    assert_eq!(
        interfaces
            .lines()
            .skip(2)
            .map(|s| s.split(':').next().unwrap().trim())
            .collect::<Vec<_>>(),
        vec!["lo"]
    );
    let dir = tempfile::tempdir_in(&tmp).unwrap();
    let (p, targets) = crate::broadcast::isolated_stream_fixture();
    let session = hypewave::engine::Session::start(p.plan(None)).unwrap();
    let music = (0..20 * dsp::RATE)
        .map(|n| {
            let value = 0.31
                * ((n % dsp::RATE) as f32 * 880. * std::f32::consts::TAU / dsp::RATE as f32).sin();
            [value, value]
        })
        .collect::<Vec<_>>();
    session.play(Some((1, music.into(), false))).unwrap();
    sleep(Duration::from_millis(650));
    let mut link = client::Connection::connect(47193, "local-fixture".into()).unwrap();
    let before = client::capture(&mut link).unwrap();
    assert_eq!(before.collection, "HYPEWave Lab");
    let before = if env::var_os("HYPEWAVE_LAB_EMPTY").is_some() {
        assert!(before.sources.is_empty());
        let missing = inspect(&before, targets.clone());
        let request = super::add_sources::preview(&mut link, &missing).unwrap();
        assert_eq!(request.scene, "Blank");
        assert_eq!(request.missing.len(), 2);
        let added = super::add_sources::add(&mut link, &request).unwrap();
        let ready = inspect(&added, targets.clone());
        assert!(ready.blocked.is_empty() && ready.changes.is_empty());
        assert!(super::add_sources::add(&mut link, &request).is_err());
        // Simulate a user having selected every track. Exercise recovery on
        // new scene sources as well as existing global devices.
        let requests = added
            .sources
            .iter()
            .map(|s| {
                (
                    "SetInputAudioTracks",
                    json!({
                        "inputName":s.name,"inputAudioTracks":{"1":true,"2":true}
                    }),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(requests.len(), 2);
        assert!(link.batch(&requests).unwrap().iter().all(Option::is_some));
        eprintln!("Created two sources from a blank scene and rejected a repeated preview.");
        client::capture(&mut link).unwrap()
    } else {
        before
    };
    assert_eq!(before.sources.len(), 2);
    let plan = inspect(&before, targets.clone());
    eprintln!(
        "OBS {} · {:?} · {:?}",
        before.obs_version, plan.matched, plan.blocked
    );
    assert!(plan.ready());
    let current = apply(&mut link, dir.path(), &plan).unwrap();
    let checked = inspect(&current, targets);
    assert!(checked.changes.is_empty() && checked.blocked.is_empty());
    assert!(link.batch(&[("StartRecord", json!({}))]).unwrap()[0].is_some());
    sleep(Duration::from_secs(5));
    let active = link.batch(&[("GetRecordStatus", json!({}))]).unwrap();
    let saved = link.batch(&[("StopRecord", json!({}))]).unwrap();
    let path = saved[0].as_ref().unwrap()["outputPath"].as_str().unwrap();
    assert!(path.starts_with(&format!("{tmp}/records/")));
    assert_eq!(active[0].as_ref().unwrap()["outputActive"], true);
    let status = session.status();
    assert!(status.running && status.clips == [1] && status.fault.is_none());
    assert!(status.device_faults.is_empty());
    for _ in 0..100 {
        let status = link.batch(&[("GetRecordStatus", json!({}))]).unwrap();
        if status[0]
            .as_ref()
            .is_some_and(|s| s["outputActive"] == false)
            && fs::metadata(path).is_ok_and(|stat| stat.len() > 0)
        {
            break;
        }
        sleep(Duration::from_millis(100));
    }
    assert!(
        fs::metadata(path).is_ok_and(|stat| stat.len() > 0),
        "OBS did not write a recording"
    );
    let backup = snapshot::Backup::load(&snapshot::list(dir.path()).unwrap()[0].path).unwrap();
    let diff = snapshot::diff(&backup.snapshot, &current).unwrap();
    assert_eq!(diff.changes.len(), 2);
    client::restore(
        &mut link,
        dir.path(),
        &backup.snapshot,
        &diff,
        &[true, true],
    )
    .unwrap();
    assert_eq!(client::capture(&mut link).unwrap(), before);
    eprintln!("Saved two-track test file and restored both OBS inputs.");
}
#[derive(Default)]
struct Scene {
    obs: Fixture,
    sources: Vec<String>,
    enabled: Vec<bool>,
    fail: &'static str,
}

impl Scene {
    fn answer(&mut self, method: &str, data: &Value) -> Result<Option<Value>> {
        let i = usize::from(data["inputName"] == "HYPEWave · Mix 2");
        Ok(Some(match method {
            "GetInputList" => json!({"inputs":self.sources.iter().map(|s|
                json!({"inputName":s,"inputKind":"wasapi_input_capture"})
            ).collect::<Vec<_>>()}),
            "GetCurrentProgramScene" => {
                json!({"sceneName":if self.fail=="moved" {"Other"}else{"Game"},"sceneUuid":"game-id"})
            }
            "GetInputKindList" => json!({"inputKinds":["wasapi_input_capture"]}),
            "CreateInput" => {
                if self.fail == "second" && i == 1 {
                    return Ok(None);
                }
                assert_eq!(data["sceneItemEnabled"], false);
                assert_eq!(data["inputSettings"]["device_id"], format!("in-{}", i + 1));
                assert_eq!(data["sceneName"], "Game");
                assert_eq!(data["inputKind"], "wasapi_input_capture");
                self.sources
                    .push(data["inputName"].as_str().unwrap().to_owned());
                self.enabled.push(false);
                json!({"sceneItemId":i+1})
            }
            "GetSceneItemList" => {
                json!({"sceneItems":self.sources.iter().enumerate().map(|(i,name)|
                json!({"sceneItemId":i+1,"sourceName":if self.fail=="renamed" {"Changed"}else{name},"sceneItemEnabled":self.enabled[i]})
            ).collect::<Vec<_>>()})
            }
            "SetSceneItemEnabled" => {
                let j = data["sceneItemId"].as_u64().unwrap() as usize - 1;
                assert_eq!(data["sceneItemEnabled"], true);
                assert_eq!(self.obs.tracks[j][(j + 1).to_string()], true);
                assert_eq!(
                    self.obs.tracks[j]
                        .as_object()
                        .unwrap()
                        .values()
                        .filter(|v| **v == true)
                        .count(),
                    1
                );
                self.enabled[j] = true;
                Value::Null
            }
            "GetInputSettings" if self.fail == "wrong input" => {
                json!({"inputSettings":{"device_id":"default"}})
            }
            "GetStreamStatus" if self.fail == "started" && !self.sources.is_empty() => {
                json!({"outputActive":true})
            }
            _ => {
                let mut args = data.clone();
                if args.get("inputName").is_some() {
                    args["inputName"] = json!(if i == 0 { "Live" } else { "Replay" })
                }
                return self.obs.answer(method, &args);
            }
        }))
    }
}

impl Obs for Scene {
    fn batch(&mut self, requests: &[(&'static str, Value)]) -> Result<Vec<Option<Value>>> {
        requests
            .iter()
            .map(|(method, data)| self.answer(method, data))
            .collect()
    }
}

#[test]
fn new_cable_inputs_start_hidden_and_are_verified_before_enabling() {
    use super::add_sources;
    let mut obs = Scene::default();
    let empty = client::capture(&mut obs).unwrap();
    let missing = inspect(&empty, assignments());
    let preview = add_sources::preview(&mut obs, &missing).unwrap();
    assert!(obs.sources.is_empty());
    assert_eq!(preview.missing.len(), 2);
    let updated = add_sources::add(&mut obs, &preview).unwrap();
    assert_eq!(obs.enabled, [true, true]);
    assert_eq!(obs.sources, ["HYPEWave · Mix 1", "HYPEWave · Mix 2"]);
    let report = inspect(&updated, assignments());
    assert!(report.blocked.is_empty() && report.changes.is_empty());
    assert!(add_sources::add(&mut obs, &preview).is_err());
    assert_eq!(obs.sources.len(), 2);
}

#[test]
fn refuse_new_sources_on_scene_change_or_active_stream_and_keep_incomplete_inputs_hidden() {
    use super::add_sources;
    for failure in [
        "moved",
        "active",
        "started",
        "wrong input",
        "renamed",
        "second",
        "no track response",
    ] {
        let mut obs = Scene::default();
        let missing = inspect(&client::capture(&mut obs).unwrap(), assignments());
        let preview = add_sources::preview(&mut obs, &missing).unwrap();
        obs.fail = failure;
        if failure == "active" {
            obs.obs.active = "GetRecordStatus";
        }
        if failure == "no track response" {
            obs.obs.ignore = true;
        }
        assert!(add_sources::add(&mut obs, &preview).is_err(), "{failure}");
        if matches!(failure, "active" | "moved") {
            assert!(obs.sources.is_empty());
        }
        assert!(obs.enabled.iter().all(|v| !*v), "{failure}");
    }
}
