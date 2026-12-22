//! Finding audio devices and noticing when they change. The system can take
//! tens of milliseconds to answer, so none of this belongs on an audio thread.
use crate::Device;
use cpal::traits::{DeviceTrait, HostTrait};
use serde::Serialize;
use std::{
    cell::OnceCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Serialize, Default, Clone)]
pub struct Inventory {
    pub inputs: Vec<Device>,
    pub outputs: Vec<Device>,
    pub apps: Vec<Device>,
    pub warnings: Vec<String>,
}

pub fn inventory() -> Inventory {
    let mut devices = hardware();
    devices.apps = crate::apps::list().unwrap_or_else(|e| {
        devices.warnings.push(format!("App audio unavailable: {e}"));
        Vec::new()
    });
    devices
}

/// Endpoint checks must not enumerate processes or poll app sessions.
pub fn hardware() -> Inventory {
    let mut found = Inventory::default();
    if let Err(e) = list(&mut found) {
        found
            .warnings
            .push(format!("Audio devices unavailable: {e}"));
    }
    for list in [&mut found.inputs, &mut found.outputs] {
        list.sort_by_key(|d| (!d.default, d.name.to_lowercase()));
    }
    found
}

// CPAL reads six properties of every device here, and panics if one goes
// away meanwhile. Reading only the names takes about half the time.
#[cfg(windows)]
fn list(found: &mut Inventory) -> Result<(), String> {
    use wasapi::{DeviceEnumerator, Direction, WasapiError};
    let _com = crate::com::Apartment::enter()?;
    let mut read = || -> Result<(), WasapiError> {
        let system = DeviceEnumerator::new()?;
        for (direction, list) in [
            (Direction::Capture, &mut found.inputs),
            (Direction::Render, &mut found.outputs),
        ] {
            let default = system
                .get_default_device(direction)
                .and_then(|d| d.get_id())
                .ok();
            for device in &system.get_device_collection(direction)? {
                let named = device.and_then(|d| Ok((d.get_id()?, d.get_friendlyname()?)));
                let Ok((id, name)) = named else {
                    continue;
                };
                list.push(Device {
                    default: default.as_ref() == Some(&id),
                    name,
                    id: cpal::DeviceId::new(cpal::HostId::Wasapi, id).to_string(),
                    game: false,
                });
            }
        }
        Ok(())
    };
    read().map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn list(found: &mut Inventory) -> Result<(), String> {
    let key = |d: &cpal::Device| d.id().ok().map(|id| id.to_string());
    let host = cpal::default_host();
    let default_in = host.default_input_device().as_ref().and_then(key);
    let default_out = host.default_output_device().as_ref().and_then(key);
    for d in host.devices().map_err(|e| e.to_string())? {
        let (Some(id), Ok(desc)) = (key(&d), d.description()) else {
            continue;
        };
        let mut name = desc.name().to_string();
        let (mut input, mut output) = (d.supports_input(), d.supports_output());
        if let Some((label, record, play)) = cable_endpoint(&id) {
            name = label;
            input &= record;
            output &= play;
        }
        for (listed, default, list) in [
            (input, &default_in, &mut found.inputs),
            (output, &default_out, &mut found.outputs),
        ] {
            if listed {
                list.push(Device {
                    default: default.as_ref() == Some(&id),
                    name: name.clone(),
                    id: id.clone(),
                    game: false,
                });
            }
        }
    }
    Ok(())
}

// PipeWire also enumerates a sink's monitor and the remap module's internal
// stream as inputs. All three can have the same label and arbitrary ordering.
// Only present the named source and playback sink for our own cable format.
pub(super) fn cable_endpoint(id: &str) -> Option<(String, bool, bool)> {
    let (host, node) = id.split_once(':')?;
    if !matches!(host, "pipewire" | "pulseaudio") {
        return None;
    }
    let internal = node.starts_with("input.");
    let node = node.strip_prefix("input.").unwrap_or(node);
    let mut fields = node.strip_prefix("hypewave_cable_")?.split('_');
    let number = fields.next()?.parse::<usize>().ok()?;
    fields.next()?.parse::<u32>().ok()?;
    fields.next()?.parse::<u128>().ok()?;
    let kind = fields.next()?;
    if fields.next().is_some() || !matches!(kind, "source" | "sink" | "sink.monitor") {
        return None;
    }
    Some((
        format!("HYPEWave Cable {number}"),
        !internal && kind == "source",
        !internal && kind == "sink",
    ))
}

/// The devices to open streams on. Windows needs some 15 ms to list them, so
/// that happens once, when the first one is opened. On Linux it happens every
/// time, because devices listed together share a connection to PulseAudio, and
/// it refuses to play to more than one of them.
#[derive(Default)]
pub struct Devices(OnceCell<Vec<cpal::Device>>);

impl Devices {
    pub(super) fn find(&self, id: &str) -> Result<cpal::Device, String> {
        let id = id
            .parse::<cpal::DeviceId>()
            .map_err(|_| "Invalid audio device ID")?;
        let list = || -> Vec<_> {
            let devices = cpal::default_host().devices();
            devices.map(Iterator::collect).unwrap_or_default()
        };
        let fresh = cfg!(target_os = "linux").then(list);
        fresh
            .as_ref()
            .unwrap_or_else(|| self.0.get_or_init(list))
            .iter()
            .find(|d| d.id().is_ok_and(|listed| listed == id))
            .cloned()
            .ok_or("Device disconnected. Refresh devices and select it again.".into())
    }
}

/// Notices when audio devices come, go or become a default.
pub struct Watch(Arc<AtomicBool>);

impl Watch {
    /// Returns nothing if the system won't tell. Look every few seconds then.
    #[cfg(not(windows))]
    pub fn start() -> Option<Self> {
        None
    }

    #[cfg(windows)]
    pub fn start() -> Option<Self> {
        use wasapi::{DeviceEnumerator, DeviceEventCallbacks};
        let changed = Arc::new(AtomicBool::new(false));
        let note = || {
            let changed = changed.clone();
            move || changed.store(true, Ordering::Release)
        };
        let (state, added, removed, default) = (note(), note(), note(), note());
        let mut events = DeviceEventCallbacks::new();
        events.set_device_state_callback(move |_, _| state());
        events.set_device_added_callback(move |_| added());
        events.set_device_removed_callback(move |_| removed());
        events.set_default_device_callback(move |_, _, _| default());
        // SAFETY: never balanced on purpose. It keeps COM alive for the
        // events below, whichever thread this runs on.
        unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() }.ok()?;
        let registered = DeviceEnumerator::new()
            .and_then(|system| system.register_notification_callback(events))
            .ok()?;
        // Listen until the process ends, so that nothing depends on the order
        // in which COM and the app shut down.
        std::mem::forget(registered);
        Some(Self(changed))
    }

    /// Whether anything changed since the last call.
    pub fn changed(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }
}
