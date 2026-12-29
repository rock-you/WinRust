//! The registry: native reads and writes, and the parser for `reg query` output (the installer still goes through reg.exe).

/// The value line as (type, data), e.g. ("REG_DWORD", "0x1"). None = no value in the output.
/// reg.exe writes it as `    <name>    <type>    <data>`, four spaces apart; names and data may contain spaces themselves.
pub fn value(out: &str) -> Option<(&str, &str)> {
    out.lines().find_map(|l| {
        let mut f = l.strip_prefix("    ")?.splitn(3, "    ");
        let (_, ty) = (f.next()?, f.next()?);
        ty.starts_with("REG_").then(|| (ty, f.next().unwrap_or("").trim_end()))
    })
}

/// Native read, no reg.exe process: `path` like `HKLM\SOFTWARE\X` or `HKCU\...`; `name` None = the key itself.
/// true when the key (or the value in it) exists.
pub fn exists(path: &str, name: Option<&str>) -> bool {
    raw(path, name).is_some()
}

/// A REG_DWORD read natively; None when missing or of another type.
pub fn get_dword(path: &str, name: &str) -> Option<u32> {
    raw(path, Some(name)).and_then(|(ty, b)| (ty == 4 && b.len() >= 4).then(|| u32::from_le_bytes(b[..4].try_into().unwrap())))
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The names of a key's subkeys, read natively (empty when it has none or cannot be opened).
pub fn subkeys(path: &str) -> Vec<String> { subkeys_up_to(path, u32::MAX) }

/// True if the first subkey can be enumerated. False for empty, missing or unreadable keys.
pub fn has_subkeys(path: &str) -> bool { !subkeys_up_to(path, 1).is_empty() }

fn subkeys_up_to(path: &str, limit: u32) -> Vec<String> {
    use windows_sys::Win32::System::Registry::*;
    let Some((root, sub)) = split(path) else { return vec![] };
    let mut out = vec![];
    let mut name = [0u16; 256]; // key names are at most 255 characters
    unsafe {
        let mut k = std::ptr::null_mut();
        if RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return out;
        }
        for i in 0..limit {
            let mut len = name.len() as u32;
            if RegEnumKeyExW(k, i, name.as_mut_ptr(), &mut len, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        RegCloseKey(k);
    }
    out
}

/// `HKLM\x` -> (HKEY_LOCAL_MACHINE, "x" as UTF-16). None for an unknown root.
/// When `WINRUST_SID` is set (cross-account UAC), `HKCU\...` targets `HKU\<sid>\...` like `user_args` (#642).
fn split(path: &str) -> Option<(windows_sys::Win32::System::Registry::HKEY, Vec<u16>)> {
    let sid = std::env::var(SID_ENV).ok().filter(|s| valid_sid(s));
    split_for(path, sid.as_deref())
}

fn split_for(path: &str, sid: Option<&str>) -> Option<(windows_sys::Win32::System::Registry::HKEY, Vec<u16>)> {
    use windows_sys::Win32::System::Registry::*;
    let mapped = sid.filter(|s| valid_sid(s)).map(|s| for_user(path, s));
    let path = mapped.as_deref().unwrap_or(path);
    let (root, sub) = path.split_once('\\').unwrap_or((path, ""));
    let root = match root.to_ascii_uppercase().as_str() {
        "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKU" | "HKEY_USERS" => HKEY_USERS,
        "HKCR" | "HKEY_CLASSES_ROOT" => HKEY_CLASSES_ROOT,
        _ => return None,
    };
    Some((root, w(sub)))
}

/// Writes a registry value natively, creating the key when missing (`name` "" = default value). Returns `Ok(())` or the Win32 error code.
pub fn set_value(path: &str, name: &str, ty: u32, data: &[u8]) -> Result<(), u32> {
    use windows_sys::Win32::{Foundation::ERROR_INVALID_PARAMETER, System::Registry::RegSetKeyValueW};
    let Some((root, sub)) = split(path) else { return Err(ERROR_INVALID_PARAMETER) };
    let n = w(name);
    let n_ptr = if n[0] == 0 { std::ptr::null() } else { n.as_ptr() };
    let rc = unsafe { RegSetKeyValueW(root, sub.as_ptr(), n_ptr, ty, data.as_ptr().cast(), data.len() as u32) };
    if rc == 0 { Ok(()) } else { Err(rc) }
}

/// Creates a registry key natively (succeeds if it already exists).
pub fn create_key(path: &str) -> Result<(), u32> {
    use windows_sys::Win32::{Foundation::ERROR_INVALID_PARAMETER, System::Registry::*};
    let Some((root, sub)) = split(path) else { return Err(ERROR_INVALID_PARAMETER) };
    let mut k = std::ptr::null_mut();
    let rc = unsafe { RegCreateKeyExW(root, sub.as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null(), &mut k, std::ptr::null_mut()) };
    if rc == 0 { unsafe { RegCloseKey(k) }; Ok(()) } else { Err(rc) }
}

/// Deletes a registry key and all of its subkeys/values natively (`Ok(())` if already missing).
pub fn delete_tree(path: &str) -> Result<(), u32> {
    use windows_sys::Win32::{Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_PATH_NOT_FOUND}, System::Registry::{RegDeleteKeyW, RegDeleteTreeW}};
    let Some((root, sub)) = split(path) else { return Err(ERROR_INVALID_PARAMETER) };
    let rc = unsafe { RegDeleteTreeW(root, sub.as_ptr()) };
    if rc != 0 && rc != ERROR_FILE_NOT_FOUND && rc != ERROR_PATH_NOT_FOUND {
        return Err(rc);
    }
    let rc2 = unsafe { RegDeleteKeyW(root, sub.as_ptr()) };
    if rc2 == 0 || rc2 == ERROR_FILE_NOT_FOUND || rc2 == ERROR_PATH_NOT_FOUND { Ok(()) } else { Err(rc2) }
}

/// Writes a REG_DWORD natively, returning the Win32 error code on failure.
pub fn set_dword_err(path: &str, name: &str, v: u32) -> Result<(), u32> {
    set_value(path, name, windows_sys::Win32::System::Registry::REG_DWORD, &v.to_le_bytes())
}

/// Writes a REG_DWORD natively, creating the key when missing. true on success.
pub fn set_dword(path: &str, name: &str, v: u32) -> bool {
    set_dword_err(path, name, v).is_ok()
}

/// Writes a REG_SZ (or REG_EXPAND_SZ when `expand` is true) natively, creating the key when missing.
/// An empty `name` writes the key's `(Default)` value.
pub fn set_string(path: &str, name: &str, val: &str, expand: bool) -> bool {
    use windows_sys::Win32::System::Registry::*;
    let Some((root, sub)) = split(path) else { return false };
    let v = w(val);
    let n = (!name.is_empty()).then(|| w(name));
    let n_ptr = n.as_ref().map_or(std::ptr::null(), |x| x.as_ptr());
    let ty = if expand { REG_EXPAND_SZ } else { REG_SZ };
    unsafe { RegSetKeyValueW(root, sub.as_ptr(), n_ptr, ty, v.as_ptr().cast(), (v.len() * 2) as u32) == 0 }
}

/// Deletes an existing value natively, reporting whether this call actually removed it.
/// `Ok(true)` = deleted by this call; `Ok(false)` = already missing; `Err(rc)` = Win32 error code.
pub fn delete_existing_value(path: &str, name: &str) -> Result<bool, u32> {
    use windows_sys::Win32::{Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_PATH_NOT_FOUND}, System::Registry::RegDeleteKeyValueW};
    let Some((root, sub)) = split(path) else { return Err(ERROR_INVALID_PARAMETER) };
    let rc = unsafe { RegDeleteKeyValueW(root, sub.as_ptr(), w(name).as_ptr()) };
    match rc {
        0 => Ok(true),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
        _ => Err(rc),
    }
}

