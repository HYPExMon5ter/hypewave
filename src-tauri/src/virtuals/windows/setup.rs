//! Download only the reviewed USBip release. Nothing here runs during device
//! discovery. Windows elevates the signed installer, never the mixer.
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    mem::size_of,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    sync::Mutex,
    time::Duration,
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{ERROR_CANCELLED, HANDLE, HWND, WAIT_OBJECT_0},
        Security::WinTrust::*,
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            SystemInformation::{
                IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64,
            },
            Threading::{
                GetCurrentProcess, GetExitCodeProcess, IsWow64Process2, WaitForSingleObject,
                INFINITE,
            },
        },
        UI::{
            Shell::{
                ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
                SHELLEXECUTEINFOW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
};

// Compare the asset size and GitHub release digest, the Windows signature,
// and the pinned tag's userspace/innosetup/setup.iss when updating these.
const VERSION: &str = "0.9.8.1";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Installer {
    pub version: &'static str,
    pub architecture: &'static str,
    pub bytes: u64,
    #[serde(skip)]
    sha256: &'static str,
}

const X64: Installer = Installer {
    version: VERSION,
    architecture: "x64",
    bytes: 26_083_632,
    sha256: "38cad6d4432b52d5bb9409d9ad03b72fdffc4ada4cd3a48fbeca1a2752a8518a",
};
const ARM64: Installer = Installer {
    version: VERSION,
    architecture: "arm64",
    bytes: 19_060_408,
    sha256: "cab7ff97f79275eeb5c5b8bb2eb3111ff6b6c4eead07d9bec9be5bd1e3a35800",
};

impl Installer {
    fn filename(self) -> String {
        format!("USBip-{VERSION}-{}.exe", self.architecture)
    }
}

fn select(native: IMAGE_FILE_MACHINE, build: u32) -> Result<Installer, String> {
    match native {
        IMAGE_FILE_MACHINE_AMD64 if build >= 18362 => Ok(X64),
        IMAGE_FILE_MACHINE_ARM64 if build >= 22000 => Ok(ARM64),
        _ => Err("Automatic USBip setup requires Windows 10 version 1903 or later on x64, or Windows 11 on ARM64.".into()),
    }
}

pub(super) fn package() -> Result<Installer, String> {
    // Select a kernel driver for the OS, including x64 apps emulated on ARM.
    let mut process = IMAGE_FILE_MACHINE::default();
    let mut native = IMAGE_FILE_MACHINE::default();
    unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, Some(&mut native)) }
        .map_err(|_| "Could not identify the Windows processor for USBip setup.")?;
    select(native, windows_version::OsVersion::current().build)
}

#[derive(Serialize)]
#[serde(tag = "step", rename_all = "camelCase")]
pub enum SetupProgress {
    Downloading { percent: u8 },
    Verifying,
    Installing,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SetupOutcome {
    Installed,
    Restart,
}

type Report<'a> = &'a dyn Fn(SetupProgress) -> Result<(), String>;

fn download(pkg: Installer, path: &Path, report: Report<'_>) -> Result<(), String> {
    let url = format!(
        "https://github.com/vadimgrn/usbip-win2/releases/download/v.{VERSION}/{}",
        pkg.filename()
    );
    let mut response = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        // Covers the whole download, so leave room for slow connections.
        .timeout(Duration::from_secs(15 * 60))
        .user_agent(concat!("HYPEWave/", env!("CARGO_PKG_VERSION")))
        .build()
        .and_then(|client| client.get(url).send())
        .and_then(|response| response.error_for_status())
        .map_err(|e| {
            format!(
                "Could not download USBip from GitHub. Check your connection and retry. {}",
                e.without_url()
            )
        })?;
    if response
        .content_length()
        .is_some_and(|size| size != pkg.bytes)
    {
        return Err("Unexpected USBip download size. Setup stopped.".into());
    }
    let mut target = File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(path)
        .map_err(|e| format!("Could not save the USBip download. {e}"))?;
    transfer(&mut response, &mut target, pkg.bytes, report)
}

fn transfer(
    mut input: impl Read,
    mut output: impl Write,
    size: u64,
    report: Report<'_>,
) -> Result<(), String> {
    let mut buf = [0; 64 * 1024];
    let mut received = 0u64;
    let mut last = 0;
    loop {
        let n = input
            .read(&mut buf)
            .map_err(|e| format!("USBip download interrupted. Retry when online. {e}"))?;
        if n == 0 {
            return if received == size {
                Ok(())
            } else {
                Err("USBip download incomplete. Please retry.".into())
            };
        }
        received += n as u64;
        if received > size {
            return Err("USBip download exceeded its expected size. Setup stopped.".into());
        }
        output
            .write_all(&buf[..n])
            .map_err(|e| format!("Could not save USBip. {e}"))?;
        let percent = (received * 100 / size) as u8;
        if percent > last {
            report(SetupProgress::Downloading { percent })?;
            last = percent;
        }
    }
}

fn verify(pkg: Installer, path: &Path) -> Result<File, String> {
    // Re-read the actual file and keep it open without write/delete sharing
    // across the signature check, UAC prompt and setup process.
    let mut file = File::options()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|e| format!("Cannot open USBip for verification. {e}"))?;
    let mut digest = Sha256::new();
    let mut buf = [0; 64 * 1024];
    let mut length = 0;
    while length <= pkg.bytes {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Could not verify USBip. {e}"))?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
        length += n as u64;
    }
    if length != pkg.bytes || hex::encode(digest.finalize()) != pkg.sha256 {
        return Err("USBip failed the SHA-256 check. The installer was not run.".into());
    }
    check_signature(&file, path)?;
    Ok(file)
}

