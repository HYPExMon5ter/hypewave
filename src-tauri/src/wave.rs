//! Read-only import of the Wave Link 3 mixer schema. Only audio fields
//! cross into the webview. Never mutate the source or execute a supplied path.
use crate::{
    board::{Bank, Category, PadSettings, PlaybackMode},
    plugins,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

pub fn installed() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Packages/Elgato.WaveLink_g54w8ztgkx496/LocalState/Settings.json"),
        );
    }
    if let Some(roaming) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(roaming).join("Elgato/WaveLink/Settings.json"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(home.join("Library/Application Support/Elgato/Wave Link/Settings.json"));
        candidates.push(home.join("Library/Application Support/Elgato/WaveLink/Settings.json"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn named<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| v[*k].as_str().map(str::trim).filter(|s| !s.is_empty()))
}
fn order(map: &Value, sort: &Value) -> Vec<String> {
    let Some(data) = map.as_object() else {
        return vec![];
    };
    let mut ids = Vec::new();
    for key in array(sort)
        .iter()
        .filter_map(Value::as_str)
        .chain(data.keys().map(|s| s.as_str()))
    {
        if data.contains_key(key) && !ids.iter().any(|id| id == key) {
            ids.push(key.to_owned())
        }
    }
    ids
}
fn level(gain: &Value, mute: &Value) -> Value {
    json!({"gain":gain.as_f64().unwrap_or(1.).clamp(0.,1.5),"mute":mute.as_bool().unwrap_or(false)})
}
/// Windows accepts either slash for a network share, and opening one sends the
/// user's sign-in to that server.
fn network_path(path: &str) -> bool {
    let mut start = path.chars();
    let mut slash = || matches!(start.next(), Some('\\' | '/'));
    slash() && slash()
}
fn basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or("")
}

fn board_gain(value: &Value) -> f32 {
    let g = value.as_f64().unwrap_or(1.);
    (if g > 1. { g / 100. } else { g }).clamp(0., 1.) as f32
}

fn pad_hotkey(binding: &Value) -> Option<String> {
    let key = match binding["Key"].as_u64() {
        Some(v @ (48..=57 | 65..=90)) => char::from(v as u8).to_string(),
        Some(v @ 112..=135) => format!("F{}", v - 111),
        Some(_) => return None,
        None => binding["Key"].as_str()?.to_ascii_uppercase(),
    };
    if !(key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric()
        || key
            .strip_prefix('F')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=24).contains(&n)))
    {
        return None;
    }
    let mut chord = String::new();
    for modifier in ["Ctrl", "Shift", "Alt"] {
        if binding[modifier] == true {
            chord.push_str(modifier);
            chord.push('+');
        }
    }
    chord.push_str(&key);
    Some(chord)
}

fn pad_settings(pad: &Value, categories: &[(&Value, String)], bank: &Bank) -> PadSettings {
    let mode = match (pad["Mode"].as_u64(), pad["Mode"].as_str()) {
        (Some(0), _) | (_, Some("PlayStop")) => PlaybackMode::PlayStop,
        (Some(1), _) | (_, Some("Loop")) => PlaybackMode::Loop,
        (Some(3), _) | (_, Some("Multi")) => PlaybackMode::Multi,
        _ => PlaybackMode::Restart,
    };
    let fraction =
        |name: &str, default: f64| pad[name].as_f64().unwrap_or(default).clamp(0., 1.) as f32;
    let (start, end) = (fraction("StartFraction", 0.), fraction("EndFraction", 1.));
    let (start, end) = if start < end { (start, end) } else { (0., 1.) };
    let category = categories
        .iter()
        .find(|(id, _)| !id.is_null() && **id == pad["CategoryId"])
        .map(|(_, name)| name.clone());
    let colors = [
        "Red", "Orange", "Amber", "Emerald", "Cyan", "Blue", "Violet", "Fuchsia",
    ];
    let color = pad["Color"]
        .as_u64()
        .filter(|c| *c < 8)
        .map(|c| c as usize)
        .or_else(|| colors.iter().position(|c| pad["Color"] == *c))
        .unwrap_or(6);
    let hotkey = pad_hotkey(&pad["Hotkey"]).filter(|key| {
        !bank
            .clips()
            .iter()
            .any(|c| c.settings.hotkey.as_ref() == Some(key))
    });
    PadSettings {
        mode,
        volume: board_gain(&pad["Volume"]),
        start,
        end,
        fade_in: fraction("FadeInFraction", 0.),
        fade_out: fraction("FadeOutFraction", 0.),
        category,
        color,
        hotkey,
        emoji: named(&pad["Artwork"], &["Emoji"])
            .filter(|s| s.len() <= 64)
            .unwrap_or_default()
            .into(),
    }
}

