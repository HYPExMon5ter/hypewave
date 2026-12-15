use super::{Device, EditEndpoint, Reading, Result};
use ::windows::{
    core::{Interface, HSTRING},
    Win32::{
        Media::Audio::{
            eCapture, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, IMMEndpoint,
            MMDeviceEnumerator,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
        },
    },
};

pub(super) fn access(device: &Device, input: bool, edit: Option<EditEndpoint>) -> Result<Reading> {
    let id = device
        .id
        .parse::<cpal::DeviceId>()
        .map_err(|_| "Invalid device identity.")?;
    if id.host() != cpal::HostId::Wasapi || id.id().is_empty() || id.id().contains('\0') {
        return Err("Choose a Windows audio endpoint.".into());
    }
    let id = HSTRING::from(id.id());
    // CPAL's snapshot may be stale. Reopen the exact endpoint and check its
    // direction every time. Never substitute the default microphone or output.
    let read = || -> ::windows::core::Result<Reading> {
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() }
            }
        }
        // SAFETY: the apartment and all COM interfaces live on this single worker.
        // The guard is installed only after a successful COM initialization.
        unsafe {
            // CPAL may already own an STA on this worker. Borrow it without uninitializing it.
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _apartment = if hr == ::windows::Win32::Foundation::RPC_E_CHANGED_MODE {
                None
            } else {
                hr.ok()?;
                Some(Apartment)
            };
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let endpoint = devices.GetDevice(&id)?;
            if endpoint.cast::<IMMEndpoint>()?.GetDataFlow()?
                != if input { eCapture } else { eRender }
            {
                return Err(::windows::core::Error::from(
                    ::windows::Win32::Foundation::E_INVALIDARG,
                ));
            }
            let volume: IAudioEndpointVolume = endpoint.Activate(CLSCTX_ALL, None)?;
            match edit {
                Some(EditEndpoint::Level(l)) => {
                    volume.SetMasterVolumeLevelScalar(l, std::ptr::null())?
                }
                Some(EditEndpoint::Mute(b)) => volume.SetMute(b, std::ptr::null())?,
                None => {}
            }
            Ok(Reading {
                level: volume.GetMasterVolumeLevelScalar()?,
                db: volume.GetMasterVolumeLevel()?,
                muted: volume.GetMute()?.as_bool(),
            })
        }
    };
    read().map_err(|err| format!("Could not confirm device levels. Refresh to check. {err}"))
}

#[test]
#[ignore = "Requires the connected Wave:3. Reads level and mute only."]
fn wave3_endpoint_readback() {
    let devices = hypewave::audio::hardware();
    let mic = devices
        .inputs
        .iter()
        .find(|d| d.name.ends_with("(Elgato Wave:3)"))
        .expect("Wave:3 input");
    let headphones = super::paired_output(mic, &devices.outputs).expect("Wave:3 output");
    for (d, input) in [(mic, true), (headphones, false)] {
        let r = access(d, input, None).expect("read endpoint");
        assert!((0.0..=1.).contains(&r.level) && r.db.is_finite());
        assert!(access(d, !input, None).is_err());
    }
}
