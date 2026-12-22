use super::CableStatus;
use crate::realtime::raise_callback_thread;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use usbip_audio::uac2::{Uac2Config, Uac2Device, Uac2Streams};
use usbip_audio::{
    usbip_exe, IsoEndpoint, IsoTiming, MonotonicClock, Server, Setup, Speed, UsbDevice,
};
use winreg::{enums::*, RegKey};

pub(super) mod defaults;
pub(super) mod setup;

// https://pid.codes/1209/0001/ is non-unique and reserved for PRIVATE TESTS ONLY.
// Obtain an assigned PID under 1209 and set HYPEWAVE_USB_PID in hex before
// redistributing builds with virtual USB support. No hardware-specific IDs are borrowed.
const TEST_PID: u16 = 1;

fn product_id() -> Result<u16, String> {
    match option_env!("HYPEWAVE_USB_PID") {
        // CI passes an empty value when the repository variable isn't set.
        None | Some("") => Ok(TEST_PID),
        Some(hex) => u16::from_str_radix(hex.trim_start_matches("0x"), 16)
            .ok()
            .filter(|pid| *pid != 0)
            .ok_or_else(|| "Invalid build-time HYPEWAVE_USB_PID.".into()),
    }
}

// Inno Setup removes a previous installation before installing a new one. A
// broken registration or an explicit override is never an invitation to do so.
fn client() -> Result<Option<PathBuf>, String> {
    if let Some(path) = usbip_exe::find().filter(|p| p.is_absolute() && p.is_file()) {
        return Ok(Some(path));
    }
    if std::env::var_os("USBIP_EXE").is_some() {
        return Err("USBIP_EXE does not point to a usable usbip.exe. Correct the full path or remove the override and restart HYPEWave.".into());
    }
    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1";
    for (hive, view) in [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, 0),
    ] {
        match RegKey::predef(hive).open_subkey_with_flags(UNINSTALL, KEY_READ | view) {
            Ok(key) => {
                if hive == HKEY_LOCAL_MACHINE {
                    if let Ok(location) = key.get_value::<String, _>("InstallLocation") {
                        let path = PathBuf::from(location).join("usbip.exe");
                        if path.is_absolute() && path.is_file() {
                            return Ok(Some(path));
                        }
                    }
                }
                return Err("Windows lists USBip as installed, but HYPEWave cannot find its client. Repair the installation or set USBIP_EXE to the full path of usbip.exe and restart HYPEWave.".into());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "Could not check Windows for an existing USBip installation. {e}"
                ))
            }
        }
    }
    Ok(None)
}

pub(super) fn status(count: usize) -> CableStatus {
    availability(count, product_id(), client(), setup::package)
}

fn availability(
    count: usize,
    pid: Result<u16, String>,
    client: Result<Option<PathBuf>, String>,
    package: impl FnOnce() -> Result<setup::Installer, String>,
) -> CableStatus {
    let mut result = CableStatus {
        supported: false,
        count,
        message: String::new(),
        installer: None,
    };
    result.message = match (pid, client) {
        (Err(error), _) | (_, Err(error)) => error,
        (_, Ok(None)) if count > 0 => {
            "USBip is missing while cables are active. Remove them before setting up USBip again."
                .into()
        }
        (_, Ok(None)) => match package() {
            Ok(installer) => {
                result.installer = Some(installer);
                "Install usbip-win2 to create HYPEWave cables for OBS, Discord and other apps. Your existing devices work without it.".into()
            }
            Err(error) => error,
        },
        (Ok(pid), Ok(Some(_))) => {
            result.supported = true;
            if pid == TEST_PID {
                "Experimental local USB audio for private testing only. Uses the shared test ID 1209:0001.".into()
            } else {
                "Experimental local USB audio.".into()
            }
        }
    };
    result
}

// The USB host queues playback in advance and requests capture later, both
// indexed by the same clock. Store frames by their exact position, not in an
// accumulating FIFO. A silent or paused source never replays earlier audio.
// Each atomic holds the full signed sample and its ring generation together.
const CAPACITY: usize = 8192;
struct Loopback(Box<[[AtomicU64; 2]]>);

impl Loopback {
    fn new() -> Self {
        Self((0..CAPACITY).map(|_| Default::default()).collect())
    }

    fn slot(&self, frame: u64) -> (&[AtomicU64; 2], u64) {
        let generation = frame / CAPACITY as u64 + 1;
        (&self.0[frame as usize % CAPACITY], generation << 32)
    }
}

// Each direction runs on its own thread of the USB server. Raise both, or a
// busy CPU delays the transfers and the cable drops out.
impl Uac2Streams for Loopback {
    fn playback(&self, frame: u64, samples: &[i32]) {
        raise_callback_thread();
        for (offset, stereo) in samples.as_chunks::<2>().0.iter().enumerate() {
            let (slot, tag) = self.slot(frame + offset as u64);
            for (sample, value) in slot.iter().zip(stereo) {
                sample.store(tag | u64::from(*value as u32), Ordering::Relaxed);
            }
        }
    }

