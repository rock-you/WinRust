//! Dynamic `bluetoothapis.dll` helpers for Bluetooth audio service activation and device disconnect (#768, #4170).
//! Loaded via `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` so binaries never import `bthprops.lib`.

use std::ffi::c_void;
use windows_sys::{
    Win32::{
        Devices::Bluetooth::{BLUETOOTH_DEVICE_INFO, BLUETOOTH_FIND_RADIO_PARAMS, HBLUETOOTH_RADIO_FIND},
        Foundation::{CloseHandle, FreeLibrary, HANDLE, HMODULE, INVALID_HANDLE_VALUE},
        System::{
            IO::DeviceIoControl,
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        },
    },
    core::GUID,
};

const AUDIO_SINK_UUID: u128 = 0x0000110b_0000_1000_8000_00805f9b34fb; // A2DP Sink
const HANDSFREE_UUID: u128 = 0x0000111e_0000_1000_8000_00805f9b34fb; // HFP
const HEADSET_UUID: u128 = 0x00001108_0000_1000_8000_00805f9b34fb; // HSP
const AUDIO_SERVICES: [u128; 3] = [AUDIO_SINK_UUID, HANDSFREE_UUID, HEADSET_UUID];

const BLUETOOTH_SERVICE_DISABLE: u32 = 0;
const BLUETOOTH_SERVICE_ENABLE: u32 = 1;
const ERROR_SUCCESS: u32 = 0;
const ERROR_MORE_DATA: u32 = 234;
// CTL_CODE(FILE_DEVICE_BLUETOOTH=0x41, 0x03, METHOD_BUFFERED=0, FILE_ANY_ACCESS=0)
const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x0041_000C;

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
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

struct BtApi {
    find_first: FindFirstRadioFn,
    find_next: FindNextRadioFn,
    find_close: FindRadioCloseFn,
    get_info: GetDeviceInfoFn,
    enum_svcs: EnumServicesFn,
    set_svc: SetServiceStateFn,
}

