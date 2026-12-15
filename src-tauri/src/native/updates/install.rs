//! Stage on the application's own filesystem. Never execute a downloaded installer,
//! change system settings, or use a destination read from preferences or the network.
use super::{feed::Release, Result};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed},
    time::SystemTime,
};
use tempfile::TempPath;

const INTEGRITY: &str = "The update failed verification. The existing app was kept.";
const WRITABLE: &str = "Can't update in this folder. Use a writable copy or download from GitHub.";
const ATTEMPT: &str = "update-attempt";

#[derive(Default)]
pub(super) struct Progress {
    pub cancel: AtomicBool,
    pub percent: AtomicU8,
}

pub(super) struct Staged {
    pub release: Release,
    file: fs::File,
    executable: PathBuf,
    original: (u64, SystemTime),
}

fn stamp(path: &Path) -> io::Result<(u64, SystemTime)> {
    let m = fs::metadata(path)?;
    Ok((m.len(), m.modified()?))
}

pub(super) fn download(release: Release, progress: &Progress) -> Result<Staged> {
    let exe = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|_| WRITABLE)?;
    stage(&exe, release, progress, Release::download)
}

fn stage<R: Read>(
    exe: &Path,
    release: Release,
    progress: &Progress,
    fetch: impl FnOnce(&Release) -> Result<R>,
) -> Result<Staged> {
    let original = stamp(exe).map_err(|_| WRITABLE)?;
    let folder = install_folder(exe).ok_or(WRITABLE)?;
    // The OS reclaims this handle even if the user quits while a read is blocked.
    let mut file = tempfile::tempfile_in(folder).map_err(|_| WRITABLE)?;
    let reader = fetch(&release)?;
    copy_verified(reader, &mut file, &release, progress)?;
    file.rewind().map_err(|_| INTEGRITY)?;
    check_format(&mut file)?;
    Ok(Staged {
        release,
        file,
        executable: exe.to_owned(),
        original,
    })
}

fn copy_verified(
    mut reader: impl Read,
    mut output: impl Write,
    release: &Release,
    progress: &Progress,
) -> Result<()> {
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        if progress.cancel.load(Relaxed) {
            return Err("Download canceled.".into());
        }
        let n = reader
            .read(&mut buffer)
            .map_err(|_| "The download was interrupted. Try again.")?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > release.bytes {
            return Err(INTEGRITY.into());
        }
        hash.update(&buffer[..n]);
        output
            .write_all(&buffer[..n])
            .map_err(|_| "Can't save the update. Check free disk space.")?;
        progress
            .percent
            .store((total * 100 / release.bytes) as u8, Relaxed);
    }
    if total != release.bytes || hex::encode(hash.finalize()) != release.sha256 {
        return Err(INTEGRITY.into());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn install_folder(exe: &Path) -> Option<&Path> {
    exe.parent()
}

#[cfg(target_os = "macos")]
fn install_folder(exe: &Path) -> Option<&Path> {
    if !exe.ends_with("Contents/MacOS/HYPEWave") {
        return None;
    }
    let bundle = exe.ancestors().nth(3)?;
    (bundle.extension()? == "app")
        .then(|| bundle.parent())
        .flatten()
}

fn check_format(file: &mut fs::File) -> Result<()> {
    let mut header = [0; 64];
    file.read_exact(&mut header).map_err(|_| INTEGRITY)?;
    #[cfg(windows)]
    let valid = {
        use std::io::SeekFrom;
        let offset = u32::from_le_bytes(header[60..64].try_into().unwrap());
        let mut pe = [0; 6];
        &header[..2] == b"MZ"
            && file.seek(SeekFrom::Start(offset.into())).is_ok()
            && file.read_exact(&mut pe).is_ok()
            && &pe[..4] == b"PE\0\0"
            && matches!(
                (std::env::consts::ARCH, u16::from_le_bytes([pe[4], pe[5]])),
                ("x86_64", 0x8664) | ("aarch64", 0xaa64)
            )
    };
    #[cfg(target_os = "linux")]
    let valid = &header[..6] == b"\x7fELF\x02\x01"
        && matches!(
            (
                std::env::consts::ARCH,
                u16::from_le_bytes([header[18], header[19]])
            ),
            ("x86_64", 62) | ("aarch64", 183)
        );
    #[cfg(target_os = "macos")]
    let valid = header.starts_with(b"PK\x03\x04");
    if valid {
        Ok(())
    } else {
        Err("The update is not a compatible application.".into())
    }
}

impl Staged {
    // Called once, after closing the audio session. A small receipt survives an
    // interrupted quit. It is never treated as an instruction to run anything.
    pub fn finish(self, data: &Path) {
        if fs::create_dir_all(data).is_err() {
            return;
        }
        let receipt = data.join(ATTEMPT);
        if fs::write(&receipt, self.release.version.to_string()).is_err() {
            return;
        }
        if self.install().is_err() {
            let _ = fs::write(receipt, "failed");
        }
    }

    fn install(mut self) -> Result<()> {
        // Recheck the bytes while preparing the final file. Only publish its name
        // after a complete, verified write, even if the download was days ago.
        let folder = install_folder(&self.executable).ok_or(WRITABLE)?;
        let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(|_| WRITABLE)?;
        self.file.rewind().map_err(|_| INTEGRITY)?;
        copy_verified(
            &mut self.file,
            &mut temp,
            &self.release,
            &Progress::default(),
        )?;
        temp.as_file().sync_all().map_err(|_| WRITABLE)?;
        if stamp(&self.executable).ok() != Some(self.original) {
            return Err(INTEGRITY.into());
        }
        replace(self, temp.into_temp_path()).map_err(|_| WRITABLE.into())
    }
}

pub fn previous(data: &Path) -> Option<bool> {
    let path = data.join(ATTEMPT);
    let mut s = String::new();
    fs::File::open(&path)
        .ok()?
        .take(80)
        .read_to_string(&mut s)
        .ok()?;
    let _ = fs::remove_file(path);
    Some(s == super::VERSION)
}

#[cfg(windows)]
fn replace(update: Staged, file: TempPath) -> io::Result<()> {
    // Windows locks a running .exe. Keep it until the verified file is in place.
    // self_replace::self_replace would schedule deletion before copying the new file.
    let exe = &update.executable;
    let previous = exe.with_file_name(format!(".hypewave-{}.previous.exe", uuid::Uuid::new_v4()));
    fs::rename(exe, &previous)?;
    if let Err(e) = file.persist_noclobber(exe) {
        if !exe.exists() {
            fs::rename(&previous, exe)?;
        }
        return Err(e.error);
    }
    // Cleanup failure must not undo a successful installation.
    let _ = self_replace::self_delete_at(previous);
    Ok(())
}

#[cfg(target_os = "linux")]
fn replace(update: Staged, file: TempPath) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(&update.executable)?.permissions().mode() & 0o777;
    fs::set_permissions(&file, fs::Permissions::from_mode(mode))?;
    file.persist(update.executable)?;
    Ok(())
}

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod macos;
#[cfg(target_os = "macos")]
use macos::replace;

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
