//! Launched by check-vst3.ps1. The default path only loads a disposable
//! effect. Optional Windows editor tests auto-close their own helper windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use hypewave::{
    engine::{ChannelEdit, Insert, Session},
    plugins::{self, Chain, Effect},
};
use serde_json::json;
use std::{path::PathBuf, thread, time::Duration};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        EnumThreadWindows, GetClassNameW, GetClientRect, IsWindowVisible, PostMessageW, WM_CLOSE,
    },
};

// Runs only in this fixture's disposable subprocess. Never enumerate desktop
// windows, change settings or send messages to another running application.
fn close_own_editor() {
    unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        if String::from_utf16_lossy(&class[..n]) == "VST3PluginWindow"
            && IsWindowVisible(hwnd).as_bool()
        {
            *(data.0 as *mut HWND) = hwnd;
            return false.into();
        }
        true.into()
    }

    let worker = unsafe { GetCurrentThreadId() };
    thread::spawn(move || {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(90) {
            thread::sleep(Duration::from_millis(25));
            let mut hwnd = HWND::default();
            unsafe {
                let _ = EnumThreadWindows(worker, Some(find), LPARAM(&mut hwnd as *mut _ as isize));
                if !hwnd.is_invalid() {
                    let mut size = RECT::default();
                    if GetClientRect(hwnd, &mut size).is_err() {
                        continue;
                    }
                    let file = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
                        .join("editor-size.txt");
                    std::fs::write(&file, format!("{}x{}", size.right, size.bottom)).unwrap();
                    thread::sleep(Duration::from_millis(650));
                    // A previous instance can disappear while waiting. Only post
                    // to this thread's own current, still-visible editor.
                    let mut current = HWND::default();
                    let _ = EnumThreadWindows(
                        worker,
                        Some(find),
                        LPARAM(&mut current as *mut _ as isize),
                    );
                    if current != hwnd {
                        continue;
                    }
                    std::fs::write(file.with_file_name("editor-close.txt"), "close").unwrap();
                    if PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err() {
                        continue;
                    }
                    if std::env::var_os("HYPEWAVE_FIXTURE_REOPEN").is_none() {
                        return;
                    }
                    thread::sleep(Duration::from_millis(80));
                }
            }
        }
    });
}

