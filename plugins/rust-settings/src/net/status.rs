//! Opens the native Windows Network Connection Status (or Properties) dialog for an adapter GUID.
//!
//! Uses `SHParseDisplayName` + `ShellExecuteExW(SEE_MASK_INVOKEIDLIST)` against the Network
//! Connections shell folder (`CLSID_NetworkConnections`), so it works even when Explorer is not
//! the active shell and never spawns a command-line shell.

use crate::wide;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, S_FALSE, S_OK},
    System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    },
    UI::{
        Shell::{
            Common::ITEMIDLIST, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
            SHParseDisplayName, ShellExecuteExW,
        },
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

/// `CLSID_NetworkConnections` (`netshell.dll`).
const NET_CONNECTIONS_CLSID: &str = "::{7007ACC7-3202-11D1-AAD2-00805FC1270E}";

/// Returns `true` when `s` is a canonical braced GUID (`{8-4-4-4-12}` ASCII hex).
pub(crate) fn is_braced_guid(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 38 || b[0] != b'{' || b[37] != b'}' {
        return false;
    }
    b[1..37].iter().enumerate().all(|(i, &c)| match i {
        8 | 13 | 18 | 23 => c == b'-',
        _ => c.is_ascii_hexdigit(),
    })
}

/// Builds the shell namespace parsing path for an adapter GUID inside Network Connections.
pub(crate) fn shell_path(guid: &str) -> Option<String> {
    let trimmed = guid.trim();
    is_braced_guid(trimmed).then(|| format!("{NET_CONNECTIONS_CLSID}\\{trimmed}"))
}

/// Shell verbs to try for an adapter item in `netshell.dll`.
///
/// Connected adapters use the default verb (`None`), which opens the Network Connection Status
/// dialog (with Details, Properties, Disable, and Diagnose), falling back to `"properties"`.
/// Disconnected adapters invoke `"properties"` directly because Status is unavailable and the
/// default verb can trigger Connect/Enable.
pub(crate) fn verbs_for_adapter(up: bool) -> &'static [Option<&'static str>] {
    if up { &[None, Some("properties")] } else { &[Some("properties")] }
}

struct ComGuard(bool);

impl ComGuard {
    fn init_sta() -> Self {
        let hr = unsafe {
            CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32)
        };
        Self(hr == S_OK || hr == S_FALSE)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

struct PidlGuard(*mut ITEMIDLIST);

impl Drop for PidlGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CoTaskMemFree(self.0 as *const c_void) };
        }
    }
}

/// Opens the native Windows Network Connection Status (when `up`) or Properties dialog for `guid`.
pub(crate) fn open(hwnd: HWND, guid: &str, up: bool) -> bool {
    let Some(path) = shell_path(guid) else {
        return false;
    };
    let _com = ComGuard::init_sta();
    let mut pidl: *mut ITEMIDLIST = null_mut();
    let hr = unsafe { SHParseDisplayName(wide(&path).as_ptr(), null_mut(), &mut pidl, 0, null_mut()) };
    if hr < 0 || pidl.is_null() {
        return false;
    }
    let _pidl = PidlGuard(pidl);

    for &verb in verbs_for_adapter(up) {
        let verb_w = verb.map(wide);
        let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI;
        sei.hwnd = hwnd;
        sei.lpVerb = verb_w.as_ref().map_or(null(), Vec::as_ptr);
        sei.lpIDList = pidl as *mut c_void;
        sei.nShow = SW_SHOWNORMAL;
        if unsafe { ShellExecuteExW(&mut sei) } != 0 {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_braced_adapter_guids() {
        assert!(is_braced_guid("{12345678-9ABC-DEF0-1234-56789ABCDEF0}"));
        assert!(is_braced_guid("{00000000-0000-0000-0000-000000000001}"));
        assert!(!is_braced_guid("12345678-9ABC-DEF0-1234-56789ABCDEF0"));
        assert!(!is_braced_guid("{12345678-9ABC-DEF0-1234-56789ABCDEFG}"));
        assert!(!is_braced_guid("{12345678-9ABC-DEF0-1234-56789ABCDEF0}\\..\\cmd"));
        assert!(!is_braced_guid(""));
    }

    #[test]
    fn builds_network_connections_shell_path() {
        assert_eq!(
            shell_path(" {12345678-9ABC-DEF0-1234-56789ABCDEF0} ").as_deref(),
            Some("::{7007ACC7-3202-11D1-AAD2-00805FC1270E}\\{12345678-9ABC-DEF0-1234-56789ABCDEF0}")
        );
        assert_eq!(shell_path("not-a-guid"), None);
    }

    #[test]
    fn chooses_safe_verbs_for_connected_and_disconnected_adapters() {
        assert_eq!(verbs_for_adapter(true), &[None, Some("properties")]);
        assert_eq!(verbs_for_adapter(false), &[Some("properties")]);
    }
}
