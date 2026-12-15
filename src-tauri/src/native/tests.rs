use super::*;
use hypewave::{archive::Document, audio::Inventory, board::Bank};
use serde_json::json;
fn mock() -> Studio {
    let mut s = Studio::default();
    s.simulated = true;
    s.status.running = true;
    s
}
fn same(a: &Profile, b: &Profile) {
    assert!(a == b, "Profiles differ")
}
#[test]
fn layouts_and_routing_preserve_the_vod_split() {
    for layout in [
        Layout::Board,
        Layout::Everyday,
        Layout::Stream,
        Layout::Default,
    ] {
        let mut p = Profile::new(layout);
        p.validate().unwrap();
        p.add(false);
        p.add(true);
        p.validate().unwrap();
        p.remove(true, p.mixes.len() - 1).unwrap();
        p.remove(false, p.channels.len() - 1).unwrap();
        p.validate().unwrap();
        if layout == Layout::Stream {
            let music = p.channels.iter().find(|c| c.is_music()).unwrap();
            assert!(music.sends[1].is_some() && music.sends[2].is_none());
            assert!(p.music_warning().is_none());
            p.channels[3].sends[2] = Some(level(1.));
            assert!(p.music_warning().is_some());
            p.channels[3].sends[2].as_mut().unwrap().mute = true;
            assert!(p.music_warning().is_none());
            for c in &p.channels[..2] {
                assert!(c.sends[1].is_some() && c.sends[2].is_some())
            }
        }
    }
}
#[test]
fn invalid_edits_leave_previous_routes_active() {
    let mut s = mock();
    let before = s.p().clone();
    let mut bad = before.clone();
    bad.channels[0].sends.pop();
    assert!(s.apply(bad, Edit::Layout).is_err());
    let mut bad = before.clone();
    bad.auto.rules.remove("games");
    assert!(s.apply(bad, Edit::Layout).is_err());
    let mut bad = before.clone();
    bad.channels[0].bus.devices.push(board());
    assert!(s.apply(bad, Edit::Sources(0)).is_err());
    let mut bad = before.clone();
    bad.mixes[0].devices.push(device("out", "Out"));
    bad.monitor = Some(device("out", "Out"));
    assert!(s.apply(bad, Edit::Outputs).is_err());
    same(s.p(), &before);
    assert!(s.status.running);
}
#[test]
fn control_and_gui_share_a_mixer_and_reject_ambiguous_edits() {
    let mut s = mock();
    let send = json!({"action":"route","channel":"Microphone","mix":"Personal Mix","connected":true,"mute":true,"gain":0.5});
    let order = || serde_json::from_value(send.clone()).unwrap();
    assert!(s.order(order(), 0).is_err());
    assert!(s.p().channels[0].sends[0].is_none());
    s.order(order(), u64::MAX).unwrap();
    let state = s.snapshot("");
    assert_eq!(state["channels"][0]["sends"][0]["level"]["mute"], true);
    assert_eq!(s.p().channels[0].sends[0].unwrap().gain, 0.5);
    s.w.profile.channels[1].bus.name = "Microphone".into();
    assert!(s.order(order(), u64::MAX).is_err());
}
#[test]
fn detection_respects_opt_in_manual_routes_exclusions_limits_and_stable_targets() {
    let mut p = Profile::default();
    let apps = vec![
        device("app:1", "firefox.exe (100)"),
        device("app:2", "Discord"),
        device("app:3", "spotify"),
    ];
    let count = |p: &Profile| detection::detect(p, &apps).0.into_iter().flatten().count();
    assert_eq!(count(&p), 0);
    p.auto.enabled = true;
    assert_eq!(count(&p), 3);
    p.auto.excluded = "spotify".into();
    p.auto.rules.get_mut("voice").unwrap().enabled = false;
    p.auto.rules.get_mut("browsers").unwrap().target = p.channels[2].uid.clone();
    assert_eq!(detection::detect(&p, &apps).0[2].len(), 1);
    assert_eq!(count(&p), 1);
    p.channels[3].bus.devices.push(apps[0].clone());
    assert_eq!(count(&p), 0);
    p.remove(false, 2).unwrap();
    assert!(p.auto.rules["browsers"].target.is_empty());
    let many = (10..110)
        .map(|n| device(&format!("app:{n}"), "Firefox"))
        .collect::<Vec<_>>();
    let (routes, omitted) = detection::detect(&p, &many);
    assert_eq!(routes.into_iter().flatten().count(), 46);
    assert_eq!(omitted, 54);
}
#[test]
fn backup_is_portable_uses_only_local_plugins_and_preserves_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.hypewave");
    let mut s = mock();
    let mut p = Profile::default();
    p.channels[4]
        .bus
        .devices
        .push(device("app:123", "Firefox (123)"));
    p.channels[0].plugin = Some("/some/folder/Test.vst3".into());
    let value = storage::portable(&p).unwrap();
    assert!(value.get("overlap").is_none());
    assert!(!value.to_string().contains("app:123"));
    assert!(!value.to_string().contains("some/folder"));
    assert_eq!(value["channels"][4]["linked"][0], "Firefox");
    Document {
        board: None,
        mixer: Some(value),
        overlap: false,
    }
    .save(&path)
    .unwrap();
    let data = storage::preview(
        Import::Backup,
        &path,
        &Inventory::default(),
        &["/local/Test.vst3".into()],
    )
    .unwrap();
    let mut others = storage::preview(
        Import::Backup,
        &path,
        &Inventory::default(),
        &["/a/Test.vst3".into(), "/b/Test.vst3".into()],
    )
    .unwrap();
    assert!(!others.profile.take().unwrap().channels[0].inserts[0].active());
    s.w.agent = true;
    s.w.usage = Some(false);
    let mut cautious = mock();
    cautious
        .import(data.clone(), true, BoardAction::Keep, false, false)
        .unwrap();
    assert!(cautious.p().channels[0].inserts[0].bypass);
    assert!(!cautious.p().auto.enabled);
    assert!(cautious.p().plan(None).inputs[0].inserts.is_empty());
    s.import(data, true, BoardAction::Keep, true, true).unwrap();
    assert!(s.p().channels[0].inserts[0].active());
    assert!(s.w.agent && s.w.usage == Some(false));
    assert!(s.p().auto.enabled);
    assert_eq!(
        s.p().channels[0].inserts[0].path.as_deref(),
        Some("/local/Test.vst3")
    );
    assert!(s.last.is_some());
}
#[test]
fn soundboard_only_import_keeps_mixer_and_legacy_board_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("soundboard.hypewave");
    let mut s = mock();
    s.w.profile.compact = true;
    let old = s.p().clone();
    Document {
        board: Some(Bank::default()),
        mixer: None,
        overlap: false,
    }
    .save(&path)
    .unwrap();
    storage::load_board(dir.path()).unwrap();
    let data = storage::preview(Import::Backup, &path, &Inventory::default(), &[]).unwrap();
    s.import(data, false, BoardAction::Append, false, false)
        .unwrap();
    same(s.p(), &old);
    s.w.save(dir.path()).unwrap();
    same(&storage::Workspace::load(dir.path()).unwrap().profile, &old);
    s.w.profile.channels[0].plugin = Some("audition.vst3".into());
    s.w.save(dir.path()).unwrap();
    assert!(storage::Workspace::load(dir.path())
        .unwrap()
        .profile
        .channels[0]
        .plugin
        .is_none());
}
#[test]
fn wave_link_settings_match_monitor_sends_and_plugins() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Settings.json");
    let settings = json!({"General":{"SortedMixList":["b","a"]},"MixerConfiguration":{
 "MixSettings":{"a":{"Name":"Live"},"b":{"Name":"Personal Mix","OutputDevices":[{"FriendlyName":"Headphones","Volume":0.75}]}},
 "InputSettings":{"s":{"InputName":"Music","MasterVolume":0.75,"MixerIds":["b"],"VolumeForMix":{"b":0.45},"MuteForMix":{"b":true},"AudioAppConfigurations":[{"DisplayName":"Player"}],"AudioPluginConfigurations":[{"Name":"Test","FilePath":"./x.vst3","BypassState":true}]}}}});
    std::fs::write(&path, settings.to_string()).unwrap();
    let inv = Inventory {
        outputs: vec![device("out", "Headphones")],
        ..Default::default()
    };
    let data = storage::preview(Import::Wave, &path, &inv, &["/local/x.vst3".into()]).unwrap();
    let p = data.profile.unwrap();
    assert_eq!(p.monitor.as_ref().unwrap().id, "out");
    assert_eq!(p.mixes[0].level, level(1.));
    assert_eq!(p.device_level("out"), level(0.75));
    assert!(p.channels[0].sends[0].unwrap().mute);
    assert_eq!(p.channels[0].linked, ["Player"]);
    assert!(p.channels[0].inserts[0].bypass)
}
#[test]
fn wave_link_keeps_each_device_level_separate_from_mix_master() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Settings.json");
    let settings = json!({
        "MixerConfiguration": {
            "MixSettings": {"a": {
                "Name": "Personal Mix", "Volume": 0.65,
                "OutputDevices": [
                    {"FriendlyName": "Headphones", "Volume": 0.7},
                    {"FriendlyName": "Speakers", "Volume": 0.4, "IsMuted": true},
                    {"FriendlyName": "Meter", "Volume": 1.2}
                ]
            }},
            "InputSettings": {"s": {"InputName": "Music", "MixerIds": ["a"]}}
        }
    });
    std::fs::write(&path, settings.to_string()).unwrap();
    let inv = Inventory {
        outputs: vec![
            device("h", "Headphones"),
            device("s", "Speakers"),
            device("m", "Meter"),
        ],
        ..Default::default()
    };
    let data = storage::preview(Import::Wave, &path, &inv, &[]).unwrap();
    let p = data.profile.unwrap();
    assert_eq!(p.mixes[0].level, level(0.65));
    assert_eq!(p.outputs(0).count(), 3);
    assert_eq!(p.monitor.as_ref().unwrap().id, "h");
    assert_eq!(p.device_level("h"), level(0.7));
    assert_eq!(p.device_level("s").gain, 0.4);
    assert!(p.device_level("s").mute);
    assert_eq!(p.device_level("m"), level(1.));
    assert!(data
        .warnings
        .iter()
        .any(|message| message.contains("limited to 100%")));
}
#[test]
fn native_studio_mixes_synthetic_audio_and_edits_while_running_without_devices() {
    let mut s = Studio::default();
    s.w.profile = Profile::new(Layout::Board);
    s.reconnect();
    s.poll();
    assert!(s.status.running, "{}", s.warning);
    let mut p = s.p().clone();
    p.add(false);
    s.apply(p, Edit::Add).unwrap();
    s.assigned(false, 1, tone(), true).unwrap();
    let mut p = s.p().clone();
    p.channels[1].sends[0] = Some(level(0.4));
    s.apply(p, Edit::Levels).unwrap();
    for _ in 0..120 {
        std::thread::sleep(Duration::from_millis(5));
        s.poll();
        if s.status.peaks.mixes.first().is_some_and(|m| m[0] > 0.) {
            break;
        }
    }
    assert!(s.status.peaks.mixes[0][0] > 0.);
    assert_eq!(s.status.peaks.mixes[1], [0.; 2]);
    let mut p = s.p().clone();
    p.channels[1].effects.high_pass = true;
    p.channels[1].sends[0].as_mut().unwrap().mute = true;
    s.apply(p, Edit::Levels).unwrap();
    let mut p = s.p().clone();
    p.remove(false, 1).unwrap();
    s.apply(p, Edit::Remove(1)).unwrap();
    s.poll();
    assert!(s.status.running);
    s.shutdown();
    s.poll();
    assert!(!s.status.running);
}
#[test]
fn blocked_plugins_are_local_and_never_reenabled_by_reload_or_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = storage::Workspace::default();
    let path = "example.vst3".to_owned();
    workspace.blocked_plugins.push(path.clone());
    let ch = &mut workspace.profile.channels[0];
    ch.inserts.push(Fx::new(path.clone()));
    workspace.save(dir.path()).unwrap();
    let mut loaded = storage::Workspace::load(dir.path()).unwrap();
    assert!(!loaded.profile.channels[0].inserts[0].active());
    assert!(loaded.profile.channels[0].input().inserts.is_empty());
    loaded.profile.channels[0].inserts.push(Fx::new(path));
    loaded.profile.restrict_plugins(&loaded.blocked_plugins);
    assert!(loaded.profile.channels[0].input().inserts.is_empty());
    loaded.profile.restrict_plugins(&[]);
    assert!(loaded.profile.channels[0]
        .inserts
        .iter()
        .all(|fx| fx.reason.is_none() && fx.bypass));
    assert!(!storage::portable(&loaded.profile)
        .unwrap()
        .to_string()
        .contains("blocked_plugins"));
}

#[test]
fn ducking_is_backward_compatible_and_bound_to_channel_ids() {
    let p = Profile::default();
    let mut legacy = serde_json::to_value(&p).unwrap();
    legacy.as_object_mut().unwrap().remove("duckSettings");
    for c in legacy["channels"].as_array_mut().unwrap() {
        c.as_object_mut().unwrap().remove("ducking");
    }
    let mut p: Profile = serde_json::from_value(legacy).unwrap();
    p.validate().unwrap();
    let mic = p.channels[0].uid.clone();
    p.channels[2].ducking = vec![
        None,
        Some(DuckRoute {
            enabled: true,
            triggers: vec![mic],
        }),
    ];
    p.channels.swap(0, 1);
    assert_eq!(p.levels().channels[2].ducking[1].unwrap().triggers, 2);
    p.remove(true, 0).unwrap();
    assert_eq!(p.levels().channels[2].ducking[0].unwrap().triggers, 2);
    p.remove(false, 1).unwrap();
    assert!(p.levels().channels[1].ducking[0].is_none());
    p.validate().unwrap();
}
