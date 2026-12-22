//! Offline smoke check for the separate VST2 and Audio Unit workers.
//! Select a generated fixture or an explicit installed effect by name.
//! No device, mixer workspace or application settings are used.
use hypewave::plugins::{self, Chain, Effect, Overrides};
use std::{path::Path, thread::sleep, time::Duration};

fn render(path: &str, parameters: &Overrides, expected: Option<f32>) -> f32 {
    let mut chain = Chain::new(vec![Effect::configured(path, None, parameters).unwrap()]).unwrap();
    let mut measured = Vec::new();
    for i in 0..80 {
        // Exactly 30 cycles per block. Both channels are nonzero and distinct.
        let mut block: [[f32; 2]; 240] = std::array::from_fn(|j| {
            let x = (j as f32 * std::f32::consts::FRAC_PI_4).sin();
            [0.25 * x, -0.5 * x]
        });
        let signal = block;
        chain.process(&mut block);
        assert_eq!(chain.effects()[0].failure(), None);
        assert!(block.iter().flatten().all(|s| s.is_finite()));
        if i >= 10 {
            if let Some(gain) = expected {
                let matches = block
                    .iter()
                    .flatten()
                    .zip(signal.iter().flatten())
                    .all(|(v, x)| (v - x * gain).abs() < 0.0001);
                if matches {
                    measured.push(gain);
                }
            } else {
                measured.push(block.iter().flatten().fold(0f32, |max, x| max.max(x.abs())));
            }
        }
        sleep(Duration::from_millis(5));
    }
    assert!(
        measured.len() >= 60,
        "Only {} of 70 processed windows matched",
        measured.len()
    );
    measured.sort_by(f32::total_cmp);
    measured[measured.len() / 2]
}

