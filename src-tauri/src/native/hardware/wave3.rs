//! First generation Wave:3 only. Never detach a driver, reset a device,
//! claim the audio or firmware interface, or guess a control on a new model.
//! See docs/HARDWARE.md for the protocol sources and supported fields.
use super::{Control, Result};
use nusb::{
    transfer::{ControlIn, ControlOut, ControlType, Recipient},
    MaybeFuture,
};
use std::time::Duration;
const CONTROL: u8 = 3;
const INDEX: u16 = 0x3303;
const WAIT: Duration = Duration::from_millis(650);

fn open() -> Result<(nusb::DeviceId, nusb::Interface)> {
    let mut candidates = nusb::list_devices()
        .wait()
        .map_err(|_| "Cannot list USB devices.")?
        .filter(|d| d.vendor_id() == 0x0fd9 && d.product_id() == 0x0070);
    let device = candidates
        .next()
        .ok_or("No first-generation Wave:3 is connected.")?;
    if candidates.next().is_some() {
        return Err(
            "More than one Wave:3 is connected. Use the system controls for the selected device."
                .into(),
        );
    }
    if !device
        .interfaces()
        .any(|i| i.interface_number() == CONTROL && i.class() == 0xff && i.subclass() == 0xf0)
    {
        return Err("This Wave:3 does not expose its supported control interface.".into());
    }
    let handle=device.open().wait().and_then(|d|d.claim_interface(CONTROL).wait())
        .map_err(|e|format!("Cannot open Wave:3 controls. Check device permissions or close another app using this microphone. {e}"))?;
    Ok((device.id(), handle))
}
fn read(iface: &nusb::Interface, value: u16, length: u16) -> Result<Vec<u8>> {
    iface
        .control_in(
            ControlIn {
                control_type: ControlType::Class,
                recipient: Recipient::Interface,
                request: 0x85,
                value,
                index: INDEX,
                length,
            },
            WAIT,
        )
        .wait()
        .map_err(|e| format!("Unable to read the Wave:3. {e}"))
}

const STALE: &str = "The microphone changed since the last read. Refresh levels and try again.";
const UNKNOWN: &str = "The device did not confirm the change. Refresh levels before continuing.";
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Snapshot {
    identity: Option<nusb::DeviceId>,
    pub firmware: [u8; 3],
    config: [u8; 16],
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Level(Control, f32),
    MuteMic(bool),
    MutePhones(bool),
    Clipguard(bool),
    LowCut(bool),
    Dial(u8),
}

impl Control {
    fn fixed(self) -> (usize, i16, i16, i16) {
        // Byte offset, minimum, maximum and step in signed 8.8 units.
        match self {
            Self::Input => (0, 0, 40 * 256, 128),
            Self::Headphones => (7, -60 * 256, 0, 128),
            Self::Monitor => (10, 0, 100 * 256, 5 * 256),
        }
    }
    pub(super) fn snap(self, ratio: f32) -> f32 {
        let (_, lo, hi, step) = self.fixed();
        let ticks = f32::from((hi - lo) / step);
        (ratio.clamp(0., 1.) * ticks).round() / ticks
    }
    pub(super) fn display(self, ratio: f32) -> String {
        let (_, lo, hi, _) = self.fixed();
        let number = (f32::from(lo) + f32::from(hi - lo) * self.snap(ratio)) / 256.;
        if self == Self::Monitor {
            format!("{number:.0}%")
        } else {
            format!("{number:.1} dB")
        }
    }
}