/// Deletes a value natively. true when it is gone (also when it never existed).
pub fn delete_value(path: &str, name: &str) -> bool {
    delete_existing_value(path, name).is_ok()
}

/// Reads a value as `(reg_type, data)` matching journal format (REG_DWORD as decimal string).
pub fn get_typed(path: &str, name: &str) -> Option<(String, String)> {
    let (ty, b) = raw(path, Some(name))?;
    match ty {
        1 => Some(("REG_SZ".into(), text(1, &b)?)),
        2 => Some(("REG_EXPAND_SZ".into(), text(2, &b)?)),
        4 if b.len() >= 4 => Some(("REG_DWORD".into(), u32::from_le_bytes(b[..4].try_into().unwrap()).to_string())),
        _ => None,
    }
}

/// Writes a typed value (`REG_SZ`, `REG_EXPAND_SZ`, or `REG_DWORD` in decimal or `0x` hex) natively.
pub fn set_typed(path: &str, name: &str, ty: &str, data: &str) -> Result<(), String> {
    let ok = match ty {
        "REG_SZ" => set_string(path, name, data, false),
        "REG_EXPAND_SZ" => set_string(path, name, data, true),
        "REG_DWORD" => {
            let n = if let Some(hex) = data.strip_prefix("0x").or_else(|| data.strip_prefix("0X")) {
                u32::from_str_radix(hex, 16)
            } else {
                data.parse::<u32>()
            }
            .map_err(|e| format!("invalid REG_DWORD {data}: {e}"))?;
            set_dword(path, name, n)
        }
        other => return Err(format!("unsupported registry type {other}")),
    };
    if ok { Ok(()) } else { Err(format!("registry write failed: {path}\\{name}")) }
}

