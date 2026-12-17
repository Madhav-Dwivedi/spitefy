//! Audio output endpoint enumeration (WASAPI endpoint IDs on Windows) for
//! shared Soloist + Local Files output selection (MIT).

use cpal::traits::{DeviceTrait, HostTrait};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Lists active audio output endpoints. On Windows, `id` is the WASAPI endpoint ID
/// accepted by `soloist -d <id>` while `name` is the friendly device name matched by `cpal`.
pub fn list_output_devices() -> Vec<AudioOutputDevice> {
    #[cfg(windows)]
    {
        list_wasapi_output_devices()
    }
    #[cfg(not(windows))]
    {
        list_cpal_output_devices()
    }
}

/// Finds a `cpal` output device matching `preferred_name`, falling back to system default.
pub fn find_cpal_output_device(preferred_name: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Some(wanted) = preferred_name.map(str::trim).filter(|s| !s.is_empty())
        && let Ok(devices) = host.output_devices()
    {
        let mut fallback_ci = None;
        for dev in devices {
            if let Ok(name) = dev.name() {
                if name == wanted {
                    return Some(dev);
                }
                if fallback_ci.is_none() && name.eq_ignore_ascii_case(wanted) {
                    fallback_ci = Some(dev);
                }
            }
        }
        if fallback_ci.is_some() {
            return fallback_ci;
        }
    }
    host.default_output_device()
}

#[cfg(not(windows))]
fn list_cpal_output_devices() -> Vec<AudioOutputDevice> {
    let host = cpal::default_host();
    let default_name = host
        .default_output_device()
        .and_then(|d| d.name().ok())
        .unwrap_or_default();
    let mut out = Vec::new();
    if let Ok(devs) = host.output_devices() {
        for dev in devs {
            if let Ok(name) = dev.name() {
                let is_default = !default_name.is_empty() && name == default_name;
                out.push(AudioOutputDevice {
                    id: name.clone(),
                    name,
                    is_default,
                });
            }
        }
    }
    out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
    out
}

#[cfg(windows)]
fn list_wasapi_output_devices() -> Vec<AudioOutputDevice> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        STGM_READ,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;

    let devices = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);

        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return Vec::new();
        };

        let default_id = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|d| read_device_id(&d))
            .unwrap_or_default();

        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        let count = collection.GetCount().unwrap_or(0);
        let mut out = Vec::with_capacity(count as usize);

        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue;
            };
            let Some(id) = read_device_id(&device) else {
                continue;
            };
            let name = read_friendly_name(&device).unwrap_or_else(|| id.clone());
            let is_default = !default_id.is_empty() && id == default_id;
            out.push(AudioOutputDevice {
                id,
                name,
                is_default,
            });
        }

        out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
        out
    };
    return devices;

    unsafe fn read_device_id(device: &IMMDevice) -> Option<String> {
        unsafe {
            let pwstr = device.GetId().ok()?;
            let s = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
            s
        }
    }

    unsafe fn read_friendly_name(device: &IMMDevice) -> Option<String> {
        unsafe {
            let store = device.OpenPropertyStore(STGM_READ).ok()?;
            let mut prop = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
            let mut result = None;
            if prop.Anonymous.Anonymous.vt == VT_LPWSTR {
                let ptr = prop.Anonymous.Anonymous.Anonymous.pwszVal;
                if !ptr.is_null() {
                    result = ptr.to_string().ok();
                }
            }
            let _ = PropVariantClear(&mut prop);
            result
        }
    }
}