fn main() {
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--hypewave-vst3"))
        && matches!(
            std::env::var("HYPEWAVE_TEST_V2").as_deref(),
            Ok("params" | "chunk" | "installed")
        )
    {
        close_own_view();
    }
    plugins::run_worker_if_requested();
    let temp = tempfile::tempdir().unwrap();
    for var in [
        "LOCALAPPDATA",
        "APPDATA",
        "USERPROFILE",
        "TEMP",
        "TMP",
        "TMPDIR",
        "HOME",
    ] {
        std::env::set_var(var, temp.path());
    }
    std::env::set_var("HYPEWAVE_TEST_MARKER", temp.path().join("view.txt"));
    let arg = std::env::args()
        .nth(1)
        .expect("Pass a generated library, --apple-lowpass or --installed NAME");
    if arg == "--apple-lowpass" {
        let path = plugins::discover()
            .into_iter()
            .find(|name| name.ends_with("[6c706173-6170706c].au"))
            .expect("Apple Low Pass Audio Unit is unavailable");
        let params = plugins::parameters(&path).unwrap();
        assert!(params
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == 0 && row["readOnly"] == false));
        let open = render(&path, &[(0, 0.95)].into(), None);
        let closed = render(&path, &[(0, 0.01)].into(), None);
        assert!(
            open > 0.1 && closed < 0.1 * open,
            "Unexpected AU peaks {open} → {closed}"
        );
        println!(
            "Apple low-pass cutoff changed the measured 6 kHz peak from {open:.4} to {closed:.4}."
        );
        return;
    }
    if arg == "--installed" {
        let name = std::env::args()
            .nth(2)
            .expect("Pass the exact filename of a trusted installed effect");
        let matches: Vec<_> = plugins::discover()
            .into_iter()
            .filter(|p| Path::new(p).file_name().is_some_and(|n| n == name.as_str()))
            .collect();
        assert_eq!(matches.len(), 1, "Expected exactly one match for {name}");
        let path = &matches[0];
        let rows = plugins::parameters(path).unwrap();
        let params = rows.as_array().unwrap();
        // Prefer continuous controls. A discrete switch can report 0.65 as
        // "On" while editing, then normalize that same state to 1 on reload.
        let control = params
            .iter()
            .filter(|p| p["readOnly"] == false)
            .min_by_key(|p| {
                let current = p["current"].as_f64().unwrap_or_default();
                !(0.01..0.99).contains(&current) || (current - 0.65).abs() < 0.05
            })
            .expect("No writable control");
        let id = control["id"].as_u64().unwrap() as u32;
        let values = [(id, 0.65)].into();
        let labels = plugins::editor_parameters(path, None, &values).unwrap();
        assert!(labels.as_array().unwrap().iter().any(|p| p["id"] == id));
        let peak = render(path, &values, None);
        println!("{name} opened, {} controls, parameter {id} submitted and 80 blocks completed, peak {peak:.6}.",params.len());
        #[cfg(windows)]
        if std::env::args().any(|s| s == "--editor") {
            editor_test(path, "installed", id);
        }
        return;
    }

    let source = std::fs::canonicalize(&arg).unwrap();
    let folder = temp.path().join("TestEffects");
    std::fs::create_dir(&folder).unwrap();
    #[cfg(target_os = "macos")]
    let (target, plugin) = {
        let bundle = folder.join("Gain.vst");
        std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
        (bundle.join("Contents/MacOS/Gain"), bundle)
    };
    #[cfg(not(target_os = "macos"))]
    let (target, plugin) = {
        let path = folder.join(format!("Gain.{}", std::env::consts::DLL_EXTENSION));
        (path.clone(), path)
    };
    std::fs::copy(source, target).unwrap();
    let path = plugin.to_str().unwrap();
    assert!(plugins::parameters(path).is_err());
    plugins::set_vst2_directory(Some(folder));
    assert!(plugins::discover().iter().any(|s| s == path));
    let params = plugins::parameters(path).unwrap();
    assert_eq!(params[0]["name"], "Level");
    assert_eq!(params[0]["display"], "0.50 x");
    let edits = [(0, 0.25)].into();
    let edited = plugins::editor_parameters(path, None, &edits).unwrap();
    assert_eq!(edited[0]["display"], "0.50 x");
    assert_eq!(edited[0]["appliedDisplay"], "0.25 x");
    assert!(Effect::configured(path, None, &[(1, 0.5)].into()).is_err());
    assert!(Effect::restore(path, Some(vec![1, 2, 3])).is_err());
    render(path, &Overrides::default(), Some(0.50));
    render(path, &edits, Some(0.25));
    render(path, &Overrides::default(), Some(0.50));
    #[cfg(windows)]
    if std::env::args().any(|s| s == "--editor") {
        for mode in ["params", "chunk", "no-editor", "worker-exit"] {
            editor_test(path, mode, 0)
        }
    }
    plugins::set_vst2_directory(None);
    assert!(plugins::parameters(path).is_err());
    println!("Isolated VST2 gain passed. Stereo output followed 0.50 → 0.25 → 0.50. Bad IDs, incompatible presets and unapproved paths were rejected.");
}
// Only this temporary helper's own editor may be closed. The normal app
// binary does not contain the probing code or handle the testing variable.
#[cfg(windows)]
fn close_own_view() {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{
            EnumThreadWindows, GetClassNameW, GetClientRect, IsWindowVisible, PostMessageW,
            WM_CLOSE,
        },
    };
    unsafe extern "system" fn find(hwnd: HWND, p: LPARAM) -> windows::core::BOOL {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut buf) as usize;
        if String::from_utf16_lossy(&buf[..n]) == "HYPEWaveVST2Window"
            && IsWindowVisible(hwnd).as_bool()
        {
            *(p.0 as *mut HWND) = hwnd;
            return false.into();
        }
        true.into()
    }
    let id = unsafe { GetCurrentThreadId() };
    std::thread::spawn(move || {
        for _ in 0..800 {
            sleep(Duration::from_millis(20));
            let mut hwnd = HWND::default();
            unsafe {
                let _ = EnumThreadWindows(id, Some(find), LPARAM(&mut hwnd as *mut HWND as isize));
                if hwnd.is_invalid() {
                    continue;
                }
                let mut bounds = Default::default();
                GetClientRect(hwnd, &mut bounds).unwrap();
                let marker =
                    std::path::PathBuf::from(std::env::var_os("HYPEWAVE_TEST_MARKER").unwrap());
                std::fs::write(marker, format!("{}x{}", bounds.right, bounds.bottom)).unwrap();
                sleep(Duration::from_millis(720));
                PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
                break;
            }
        }
    });
}