/// Every value of a key as (name, type, data); empty when the key is missing.
pub fn values(path: &str) -> Vec<(String, u32, Vec<u8>)> {
    use windows_sys::Win32::{Foundation::ERROR_MORE_DATA, System::Registry::*};
    let mut v = vec![];
    let Some((root, sub)) = split(path) else { return v };
    unsafe {
        let mut k = std::ptr::null_mut();
        if RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return v;
        }
        let (mut name, mut data) = (vec![0u16; 16384], vec![0u8; 4096]); // 16383 chars = the longest value name
        let mut i = 0;
        loop {
            let (mut nl, mut dl, mut ty) = (name.len() as u32, data.len() as u32, 0u32);
            let rc = RegEnumValueW(k, i, name.as_mut_ptr(), &mut nl, std::ptr::null(), &mut ty, data.as_mut_ptr(), &mut dl);
            if rc == ERROR_MORE_DATA {
                data.resize(dl as usize + 2, 0); // a big value: grow and read this index again
                continue;
            }
            if rc != 0 {
                break; // ERROR_NO_MORE_ITEMS
            }
            v.push((String::from_utf16_lossy(&name[..nl as usize]), ty, data[..dl as usize].to_vec()));
            i += 1;
        }
        RegCloseKey(k);
    }
    v
}

/// REG_SZ / REG_EXPAND_SZ data as text (as stored: %VARS% not expanded); None for other types.
pub fn text(ty: u32, b: &[u8]) -> Option<String> {
    (ty == 1 || ty == 2).then(|| {
        let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&u).trim_end_matches('\0').to_string()
    })
}

/// A REG_SZ / REG_EXPAND_SZ read natively (not expanded); None when missing or of another type.
pub fn get_text(path: &str, name: &str) -> Option<String> {
    raw(path, Some(name)).and_then(|(ty, b)| text(ty, &b))
}

/// The strings of a REG_MULTI_SZ value; empty when it is missing or of another type.
pub fn get_multi(path: &str, name: &str) -> Vec<String> {
    raw(path, Some(name)).filter(|(ty, _)| *ty == 7).map(|(_, b)| multi(&b)).unwrap_or_default()
}