// Wave Link 3 stores a JUCE binary XML envelope. Its IComponent text uses
// little-endian six-bit groups after a decimal byte count, not MIME base64.
fn component(encoded: &str) -> Option<Vec<u8>> {
    if encoded.len() > 1_048_576 {
        return None;
    }
    let raw = STANDARD.decode(encoded).ok()?;
    if !raw.starts_with(b"VC2!") {
        return None;
    }
    let n = u32::from_le_bytes(raw.get(4..8)?.try_into().ok()?) as usize;
    let xml = std::str::from_utf8(raw.get(8..8 + n)?).ok()?;
    if !xml.contains("<VST3PluginState>") {
        return None;
    }
    let text = xml
        .split_once("<IComponent>")?
        .1
        .split_once("</IComponent>")?
        .0
        .trim();
    let (len, body) = text.split_once('.')?;
    let len = len.parse::<usize>().ok()?;
    if len == 0 || len > 512 * 1024 || body.len() != (len * 8).div_ceil(6) {
        return None;
    }
    let mut buf = Vec::with_capacity(len);
    let mut word = 0u16;
    let mut bits = 0;
    for c in body.bytes() {
        let v = match c {
            b'.' => 0,
            b'A'..=b'Z' => c - b'A' + 1,
            b'a'..=b'z' => c - b'a' + 27,
            b'0'..=b'9' => c - b'0' + 53,
            b'+' => 63,
            _ => return None,
        };
        word |= (v as u16) << bits;
        bits += 6;
        if bits >= 8 {
            buf.push(word as u8);
            word >>= 8;
            bits -= 8
        }
    }
    (buf.len() == len).then_some(buf)
}

#[derive(Serialize)]
pub struct Report {
    pub channels: Vec<Value>,
    pub mixes: Vec<Value>,
    pub overlap: bool,
    pub warnings: Vec<String>,
}

pub fn read(path: &Path, local: bool) -> Result<(Report, Option<Bank>), String> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(16777217)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 16777216 {
        return Err("Wave Link settings exceed 16 MiB.".into());
    }
    let data: Value = serde_json::from_slice(
        bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes),
    )
    .map_err(|_| "Could not read Wave Link settings. Choose the Wave Link 3 Settings.json file.")?;
    parse(&data, &plugins::discover(), local)
}