fn check_editor(path: &str, synthetic: bool) -> serde_json::Value {
    let unity = json!({"gain": 1.0, "mute": false});
    let info = plugins::parameters(path).unwrap();
    let params = info.as_array().unwrap();
    let param = params
        .iter()
        .find(|p| p["readOnly"] == false && p["steps"] == 0)
        .or_else(|| params.iter().find(|p| p["readOnly"] == false))
        .unwrap();
    let id = param["id"].as_u64().unwrap() as u32;
    let target = if param["steps"] == 0 { 0.75 } else { 0.0 };
    println!("Testing {path}, {} = {target}.", param["name"]);
    let plan = serde_json::from_value(json!({
        "inputs": [{"sources": ["tone"], "inserts": [{"path": path, "parameters": {id.to_string(): target}}]}],
        "outputs": [[]],
        "levels": {
            "channels": [{"level": unity, "sends": [unity], "effects": {}}],
            "masters": [unity]
        }
    })).unwrap();
    let session = Session::start(plan).unwrap();
    let input = session.input_control().unwrap();
    thread::sleep(Duration::from_millis(180));
    let status = session.status();
    assert_eq!(status.plugin_faults, [None]);
    if synthetic {
        assert!((status.peaks.mixes[0][0] - 0.03).abs() < 0.001);
    }
    let start = std::time::SystemTime::now();
    let timing = || {
        let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        let stamp = |name: &str| {
            std::fs::metadata(root.join(name))
                .ok()?
                .modified()
                .ok()?
                .duration_since(start)
                .ok()
        };
        format!(
            "visible at {:?}, close requested at {:?}, finished at {:?}",
            stamp("editor-size.txt"),
            stamp("editor-close.txt"),
            start.elapsed()
        )
    };
    let editor = input.edit_plugin(0, 0).unwrap();
    assert!(input.edit_plugin(0, 0).is_err());
    let (send, receive) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(editor.wait());
    });
    let mut live_edits = 0;
    let mut result = None;
    for tick in 0..240 {
        thread::sleep(Duration::from_millis(50));
        let status = session.status();
        assert!(
            status.running && status.plugin_faults == [None],
            "At tick {tick}, {}, {:?}",
            timing(),
            status.plugin_faults
        );
        if let Ok(saved) = receive.try_recv() {
            result = Some(saved.unwrap_or_else(|e| panic!("{e} {}", timing())));
            break;
        }
        if (status.peaks.mixes[0][0] - 0.015).abs() < 0.001 {
            live_edits += 1;
        }
    }
    let saved = result.expect("Editor failed to close before deadline");
    println!("Editor timing {}", timing());
    let state = saved.state.expect("No component state was saved");
    let dimensions = std::fs::read_to_string(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("editor-size.txt"),
    )
    .unwrap();
    println!(
        "Native editor {path}: {dimensions}, {} bytes of base64 state, overrides {:?}.",
        state.len(),
        saved.parameters
    );
    let restored_parameters = plugins::preset_parameters(path, Some(&state)).unwrap();
    let restored = restored_parameters
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap();
    println!(
        "Controller reports {} = {} ({}).",
        restored["name"], restored["current"], restored["display"]
    );
    if synthetic {
        assert!(
            live_edits >= 9,
            "Only {live_edits} live windows reflected the editor gesture"
        );
        assert_eq!(saved.parameters[&id], 0.25);
        assert_eq!(restored["current"], 0.25);
        assert!(restored["display"].is_string());
    } else {
        assert!(
            (saved.parameters[&id] - target).abs() < 0.001,
            "Configured value changed on close"
        );
        assert!(
            (restored["current"].as_f64().unwrap() - target).abs() < 0.001,
            "The stored value changed on reload"
        );
    }
    if std::env::var_os("HYPEWAVE_FIXTURE_REOPEN").is_some() {
        for iteration in 2..=4 {
            let editor = input
                .edit_plugin_with_scale(0, 0, iteration % 2 == 1)
                .unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            thread::spawn(move || {
                let _ = send.send(editor.wait());
            });
            let again = receive
                .recv_timeout(Duration::from_secs(15))
                .unwrap_or_else(|e| panic!("Reopen {iteration}: {e} {}", timing()))
                .unwrap();
            assert!(again.state.is_some());
            assert!((again.parameters[&id] - target).abs() < 0.001);
            assert_eq!(session.status().plugin_faults, [None]);
            println!("Same live instance reopened {iteration} with its setting intact.");
        }
    }
    // Restore without the parameter map: the sample change must be in the
    // component state itself rather than an accidental later override.
    input
        .edit(ChannelEdit::Effects {
            index: 0,
            plugin: None,
            inserts: vec![Insert {
                path: path.into(),
                state: Some(state.clone()),
                parameters: Default::default(),
            }],
        })
        .unwrap();
    thread::sleep(Duration::from_millis(150));
    session.status();
    thread::sleep(Duration::from_millis(100));
    let status = session.status();
    assert_eq!(status.plugin_faults, [None]);
    if synthetic {
        assert!(
            (status.peaks.mixes[0][0] - 0.010).abs() < 0.001,
            "{:?}",
            status.peaks.mixes
        );
        println!(
            "Live gain received in {live_edits} windows and restored from component state alone."
        );
        let editor = input.edit_plugin(0, 0).unwrap();
        thread::sleep(Duration::from_millis(200));
        input
            .edit(ChannelEdit::Effects {
                index: 0,
                plugin: None,
                inserts: vec![],
            })
            .unwrap();
        assert!(editor.wait().is_err());
        assert!(input.edit_plugin(0, 0).is_err());
        println!("Removing a live insert closed its pending editor without saving stale settings.");
    } else {
        println!(
            "Installed effect reopened from the captured native state without a plugin fault."
        );
    }
    json!({"path":path,"state":state,"parameters":saved.parameters})
}

