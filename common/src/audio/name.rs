//! The editable name on the General tab of a Windows audio endpoint. Caller initializes COM.
use super::*;
use windows::Win32::{
    Devices::FunctionDiscovery::PKEY_Device_DeviceDesc,
    System::{Com::StructuredStorage::{PROPVARIANT, PROPVAR_CHANGE_FLAGS, PropVariantChangeType}, Variant::VT_LPWSTR},
};

/// The adapter and any duplicate numbering on a mixer row are not part of the name.
pub fn get(id: &str) -> Option<String> {
    if id.is_empty() || id.contains('\0') { return None; }
    let wide: Vec<_> = id.encode_utf16().chain([0]).collect();
    unsafe {
        let device = enumerator()?.GetDevice(PCWSTR(wide.as_ptr())).ok()?;
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let name = store.GetValue(&PKEY_Device_DeviceDesc).ok()?.to_string();
        (!name.is_empty()).then_some(name)
    }
}

pub const LIMIT: usize = 255;

pub fn valid(name: &str) -> bool {
    !name.trim().is_empty() && !name.chars().any(char::is_control) && name.encode_utf16().count() <= LIMIT
}

fn value(name: &str) -> Option<PROPVARIANT> {
    if !valid(name) { return None; }
    // PROPVARIANT::from(&str) is VT_BSTR. DeviceDesc requires an owned VT_LPWSTR.
    let mut result = PROPVARIANT::default();
    unsafe { PropVariantChangeType(&mut result, &PROPVARIANT::from(name), PROPVAR_CHANGE_FLAGS(0), VT_LPWSTR).ok()?; }
    Some(result)
}

/// Re-read the original endpoint before saving so a stale dialog cannot overwrite an external rename.
pub fn rename(id: &str, original: &str, name: &str) -> bool {
    let Some(mut value) = value(name) else { return false };
    if get(id).as_deref() != Some(original) { return false; }
    if original == name { return true; }
    let wide: Vec<_> = id.encode_utf16().chain([0]).collect();
    unsafe {
        let Ok(pc) = CoCreateInstance::<_, IPolicyConfig>(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) else { return false };
        pc.SetPropertyValue(PCWSTR(wide.as_ptr()), 0, std::ptr::from_ref(&PKEY_Device_DeviceDesc).cast(),
            std::ptr::from_mut(&mut value).cast()).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_unicode_in_windows_string_format_and_rejects_invalid_names() {
        let name = "🎧 Studio (左右) – Микрофон";
        let v = value(name).unwrap();
        assert_eq!(unsafe { v.Anonymous.Anonymous.vt }, VT_LPWSTR);
        assert_eq!(v.to_string(), name);
        assert!(valid(&"a".repeat(LIMIT)));
        for bad in ["", "   ", "a\0b", "a\nb", &"🎧".repeat(LIMIT / 2 + 1)] { assert!(value(bad).is_none()); }
    }

    #[test]
    #[ignore = "requires Windows audio devices; only reads their editable names"]
    fn live_device_names() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap(); }
        for mic in [false, true] {
            let list = endpoints(mic).unwrap();
            let mut count = 0;
            for dev in list.iter().filter(|d| matches!(d.state, EndpointState::Active | EndpointState::Disabled)) {
                let name = get(&dev.id).unwrap();
                assert!(valid(&name));
                // Verify the policy client's matching property key and store without writing.
                let pc = unsafe { CoCreateInstance::<_, IPolicyConfig>(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL).unwrap() };
                let wide: Vec<_> = dev.id.encode_utf16().chain([0]).collect();
                let mut description = PROPVARIANT::default();
                unsafe { pc.GetPropertyValue(PCWSTR(wide.as_ptr()), 0, std::ptr::from_ref(&PKEY_Device_DeviceDesc).cast(),
                    std::ptr::from_mut(&mut description).cast()).ok().unwrap(); }
                assert_eq!(description.to_string(), name);
                assert!(dev.name.contains(&name), "unexpected name for {}", dev.name);
                count += 1;
            }
            eprintln!("mic={mic}, read {count} active or disabled names");
        }
        unsafe { windows::Win32::System::Com::CoUninitialize(); }
    }
}
