use super::{Defaults, SystemMic};
use windows::core::{interface, IUnknown, IUnknown_Vtbl, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCapture, ERole, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};

/// Undocumented, but the only way to change the default device; the same one audio switcher tools use.
/// Only `set_default_endpoint` is called; the entries before it hold its place in the vtable.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    unsafe fn get_mix_format(&self) -> HRESULT;
    unsafe fn get_device_format(&self) -> HRESULT;
    unsafe fn reset_device_format(&self) -> HRESULT;
    unsafe fn set_device_format(&self) -> HRESULT;
    unsafe fn get_processing_period(&self) -> HRESULT;
    unsafe fn set_processing_period(&self) -> HRESULT;
    unsafe fn get_share_mode(&self) -> HRESULT;
    unsafe fn set_share_mode(&self) -> HRESULT;
    unsafe fn get_property_value(&self) -> HRESULT;
    unsafe fn set_property_value(&self) -> HRESULT;
    unsafe fn set_default_endpoint(&self, device_id: PCWSTR, role: ERole) -> HRESULT;
}

const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

struct Com(bool);

impl Com {
    /// A thread that already runs another apartment type can still make these calls.
    fn init() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn id_of(device: &IMMDevice) -> Option<String> {
    unsafe {
        let raw: PWSTR = device.GetId().ok()?;
        let id = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        id
    }
}

fn name_of(device: &IMMDevice) -> Option<String> {
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        Some(value.to_string())
    }
}

/// (id, name) of every active recording device.
fn inputs() -> Vec<(String, String)> {
    let _com = Com::init();
    let list = || -> windows::core::Result<Vec<(String, String)>> {
        unsafe {
            let devices = enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            Ok((0..devices.GetCount()?)
                .filter_map(|i| devices.Item(i).ok())
                .filter_map(|d| Some((id_of(&d)?, name_of(&d)?)))
                .collect())
        }
    };
    list().unwrap_or_default()
}

pub struct WindowsMic;

impl SystemMic for WindowsMic {
    fn supported(&self) -> bool {
        true
    }

    fn defaults(&self) -> Defaults {
        let _com = Com::init();
        let Ok(devices) = enumerator() else { return Defaults::default() };
        std::array::from_fn(|role| {
            unsafe { devices.GetDefaultAudioEndpoint(eCapture, ERole(role as i32)) }.ok().and_then(|d| id_of(&d))
        })
    }

    fn virtual_id(&self) -> Option<String> {
        let label = crate::virtual_mic::label().to_lowercase();
        inputs().into_iter().find(|(_, n)| n.to_lowercase().starts_with(&label)).map(|(id, _)| id)
    }

    fn first_real_id(&self) -> Option<String> {
        inputs().into_iter().find(|(_, n)| !crate::virtual_mic::is_virtual(n)).map(|(id, _)| id)
    }

    fn name(&self, id: &str) -> Option<String> {
        inputs().into_iter().find(|(i, _)| i == id).map(|(_, n)| n)
    }

    fn set_default(&self, role: usize, id: &str) -> Result<(), String> {
        let _com = Com::init();
        let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let policy: IPolicyConfig =
                CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
            policy.set_default_endpoint(PCWSTR(wide.as_ptr()), ERole(role as i32)).ok().map_err(|e| e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sets each current default to itself, so the call is exercised without changing anything.
    #[test]
    #[ignore = "talks to the real audio system"]
    fn reassigning_the_current_defaults_succeeds() {
        let before = WindowsMic.defaults();
        for (role, id) in before.iter().enumerate() {
            if let Some(id) = id {
                println!("role {role}: {:?}", WindowsMic.name(id));
                WindowsMic.set_default(role, id).unwrap();
            }
        }
        println!("virtual mic: {:?}", WindowsMic.virtual_id().and_then(|id| WindowsMic.name(&id)));
        assert_eq!(WindowsMic.defaults(), before);
    }
}