fn check_crash_recovery(mut insert: serde_json::Value) {
    let path = insert["path"]
        .as_str()
        .unwrap()
        .replace("EditorGain.vst3", "CrashGain.vst3");
    insert["path"] = json!(path);
    let unity = json!({"gain": 1.0, "mute": false});
    let plan = serde_json::from_value(json!({
        "inputs": [{"sources": ["tone"], "inserts": [insert]}],
        "outputs": [[]],
        "levels": {
            "channels": [{"level": unity, "sends": [unity], "effects": {}}],
            "masters": [unity]
        }
    }))
    .unwrap();
    let session = Session::start(plan).unwrap();
    let input = session.input_control().unwrap();
    assert!(input.edit_plugin(0, 0).unwrap().wait().is_err());
    thread::sleep(Duration::from_millis(150));
    let status = session.status();
    assert!(status.running && status.plugin_faults[0].is_some());
    assert!((status.peaks.mixes[0][0] - 0.04).abs() < 0.001);
    let params = plugins::preset_parameters(&path, insert["state"].as_str()).unwrap();
    assert_eq!(params[0]["current"], 0.25);
    input
        .edit(ChannelEdit::Effects {
            index: 0,
            plugin: None,
            inserts: vec![serde_json::from_value(insert).unwrap()],
        })
        .unwrap();
    thread::sleep(Duration::from_millis(100));
    session.status();
    thread::sleep(Duration::from_millis(100));
    let restored = session.status();
    assert_eq!(restored.plugin_faults, [None]);
    assert!((restored.peaks.mixes[0][0] - 0.01).abs() < 0.001);
    println!("Editor crash reported, mixer stayed live, Parameters recovered the prior preset and the original gain was restored.");
}

// The normal Windows EQ path edits the first high-pass filter via Parameters.
// Measure the actual signal before the edit, with the override, and after reset.
fn check_eq_controls(path: &str) -> serde_json::Value {
    let params = plugins::parameters(path).unwrap();
    let frequency = params
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Band 1 Filter Frequency" && p["readOnly"] == false)
        .unwrap();
    let id = frequency["id"].as_u64().unwrap().to_string();
    let labels =
        plugins::editor_parameters(path, None, &[(id.parse().unwrap(), 0.75)].into()).unwrap();
    let rows = labels.as_array().unwrap();
    let value = rows.iter().find(|r| r["id"] == frequency["id"]).unwrap();
    assert_eq!(value["display"], frequency["display"]);
    assert_ne!(value["appliedDisplay"], value["display"]);
    assert!(value["appliedDisplay"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
    let bypass = rows.iter().find(|r| r["name"] == "Bypass").unwrap();
    assert_eq!(bypass["choices"].as_array().unwrap().len(), 2);
    assert_ne!(bypass["choices"][0], bypass["choices"][1]);
    println!(
        "EQ preset label {}, applied {}, bypass choices {}.",
        value["display"], value["appliedDisplay"], bypass["choices"]
    );
    let insert = json!({"path":path,"parameters": {id: 0.75}});
    let unity = json!({"gain":1.0, "mute":false});
    let plan = serde_json::from_value(json!({
        "inputs": [{"sources":["tone"], "inserts":[{"path":path}]}],
        "outputs": [[]],
        "levels": {
            "channels": [{"level":unity, "sends":[unity], "effects":{}}],
            "masters":[unity]
        }
    }))
    .unwrap();
    let session = Session::start(plan).unwrap();
    let input = session.input_control().unwrap();
    let measure = || {
        thread::sleep(Duration::from_millis(300));
        session.status();
        let mut peaks = vec![];
        for _ in 0..9 {
            thread::sleep(Duration::from_millis(50));
            let status = session.status();
            assert!(
                status.running && status.plugin_faults == [None],
                "Mixer fault: {:?}, effect faults: {:?}",
                status.fault,
                status.plugin_faults
            );
            peaks.push(status.peaks.mixes[0][0]);
        }
        peaks.sort_by(f32::total_cmp);
        peaks[4]
    };
    let edit = |data| {
        input
            .edit(ChannelEdit::Effects {
                index: 0,
                plugin: None,
                inserts: vec![serde_json::from_value(data).unwrap()],
            })
            .unwrap();
        measure()
    };
    let dry = measure();
    let filtered = edit(insert.clone());
    let reset = edit(json!({"path":path}));
    println!("Elgato EQ tone peaks, default {dry:.6}, high-pass override {filtered:.6}, reset {reset:.6}.");
    assert!(dry > 0.03 && filtered < dry * 0.1 && (reset - dry).abs() < 0.002);
    insert
}

// Exercise the same full snapshots and parameter overlays saved into a real
// profile, but in a generated plan with no device or persistent profile.
fn check_chain(inserts: &[serde_json::Value], slot: usize) {
    let unity = json!({"gain": 1.0, "mute": false});
    let plan = serde_json::from_value(json!({
        "inputs": [{"sources": ["tone"], "inserts": inserts}],
        "outputs": [[]],
        "levels": {
            "channels": [{"level": unity, "sends": [unity], "effects": {}}],
            "masters": [unity]
        }
    }))
    .unwrap();
    let session = Session::start(plan).unwrap();
    let input = session.input_control().unwrap();
    let opened = std::time::Instant::now();
    let editor = input.edit_plugin(0, slot).unwrap();
    let (send, recv) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(editor.wait());
    });
    let saved = recv
        .recv_timeout(Duration::from_secs(12))
        .unwrap()
        .unwrap_or_else(|e| {
            thread::sleep(Duration::from_millis(120));
            let s = session.status();
            panic!(
                "Chain slot {slot} after {:?}: {e} Faults {:?}, activity {:?}, mixer fault {:?}",
                opened.elapsed(),
                s.plugin_faults,
                s.plugin_activity,
                s.fault
            )
        });
    assert!(saved.state.is_some());
    for (key, value) in inserts[slot]["parameters"].as_object().unwrap() {
        assert!(
            (saved.parameters[&key.parse::<u32>().unwrap()] - value.as_f64().unwrap()).abs()
                < 0.001
        );
    }
    for _ in 0..60 {
        thread::sleep(Duration::from_millis(50));
        let status = session.status();
        assert!(status.running, "{:?}", status.fault);
        assert_eq!(status.plugin_activity[0].len(), inserts.len());
        assert_eq!(status.plugin_faults, [None]);
        assert_eq!(
            (status.dropped, status.underruns, status.glitches),
            (0, 0, 0)
        );
    }
    println!("Restored {} effects together, opened slot {} and ran 3 s of generated tone with no worker faults or mixer losses.", inserts.len(), slot+1);
}

