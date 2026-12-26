//! The right-click menu (#300): the COM extensions programs add to it, each of which Windows skips when its CLSID is listed
//! under "Shell Extensions\Blocked". Only the HKCU list is written, so turning a row back on undoes it completely.
//! Our entries carry the data "WinRust": uninstalling rust-settings removes exactly those (src/install/tools.rs).
// shortcut: only COM handlers (7-Zip, antivirus, cloud drives...), not the plain "shell\verb" entries; add them if asked.

use crate::sys::{self, wide};
use std::{cell::RefCell, collections::HashMap, ptr::null_mut};
use windows_sys::Win32::{Foundation::ERROR_SUCCESS, System::Registry::*};

const BLOCKED: &str = r"Software\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked";
const ROOTS: [&str; 6] = ["*", "AllFilesystemObjects", "Directory", r"Directory\Background", "Folder", "Drive"];

thread_local! {
    static FRIENDLY: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

fn bare_clsid(clsid: &str) -> &str { clsid.trim_end_matches('-') }

/// `%SystemRoot%\...` DLL paths as the registry stores them.
fn expand_env(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let tail = &rest[a + 1..];
        let Some(b) = tail.find('%') else { out.push_str(&rest[a..]); return out; };
        out.push_str(&std::env::var(&tail[..b]).unwrap_or_else(|_| format!("%{}%", &tail[..b])));
        rest = &tail[b + 1..];
    }
    out.push_str(rest);
    out
}

/// The module behind a COM handler (`CLSID\{...}\InprocServer32`).
fn handler_dll(clsid: &str) -> Option<String> {
    let key = format!(r"CLSID\{}\InprocServer32", bare_clsid(clsid));
    let raw = sys::string_long(HKEY_CLASSES_ROOT, &key, "").or_else(|| sys::string(HKEY_CLASSES_ROOT, &key, ""))?;
    let raw = raw.trim().trim_matches('"');
    (!raw.is_empty()).then(|| expand_env(raw))
}

/// FileDescription (else ProductName) of a third-party handler DLL: the readable name people know, where the handler
/// key only says "HRShell" or "AABdzCtx". Windows' own modules keep the registry key name.
fn dll_label(clsid: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let dll = handler_dll(clsid)?;
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_ascii_lowercase();
    if dll.to_ascii_lowercase().starts_with(&sys_root) { return None; }
    unsafe {
        let w = wide(&dll);
        let size = GetFileVersionInfoSizeW(w.as_ptr(), null_mut());
        if size == 0 { return None; }
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(w.as_ptr(), 0, size, buf.as_mut_ptr() as _) == 0 { return None; }
        let (mut p, mut n) = (null_mut(), 0u32);
        if VerQueryValueW(buf.as_ptr() as _, wide(r"\VarFileInfo\Translation").as_ptr(), &mut p, &mut n) == 0 || n < 4 { return None; }
        let (lang, cp) = (*(p as *const u16), *(p as *const u16).add(1));
        for key in ["FileDescription", "ProductName"] {
            let q = wide(&format!(r"\StringFileInfo\{lang:04x}{cp:04x}\{key}"));
            let (mut v, mut vn) = (null_mut(), 0u32);
            if VerQueryValueW(buf.as_ptr() as _, q.as_ptr(), &mut v, &mut vn) != 0 && vn > 1 {
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(v as *const u16, vn as usize - 1)).trim().to_string();
                if !s.is_empty() && s.len() <= 64 && !s.contains('<') && !s.starts_with("TODO") && s != "FileDescription" { return Some(s); }
            }
        }
    }
    None
}

/// The readable label of a handler; the DLL description is looked up once per CLSID.
fn display_name(key: &str, clsid: &str) -> String {
    let base = if key.starts_with('{') {
        sys::string(HKEY_CLASSES_ROOT, &format!(r"CLSID\{}", bare_clsid(clsid)), "").filter(|s| !s.is_empty()).unwrap_or_else(|| key.to_string())
    } else { key.to_string() };
    let id = bare_clsid(clsid);
    if let Some(cached) = FRIENDLY.with_borrow(|m| m.get(id).cloned()) { return cached; }
    let Some(label) = dll_label(clsid) else { return base };
    FRIENDLY.with_borrow_mut(|m| { m.insert(id.to_string(), label.clone()); });
    label
}