impl Snapshot {
    pub(super) fn example() -> Self {
        Self {
            identity: None,
            firmware: [1, 2, 2],
            config: [0, 22, 0, 0, 0, 1, 0, 0, 244, 0, 0, 50, 1, 0, 0, 0],
        }
    }
    fn parse(identity: Option<nusb::DeviceId>, version: &[u8], config: &[u8]) -> Result<Self> {
        if version.len() != 52 || version[..2] != [5, 3] {
            return Err("This Wave:3 firmware uses an unsupported control format.".into());
        }
        let config: [u8; 16] = config
            .try_into()
            .map_err(|_| "Incomplete Wave:3 configuration.")?;
        for control in [Control::Input, Control::Headphones, Control::Monitor] {
            let (pos, lo, hi, _) = control.fixed();
            if !(lo..=hi).contains(&i16::from_le_bytes([config[pos], config[pos + 1]])) {
                return Err("Unrecognized Wave:3 range. Use system controls.".into());
            }
        }
        if [4, 5, 6, 9].iter().any(|i| config[*i] > 1) || !(1..=3).contains(&config[12]) {
            return Err("Unrecognized Wave:3 settings. Use system controls.".into());
        }
        Ok(Self {
            identity,
            firmware: [version[21], version[22], version[23]],
            config,
        })
    }
    pub(super) fn clipguard(&self) -> bool {
        self.config[5] == 1
    }
    pub(super) fn low_cut(&self) -> bool {
        self.config[6] == 1
    }
    pub(super) fn mic_muted(&self) -> bool {
        self.config[4] == 1
    }
    pub(super) fn phones_muted(&self) -> bool {
        self.config[9] == 1
    }
    pub(super) fn dial(&self) -> u8 {
        self.config[12]
    }
    pub(super) fn level(&self, control: Control) -> f32 {
        let (pos, lo, hi, _) = control.fixed();
        f32::from(i16::from_le_bytes([self.config[pos], self.config[pos + 1]]) - lo)
            / f32::from(hi - lo)
    }
    fn edit(mut self, change: Change) -> Result<Self> {
        if self.firmware != [1, 2, 2] {
            return Err("This firmware supports read-only access.".into());
        }
        match change {
            Change::Level(c, value) if (0.0..=1.).contains(&value) => {
                let (pos, lo, hi, _) = c.fixed();
                let fixed = lo + (f32::from(hi - lo) * c.snap(value)).round() as i16;
                self.config[pos..pos + 2].copy_from_slice(&fixed.to_le_bytes());
            }
            Change::MuteMic(v) => self.config[4] = v.into(),
            Change::MutePhones(v) => self.config[9] = v.into(),
            Change::Clipguard(v) => self.config[5] = v.into(),
            Change::LowCut(v) => self.config[6] = v.into(),
            Change::Dial(v @ 1..=3) => self.config[12] = v,
            _ => return Err("Unsupported Wave:3 setting.".into()),
        }
        Ok(self)
    }
}

// One read-modify-write followed by a fresh read. Never retry a write whose
// outcome is uncertain. Preserve the entire device record outside the selection.
trait Transport {
    fn snapshot(&self) -> Result<Snapshot>;
    fn send(&self, bytes: &[u8; 16]) -> Result<()>;
}
fn apply(usb: &impl Transport, expected: Snapshot, change: Change) -> Result<Snapshot> {
    let fresh = usb.snapshot()?;
    if fresh != expected {
        return Err(STALE.into());
    }
    let next = fresh.edit(change)?;
    if next == fresh {
        return Ok(fresh);
    }
    usb.send(&next.config)?;
    let actual = usb.snapshot().map_err(|_| UNKNOWN)?;
    if actual != next {
        return Err(UNKNOWN.into());
    }
    Ok(actual)
}
struct Device(nusb::DeviceId, nusb::Interface);
impl Transport for Device {
    fn snapshot(&self) -> Result<Snapshot> {
        let version = read(&self.1, 10, 52)?;
        if !version.starts_with(&[5, 3]) {
            return Err("Unsupported Wave:3 API version.".into());
        }
        Snapshot::parse(Some(self.0), &version, &read(&self.1, 0, 16)?)
    }
    fn send(&self, data: &[u8; 16]) -> Result<()> {
        self.1
            .control_out(
                ControlOut {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request: 5,
                    value: 0,
                    index: INDEX,
                    data,
                },
                WAIT,
            )
            .wait()
            .map_err(|_| UNKNOWN.into())
    }
}