// A caller-paced loop alone cannot catch bursty scheduling in the mixer.
// Send its 0.04-amplitude tone through the real worker, with no device open.
fn check_mixer_pacing(path: &str) {
    let unity = json!({"gain": 1.0, "mute": false});
    let plan = serde_json::from_value(json!({
        "inputs": [{"sources": ["tone"], "plugin": path}],
        "outputs": [[]],
        "levels": {
            "channels": [{"level": unity, "sends": [unity], "effects": {}}],
            "masters": [unity]
        }
    }))
    .unwrap();
    let session = Session::start(plan).unwrap();
    let mut processed = 0;
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(50));
        let status = session.status();
        assert!(status.running, "{:?}", status.fault);
        assert_eq!(status.plugin_faults, [None]);
        if processed > 4 {
            assert_eq!(status.plugin_activity[0], [plugins::Activity::Changed]);
        }
        if status.peaks.mixes[0]
            .iter()
            .all(|p| (0.019..=0.021).contains(p))
        {
            processed += 1;
        }
    }
    assert!(processed >= 24, "half gain in only {processed}/30 windows");
    println!("Mixer delivered half gain in {processed}/30 windows with no plugin faults.");
    let input = session.input_control().unwrap();
    assert!(input.edit_plugin(99, 0).is_err());
    assert!(input.edit_plugin(0, 1).is_err());
    let error = input.edit_plugin(0, 0).unwrap().wait().unwrap_err();
    assert!(error.contains("native editor"), "{error}");
    println!("No-editor fallback: {error}");
    let replace = |effect: Option<&str>| ChannelEdit::Effects {
        index: 0,
        plugin: effect.map(str::to_owned),
        inserts: vec![],
    };
    let verify = |peak: f32| {
        // Discard the block straddling the edit, then verify actual samples.
        thread::sleep(Duration::from_millis(50));
        session.status();
        thread::sleep(Duration::from_millis(100));
        let status = session.status();
        assert!(status.running && status.plugin_faults == [None]);
        assert!(
            (status.peaks.mixes[0][0] - peak).abs() < 0.001,
            "{:?}",
            status.peaks.mixes
        );
    };
    assert!(input.edit(replace(Some("Missing.vst3"))).is_err());
    verify(0.02);
    input.edit(replace(None)).unwrap();
    verify(0.04);
    input.edit(replace(Some(path))).unwrap();
    verify(0.02);
    println!("Live replacement kept half gain on failure and restored it after bypass.");
}