fn multi(b: &[u8]) -> Vec<String> {
    let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    u.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

/// Writes a REG_SZ (`expand = false`) or REG_EXPAND_SZ (`expand = true`) natively (`name` "" = default value).
pub fn set_str_err(path: &str, name: &str, value: &str, expand: bool) -> Result<(), u32> {
    use windows_sys::Win32::System::Registry::{REG_EXPAND_SZ, REG_SZ};
    let bytes: Vec<u8> = w(value).into_iter().flat_map(u16::to_le_bytes).collect();
    set_value(path, name, if expand { REG_EXPAND_SZ } else { REG_SZ }, &bytes)
}

/// Writes an empty REG_NONE value natively (used for `OpenWithProgids` entries).
pub fn set_none_err(path: &str, name: &str) -> Result<(), u32> {
    set_value(path, name, windows_sys::Win32::System::Registry::REG_NONE, &[])
}

/// Writes a REG_SZ value natively (`name` "" = the key's default value). true when the write worked.
pub fn set_text(path: &str, name: &str, value: &str) -> bool {
    set_str_err(path, name, value, false).is_ok()
}

/// Reads a value natively as `(type_name, data)` for the change journal (DWORD in decimal, strings as UTF-16 text).
/// Returns `Ok(None)` if the key or value does not exist, `Err(rc)` on access/other errors.
pub fn query_typed(path: &str, name: &str) -> Result<Option<(String, String)>, u32> {
    use windows_sys::Win32::{Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_PATH_NOT_FOUND}, System::Registry::*};
    let Some((root, sub)) = split(path) else { return Err(ERROR_INVALID_PARAMETER) };
    unsafe {
        let mut k = std::ptr::null_mut();
        match RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut k) {
            0 => {}
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => return Ok(None),
            rc => return Err(rc),
        }
        let n = w(name);
        let n_ptr = if n[0] == 0 { std::ptr::null() } else { n.as_ptr() };
        let (mut ty, mut len) = (0u32, 0u32);
        let rc = RegQueryValueExW(k, n_ptr, std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut len);
        if matches!(rc, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) { RegCloseKey(k); return Ok(None); }
        if rc != 0 { RegCloseKey(k); return Err(rc); }
        let mut b = vec![0u8; len as usize];
        let rc = RegQueryValueExW(k, n_ptr, std::ptr::null(), &mut ty, b.as_mut_ptr(), &mut len);
        RegCloseKey(k);
        if rc != 0 { return Err(rc); }
        b.truncate(len as usize);
        let res = match ty {
            REG_DWORD if b.len() >= 4 => ("REG_DWORD", u32::from_le_bytes(b[..4].try_into().unwrap()).to_string()),
            REG_SZ => ("REG_SZ", text(ty, &b).unwrap_or_default()),
            REG_EXPAND_SZ => ("REG_EXPAND_SZ", text(ty, &b).unwrap_or_default()),
            _ => return Err(ERROR_INVALID_PARAMETER),
        };
        Ok(Some((res.0.into(), res.1)))
    }
}

/// `path` aimed at the signed-in user the installer passed (see `user_args`): `HKCU\x` -> `HKU\<sid>\x`.
pub fn user_path(path: &str) -> String {
    user_args(&[path]).remove(0)
}

pub(crate) fn raw(path: &str, name: Option<&str>) -> Option<(u32, Vec<u8>)> {
    use windows_sys::Win32::System::Registry::*;
    let (root, sub) = split(path)?;
    unsafe {
        let mut k = std::ptr::null_mut();
        if RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return None;
        }
        let r = match name {
            None => Some((0, vec![])),
            Some(n) => {
                let n = w(n);
                let (mut ty, mut len) = (0u32, 0u32);
                if RegQueryValueExW(k, n.as_ptr(), std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut len) != 0 {
                    None
                } else {
                    let mut b = vec![0u8; len as usize];
                    let ok = RegQueryValueExW(k, n.as_ptr(), std::ptr::null(), &mut ty, b.as_mut_ptr(), &mut len) == 0;
                    b.truncate(len as usize);
                    ok.then_some((ty, b))
                }
            }
        };
        RegCloseKey(k);
        r
    }
}

/// The value as a number when it is a REG_DWORD; None when missing or of another type.
pub fn dword(out: &str) -> Option<u32> {
    match value(out)? {
        ("REG_DWORD", d) => u32::from_str_radix(d.trim_start_matches("0x"), 16).ok(),
        _ => None,
    }
}

/// Set by the installer for its children when the signed-in user is not the elevated account (UAC was answered with another
/// administrator): the SID of the signed-in user. Per-user keys then go to `HKU\<sid>`, not to the elevated account's HKCU.
pub const SID_ENV: &str = "WINRUST_SID";