pub(super) fn inspect() -> Result<Snapshot> {
    let (id, interface) = open()?;
    Device(id, interface).snapshot()
}
pub(super) fn update(expected: Snapshot, op: Change, simulated: bool) -> Result<Snapshot> {
    if simulated {
        return expected.edit(op);
    }
    let (id, interface) = open()?;
    if Some(id) != expected.identity {
        return Err(STALE.into());
    }
    apply(&Device(id, interface), expected, op)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    struct Fake {
        record: Cell<Snapshot>,
        writes: Cell<usize>,
        ignore: bool,
    }
    impl Transport for Fake {
        fn snapshot(&self) -> Result<Snapshot> {
            Ok(self.record.get())
        }
        fn send(&self, data: &[u8; 16]) -> Result<()> {
            self.writes.set(self.writes.get() + 1);
            if !self.ignore {
                self.record.set(Snapshot {
                    config: *data,
                    ..self.record.get()
                })
            }
            Ok(())
        }
    }
    #[test]
    #[ignore = "Requires a connected Wave:3. Only reads version and configuration."]
    fn wave3_usb_readback() {
        let s = inspect().unwrap();
        println!(
            "Validated Wave:3 API 5.3, firmware {}.{}.{}, expected ranges, flags and dial mode.",
            s.firmware[0], s.firmware[1], s.firmware[2]
        );
        assert!(s.identity.is_some());
    }
    #[test]
    fn fixed_point_roundtrips_and_preserves_unknown_bytes() {
        let mut s = Snapshot::example();
        s.config[2..4].copy_from_slice(&[126, 32]);
        s.config[13..].copy_from_slice(&[4, 5, 6]);
        for c in [Control::Input, Control::Headphones, Control::Monitor] {
            for i in 0..=120 {
                let ratio = i as f32 / 120.;
                let mut t = s.edit(Change::Level(c, ratio)).unwrap();
                assert!((t.level(c) - c.snap(ratio)).abs() < 0.0001);
                let pos = c.fixed().0;
                t.config[pos..pos + 2].copy_from_slice(&s.config[pos..pos + 2]);
                assert_eq!(t, s);
            }
        }
        assert!(s.edit(Change::Level(Control::Input, f32::NAN)).is_err());
        assert!(s.edit(Change::Dial(4)).is_err());
        assert_eq!(Control::Headphones.display(0.5), "-30.0 dB");
        assert_eq!(Control::Input.display(0.5), "20.0 dB");
        assert_eq!(Control::Monitor.display(0.54), "55%");
    }
    #[test]
    fn rejects_wrong_format_stale_edits_and_unconfirmed_writes() {
        let s = Snapshot::example();
        assert!(Snapshot::parse(None, &[0; 52], &s.config).is_err());
        let mut v = [0; 52];
        v[..2].copy_from_slice(&[5, 3]);
        assert!(Snapshot::parse(None, &v, &s.config[..12]).is_err());
        let mut invalid = s.config;
        invalid[6] = 2;
        assert!(Snapshot::parse(None, &v, &invalid).is_err());
        assert!(Snapshot::parse(None, &v, &s.config)
            .unwrap()
            .edit(Change::Dial(2))
            .is_err());
        let mut usb = Fake {
            record: Cell::new(s),
            writes: Cell::new(0),
            ignore: false,
        };
        let mut current = s;
        for (pos, op) in [
            (4, Change::MuteMic(true)),
            (5, Change::Clipguard(false)),
            (6, Change::LowCut(true)),
            (9, Change::MutePhones(true)),
            (12, Change::Dial(3)),
        ] {
            let next = apply(&usb, current, op).unwrap();
            let mut expected = current;
            expected.config[pos] = if pos == 12 {
                3
            } else {
                1 - current.config[pos]
            };
            assert_eq!(next, expected);
            current = next;
        }
        assert_eq!(apply(&usb, s, Change::MuteMic(false)).unwrap_err(), STALE);
        assert_eq!(usb.writes.get(), 5);
        usb.ignore = true;
        assert_eq!(
            apply(&usb, current, Change::MuteMic(false)).unwrap_err(),
            UNKNOWN
        );
        assert_eq!(usb.writes.get(), 6);
    }
}
