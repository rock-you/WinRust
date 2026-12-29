//! File-association registration helpers shared by photoview and wintools.
#![cfg_attr(test, allow(dead_code))]

use winrust_common::assoc::{PV_APP, PV_EXTS, PV_PROG};

/// Formats a registry icon reference (`"<exe>",<id>`) with quoted path.
pub(crate) fn icon_ref(exe: &str, id: i32) -> String {
    format!("\"{exe}\",{id}")
}

/// Resource icon reference for a wintools sub-app (`1` = notepad, `7` = player in `plugins/wintools/app.rc`).
pub(crate) fn wt_icon_id(tool: &str) -> i32 {
    match tool {
        "player" => -7,
        _ => 0,
    }
}

/// Escapes backslashes and quotes for a `.reg` string value.
fn reg_esc(s: &str) -> String {
    s.replace('\\', r"\\").replace('"', r#"\""#)
}

/// Full HKLM `.reg` registration for WinRust Photo Viewer: ProgID (with DefaultIcon, FriendlyTypeName, Application),
/// `Applications\photoview.exe` (with SupportedTypes), Capabilities (with ApplicationIcon), RegisteredApplications,
/// and `REG_NONE` OpenWithProgids entries. Never touches `.ext\@` or `UserChoice`.
pub(crate) fn pv_registration_for(exe_path: &str) -> String {
    let exe = reg_esc(exe_path);
    let icon = reg_esc(&icon_ref(exe_path, 0));
    let cmd = format!("\\\"{exe}\\\" \\\"%1\\\"");
    let mut reg = format!(
        "Windows Registry Editor Version 5.00\r\n\r\n\
         [HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{PV_PROG}]\r\n\
         @=\"Picture\"\r\n\
         \"FriendlyTypeName\"=\"Picture\"\r\n\r\n\
         [HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{PV_PROG}\\DefaultIcon]\r\n\
         @=\"{icon}\"\r\n\r\n\
         [HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{PV_PROG}\\Application]\r\n\
         \"ApplicationName\"=\"{PV_APP}\"\r\n\
         \"ApplicationDescription\"=\"Fast picture viewer\"\r\n\
         \"ApplicationIcon\"=\"{icon}\"\r\n\r\n\
         [HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{PV_PROG}\\shell\\open\\command]\r\n\
         @=\"{cmd}\"\r\n\r\n\
         [HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Applications\\photoview.exe]\r\n\
         \"FriendlyAppName\"=\"{PV_APP}\"\r\n\r\n\
         [HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Applications\\photoview.exe\\DefaultIcon]\r\n\
         @=\"{icon}\"\r\n\r\n\
         [HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Applications\\photoview.exe\\shell\\open\\command]\r\n\
         @=\"{cmd}\"\r\n\r\n\
         [HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Applications\\photoview.exe\\SupportedTypes]\r\n"
    );
    for e in PV_EXTS {
        reg += &format!("\".{e}\"=\"\"\r\n");
    }
    reg += &format!(
        "\r\n[HKEY_LOCAL_MACHINE\\SOFTWARE\\WinRust\\PhotoView\\Capabilities]\r\n\
         \"ApplicationName\"=\"{PV_APP}\"\r\n\
         \"ApplicationDescription\"=\"Fast picture viewer\"\r\n\
         \"ApplicationIcon\"=\"{icon}\"\r\n\r\n\
         [HKEY_LOCAL_MACHINE\\SOFTWARE\\WinRust\\PhotoView\\Capabilities\\FileAssociations]\r\n"
    );
    for e in PV_EXTS {
        reg += &format!("\".{e}\"=\"{PV_PROG}\"\r\n");
    }
    reg += &format!(
        "\r\n[HKEY_LOCAL_MACHINE\\SOFTWARE\\RegisteredApplications]\r\n\
         \"{PV_APP}\"=\"SOFTWARE\\\\WinRust\\\\PhotoView\\\\Capabilities\"\r\n"
    );
    for e in PV_EXTS {
        reg += &format!(
            "\r\n[HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.{e}\\OpenWithProgids]\r\n\
             \"{PV_PROG}\"=hex(0):\r\n"
        );
    }
    reg
}

/// Notifies Explorer and the Shell that file associations changed (non-blocking: omits `SHCNF_FLUSH` so a hung Explorer
/// never stalls the installer).
pub(crate) fn notify_assoc_changed() {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    type ShChangeNotifyFn = unsafe extern "system" fn(i32, u32, *const c_void, *const c_void);
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0x0000;
    static NOTIFY: OnceLock<Option<ShChangeNotifyFn>> = OnceLock::new();
    let f = *NOTIFY.get_or_init(|| {
        let dll: Vec<u16> = "shell32.dll\0".encode_utf16().collect();
        unsafe {
            let h = LoadLibraryExW(dll.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if h.is_null() {
                return None;
            }
            GetProcAddress(h, c"SHChangeNotify".as_ptr().cast()).map(|p| std::mem::transmute::<_, ShChangeNotifyFn>(p))
        }
    });
    if let Some(notify) = f {
        unsafe { notify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, null(), null()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_ref_quotes_path_and_maps_wintools_ids() {
        assert_eq!(icon_ref(r"C:\Program Files\photoview\photoview.exe", 0), "\"C:\\Program Files\\photoview\\photoview.exe\",0");
        assert_eq!(wt_icon_id("notepad"), 0);
        assert_eq!(wt_icon_id("player"), -7);
    }

    #[test]
    fn pv_registration_includes_complete_default_apps_metadata() {
        let reg = pv_registration_for(r"C:\Program Files\photoview\photoview.exe");
        assert!(reg.contains("[HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WinRustPhoto\\DefaultIcon]"));
        assert!(reg.contains("[HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\WinRustPhoto\\Application]"));
        assert!(reg.contains("\"FriendlyTypeName\"=\"Picture\""));
        assert!(reg.contains("\"ApplicationIcon\"=\"\\\"C:\\\\Program Files\\\\photoview\\\\photoview.exe\\\",0\""));
        assert!(reg.contains("[HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Applications\\photoview.exe\\SupportedTypes]"));
        assert!(reg.contains("\"FriendlyAppName\"=\"WinRust Photo Viewer\""));
        assert!(reg.contains("\"WinRust Photo Viewer\"=\"SOFTWARE\\\\WinRust\\\\PhotoView\\\\Capabilities\""));
        assert!(reg.contains("\"WinRustPhoto\"=hex(0):"));
        assert!(!reg.contains("NoOpenWith"));
        assert!(!reg.contains("[HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.png]\r\n@="));
    }
}
