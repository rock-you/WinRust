//! Windows adaptive brightness (`SUB_VIDEO` / `ADAPTBRIGHT`) read, write, and uninstall restore.
//! Writes both AC and DC indices on the active power scheme and saves each scheme's original AC/DC pair
//! under `HKCU\Software\WinRust\AdaptiveBrightness` so uninstall restores them.

use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, LocalFree},
        System::Power::{
            ACCESS_AC_POWER_SETTING_INDEX, ACCESS_DC_POWER_SETTING_INDEX, GetSystemPowerStatus,
            PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex,
            PowerSetActiveScheme, PowerSettingAccessCheck, PowerWriteACValueIndex,
            PowerWriteDCValueIndex, SYSTEM_POWER_STATUS,
        },
    },
    core::GUID,
};

const SUB_VIDEO: GUID = GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99);
const ADAPTBRIGHT: GUID = GUID::from_u128(0xfbd9aa66_9553_4097_ba44_ed6e9d65eab8);
const BACKUP_KEY: &str = r"HKCU\Software\WinRust\AdaptiveBrightness";

fn active_scheme() -> Option<GUID> {
    let mut p: *mut GUID = null_mut();
    unsafe {
        if PowerGetActiveScheme(null_mut(), &mut p) != ERROR_SUCCESS || p.is_null() {
            return None;
        }
        let g = *p;
        LocalFree(p as _);
        Some(g)
    }
}

fn on_battery() -> bool {
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 0 }
}

fn read_scheme(scheme: &GUID) -> Option<(u32, u32)> {
    let (mut ac, mut dc) = (0u32, 0u32);
    unsafe {
        let rc_ac = PowerReadACValueIndex(null_mut(), scheme, &SUB_VIDEO, &ADAPTBRIGHT, &mut ac);
        let rc_dc = PowerReadDCValueIndex(null_mut(), scheme, &SUB_VIDEO, &ADAPTBRIGHT, &mut dc);
        (rc_ac == ERROR_SUCCESS && rc_dc == ERROR_SUCCESS).then_some((ac, dc))
    }
}

fn write_ac_rc(scheme: &GUID, val: u32) -> u32 {
    unsafe { PowerWriteACValueIndex(null_mut(), scheme, &SUB_VIDEO, &ADAPTBRIGHT, val) }
}

fn write_dc_rc(scheme: &GUID, val: u32) -> u32 {
    unsafe { PowerWriteDCValueIndex(null_mut(), scheme, &SUB_VIDEO, &ADAPTBRIGHT, val) }
}

fn scheme_gone(rc: u32) -> bool {
    matches!(rc, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
}

fn apply_scheme(scheme: &GUID) -> bool {
    unsafe { PowerSetActiveScheme(null_mut(), scheme) == ERROR_SUCCESS }
}

fn current_on(ac: u32, dc: u32, battery: bool) -> bool {
    (if battery { dc } else { ac }) != 0
}

fn guid_eq(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

fn format_guid(g: &GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7],
    )
}

