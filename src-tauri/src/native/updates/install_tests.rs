use super::*;

fn release(data: &[u8]) -> Release {
    Release {
        version: semver::Version::parse(super::super::VERSION).unwrap(),
        bytes: data.len() as u64,
        sha256: hex::encode(Sha256::digest(data)),
    }
}

#[test]
fn stream_rejects_truncation_excess_bytes_wrong_hash_and_cancellation() {
    let target = release(b"valid file");
    let progress = Progress::default();
    let mut out = Vec::new();
    copy_verified(&b"valid file"[..], &mut out, &target, &progress).unwrap();
    assert_eq!(out, b"valid file");
    assert_eq!(progress.percent.load(Relaxed), 100);
    for data in ["val", "valid file+", "other file"] {
        assert!(copy_verified(data.as_bytes(), io::sink(), &target, &progress).is_err());
    }
    progress.cancel.store(true, Relaxed);
    assert!(copy_verified(&b"valid file"[..], io::sink(), &target, &progress).is_err());
}

#[test]
fn receipt_is_consumed_once_and_never_executes_instructions() {
    let dir = tempfile::tempdir().unwrap();
    for (s, expected) in [
        (super::super::VERSION, true),
        ("failed", false),
        ("2.0.0", false),
    ] {
        fs::write(dir.path().join(ATTEMPT), s).unwrap();
        assert_eq!(previous(dir.path()), Some(expected));
        assert_eq!(previous(dir.path()), None);
    }
}

#[cfg(not(target_os = "macos"))]
fn mock_binary() -> Vec<u8> {
    let mut bytes = vec![0_u8; 256];
    #[cfg(windows)]
    {
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 80;
        bytes[80..84].copy_from_slice(b"PE\0\0");
        let machine: u16 = if cfg!(target_arch = "aarch64") {
            0xaa64
        } else {
            0x8664
        };
        bytes[84..86].copy_from_slice(&machine.to_le_bytes());
    }
    #[cfg(target_os = "linux")]
    {
        bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
        bytes[18] = if cfg!(target_arch = "aarch64") {
            183
        } else {
            62
        };
    }
    bytes
}

#[cfg(not(target_os = "macos"))]
#[test]
fn canceled_changed_and_invalid_updates_keep_original() {
    use super::super::{Phase, Updater};
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("old");
    fs::write(&exe, b"original").unwrap();
    let data = mock_binary();
    let prepare = || {
        stage(&exe, release(&data), &Progress::default(), |_| {
            Ok(data.as_slice())
        })
        .unwrap()
    };
    let s = prepare();
    let mut u = Updater {
        phase: Phase::Ready(s),
        ..Default::default()
    };
    u.cancel();
    u.close(Some(dir.path()));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(previous(dir.path()), None);
    let s = prepare();
    s.file.set_len(8).unwrap();
    s.finish(dir.path());
    assert_eq!(previous(dir.path()), Some(false));
    let bad = [0_u8; 256];
    assert!(stage(&exe, release(&bad), &Progress::default(), |_| Ok(&bad[..])).is_err());
    assert_eq!(fs::read(&exe).unwrap(), b"original");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    let s = prepare();
    fs::write(&exe, b"replaced externally").unwrap();
    assert!(s.install().is_err());
    assert_eq!(fs::read(&exe).unwrap(), b"replaced externally");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn replace_a_running_disposable_copy_on_exit() {
    use super::super::{Phase, Updater};
    use std::process::Command;
    const MARKER: &[u8] = b"HYPEWave local update fixture";
    let this = std::env::current_exe().unwrap().canonicalize().unwrap();
    let name = format!("hypewave-updater-fixture{}", std::env::consts::EXE_SUFFIX);
    if this.file_name().unwrap() == name.as_str() {
        // Only the child test executable, inside the directory created below.
        assert!(this
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("hypewave-qa-"));
        let mut data = fs::read(&this).unwrap();
        data.extend_from_slice(MARKER);
        let staged = stage(&this, release(&data), &Progress::default(), |_| {
            Ok(data.as_slice())
        })
        .unwrap();
        assert_eq!(fs::metadata(&this).unwrap().len(), staged.original.0);
        let mut u = Updater {
            phase: Phase::Ready(staged),
            ..Default::default()
        };
        u.close(this.parent());
        return;
    }
    let dir = tempfile::Builder::new()
        .prefix("hypewave-qa-")
        .tempdir()
        .unwrap();
    let child = dir.path().join(name);
    let len = fs::copy(&this, &child).unwrap();
    let output = Command::new(&child)
        .args([
            "--exact",
            "updates::install::tests::replace_a_running_disposable_copy_on_exit",
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(previous(dir.path()), Some(true), "{output:?}");
    let installed = fs::read(&child).unwrap();
    assert_eq!(installed.len() as u64, len + MARKER.len() as u64);
    assert!(installed.ends_with(MARKER));
    assert!(Command::new(&child)
        .arg("--list")
        .output()
        .unwrap()
        .status
        .success());
}

#[cfg(target_os = "macos")]
#[test]
fn macos_requires_a_real_bundle_and_swaps_the_whole_app() {
    use std::process::Command;
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("HYPEWave.app/Contents");
    let exe = bundle.join("MacOS/HYPEWave");
    assert!(install_folder(&dir.path().join("hypewave")).is_none());
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::create_dir_all(bundle.join("Resources")).unwrap();
    fs::copy("/usr/bin/true", &exe).unwrap();
    fs::write(bundle.join("Resources/HYPEWave.icns"), b"fixture").unwrap();
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>app.hypewave.mixer</string>
<key>CFBundleExecutable</key><string>HYPEWave</string><key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>{}</string></dict></plist>"#,
        super::super::VERSION
    );
    fs::write(bundle.join("Info.plist"), plist).unwrap();
    assert!(Command::new("/usr/bin/codesign")
        .current_dir(dir.path())
        .args(["--force", "--sign", "-", "HYPEWave.app"])
        .status()
        .unwrap()
        .success());
    assert!(Command::new("/usr/bin/zip")
        .current_dir(dir.path())
        .args(["-qr", "update.zip", "HYPEWave.app"])
        .status()
        .unwrap()
        .success());
    let zip = fs::read(dir.path().join("update.zip")).unwrap();
    fs::write(&exe, b"old").unwrap();
    let s = stage(&exe, release(&zip), &Progress::default(), |_| {
        Ok(zip.as_slice())
    })
    .unwrap();
    s.install().unwrap();
    assert!(Command::new(exe).status().unwrap().success());
}