fn check_signature(file: &File, path: &Path) -> Result<(), String> {
    let name = HSTRING::from(path.as_os_str());
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(name.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        ..Default::default()
    };
    let mut trust = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_IGNORE,
        dwProvFlags: WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // The name, file and info remain live for this synchronous call. The
    // IGNORE action does not retain provider state after verification.
    let code = unsafe { WinVerifyTrustEx(HWND::default(), &mut action, &mut trust) };
    if code != 0 {
        return Err(format!("Windows could not verify the USBip signature (0x{code:08X}). Check your connection and system clock. Setup stopped."));
    }
    Ok(())
}

fn outcome(code: u32) -> Result<SetupOutcome, String> {
    match code {
        0 => Ok(SetupOutcome::Installed),
        3010 => Ok(SetupOutcome::Restart),
        2 | 5 => Err("USBip setup was cancelled. You can retry in Virtual devices.".into()),
        8 => Err("Restart Windows before trying USBip setup again.".into()),
        _ => Err(format!(
            "USBip setup ended with code {code}. Check Windows Installed apps before retrying."
        )),
    }
}

fn launch(path: &Path) -> Result<SetupOutcome, String> {
    let name = HSTRING::from(path.as_os_str());
    let directory = HSTRING::from(path.parent().ok_or("Missing setup folder.")?.as_os_str());
    // Compact selects the required main files and client drivers. Keep the
    // progress window, errors and Cancel button. Never reboot or close apps.
    let mut execute = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(name.as_ptr()),
        lpDirectory: PCWSTR(directory.as_ptr()),
        lpParameters: w!("/SP- /SILENT /TYPE=compact /TASKS=vcredist /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS /NORESTART /RESTARTEXITCODE=3010"),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // The shell consumes the strings synchronously. The returned process
    // handle belongs to us and is released on every return path.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| format!("Windows could not start setup. {e}"))?;
        let started = ShellExecuteExW(&mut execute);
        CoUninitialize();
        if let Err(e) = started {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Err(
                    "Windows approval was cancelled. You can retry in Virtual devices.".into(),
                );
            }
            return Err(format!("Windows could not open the USBip installer. {e}"));
        }
        if execute.hProcess.is_invalid() {
            return Err("Cannot track setup. Check Windows Installed apps before retrying.".into());
        }
        let _process = OwnedHandle::from_raw_handle(execute.hProcess.0);
        if WaitForSingleObject(execute.hProcess, INFINITE) != WAIT_OBJECT_0 {
            return Err("Could not wait for USBip setup. Check Windows Installed apps.".into());
        }
        let mut code = 0;
        GetExitCodeProcess(execute.hProcess, &mut code)
            .map_err(|e| format!("Could not confirm USBip setup. {e}"))?;
        outcome(code)
    }
}

pub fn install_usbip(
    eligible: impl Fn() -> Result<Installer, String>,
    report: impl Fn(SetupProgress) -> Result<(), String>,
) -> Result<SetupOutcome, String> {
    static SETUP: Mutex<()> = Mutex::new(());
    let _guard = SETUP
        .try_lock()
        .map_err(|_| "USBip setup is already running.")?;
    setup_with(eligible, &report, launch)
}

