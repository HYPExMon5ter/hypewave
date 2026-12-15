//! Replace the complete signed application bundle, never just Contents/MacOS.
use super::{install_folder, Staged, TempPath};
use std::{
    ffi::CString,
    fs,
    io::{self, Read},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::Path,
    process::Command,
};

const FILES: [&str; 4] = [
    "Contents/Info.plist",
    "Contents/MacOS/HYPEWave",
    "Contents/Resources/HYPEWave.icns",
    "Contents/_CodeSignature/CodeResources",
];

fn validate(bundle: &Path, version: &str) -> io::Result<()> {
    let invalid = || io::Error::other("Invalid application bundle");
    for (key, expected) in [
        ("CFBundleIdentifier", "app.hypewave.mixer"),
        ("CFBundleExecutable", "HYPEWave"),
        ("CFBundleShortVersionString", version),
    ] {
        let field = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(bundle.join("Contents/Info.plist"))
            .output()?;
        if !field.status.success() || String::from_utf8_lossy(&field.stdout).trim() != expected {
            return Err(invalid());
        }
    }
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86_64"
    };
    if !Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "--architecture", arch])
        .arg(bundle)
        .status()?
        .success()
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn replace(update: Staged, file: TempPath) -> io::Result<()> {
    let parent =
        install_folder(&update.executable).ok_or_else(|| io::Error::other("Not a bundle"))?;
    let current = update.executable.ancestors().nth(3).unwrap();
    let staging = tempfile::tempdir_in(parent)?;
    let bundle = staging.path().join("HYPEWave.app");
    let mut archive = zip::ZipArchive::new(fs::File::open(&file)?)?;
    // Never interpret an archive path or symlink as a filesystem destination.
    let mut left = 256 * 1024 * 1024u64;
    for relative in FILES {
        let entry = archive.by_name(&format!("HYPEWave.app/{relative}"))?;
        let size = entry.size();
        if !entry.is_file() || size == 0 || size > left {
            return Err(io::Error::other("Invalid file"));
        }
        left -= size;
        let target = bundle.join(relative);
        fs::create_dir_all(target.parent().unwrap())?;
        let mut out = fs::File::create_new(&target)?;
        if io::copy(&mut entry.take(size + 1), &mut out)? != size {
            return Err(io::Error::other("Truncated file"));
        }
        out.sync_all()?;
    }
    fs::set_permissions(
        bundle.join("Contents/MacOS/HYPEWave"),
        fs::Permissions::from_mode(0o755),
    )?;
    validate(&bundle, &update.release.version.to_string())?;
    let a = CString::new(current.as_os_str().as_bytes())?;
    let b = CString::new(bundle.as_os_str().as_bytes())?;
    // SAFETY: both paths are live NUL-terminated strings on the same volume.
    // An unsupported swap leaves the installed bundle in place.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