// Six real helpers in a row have to finish within the one block of delay they
// share. When one of them dies, the other five keep processing.
fn check_shared_delay(path: &str) {
    let effects = (0..6).map(|_| Effect::open(path).unwrap()).collect();
    let mut chain = Chain::new(effects).unwrap();
    let mut play = |value: f32| {
        let mut block = [[value; 2]; 240];
        chain.process(&mut block);
        thread::sleep(Duration::from_millis(5));
        assert!(block.iter().all(|frame| *frame == block[0]));
        block[0][0]
    };
    // Stay below the values that trigger the fixture's faults.
    let level = |n: i32| n as f32 / 256.;
    let mut wet = 0;
    for n in 0..100 {
        wet += usize::from(play(level(n)) == level(n - 1) / 64.);
    }
    assert!(wet >= 90, "only {wet} of 100 blocks came back in time");
    // Halved five times, this makes the last effect exit. An earlier one
    // would pass the same block on, and take the rest with it.
    play(0.875 * 32.);
    for _ in 0..10 {
        play(0.5);
    }
    let mut kept = 0;
    for _ in 0..50 {
        kept += usize::from(play(0.5) == 0.5 / 32.);
    }
    assert!(
        kept >= 40,
        "only {kept} of 50 blocks used the other effects"
    );
    for (i, effect) in chain.effects().iter().enumerate() {
        assert_eq!(effect.failure().is_some(), i == 5, "effect {i}");
    }
    println!("Six helpers shared one block of delay in {wet}/100 blocks. Five of them carried on in {kept}/50 blocks after the last one exited.");
}

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--hypewave-vst3"))
        && std::env::var_os("HYPEWAVE_FIXTURE_EDITOR").is_some()
    {
        close_own_editor();
    }
    plugins::run_worker_if_requested();
    let root = PathBuf::from(std::env::args_os().nth(1).unwrap());
    for key in ["LOCALAPPDATA", "APPDATA", "USERPROFILE", "TEMP", "TMP"] {
        std::env::set_var(key, &root);
    }
    let editor = std::env::args_os().any(|a| a == "--editor");
    let compressor = std::env::args_os().any(|a| a == "--elgato-compressor");
    let defaults = std::env::args_os().any(|a| a == "--default-editors");
    let installed = defaults || std::env::args_os().any(|a| a == "--installed-editors");
    let stress = std::env::args_os().any(|a| a == "--eq-stress");
    if editor || compressor || installed || stress {
        std::env::set_var("HYPEWAVE_FIXTURE_EDITOR", "1");
    }
    let path = root.join("Programs/Common/VST3/HalfGain.vst3");
    let path = path.to_str().unwrap().replace('/', "\\");
    assert!(plugins::discover().contains(&path));
    check_mixer_pacing(&path);
    if editor {
        let saved = check_editor(&path.replace("HalfGain.vst3", "EditorGain.vst3"), true);
        check_crash_recovery(saved);
    }
    if stress {
        std::env::set_var("HYPEWAVE_FIXTURE_REOPEN", "1");
        let eq = PathBuf::from(std::env::var_os("CommonProgramFiles").unwrap())
            .join(r"VST3\Elgato\ElgatoEq.vst3");
        let mut failures = 0;
        for n in 1..=6 {
            println!("EQ open and restore iteration {n}.");
            if std::panic::catch_unwind(|| check_editor(eq.to_str().unwrap(), false)).is_err() {
                failures += 1;
            }
        }
        assert_eq!(failures, 0, "EQ editor failures");
        std::env::remove_var("HYPEWAVE_FIXTURE_REOPEN");
    }
    if installed || compressor {
        let folder = PathBuf::from(std::env::var_os("CommonProgramFiles").unwrap()).join("VST3");
        let mut failures = vec![];
        let mut chain = vec![];
        for name in [
            r"Elgato\ElgatoCompressor.vst3",
            r"Elgato\ElgatoDeEsser.vst3",
            r"Elgato\ElgatoEq.vst3",
            r"Elgato\ElgatoNoiseRemoval.vst3",
            "Auburn Sounds Renegate-64.vst3",
        ] {
            if !installed && !name.ends_with("Compressor.vst3") {
                continue;
            }
            let fx = folder.join(name);
            if !fx.exists() {
                if compressor && name.ends_with("Compressor.vst3") {
                    panic!("Missing {name}");
                }
                println!("Skipping {name} because it isn't installed.");
                continue;
            }
            match std::panic::catch_unwind(|| {
                let path = fx.to_str().unwrap();
                if defaults && name.ends_with("ElgatoEq.vst3") {
                    check_eq_controls(path)
                } else {
                    check_editor(path, false)
                }
            }) {
                Ok(data) => chain.push(data),
                Err(_) => failures.push(name),
            }
        }
        assert!(
            failures.is_empty(),
            "Installed editor failures: {failures:?}"
        );
        assert!(
            !chain.is_empty(),
            "No supported fixture plugins are installed."
        );
        if chain.len() > 1 {
            let slot = if defaults {
                chain
                    .iter()
                    .position(|insert| insert["state"].is_string())
                    .unwrap()
            } else {
                chain.len() / 2
            };
            check_chain(&chain, slot);
        }
    }
    let solo = |effect: Result<Effect, String>| Chain::new(vec![effect.unwrap()]).unwrap();
    let failure = |chain: &Chain| chain.effects()[0].failure();
    let mut fx = solo(Effect::open(&path));
    let mut wet_blocks = 0;
    for i in 0..40 {
        let mut block = [[0.25, -0.5]; 240];
        fx.process(&mut block);
        if i > 0 && block.iter().all(|s| *s == [0.125, -0.25]) {
            wet_blocks += 1;
        }
        assert_eq!(failure(&fx), None);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(wet_blocks >= 30, "only {wet_blocks} wet blocks");
    fx.process(&mut [[0.875, 0.25]; 240]);
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(5));
        fx.process(&mut [[0.25, -0.5]; 240]);
    }
    assert!(failure(&fx).is_some());
    let mut dry = [[0.75, 0.0]; 240];
    fx.process(&mut dry);
    assert_eq!(dry, [[0.25, -0.5]; 240]);
    println!("VST3 passed {wet_blocks}/39 wet blocks and survived helper exit with dry bypass.");
    drop(fx);
    check_shared_delay(&path);
    for (trigger, reason) in [(0.625, "stopped responding"), (-0.875, "invalid audio")] {
        let mut broken = solo(Effect::open(&path));
        let start = std::time::Instant::now();
        broken.process(&mut [[trigger, 0.25]; 240]);
        // An effect has a second to respond.
        for _ in 0..250 {
            thread::sleep(Duration::from_millis(5));
            let mut block = [[0.125, -0.5]; 240];
            broken.process(&mut block);
            assert!(block.as_flattened().iter().all(|x| x.is_finite()));
            if failure(&broken).is_some() {
                break;
            }
        }
        let failure = failure(&broken).expect("the plugin failure should be reported");
        assert!(
            failure.contains("HalfGain") && failure.contains(reason),
            "{failure}"
        );
        let mut dry = [[0.375, 0.0]; 240];
        broken.process(&mut dry);
        assert_eq!(dry, [[0.125, -0.5]; 240]);
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "a plugin blocked audio"
        );
        println!("Recovered from {reason} with time-aligned dry audio.");
    }
    let mut restored = solo(Effect::restore(&path, Some(0.25f64.to_le_bytes().to_vec())));
    let mut changed = 0;
    for _ in 0..40 {
        let mut block = [[0.25, -0.5]; 240];
        restored.process(&mut block);
        if block.iter().all(|s| *s == [0.0625, -0.125]) {
            changed += 1;
        }
        assert_eq!(failure(&restored), None);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        changed >= 30,
        "only {changed} blocks used the restored gain"
    );
    println!("Restored component state applied to {changed}/39 blocks.");
    drop(restored);
    let info = plugins::parameters(&path).unwrap();
    let id = info[0]["id"].as_u64().unwrap() as u32;
    let mut fx = solo(Effect::configured(&path, None, &[(id, 0.75)].into()));
    let mut passed = 0;
    for _ in 0..40 {
        let mut block = [[0.25, -0.5]; 240];
        fx.process(&mut block);
        if block.iter().all(|s| *s == [0.1875, -0.375]) {
            passed += 1;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        passed >= 30,
        "only {passed} blocks used the configured gain"
    );
    println!("Inspected and set VST3 parameter {id}, verified {passed}/39 blocks.");
}