fn parse(
    data: &Value,
    installed: &[String],
    local: bool,
) -> Result<(Report, Option<Bank>), String> {
    let cfg = &data["MixerConfiguration"];
    let general = &data["General"];
    let inputs = &cfg["InputSettings"];
    let mixes = &cfg["MixSettings"];
    let board = &data["Soundboard"]["SoundboardConfiguration"];
    // Check the sizes first. Ordering compares every pair of entries.
    let sized = |v: &Value, most: usize| v.as_object().is_some_and(|o| o.len() <= most);
    let (ids, sources) = if sized(mixes, 5) && sized(inputs, 32) {
        (
            order(mixes, &general["SortedMixList"]),
            order(inputs, &general["SortedInputList"]),
        )
    } else {
        Default::default()
    };
    if ids.is_empty() || sources.is_empty() {
        return Err(
            "Expected a Wave Link 3 configuration with 1–5 mixes and 1–32 channels.".into(),
        );
    }
    let mut report = Report {
        channels: vec![],
        mixes: vec![],
        warnings: Vec::new(),
        overlap: board["AllowMultiplePlayback"].as_bool().unwrap_or(true),
    };
    for id in &ids {
        let m = &mixes[id];
        let devices: Vec<_> = array(&m["OutputDevices"])
            .iter()
            .filter_map(|d| {
                let name = named(d, &["FriendlyName", "Name"])?;
                Some(json!({"name":name,"level":level(&d["Volume"],&d["IsMuted"])}))
            })
            .collect();
        if m["HasWaveCastOutput"] == true {
            report
                .warnings
                .push("WaveCast network destinations need manual setup.".into());
        }
        report.mixes.push(json!({"name":named(m,&["Name"]).unwrap_or("Mix"),"level":level(&m["Volume"],&m["IsMuted"]),"outputs":devices}));
    }
    for id in sources {
        let c = &inputs[&id];
        let name = named(c, &["InputName"]).unwrap_or("Channel");
        let sends: Vec<_> = ids
            .iter()
            .map(|m| {
                if c["IsHiddenFromMixes"] == true || !array(&c["MixerIds"]).iter().any(|s| s == m) {
                    Value::Null
                } else {
                    level(&c["VolumeForMix"][m], &c["MuteForMix"][m])
                }
            })
            .collect();
        let mut apps = Vec::new();
        for app in array(&c["AudioAppConfigurations"]) {
            if let Some(label) = named(app, &["ProcessName", "DisplayName"]) {
                let label = basename(label);
                if !apps.contains(&label) {
                    apps.push(label)
                }
            }
        }
        let mut inserts = Vec::new();
        for fx in array(&c["AudioPluginConfigurations"]) {
            let name = named(fx, &["CustomName", "Name"]).unwrap_or("Effect");
            let file = named(fx, &["FilePath"]).map(basename).unwrap_or("");
            let matches: Vec<_> = installed
                .iter()
                .filter(|p| basename(p).eq_ignore_ascii_case(file))
                .collect();
            let path = if matches.len() == 1 {
                Some(matches[0])
            } else {
                None
            };
            let state = fx["ParameterState"]
                .as_str()
                .and_then(component)
                .map(|s| STANDARD.encode(s));
            let bypass = fx["BypassState"].as_bool().unwrap_or(true);
            let reason = if file.is_empty() {
                Some("Wave Link built-in")
            } else if path.is_none() {
                Some("Plugin unavailable")
            } else if state.is_none()
                && fx["ParameterState"].as_str().is_some_and(|s| !s.is_empty())
            {
                Some("Unsupported preset")
            } else {
                None
            };
            inserts.push(json!({"name":name,"file":file,"path":path,"state":state,"bypass":bypass,"reason":reason}));
        }
        let device = &c["DeviceSettings"];
        let pad = board["OutputInputId"] == id
            || (board["OutputInputId"].is_null() && board["OutputInputName"] == name);
        report.channels.push(json!({
            "name":name,"level":level(&c["MasterVolume"],&c["MasterMute"]),"sends":sends,
            "device":named(device,&["FriendlyName","DeviceName"]),"hardware":id.contains('\\')||device["DeviceType"].as_str().is_some_and(|s|s.contains("Hardware")),
            "board":pad,"apps":apps,"inserts":inserts
        }));
    }
    let mut bank = Bank::default();
    bank.settings.volume = board_gain(&board["MasterVolume"]);
    bank.settings.uncategorized_collapsed = board["IsUncategorisedCollapsed"] == true;
    let mut categories = Vec::new();
    for cat in array(&board["Categories"]).iter().take(64) {
        if let Some(label) = named(cat, &["Name"]).filter(|s| s.len() <= 128) {
            if bank
                .settings
                .categories
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(label))
            {
                continue;
            }
            bank.settings.categories.push(Category {
                name: label.into(),
                collapsed: cat["IsCollapsed"] == true,
            });
            categories.push((&cat["Id"], label.to_owned()));
        }
    }
    let pads = array(&board["Pads"]);
    let mut ordered = pads.iter().take(32).collect::<Vec<_>>();
    ordered.sort_by_key(|p| p["PadIndex"].as_u64().unwrap_or(u64::MAX));
    let mut partial = false;
    for p in ordered {
        let Some(path) = named(
            p,
            &[
                "FilePath",
                "AudioFilePath",
                "SoundFilePath",
                "Path",
                "FileName",
            ],
        )
        .or_else(|| named(&p["Sound"], &["FilePath", "Path"])) else {
            continue;
        };
        let path = Path::new(path);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        // A settings document supplied by another person must never be
        // allowed to read arbitrary audio files from this machine.
        if !local
            || !path.is_absolute()
            || network_path(&path.to_string_lossy())
            || !matches!(ext.as_str(), "wav" | "mp3" | "flac" | "ogg")
        {
            continue;
        }
        if bank.add(path).is_ok() {
            let settings = pad_settings(p, &categories, &bank);
            partial |= !p["Artwork"]["ImagePath"].is_null()
                || (settings.hotkey.is_none()
                    && !p["Hotkey"]["Key"].is_null()
                    && p["Hotkey"]["Key"] != 0);
            let clip = bank.clips.last_mut().unwrap();
            if let Some(label) =
                named(p, &["Label", "Name", "DisplayName", "Title"]).filter(|s| s.len() <= 1024)
            {
                clip.name = label.into()
            }
            clip.settings = settings;
        }
    }
    if bank.clips.len() != pads.len() {
        report.warnings.push(format!("{} of {} sound pads could be read. Add missing audio manually. Only local Wave Link settings can link audio files.",bank.clips.len(),pads.len()));
    }
    if partial {
        report.warnings.push("Check pad artwork and shortcuts. Image files and conflicting or unsupported keys were skipped.".into())
    }
    if board["GlobalHotkeysEnabled"] == true && !bank.clips.is_empty() {
        report.warnings.push(
            "Imported shortcuts work inside HYPEWave. Global shortcuts are not enabled by import."
                .into(),
        )
    }
    Ok((report, (!bank.clips.is_empty()).then_some(bank)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_order_sends_mute_apps_and_bypass() {
        let settings = json!({"General":{"SortedMixList":["b","a"]},"MixerConfiguration":{
            "MixSettings":{"a":{"Name":"Live"},"b":{"Name":"Replay"}},
            "InputSettings":{"s":{"InputName":"Music","MasterVolume":0.75,"MixerIds":["b"],
            "VolumeForMix":{"b":0.45},"MuteForMix":{"b":true},"AudioAppConfigurations":[{"DisplayName":"Player"}],
            "AudioPluginConfigurations":[{"Name":"Test","FilePath":"./x.vst3","BypassState":true}]}}
        },"Soundboard":{"SoundboardConfiguration":{"Pads":[{"FilePath":"/other.wav"}]}}});
        let (r, b) = parse(&settings, &["/known/x.vst3".into()], false).unwrap();
        assert_eq!(r.mixes[0]["name"], "Replay");
        assert_eq!(
            r.channels[0]["sends"],
            json!([{"gain":0.45,"mute":true},null])
        );
        assert_eq!(r.channels[0]["apps"][0], "Player");
        assert_eq!(r.channels[0]["inserts"][0]["path"], "/known/x.vst3");
        assert!(b.is_none() && !r.warnings.is_empty());
        assert!(parse(&json!({}), &[], false).is_err());
    }
    #[test]
    fn local_audio_is_embedded_and_external_json_never_reads_linked_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sound.wav");
        crate::board::tests::write_wav(&path);
        let settings = json!({
            "MixerConfiguration":{
                "MixSettings":{"a":{"Name":"Live"}},
                "InputSettings":{"s":{"InputName":"SFX","MixerIds":["a"]}}
            },
            "Soundboard":{"SoundboardConfiguration":{
                "Pads":[{"Label":"Bell","FilePath":path,"Volume":50,"Mode":1,"Color":"Cyan","Artwork":{"Emoji":"🔔"},
                    "CategoryId":"alerts","Hotkey":{"Key":116,"Ctrl":true},"StartFraction":0.1,
                    "EndFraction":0.9,"FadeInFraction":0.2,"FadeOutFraction":0.25}],
                "Categories":[{"Id":"alerts","Name":"Alerts","IsCollapsed":true}],
                "MasterVolume":0.5,"OutputInputId":"s","AllowMultiplePlayback":false}}
        });
        let (report, external) = parse(&settings, &[], false).unwrap();
        assert!(external.is_none());
        assert!(report.warnings.iter().any(|w| w.starts_with("0 of 1")));
        let (report, local) = parse(&settings, &[], true).unwrap();
        assert_eq!(report.channels[0]["board"], true);
        assert!(!report.overlap);
        let export = dir.path().join("share.hypewave");
        crate::archive::Document {
            board: local,
            overlap: report.overlap,
            ..Default::default()
        }
        .save(&export)
        .unwrap();
        std::fs::remove_file(path).unwrap();
        let doc = crate::archive::Document::load(&export).unwrap();
        assert!(doc.mixer.is_none() && !doc.overlap);
        let bank = doc.board.unwrap();
        assert_eq!(bank.clips[0].name, "Bell");
        let settings = &bank.clips[0].settings;
        assert_eq!(settings.mode, PlaybackMode::Loop);
        assert_eq!(settings.category.as_deref(), Some("Alerts"));
        assert!(bank.settings.categories[0].collapsed);
        assert_eq!(settings.hotkey.as_deref(), Some("Ctrl+F5"));
        assert_eq!((settings.start, settings.end), (0.1, 0.9));
        assert_eq!((settings.fade_in, settings.fade_out), (0.2, 0.25));
        assert_eq!(settings.emoji, "🔔");
        assert_eq!(settings.color, 4);
        assert_eq!(bank.clips[0].audio[32], [0.25; 2]);
        let gain = bank.clips[0].settings.volume * bank.settings.gain();
        assert_eq!(bank.clips[0].audio[32].map(|v| v * gain), [0.0625; 2]);
        let mut dest = bank.clone();
        dest.append(&bank).unwrap();
        assert_eq!(dest.clips.len(), 2);
        assert_eq!(dest.settings.categories.len(), 1);
        assert!(dest.clips[1].settings.hotkey.is_none());
        assert_ne!(dest.clips[0].id, dest.clips[1].id);
        assert_eq!(dest.clips[0].audio, dest.clips[1].audio);
    }
    #[test]
    fn network_paths_and_oversized_layouts_are_refused() {
        for path in [
            r"\\server\share\a.wav",
            "//server/share/a.wav",
            r"\/a/b.wav",
        ] {
            assert!(network_path(path), "{path}");
        }
        for path in [r"C:\Sounds\a.wav", "/home/a.wav", ""] {
            assert!(!network_path(path), "{path}");
        }
        let many = |n: usize| -> Value {
            (0..n)
                .map(|i| (i.to_string(), json!({})))
                .collect::<serde_json::Map<_, _>>()
                .into()
        };
        for (mixes, inputs) in [(6, 1), (1, 33), (0, 1), (1, 0)] {
            let data = json!({"MixerConfiguration": {
                "MixSettings": many(mixes), "InputSettings": many(inputs)
            }});
            assert!(parse(&data, &[], false).is_err());
        }
    }
    #[test]
    fn decodes_bounded_juce_component() {
        let xml = b"<VST3PluginState><IComponent>3.AHk.</IComponent></VST3PluginState>";
        let mut data = b"VC2!".to_vec();
        data.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        data.extend_from_slice(xml);
        assert_eq!(component(&STANDARD.encode(data)).unwrap(), [1, 82, 2]);
        assert!(component("bad").is_none());
    }
}