// Keep the single privileged operation separate so the entire download,
// verification, final eligibility check and cleanup can run in a dry run.
fn setup_with(
    eligible: impl Fn() -> Result<Installer, String>,
    report: Report<'_>,
    start: impl FnOnce(&Path) -> Result<SetupOutcome, String>,
) -> Result<SetupOutcome, String> {
    let pkg = eligible()?;
    let dir = tempfile::Builder::new()
        .prefix("HYPEWave-USBip-")
        .tempdir()
        .map_err(|e| format!("Could not prepare the USBip download. {e}"))?;
    let path = dir.path().join(pkg.filename());
    if !path.is_absolute() {
        return Err("Windows did not provide an absolute temporary directory.".into());
    }
    download(pkg, &path, report)?;
    report(SetupProgress::Verifying)?;
    let _verified = verify(pkg, &path)?;
    if eligible()? != pkg {
        return Err("USBip availability changed. Check Virtual devices again.".into());
    }
    report(SetupProgress::Installing)?;
    start(&path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io};

    #[test]
    fn install_is_only_offered_for_a_missing_supported_client() {
        use super::super::availability;
        let missing = availability(0, Ok(1), Ok(None), || Ok(X64));
        assert_eq!(missing.installer, Some(X64));
        assert!(!missing.supported);
        let present = availability(0, Ok(1), Ok(Some("usbip.exe".into())), || unreachable!());
        assert!(present.supported && present.installer.is_none());
        for status in [
            availability(0, Ok(1), Err("override".into()), || unreachable!()),
            availability(1, Ok(1), Ok(None), || unreachable!()),
            availability(
                0,
                Err("invalid product".into()),
                Ok(None),
                || unreachable!(),
            ),
            availability(0, Ok(1), Ok(None), || Err("unsupported".into())),
        ] {
            assert!(!status.supported && status.installer.is_none());
        }
        let stop = install_usbip(|| Err("already installed".into()), |_| panic!());
        assert_eq!(stop.unwrap_err(), "already installed");
    }

    #[test]
    fn choose_for_native_windows_not_the_app_architecture() {
        assert_eq!(select(IMAGE_FILE_MACHINE_AMD64, 18362), Ok(X64));
        assert!(select(IMAGE_FILE_MACHINE_AMD64, 18361).is_err());
        assert_eq!(select(IMAGE_FILE_MACHINE_ARM64, 22000), Ok(ARM64));
        assert!(select(IMAGE_FILE_MACHINE_ARM64, 19045).is_err());
        assert!(select(IMAGE_FILE_MACHINE::default(), 26000).is_err());
    }

    #[test]
    fn incomplete_oversized_or_modified_downloads_fail_closed() {
        let percent = Cell::new(0);
        let progress = |step| {
            if let SetupProgress::Downloading { percent: p } = step {
                assert!(p > percent.get() && p <= 100);
                percent.set(p);
            }
            Ok(())
        };
        let mut bytes = Vec::new();
        let input = [1; 80_000];
        transfer(&input[..], &mut bytes, 80_000, &progress).unwrap();
        assert_eq!(bytes, input);
        assert_eq!(percent.get(), 100);
        assert!(transfer(&b"ab"[..], io::sink(), 3, &|_| Ok(())).is_err());
        assert!(transfer(&b"abcd"[..], io::sink(), 3, &|_| Ok(())).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("untrusted.exe");
        std::fs::write(&path, b"abc").unwrap();
        let fake = Installer { bytes: 3, ..X64 };
        assert!(verify(fake, &path).unwrap_err().contains("SHA-256"));
        let unsigned = Installer {
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ..fake
        };
        assert!(verify(unsigned, &path).unwrap_err().contains("signature"));
    }

    #[test]
    fn distinguish_restart_and_cancellation_from_success() {
        assert_eq!(outcome(0), Ok(SetupOutcome::Installed));
        assert_eq!(outcome(3010), Ok(SetupOutcome::Restart));
        for code in [2, 5] {
            assert!(outcome(code).unwrap_err().contains("cancelled"));
        }
        assert!(outcome(8).unwrap_err().contains("Restart"));
        assert!(outcome(99).unwrap_err().contains("99"));
    }

    #[test]
    #[ignore = "Network test. Downloads and verifies both official installers without executing them."]
    fn verify_release_downloads_only() {
        let local = super::super::status(0);
        println!(
            "Local detection: {}",
            serde_json::to_string(&local).unwrap()
        );
        for pkg in [X64, ARM64] {
            let checks = Cell::new(0);
            let step = Cell::new(0);
            let mut saved = None;
            let result = setup_with(
                || {
                    checks.set(checks.get() + 1);
                    Ok(pkg)
                },
                &|progress| {
                    match progress {
                        SetupProgress::Downloading { percent } => step.set(percent),
                        SetupProgress::Verifying => assert_eq!(step.replace(101), 100),
                        SetupProgress::Installing => assert_eq!(step.replace(102), 101),
                    }
                    Ok(())
                },
                |path| {
                    assert_eq!(checks.get(), 2);
                    assert_eq!(step.get(), 102);
                    assert!(File::options().write(true).open(path).is_err());
                    assert!(File::open(path).is_ok());
                    saved = Some(path.to_owned());
                    outcome(3010)
                },
            );
            assert_eq!(result, Ok(SetupOutcome::Restart));
            assert!(!saved.unwrap().parent().unwrap().exists());
            println!(
                "Verified {} {} ({} bytes), removed download.",
                VERSION, pkg.architecture, pkg.bytes
            );
        }
    }
}
