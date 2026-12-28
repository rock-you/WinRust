//! Dynamic `bluetoothapis.dll` fallback for enabling missing Bluetooth audio services (A2DP, HFP, HSP)
//! on paired devices before retrying Kernel Streaming reconnect (#768).
//! Loaded via `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` so binaries never import `bthprops.lib`.

use std::ffi::c_void;
use windows_sys::{
    Win32::{
        Devices::Bluetooth::{BLUETOOTH_DEVICE_INFO, BLUETOOTH_FIND_RADIO_PARAMS, HBLUETOOTH_RADIO_FIND},
        Foundation::{CloseHandle, FreeLibrary, HANDLE, HMODULE},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::GUID,
};

const AUDIO_SINK_UUID: u128 = 0x0000110b_0000_1000_8000_00805f9b34fb; // A2DP Sink
const HANDSFREE_UUID: u128 = 0x0000111e_0000_1000_8000_00805f9b34fb; // HFP
const HEADSET_UUID: u128 = 0x00001108_0000_1000_8000_00805f9b34fb; // HSP
const AUDIO_SERVICES: [u128; 3] = [AUDIO_SINK_UUID, HANDSFREE_UUID, HEADSET_UUID];

const BLUETOOTH_SERVICE_ENABLE: u32 = 1;
const ERROR_SUCCESS: u32 = 0;
const ERROR_MORE_DATA: u32 = 234;

type FindFirstRadioFn = unsafe extern "system" fn(*const BLUETOOTH_FIND_RADIO_PARAMS, *mut HANDLE) -> HBLUETOOTH_RADIO_FIND;
type FindNextRadioFn = unsafe extern "system" fn(HBLUETOOTH_RADIO_FIND, *mut HANDLE) -> i32;
type FindRadioCloseFn = unsafe extern "system" fn(HBLUETOOTH_RADIO_FIND) -> i32;
type GetDeviceInfoFn = unsafe extern "system" fn(HANDLE, *mut BLUETOOTH_DEVICE_INFO) -> u32;
type EnumServicesFn = unsafe extern "system" fn(HANDLE, *const BLUETOOTH_DEVICE_INFO, *mut u32, *mut GUID) -> u32;
type SetServiceStateFn = unsafe extern "system" fn(HANDLE, *const BLUETOOTH_DEVICE_INFO, *const GUID, u32) -> u32;

struct BtLib(HMODULE);

impl Drop for BtLib {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                FreeLibrary(self.0);
            }
        }
    }
}

struct RadioHandle(HANDLE);

impl Drop for RadioHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn guid_to_u128(g: GUID) -> u128 {
    let mut bytes = [0u8; 16];
    bytes[0..4].copy_from_slice(&g.data1.to_be_bytes());
    bytes[4..6].copy_from_slice(&g.data2.to_be_bytes());
    bytes[6..8].copy_from_slice(&g.data3.to_be_bytes());
    bytes[8..16].copy_from_slice(&g.data4);
    u128::from_be_bytes(bytes)
}

/// True when the Bluetooth Class of Device (CoD) advertises the Audio major service class (bit 21)
/// or the Audio/Video major device class (bits 12..8 == 0x04), avoiding probing mice/keyboards.
pub(super) fn is_audio_cod(cod: u32) -> bool {
    (cod & 0x0020_0000) != 0 || ((cod >> 8) & 0x1F) == 0x04
}

/// Returns the standard Bluetooth audio profile UUIDs not yet present in `installed`.
pub(super) fn missing_audio_services(installed: &[u128]) -> Vec<u128> {
    AUDIO_SERVICES.iter().copied().filter(|svc| !installed.contains(svc)).collect()
}

unsafe fn proc_addr<T>(lib: HMODULE, name: &[u8]) -> Option<T> {
    let p: Option<unsafe extern "system" fn() -> isize> = unsafe { GetProcAddress(lib, name.as_ptr()) };
    let raw: *const c_void = p.map(|f| f as *const c_void)?;
    if raw.is_null() {
        return None;
    }
    Some(unsafe { std::mem::transmute_copy(&raw) })
}