pub fn valid_sid(s: &str) -> bool {
    s.strip_prefix("S-1-").is_some_and(|rest| {
        rest.split('-').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// A reg.exe key argument aimed at the user `sid`: `HKCU\x` becomes `HKU\<sid>\x`. Anything else (HKLM, values, flags) is unchanged.
pub fn for_user(arg: &str, sid: &str) -> String {
    let rest = ["HKCU", "HKEY_CURRENT_USER"].iter().find_map(|p| {
        (arg.len() >= p.len() && arg.is_char_boundary(p.len()) && arg[..p.len()].eq_ignore_ascii_case(p))
            .then(|| &arg[p.len()..])
            .filter(|r| r.is_empty() || r.starts_with('\\'))
    });
    rest.map_or_else(|| arg.to_string(), |r| format!("HKU\\{sid}{r}"))
}

/// `for_user` for the SID the installer passed in the environment; the arguments as they are when it passed none.
pub fn user_args(args: &[&str]) -> Vec<String> {
    let sid = std::env::var(SID_ENV).ok().filter(|s| valid_sid(s));
    args.iter().map(|a| sid.as_deref().map_or_else(|| a.to_string(), |s| for_user(a, s))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_multi_string() {
        let bytes: Vec<u8> = "en-US\0ja\0\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(multi(&bytes), ["en-US", "ja"]);
        assert!(multi(&[]).is_empty());
    }

    #[test]
    fn aims_hkcu_at_the_given_user() {
        assert_eq!(for_user(r"HKCU\Software\X", "S-1-5-21-1-2-3-1001"), r"HKU\S-1-5-21-1-2-3-1001\Software\X");
        assert_eq!(for_user("HKEY_CURRENT_USER", "S-1-5-21-9"), r"HKU\S-1-5-21-9");
        assert_eq!(for_user(r"HKLM\SOFTWARE\X", "S-1-5-21-9"), r"HKLM\SOFTWARE\X");
        assert_eq!(for_user(r"HKCUX\a", "S-1-5-21-9"), r"HKCUX\a");
        assert_eq!(for_user("/v", "S-1-5-21-9"), "/v");
        assert!(valid_sid("S-1-5-21-1-2-3-1001") && !valid_sid("S-1-5-x; calc") && !valid_sid(""));
        for bad in ["S-1-", "S-1-S", "S-1--", "S-1-5-", "S-1-5--21"] {
            assert!(!valid_sid(bad), "{bad}");
        }
    }

    #[test]
    fn native_split_follows_signed_in_user_hive() {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS};
        let sid = "S-1-5-21-1-2-3-1001";
        assert_eq!(split_for(r"HKCU\Software\rs-shell", Some(sid)), Some((HKEY_USERS, w(r"S-1-5-21-1-2-3-1001\Software\rs-shell"))));
        assert_eq!(split_for(r"hkcu\Software\rs-shell", Some(sid)), Some((HKEY_USERS, w(r"S-1-5-21-1-2-3-1001\Software\rs-shell"))));
        assert_eq!(split_for(r"HKCU\Software\rs-shell", None), Some((HKEY_CURRENT_USER, w(r"Software\rs-shell"))));
        assert_eq!(split_for(r"HKCU\Software\rs-shell", Some("not-a-sid")), Some((HKEY_CURRENT_USER, w(r"Software\rs-shell"))));
        assert_eq!(split_for(r"HKLM\SOFTWARE\X", Some(sid)), Some((HKEY_LOCAL_MACHINE, w(r"SOFTWARE\X"))));
    }

    #[test]
    fn reads_reg_query_output() {
        let key = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\REG_X\r\n";
        assert_eq!(dword(&format!("{key}    AllowTelemetry    REG_DWORD    0x1a\r\n\r\n")), Some(26));
        assert_eq!(value(&format!("{key}    Debugger    REG_SZ    \"C:\\Program Files\\x.exe\" /e\r\n")), Some(("REG_SZ", "\"C:\\Program Files\\x.exe\" /e")));
        assert_eq!(value("    (Default)    REG_SZ    \r\n"), Some(("REG_SZ", "")));
        assert_eq!(dword("    V    REG_SZ    0x1\r\n"), None);
        assert_eq!(value("ERROR: The system was unable to find the specified registry key or value."), None);
    }

    #[test]
    fn native_write_enumerate_delete() {
        let k = r"HKCU\Software\winrust-reg-test-5c1d";
        assert!(set_dword(k, "a", 7) && get_dword(k, "a") == Some(7));
        assert!(set_dword(k, "a", 0x8000_0001) && get_dword(k, "a") == Some(0x8000_0001));
        assert_eq!(values(k), [("a".to_string(), 4, 0x8000_0001u32.to_le_bytes().to_vec())]);
        assert!(set_text(k, "s", "hello 世界") && get_text(k, "s").as_deref() == Some("hello 世界"));
        assert!(set_text(k, "", "default text") && get_text(k, "").as_deref() == Some("default text"));
        assert_eq!(delete_existing_value(k, "a"), Ok(true));
        assert!(get_dword(k, "a").is_none());
        assert_eq!(delete_existing_value(k, "a"), Ok(false), "already gone reports false");
        assert!(delete_value(k, "a"), "already gone counts as done");
        assert!(set_text(k, "s", "hello") && get_text(k, "s").as_deref() == Some("hello"));
        assert_eq!(get_typed(k, "s"), Some(("REG_SZ".into(), "hello".into())));
        assert!(set_typed(k, "d", "REG_DWORD", "42").is_ok() && get_typed(k, "d") == Some(("REG_DWORD".into(), "42".into())));
        assert!(set_typed(k, "e", "REG_EXPAND_SZ", "%WINDIR%").is_ok() && get_typed(k, "e") == Some(("REG_EXPAND_SZ".into(), "%WINDIR%".into())));
        assert!(create_key(&format!(r"{k}\sub")).is_ok() && exists(&format!(r"{k}\sub"), None));
        assert!(delete_tree(k).is_ok() && !exists(k, None));
        assert!(delete_tree(k).is_ok(), "already deleted tree counts as done");
        assert!(values(r"HKCU\Software\no-such-key-winrust").is_empty());
        let sz: Vec<u8> = w(r"C:\x.exe /s").iter().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(text(1, &sz).as_deref(), Some(r"C:\x.exe /s"));
        assert_eq!(text(3, &[1, 2]), None);
        assert!(values(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion").iter().any(|(n, t, _)| n == "ProductName" && *t == 1));
    }

    #[test]
    fn native_create_query_typed_and_delete_tree() {
        let k = r"HKCU\Software\winrust-reg-typed-test-9a2e";
        let sub = r"HKCU\Software\winrust-reg-typed-test-9a2e\child";
        assert_eq!(create_key(sub), Ok(()));
        assert!(exists(sub, None));
        assert_eq!(query_typed(k, "missing"), Ok(None));
        assert_eq!(set_dword_err(k, "num", 42), Ok(()));
        assert_eq!(query_typed(k, "num"), Ok(Some(("REG_DWORD".into(), "42".into()))));
        assert_eq!(set_str_err(k, "sz", "hello 世界", false), Ok(()));
        assert_eq!(query_typed(k, "sz"), Ok(Some(("REG_SZ".into(), "hello 世界".into()))));
        assert_eq!(set_str_err(k, "exp", "%SystemRoot%\\cmd.exe", true), Ok(()));
        assert_eq!(query_typed(k, "exp"), Ok(Some(("REG_EXPAND_SZ".into(), "%SystemRoot%\\cmd.exe".into()))));
        assert_eq!(set_str_err(sub, "", "default-val", false), Ok(()));
        assert_eq!(query_typed(sub, ""), Ok(Some(("REG_SZ".into(), "default-val".into()))));
        assert!(has_subkeys(k));
        assert!(!has_subkeys(sub), "a value alone does not make a key expandable");
        assert_eq!(delete_tree(k), Ok(()));
        assert!(!exists(k, None));
        assert_eq!(delete_tree(k), Ok(()), "deleting an already missing tree succeeds");
    }

    #[test]
    fn native_read() {
        assert!(exists(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", Some("ProductName")));
        assert!(exists(r"HKLM\SOFTWARE\Microsoft", None));
        assert!(!exists(r"HKLM\SOFTWARE\no-such-key-winrust", None));
        assert!(!exists(r"BAD\x", None));
        assert!(get_dword(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentMajorVersionNumber").is_some_and(|v| v >= 10));
        assert_eq!(get_dword(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "ProductName"), None, "REG_SZ is not a DWORD");
        assert!(subkeys(r"HKLM\SOFTWARE").iter().any(|k| k == "Microsoft"));
        assert!(subkeys(r"HKLM\SOFTWARE\no-such-key-winrust").is_empty());
    }
}
