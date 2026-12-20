//! Windows gives a newly connected microphone the communications role unless
//! someone chose that role by hand, so Discord and similar apps would move
//! to a silent cable each time cables connect. Save the default devices
//! before connecting and give back every role a cable took.

// Method names follow the Windows interface.
#![allow(non_snake_case)]

use std::ffi::c_void;
use wasapi::{DeviceEnumerator, DeviceState, Direction, Role};
use windows::{
    core::{interface, IUnknown, IUnknown_Vtbl, BOOL, GUID, HRESULT, HSTRING, PCWSTR},
    Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        Media::Audio::{eCommunications, eConsole, eMultimedia, ERole},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
        },
    },
};

// Windows has no documented way to choose a default device. Sound settings
// and established tools such as EarTrumpet use this interface, unchanged
// since Windows 7. Only SetDefaultEndpoint is called. The methods before it
// keep the vtable layout.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, device: PCWSTR, format: *mut *mut c_void) -> HRESULT;
    fn GetDeviceFormat(&self, device: PCWSTR, default: BOOL, format: *mut *mut c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, device: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, device: PCWSTR, endpoint: *mut c_void, mix: *mut c_void) -> HRESULT;
    fn GetProcessingPeriod(
        &self,
        device: PCWSTR,
        default: BOOL,
        period: *mut i64,
        minimum: *mut i64,
    ) -> HRESULT;
    fn SetProcessingPeriod(&self, device: PCWSTR, period: *mut i64) -> HRESULT;
    fn GetShareMode(&self, device: PCWSTR, mode: *mut c_void) -> HRESULT;
    fn SetShareMode(&self, device: PCWSTR, mode: *mut c_void) -> HRESULT;
    fn GetPropertyValue(
        &self,
        device: PCWSTR,
        fx: BOOL,
        key: *const c_void,
        value: *mut c_void,
    ) -> HRESULT;
    fn SetPropertyValue(
        &self,
        device: PCWSTR,
        fx: BOOL,
        key: *const c_void,
        value: *mut c_void,
    ) -> HRESULT;
    fn SetDefaultEndpoint(&self, device: PCWSTR, role: ERole) -> HRESULT;
}

const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

const ROLES: [(Role, ERole); 3] = [
    (Role::Console, eConsole),
    (Role::Multimedia, eMultimedia),
    (Role::Communications, eCommunications),
];

/// Enter COM for this call. GPUI's thread may already be a single-threaded
/// apartment: borrow it then, without uninitializing it.
struct Apartment(bool);
impl Apartment {
    fn enter() -> Result<Self, String> {
        // SAFETY: paired with CoUninitialize in drop when it succeeded.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            return Ok(Self(false));
        }
        hr.ok().map_err(|e| e.to_string())?;
        Ok(Self(true))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: enter initialized COM on this thread. Every COM
            // object made inside the apartment has already dropped.
            unsafe { CoUninitialize() }
        }
    }
}

/// The default device for each direction and role, by endpoint ID.
pub(crate) struct Saved(Vec<(Direction, Role, ERole, String)>);

pub(crate) fn save() -> Saved {
    let mut saved = Vec::new();
    let Ok(_com) = Apartment::enter() else {
        return Saved(saved);
    };
    let Ok(devices) = DeviceEnumerator::new() else {
        return Saved(saved);
    };
    for direction in [Direction::Render, Direction::Capture] {
        for (role, erole) in ROLES {
            // A role with no device has nothing to give back.
            if let Ok(id) = devices
                .get_default_device_for_role(direction, role)
                .and_then(|d| d.get_id())
            {
                saved.push((direction, role, erole, id));
            }
        }
    }
    Saved(saved)
}

impl Saved {
    pub(crate) fn restore(&self) -> Result<(), String> {
        if self.0.is_empty() {
            return Ok(());
        }
        let _com = Apartment::enter()?;
        let devices = DeviceEnumerator::new().map_err(|e| e.to_string())?;
        let mut taken = Vec::new();
        for (direction, role, erole, id) in &self.0 {
            let Ok(now) = devices.get_default_device_for_role(*direction, *role) else {
                continue;
            };
            let cable = now.get_id().is_ok_and(|now| now != *id)
                && now
                    .get_interface_friendlyname()
                    .is_ok_and(|name| super::is_cable(&name));
            // The earlier default may have gone in the meantime.
            let present = devices
                .get_device(id)
                .and_then(|d| d.get_state())
                .is_ok_and(|s| s == DeviceState::Active);
            if cable && present {
                taken.push((HSTRING::from(id.as_str()), *erole));
            }
        }
        if taken.is_empty() {
            return Ok(());
        }
        // SAFETY: plain COM activation inside the apartment above.
        let policy: IPolicyConfig = unsafe { CoCreateInstance(&POLICY_CONFIG, None, CLSCTX_ALL) }
            .map_err(|e| e.to_string())?;
        for (id, role) in taken {
            // SAFETY: the interface came from the class registered for it,
            // and `id` outlives the call.
            unsafe { policy.SetDefaultEndpoint(PCWSTR(id.as_ptr()), role) }
                .ok()
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}