    fn capture(&self, frame: u64, samples: &mut [i32]) {
        raise_callback_thread();
        for (offset, stereo) in samples.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let (slot, tag) = self.slot(frame + offset as u64);
            let [left, right] = slot.each_ref().map(|sample| sample.load(Ordering::Relaxed));
            if (left ^ tag) >> 32 == 0 && (right ^ tag) >> 32 == 0 {
                stereo.copy_from_slice(&[left as i32, right as i32]);
            } else {
                stereo.fill(0);
            }
        }
    }
}

/// A cable whose recording end is a line input. The library calls that end a
/// microphone, and Windows 11 runs Voice Clarity on every microphone, which
/// takes the music and game sound out as background noise.
struct LineIn(Uac2Device<Loopback>);

impl UsbDevice for LineIn {
    fn configuration_descriptor(&self) -> Vec<u8> {
        const MICROPHONE: [u8; 2] = 0x0201_u16.to_le_bytes();
        const LINE_CONNECTOR: [u8; 2] = 0x0603_u16.to_le_bytes();
        let mut bytes = self.0.configuration_descriptor();
        let mut rest = bytes.as_mut_slice();
        // Every descriptor starts with its length. An input terminal's type
        // follows its ID.
        while let Some(&length) = rest.first() {
            let (descriptor, next) = rest.split_at_mut(length.into());
            if let [17, 0x24, 0x02, _, a, b, ..] = descriptor {
                if [*a, *b] == MICROPHONE {
                    [*a, *b] = LINE_CONNECTOR;
                }
            }
            rest = next;
        }
        bytes
    }

    fn control(&self, setup: Setup, data: &[u8]) -> Result<Vec<u8>, i32> {
        const READ_CONFIGURATION: (u8, u8, u16) = (0x80, 6, 0x0200);
        if (setup.request_type, setup.request, setup.value) == READ_CONFIGURATION {
            let mut bytes = self.configuration_descriptor();
            bytes.truncate(setup.length.into());
            return Ok(bytes);
        }
        self.0.control(setup, data)
    }

    fn speed(&self) -> Speed {
        self.0.speed()
    }

    fn device_descriptor(&self) -> Vec<u8> {
        self.0.device_descriptor()
    }

    fn iso_endpoint(&self, address: u8) -> Option<IsoEndpoint> {
        self.0.iso_endpoint(address)
    }

    fn iso_out(&self, address: u8, timing: IsoTiming, packets: &[&[u8]]) {
        self.0.iso_out(address, timing, packets)
    }

    fn iso_in(
        &self,
        address: u8,
        timing: IsoTiming,
        capacity: &[usize],
        data: &mut Vec<u8>,
    ) -> Vec<usize> {
        self.0.iso_in(address, timing, capacity, data)
    }
}

/// Whether a USB device name is one of ours, as `descriptor` names it.
fn is_cable(name: &str) -> bool {
    name.strip_prefix("HYPEWave Cable ")
        .is_some_and(|n| n.parse::<u8>().is_ok())
}

fn descriptor(number: usize) -> Result<Uac2Config, String> {
    let name = format!("HYPEWave Cable {number}");
    Ok(Uac2Config {
        vendor_id: 0x1209,
        product_id: product_id()?,
        bcd_device: 0x0100,
        manufacturer: "HYPEWave".into(),
        product: name.clone(),
        serial: format!("HYPEWave-Cable-{number}"),
        sample_rate: 48_000,
        playback_channels: 2,
        capture_channels: 2,
        playback_name: Some(name.clone()),
        capture_name: Some(name),
        capture_connector: false,
    })
}