pub struct Entry {
    pub name: String,
    pub clsid: String,
    pub on: bool,
}

/// A handler CLSID in canonical form. Some installers write an extra dash ("{...-}") and Windows still loads them,
/// so any 32 hex digits in a braced GUID are accepted and written in the one spelling the Blocked list expects.
pub(super) fn canonical_clsid(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !raw.starts_with('{') || !raw.ends_with('}') { return None; }
    let inner = &raw[1..raw.len() - 1];
    if !inner.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') { return None; }
    let hex: String = inner.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 { return None; }
    let up = hex.to_ascii_uppercase();
    Some(format!("{{{}-{}-{}-{}-{}}}", &up[0..8], &up[8..12], &up[12..16], &up[16..20], &up[20..32]))
}

/// A handler's CLSID: the key's default value, or the key's own name.
fn clsid_of(key: &str, value: Option<&str>) -> Option<String> {
    [value.unwrap_or(""), key].into_iter().find_map(canonical_clsid)
}

fn blocked(root: HKEY, clsid: &str) -> bool {
    sys::string(root, BLOCKED, clsid).is_some()
}

/// Every handler once, by name. The ones blocked for all users (HKLM) are left out: they can't be turned on from here.
pub fn entries() -> Vec<Entry> {
    let mut out: Vec<Entry> = vec![];
    for r in ROOTS {
        let base = format!(r"{r}\shellex\ContextMenuHandlers");
        for key in sys::subkeys(HKEY_CLASSES_ROOT, &base) {
            let value = sys::string(HKEY_CLASSES_ROOT, &format!(r"{base}\{key}"), "");
            let Some(clsid) = clsid_of(&key, value.as_deref()) else { continue };
            if out.iter().any(|e| e.clsid == clsid) || blocked(HKEY_LOCAL_MACHINE, &clsid) {
                continue;
            }
            // the key name says more than the class name ("7-Zip" vs "7-Zip Shell Extension"); a bare CLSID needs the class name
            let name = display_name(&key, &clsid);
            let on = !blocked(HKEY_CURRENT_USER, &clsid);
            out.push(Entry { name, clsid, on });
        }
    }
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

pub fn set(clsid: &str, on: bool) {
    unsafe {
        if on {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(BLOCKED).as_ptr(), wide(clsid).as_ptr());
        } else {
            let data = wide("WinRust");
            let rc = RegSetKeyValueW(HKEY_CURRENT_USER, wide(BLOCKED).as_ptr(), wide(clsid).as_ptr(), REG_SZ, data.as_ptr() as _, (data.len() * 2) as u32);
            debug_assert_eq!(rc, ERROR_SUCCESS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{clsid_of, canonical_clsid};

    #[test]
    fn the_clsid_is_the_value_or_the_key_name() {
        let id = "{23170F69-40C1-278A-1000-000100020000}";
        assert_eq!(clsid_of("7-Zip", Some(id)).as_deref(), Some(id));
        assert_eq!(clsid_of(&id.to_lowercase(), None).as_deref(), Some(id));
        assert_eq!(clsid_of("Broken", Some("not a clsid")), None);
    }

    #[test]
    fn a_trailing_dash_inside_the_braces_is_still_the_same_clsid() {
        let id = "{23170F69-40C1-278A-1000-000100020000}";
        assert_eq!(canonical_clsid("{23170F69-40C1-278A-1000-000100020000-}").as_deref(), Some(id));
        assert_eq!(canonical_clsid(id.to_lowercase().as_str()).as_deref(), Some(id));
        assert_eq!(canonical_clsid("{23170F69-40C1-278A-1000-00010002000}"), None);
    }
}