fn parse_guid(s: &str) -> Option<GUID> {
    if !s.is_ascii() {
        return None;
    }
    let s = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')).unwrap_or(s);
    let mut parts = s.split('-');
    let p1 = parts.next().filter(|p| p.len() == 8)?;
    let p2 = parts.next().filter(|p| p.len() == 4)?;
    let p3 = parts.next().filter(|p| p.len() == 4)?;
    let p4 = parts.next().filter(|p| p.len() == 4)?;
    let p5 = parts.next().filter(|p| p.len() == 12)?;
    if parts.next().is_some() {
        return None;
    }
    let data1 = u32::from_str_radix(p1, 16).ok()?;
    let data2 = u16::from_str_radix(p2, 16).ok()?;
    let data3 = u16::from_str_radix(p3, 16).ok()?;
    let mut data4 = [0u8; 8];
    data4[0] = u8::from_str_radix(&p4[0..2], 16).ok()?;
    data4[1] = u8::from_str_radix(&p4[2..4], 16).ok()?;
    for i in 0..6 {
        data4[2 + i] = u8::from_str_radix(&p5[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(GUID { data1, data2, data3, data4 })
}

fn encode_pair(ac: u32, dc: u32) -> String {
    format!("{ac},{dc}")
}

fn decode_pair(s: &str) -> Option<(u32, u32)> {
    let (ac, dc) = s.split_once(',')?;
    if dc.contains(',') {
        return None;
    }
    Some((ac.parse().ok()?, dc.parse().ok()?))
}

/// Saves the original `(ac, dc)` pair for `name` under `key` only when no valid backup exists yet.
/// Returns `Ok(true)` if a new backup entry was written, `Ok(false)` if one was already preserved, or `Err(())` on write failure.
fn ensure_backup(key: &str, name: &str, ac: u32, dc: u32) -> Result<bool, ()> {
    if crate::reg::get_text(key, name).and_then(|s| decode_pair(&s)).is_some() {
        return Ok(false);
    }
    if crate::reg::set_text(key, name, &encode_pair(ac, dc)) {
        Ok(true)
    } else {
        Err(())
    }
}

/// Current adaptive brightness state for the active power scheme and power source.
pub fn get() -> Option<bool> {
    let scheme = active_scheme()?;
    let (ac, dc) = read_scheme(&scheme)?;
    Some(current_on(ac, dc, on_battery()))
}

/// Sets adaptive brightness for both AC and DC on the active power scheme, backing up the original AC/DC pair first.
pub fn set(on: bool) -> bool {
    let Some(scheme) = active_scheme() else { return false };
    let allowed = unsafe {
        PowerSettingAccessCheck(ACCESS_AC_POWER_SETTING_INDEX, &ADAPTBRIGHT) == ERROR_SUCCESS
            && PowerSettingAccessCheck(ACCESS_DC_POWER_SETTING_INDEX, &ADAPTBRIGHT) == ERROR_SUCCESS
    };
    if !allowed {
        return false;
    }
    let Some((orig_ac, orig_dc)) = read_scheme(&scheme) else { return false };
    let name = format_guid(&scheme);
    let Ok(created_backup) = ensure_backup(BACKUP_KEY, &name, orig_ac, orig_dc) else {
        return false;
    };
    let val = u32::from(on);
    if write_ac_rc(&scheme, val) != ERROR_SUCCESS {
        if created_backup {
            let _ = crate::reg::delete_value(BACKUP_KEY, &name);
        }
        return false;
    }
    if write_dc_rc(&scheme, val) != ERROR_SUCCESS {
        let rolled_back = write_ac_rc(&scheme, orig_ac) == ERROR_SUCCESS;
        if created_backup && rolled_back {
            let _ = crate::reg::delete_value(BACKUP_KEY, &name);
        }
        return false;
    }
    if !apply_scheme(&scheme) {
        let rolled_back = write_ac_rc(&scheme, orig_ac) == ERROR_SUCCESS
            && write_dc_rc(&scheme, orig_dc) == ERROR_SUCCESS
            && apply_scheme(&scheme);
        if created_backup && rolled_back {
            let _ = crate::reg::delete_value(BACKUP_KEY, &name);
        }
        return false;
    }
    true
}

/// Restores every saved scheme's original AC/DC adaptive brightness values.
/// Keeps any backup entry that fails to restore so a subsequent uninstall or manual recovery can retry.
pub fn restore() {
    let entries = crate::reg::values(BACKUP_KEY);
    if entries.is_empty() {
        let _ = crate::reg::delete_tree(BACKUP_KEY);
        return;
    }
    let active = active_scheme();
    let mut all_cleaned = true;
    for (name, ty, data) in entries {
        let Some(scheme) = parse_guid(&name) else {
            all_cleaned = false;
            continue;
        };
        let Some((ac, dc)) = crate::reg::text(ty, &data).and_then(|s| decode_pair(&s)) else {
            all_cleaned = false;
            continue;
        };
        let rc_ac = write_ac_rc(&scheme, ac);
        let rc_dc = write_dc_rc(&scheme, dc);
        let gone = scheme_gone(rc_ac) && scheme_gone(rc_dc);
        let restored = rc_ac == ERROR_SUCCESS && rc_dc == ERROR_SUCCESS;
        let is_active = active.as_ref().is_some_and(|a| guid_eq(a, &scheme));
        let applied = !is_active || !restored || apply_scheme(&scheme);
        if (gone || (restored && applied)) && crate::reg::delete_value(BACKUP_KEY, &name) {
            continue;
        }
        all_cleaned = false;
    }
    if all_cleaned {
        let _ = crate::reg::delete_tree(BACKUP_KEY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct CleanKey(&'static str);
    impl Drop for CleanKey {
        fn drop(&mut self) {
            let _ = crate::reg::delete_tree(self.0);
        }
    }

    #[test]
    fn guid_round_trips_and_rejects_malformed() {
        let formatted = format_guid(&ADAPTBRIGHT);
        assert_eq!(formatted, "fbd9aa66-9553-4097-ba44-ed6e9d65eab8");
        let parsed = parse_guid(&formatted).unwrap();
        assert!(guid_eq(&parsed, &ADAPTBRIGHT));
        assert!(guid_eq(&parse_guid("{FBD9AA66-9553-4097-BA44-ED6E9D65EAB8}").unwrap(), &ADAPTBRIGHT));
        for bad in ["", "not-a-guid", "fbd9aa66-9553-4097-ba44-ed6e9d65eab", "fbd9aa66-9553-4097-ba44-ed6e9d65eab8-00", "zzzzzzzz-9553-4097-ba44-ed6e9d65eab8", "fbd9aa66-9553-4097-ba44-世界6e9d65eab8"] {
            assert!(parse_guid(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn pair_encoding_round_trips_and_rejects_invalid() {
        assert_eq!(encode_pair(0, 1), "0,1");
        assert_eq!(decode_pair("0,1"), Some((0, 1)));
        assert_eq!(decode_pair("1,0"), Some((1, 0)));
        for bad in ["", "1", "1,2,3", "a,1", "1,b", "-1,0"] {
            assert!(decode_pair(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn current_on_follows_active_power_source() {
        assert!(!current_on(0, 1, false));
        assert!(current_on(0, 1, true));
        assert!(current_on(1, 0, false));
        assert!(!current_on(1, 0, true));
    }

    #[test]
    fn ensure_backup_preserves_first_saved_pair() {
        let key = r"HKCU\Software\winrust-adaptbright-test-3682";
        let _guard = CleanKey(key);
        let _ = crate::reg::delete_tree(key);
        let name = format_guid(&ADAPTBRIGHT);
        assert_eq!(ensure_backup(key, &name, 0, 1), Ok(true));
        assert_eq!(crate::reg::get_text(key, &name).as_deref(), Some("0,1"));
        assert_eq!(ensure_backup(key, &name, 1, 1), Ok(false));
        assert_eq!(crate::reg::get_text(key, &name).as_deref(), Some("0,1"));
    }
}