#[cfg(windows)]
fn editor_test(path: &str, mode: &str, id: u32) {
    use hypewave::engine::{ChannelEdit, Session};
    use serde_json::json;
    std::env::set_var("HYPEWAVE_TEST_V2", mode);
    let marker = std::path::PathBuf::from(std::env::var_os("HYPEWAVE_TEST_MARKER").unwrap());
    std::fs::write(&marker, "").unwrap();
    let unity = json!({"gain":1.0,"mute":false});
    let target = if mode == "installed" { 0.65 } else { 0.75 };
    let plan=serde_json::from_value(json!({
        "inputs":[{"sources":["tone"],"inserts":[{"path":path,"parameters":{id.to_string():target}}]}],
        "outputs":[[]],
        "levels":{"channels":[{"level":unity,"sends":[unity],"effects":{}}],"masters":[unity]}
    })).unwrap();
    let session = Session::start(plan).unwrap();
    let input = session.input_control().unwrap();
    sleep(Duration::from_millis(180));
    let status = session.status();
    assert_eq!(status.plugin_faults, [None]);
    if mode != "installed" {
        assert!((status.peaks.mixes[0][0] - 0.030).abs() < 0.001);
    }
    let editor = input.edit_plugin(0, 0).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(editor.wait());
    });
    if matches!(mode, "no-editor" | "worker-exit") {
        let error = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("Missing editor response")
            .unwrap_err();
        let exited = mode == "worker-exit";
        if !exited {
            assert!(error.contains("Use Parameters"), "{error}");
        }
        let peak = if exited { 0.040 } else { 0.030 };
        for _ in 0..30 {
            sleep(Duration::from_millis(50));
            let status = session.status();
            assert!(status.running);
            if status.plugin_faults[0].is_some() == exited
                && (status.peaks.mixes[0][0] - peak).abs() < 0.001
            {
                println!("{mode} returned an error and kept the mixer running at the expected {peak:.3} peak.");
                std::env::remove_var("HYPEWAVE_TEST_V2");
                return;
            }
        }
        panic!("{mode} expected a {peak:.3} peak after {error}");
    }
    let mut live = 0;
    let mut result = None;
    for _ in 0..320 {
        sleep(Duration::from_millis(50));
        let status = session.status();
        assert!(status.running);
        assert_eq!(status.plugin_faults, [None]);
        if let Ok(done) = rx.try_recv() {
            result = Some(done.unwrap());
            break;
        }
        if (status.peaks.mixes[0][0] - 0.010).abs() < 0.001 {
            live += 1;
        }
    }
    let saved = result.expect("No editor response");
    let dimensions = std::fs::read_to_string(marker).unwrap();
    assert!(!dimensions.is_empty(), "No visible editor detected");
    if mode != "installed" {
        assert_eq!(dimensions, "320x160");
        assert!(live >= 10, "Only {live} processed editor windows");
        assert_eq!(saved.state.is_some(), mode == "chunk");
        if mode == "params" {
            assert_eq!(saved.parameters[&0], 0.25)
        }
    }
    let labels =
        plugins::editor_parameters(path, saved.state.as_deref(), &saved.parameters).unwrap();
    let row = labels
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap();
    let restored = row["applied"]
        .as_f64()
        .unwrap_or_else(|| row["current"].as_f64().unwrap());
    if mode == "installed" {
        let original = plugins::editor_parameters(path, None, &[(id, target)].into()).unwrap();
        let original = original
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap();
        let expected = original["applied"].as_f64().unwrap();
        assert!(
            (expected - original["current"].as_f64().unwrap()).abs() > 0.001,
            "The selected parameter didn't change"
        );
        assert!(
            (restored - expected).abs() < 0.001,
            "Expected {expected}, restored {restored}"
        );
    } else {
        assert_eq!(restored, 0.25);
        println!("{live} quarter-gain windows while editing.");
    }
    println!("{mode} view {dimensions} closed cleanly. Program snapshot {}, {} overrides, parameter {id} restored to {restored}.", saved.state.is_some(),saved.parameters.len());
    input
        .edit(ChannelEdit::Effects {
            index: 0,
            plugin: None,
            inserts: vec![hypewave::engine::Insert {
                path: path.into(),
                state: saved.state,
                parameters: saved.parameters,
            }],
        })
        .unwrap();
    sleep(Duration::from_millis(220));
    session.status();
    sleep(Duration::from_millis(150));
    let status = session.status();
    assert_eq!(status.plugin_faults, [None]);
    assert!(status.running);
    if mode != "installed" {
        assert!((status.peaks.mixes[0][0] - 0.010).abs() < 0.001);
    }
    std::env::remove_var("HYPEWAVE_TEST_V2");
}