/// Enables missing A2DP/HFP/HSP services on the paired Bluetooth device identified by `mac`.
/// Returns `true` if at least one service was successfully enabled.
pub(super) fn enable_audio_services(mac: &str) -> bool {
    let Some(addr) = super::parse_mac(mac) else { return false };
    let dll: Vec<u16> = "bluetoothapis.dll".encode_utf16().chain([0]).collect();
    let h = unsafe { LoadLibraryExW(dll.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if h.is_null() {
        return false;
    }
    let _lib = BtLib(h);
    unsafe {
        let Some(find_first) = proc_addr::<FindFirstRadioFn>(h, b"BluetoothFindFirstRadio\0") else { return false };
        let Some(find_next) = proc_addr::<FindNextRadioFn>(h, b"BluetoothFindNextRadio\0") else { return false };
        let Some(find_close) = proc_addr::<FindRadioCloseFn>(h, b"BluetoothFindRadioClose\0") else { return false };
        let Some(get_info) = proc_addr::<GetDeviceInfoFn>(h, b"BluetoothGetDeviceInfo\0") else { return false };
        let Some(enum_svcs) = proc_addr::<EnumServicesFn>(h, b"BluetoothEnumerateInstalledServices\0") else { return false };
        let Some(set_svc) = proc_addr::<SetServiceStateFn>(h, b"BluetoothSetServiceState\0") else { return false };

        let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
        let mut radio: HANDLE = std::ptr::null_mut();
        let find = find_first(&params, &mut radio);
        if find.is_null() {
            return false;
        }
        let mut enabled_any = false;
        loop {
            let guard = RadioHandle(radio);
            if !guard.0.is_null() {
                let mut info = BLUETOOTH_DEVICE_INFO {
                    dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
                    ..Default::default()
                };
                info.Address.Anonymous.ullLong = addr;
                if get_info(guard.0, &mut info) == ERROR_SUCCESS
                    && (info.fRemembered != 0 || info.fAuthenticated != 0)
                    && is_audio_cod(info.ulClassofDevice)
                {
                    let installed = enumerate_installed(enum_svcs, guard.0, &info);
                    for uuid in missing_audio_services(&installed) {
                        let guid = GUID::from_u128(uuid);
                        if set_svc(guard.0, &info, &guid, BLUETOOTH_SERVICE_ENABLE) == ERROR_SUCCESS {
                            enabled_any = true;
                        }
                    }
                    break;
                }
            }
            radio = std::ptr::null_mut();
            if find_next(find, &mut radio) == 0 {
                break;
            }
        }
        find_close(find);
        enabled_any
    }
}

unsafe fn enumerate_installed(enum_svcs: EnumServicesFn, radio: HANDLE, info: &BLUETOOTH_DEVICE_INFO) -> Vec<u128> {
    let mut buf = vec![GUID::from_u128(0); 64];
    let mut count = buf.len() as u32;
    let rc = unsafe { enum_svcs(radio, info, &mut count, buf.as_mut_ptr()) };
    if rc == ERROR_MORE_DATA && count > buf.len() as u32 {
        buf.resize(count as usize, GUID::from_u128(0));
        let rc2 = unsafe { enum_svcs(radio, info, &mut count, buf.as_mut_ptr()) };
        if rc2 != ERROR_SUCCESS {
            return Vec::new();
        }
    } else if rc != ERROR_SUCCESS {
        return Vec::new();
    }
    let n = (count as usize).min(buf.len());
    buf[..n].iter().copied().map(guid_to_u128).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_audio_class_of_device() {
        assert!(is_audio_cod(0x240404)); // Headset
        assert!(is_audio_cod(0x240418)); // Headphones
        assert!(is_audio_cod(0x200414)); // Loudspeaker
        assert!(is_audio_cod(0x200000)); // Audio major service bit only
        assert!(!is_audio_cod(0x002580)); // Mouse
        assert!(!is_audio_cod(0x002540)); // Keyboard
        assert!(!is_audio_cod(0));
    }

    #[test]
    fn computes_missing_audio_services() {
        assert_eq!(missing_audio_services(&[]), vec![AUDIO_SINK_UUID, HANDSFREE_UUID, HEADSET_UUID]);
        assert_eq!(missing_audio_services(&[AUDIO_SINK_UUID, HANDSFREE_UUID]), vec![HEADSET_UUID]);
        assert!(missing_audio_services(&[AUDIO_SINK_UUID, HANDSFREE_UUID, HEADSET_UUID]).is_empty());
    }

    #[test]
    fn converts_guid_to_u128_losslessly() {
        let g = GUID::from_u128(AUDIO_SINK_UUID);
        assert_eq!(guid_to_u128(g), AUDIO_SINK_UUID);
        assert_eq!(guid_to_u128(GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d)), 0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);
    }
}