impl BtApi {
    unsafe fn load(h: HMODULE) -> Option<Self> {
        Some(Self {
            find_first: unsafe { proc_addr(h, b"BluetoothFindFirstRadio\0") }?,
            find_next: unsafe { proc_addr(h, b"BluetoothFindNextRadio\0") }?,
            find_close: unsafe { proc_addr(h, b"BluetoothFindRadioClose\0") }?,
            get_info: unsafe { proc_addr(h, b"BluetoothGetDeviceInfo\0") }?,
            enum_svcs: unsafe { proc_addr(h, b"BluetoothEnumerateInstalledServices\0") }?,
            set_svc: unsafe { proc_addr(h, b"BluetoothSetServiceState\0") }?,
        })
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

/// Returns the standard Bluetooth audio profile UUIDs currently present in `installed`.
pub(super) fn installed_audio_services(installed: &[u128]) -> Vec<u128> {
    AUDIO_SERVICES.iter().copied().filter(|svc| installed.contains(svc)).collect()
}

unsafe fn proc_addr<T>(lib: HMODULE, name: &[u8]) -> Option<T> {
    let p: Option<unsafe extern "system" fn() -> isize> = unsafe { GetProcAddress(lib, name.as_ptr()) };
    let raw: *const c_void = p.map(|f| f as *const c_void)?;
    if raw.is_null() {
        return None;
    }
    Some(unsafe { std::mem::transmute_copy(&raw) })
}

/// Iterates local Bluetooth radios until `f` returns `true` for the device matching `mac`.
fn with_device_radio(mac: &str, mut f: impl FnMut(HANDLE, u64, &BLUETOOTH_DEVICE_INFO, &BtApi) -> bool) -> bool {
    let Some(addr) = super::parse_mac(mac) else { return false };
    let dll: Vec<u16> = "bluetoothapis.dll".encode_utf16().chain([0]).collect();
    let h = unsafe { LoadLibraryExW(dll.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if h.is_null() {
        return false;
    }
    let _lib = BtLib(h);
    unsafe {
        let Some(api) = BtApi::load(h) else { return false };
        let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
        let mut radio: HANDLE = std::ptr::null_mut();
        let find = (api.find_first)(&params, &mut radio);
        if find.is_null() {
            return false;
        }
        let mut ok = false;
        loop {
            let guard = RadioHandle(radio);
            if !guard.0.is_null() && guard.0 != INVALID_HANDLE_VALUE {
                let mut info = BLUETOOTH_DEVICE_INFO {
                    dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
                    ..Default::default()
                };
                info.Address.Anonymous.ullLong = addr;
                if (api.get_info)(guard.0, &mut info) == ERROR_SUCCESS
                    && (info.fRemembered != 0 || info.fAuthenticated != 0 || info.fConnected != 0)
                    && f(guard.0, addr, &info, &api)
                {
                    ok = true;
                    break;
                }
            }
            radio = std::ptr::null_mut();
            if (api.find_next)(find, &mut radio) == 0 {
                break;
            }
        }
        (api.find_close)(find);
        ok
    }
}

/// Enables missing A2DP/HFP/HSP services on the paired Bluetooth device identified by `mac`.
/// Returns `true` if at least one service was successfully enabled.
pub(super) fn enable_audio_services(mac: &str) -> bool {
    with_device_radio(mac, |radio, _, info, api| {
        if (info.fRemembered == 0 && info.fAuthenticated == 0) || !is_audio_cod(info.ulClassofDevice) {
            return false;
        }
        let installed = unsafe { enumerate_installed(api.enum_svcs, radio, info) };
        let mut enabled_any = false;
        for uuid in missing_audio_services(&installed) {
            let guid = GUID::from_u128(uuid);
            if unsafe { (api.set_svc)(radio, info, &guid, BLUETOOTH_SERVICE_ENABLE) } == ERROR_SUCCESS {
                enabled_any = true;
            }
        }
        enabled_any
    })
}

/// Disconnects a Bluetooth device via `IOCTL_BTH_DISCONNECT_DEVICE` (non-destructive ACL link teardown
/// for audio and generic BR/EDR devices). When `allow_disable_services` is true and the IOCTL fails
/// on an audio device, falls back to disabling installed A2DP/HFP/HSP services via `bluetoothapis.dll`.
pub(super) fn disconnect_device(mac: &str, allow_disable_services: bool) -> bool {
    with_device_radio(mac, |radio, addr, info, api| {
        let mut returned = 0u32;
        let ioctl_ok = unsafe {
            DeviceIoControl(
                radio,
                IOCTL_BTH_DISCONNECT_DEVICE,
                (&raw const addr).cast::<c_void>(),
                size_of::<u64>() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            ) != 0
        };
        if ioctl_ok {
            return true;
        }
        if !allow_disable_services || !is_audio_cod(info.ulClassofDevice) {
            return false;
        }
        let installed = unsafe { enumerate_installed(api.enum_svcs, radio, info) };
        let mut disabled_any = false;
        for uuid in installed_audio_services(&installed) {
            let guid = GUID::from_u128(uuid);
            if unsafe { (api.set_svc)(radio, info, &guid, BLUETOOTH_SERVICE_DISABLE) } == ERROR_SUCCESS {
                disabled_any = true;
            }
        }
        disabled_any
    })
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
    fn computes_missing_and_installed_audio_services() {
        assert_eq!(missing_audio_services(&[]), vec![AUDIO_SINK_UUID, HANDSFREE_UUID, HEADSET_UUID]);
        assert_eq!(missing_audio_services(&[AUDIO_SINK_UUID, HANDSFREE_UUID]), vec![HEADSET_UUID]);
        assert!(missing_audio_services(&[AUDIO_SINK_UUID, HANDSFREE_UUID, HEADSET_UUID]).is_empty());

        let avrcp = 0x0000110e_0000_1000_8000_00805f9b34fb;
        assert!(installed_audio_services(&[]).is_empty());
        assert!(installed_audio_services(&[avrcp]).is_empty());
        assert_eq!(installed_audio_services(&[AUDIO_SINK_UUID, avrcp, HANDSFREE_UUID]), vec![AUDIO_SINK_UUID, HANDSFREE_UUID]);
    }

    #[test]
    fn converts_guid_to_u128_losslessly() {
        let g = GUID::from_u128(AUDIO_SINK_UUID);
        assert_eq!(guid_to_u128(g), AUDIO_SINK_UUID);
        assert_eq!(guid_to_u128(GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d)), 0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);
    }

    #[test]
    fn ioctl_bth_disconnect_device_matches_bthioctl_h() {
        // CTL_CODE(FILE_DEVICE_BLUETOOTH=0x41, 0x03, METHOD_BUFFERED=0, FILE_ANY_ACCESS=0)
        assert_eq!(IOCTL_BTH_DISCONNECT_DEVICE, (0x41 << 16) | (0x03 << 2));
    }
}
