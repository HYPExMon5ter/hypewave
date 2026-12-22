//! Access to COM, which Windows uses for its audio device functions.
use windows::Win32::{
    Foundation::RPC_E_CHANGED_MODE,
    System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
};

/// Enter COM for this call. The thread may already be a single-threaded
/// apartment, as GPUI's is: borrow it then, without uninitializing it.
pub(crate) struct Apartment(bool);

impl Apartment {
    pub(crate) fn enter() -> Result<Self, String> {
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