// Use the same CLI contract as usbip_audio::usbip_exe, adding CREATE_NO_WINDOW
// for the GUI process. No shell, installer, persistent attachment or remote host.
fn run(client: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(client);
    command.args(args).creation_flags(0x0800_0000);
    let output = super::run_bounded(command, "usbip-win2")?;
    if !output.status.success() {
        return Err(format!(
            "USB/IP failed ({}). {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(super) struct Cable {
    server: Arc<Server>,
    client: PathBuf,
    bus: String,
    port: u8,
}

impl Cable {
    pub(super) fn open(number: usize, first: Option<&Self>) -> Result<Self, String> {
        let client = client()?.ok_or("Open Virtual devices to install usbip-win2 first.")?;
        let device = LineIn(Uac2Device::new(descriptor(number)?, Loopback::new())?);
        let server = match first {
            Some(existing) => Arc::clone(&existing.server),
            None => Arc::new(
                Server::start(0, Arc::new(MonotonicClock::new()))
                    .map_err(|e| format!("Could not start local USB audio. {e}"))?,
            ),
        };
        let bus = format!("1-{number}");
        server.add(&bus, Arc::new(device));
        let result = run(
            &client,
            &[
                "--tcp-port",
                &server.port().to_string(),
                "attach",
                "--remote",
                "127.0.0.1",
                "--bus-id",
                &bus,
                "--once",
                "--terse",
            ],
        )
        .and_then(|text| {
            text.trim()
                .parse::<u8>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| "USB/IP did not return a valid attachment port.".to_string())
        });
        match result {
            Ok(port) => Ok(Self {
                server,
                client,
                bus,
                port,
            }),
            Err(error) => {
                server.remove(&bus);
                Err(error)
            }
        }
    }

    pub(super) fn close(&mut self) -> Result<(), String> {
        // Hub port numbers can be reused after an external disconnect. Verify
        // both the port and our loopback URL before touching the shared driver.
        let detached = run(&self.client, &["port"]).and_then(|ports| {
            let expected = format!("usbip://127.0.0.1:{}/{}", self.server.port(), self.bus);
            if owns_port(&ports, self.port, &expected) {
                run(&self.client, &["detach", "--port", &self.port.to_string()])?;
            }
            Ok(())
        });
        // Ending the export closes its connection, which unplugs the device
        // even when usbip-win2 was uninstalled and can't detach it.
        self.server.remove(&self.bus);
        if let Err(error) = detached {
            eprintln!("Closed a virtual cable without detaching it first: {error}");
        }
        Ok(())
    }
}

fn owns_port(list: &str, port: u8, url: &str) -> bool {
    let mut active = false;
    for line in list.lines().map(str::trim) {
        if let Some(row) = line.strip_prefix("Port ") {
            active = row.split(':').next().and_then(|s| s.parse::<u8>().ok()) == Some(port);
        } else if active && line.strip_prefix("-> ") == Some(url) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_are_valid_and_distinct() {
        let one = descriptor(1).unwrap();
        one.validate().unwrap();
        assert_ne!(one.serial, descriptor(2).unwrap().serial);
        assert_eq!(
            (one.capture_channels, one.playback_channels, one.sample_rate),
            (2, 2, 48_000)
        );
    }

    #[test]
    fn records_through_a_line_input_with_everything_else_unchanged() {
        let cable = LineIn(Uac2Device::new(descriptor(1).unwrap(), Loopback::new()).unwrap());
        let (plain, bytes) = (
            cable.0.configuration_descriptor(),
            cable.configuration_descriptor(),
        );
        // USB streaming feeds the speakers, and the line input is recorded.
        let inputs = bytes.windows(6).filter(|w| w[..3] == [17, 0x24, 0x02]);
        let kinds: Vec<_> = inputs.map(|w| u16::from_le_bytes([w[4], w[5]])).collect();
        assert_eq!(kinds, [0x0101, 0x0603]);
        assert_eq!(plain.len(), bytes.len());
        assert_eq!(plain.iter().zip(&bytes).filter(|(a, b)| a != b).count(), 2);

        // Windows reads the start to learn the full length, then all of it.
        let read = |length| {
            let setup = Setup {
                request_type: 0x80,
                request: 6,
                value: 0x0200,
                index: 0,
                length,
            };
            cable.control(setup, &[]).unwrap()
        };
        assert_eq!(read(9), bytes[..9]);
        assert_eq!(read(u16::MAX), bytes);
    }

    #[test]
    fn same_clock_stereo_isolated_until_wrap_with_silence_on_gaps() {
        let first = Loopback::new();
        let other = Loopback::new();
        let start = CAPACITY as u64 - 1;
        let samples = [i32::MIN, i32::MAX, 256, -256];
        let mut captured = [9; 8];
        first.playback(start, &samples);
        first.capture(start - 1, &mut captured);
        assert_eq!(captured, [0, 0, i32::MIN, i32::MAX, 256, -256, 0, 0]);
        other.capture(start, &mut captured);
        assert_eq!(captured, [0; 8]);
        first.capture(start + CAPACITY as u64, &mut captured);
        assert_eq!(captured, [0; 8]);
        first.playback(start + CAPACITY as u64, &samples);
        first.capture(start, &mut captured);
        assert_eq!(captured, [0; 8]);
    }

    #[test]
    fn never_detach_reused_or_unrelated_usb_ports() {
        let list = "Port 01: device in use\n -> usbip://127.0.0.1:1234/1-11\nPort 02: device in use\n -> usbip://127.0.0.1:1234/1-1\n";
        let url = "usbip://127.0.0.1:1234/1-1";
        assert!(owns_port(list, 2, url));
        assert!(!owns_port(list, 1, url));
        assert!(!owns_port(list, 3, url));
        assert!(!owns_port(list, 2, "usbip://127.0.0.1:4321/1-1"));
    }

    #[test]
    fn recognizes_cables_by_their_usb_name_only() {
        let named = descriptor(3).unwrap().product;
        assert!(is_cable(&named));
        assert!(!is_cable("HYPEWave Cable"));
        assert!(!is_cable("Line (HYPEWave Cable 1)"));
        assert!(!is_cable("Elgato Wave:3"));
    }
}
