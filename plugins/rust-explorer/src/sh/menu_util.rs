use std::{cell::RefCell, mem::size_of, os::windows::ffi::OsStrExt, path::Path};
use windows::{core::*, Win32::{Foundation::*, UI::{Shell::*, WindowsAndMessaging::*}}};

pub(super) const CMIC_MASK_ASYNCOK: u32 = 0x0010_0000;
pub(super) const CMIC_MASK_NOASYNC: u32 = 0x0000_0100;
const CMIC_MASK_UNICODE: u32 = SEE_MASK_UNICODE; // 0x0000_4000
// Executable/script types such as .bat load extra shell handlers (Compatibility, GPU, AV) on cold open (#3014);
// Esc still cancels immediately in wait_menu_event.
pub(super) const QUERY_TIMEOUT_MS: u64 = 10_000;

#[derive(Clone)]
pub(super) enum MenuMessages {
    Native(IContextMenu2),
    Themed(IContextMenu3),
}

thread_local! { static MENU_MESSAGES: RefCell<Option<MenuMessages>> = const { RefCell::new(None) }; }
pub(super) static SHELL_MENU_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(super) static MENU_HOST_REG: std::sync::Once = std::sync::Once::new();

pub(super) struct MenuMessagesGuard;
impl MenuMessagesGuard {
    pub(super) fn set(msg: Option<MenuMessages>) -> Self { MENU_MESSAGES.set(msg); Self }
}
impl Drop for MenuMessagesGuard {
    fn drop(&mut self) { MENU_MESSAGES.set(None); }
}

/// Forward popup initialization and drawing back to the Shell, including dynamic submenus.
/// Clones the COM interface out of TLS before invoking it so nested Shell callbacks cannot re-enter RefCell.
pub fn menu_msg(m: u32, wp: usize, lp: isize) -> Option<isize> {
    let handled = if matches!(m, crate::WM_DRAWITEM | crate::WM_MEASUREITEM) { 1 } else { 0 };
    let active = MENU_MESSAGES.with_borrow(|c| c.clone())?;
    unsafe {
        match active {
            MenuMessages::Themed(cm) => {
                let mut result = LRESULT(handled);
                cm.HandleMenuMsg2(m, WPARAM(wp), LPARAM(lp), Some(&mut result)).ok()?;
                Some(if handled != 0 { handled } else { result.0 })
            }
            MenuMessages::Native(cm) if m != crate::WM_MENUCHAR => cm.HandleMenuMsg(m, WPARAM(wp), LPARAM(lp)).ok().map(|_| handled),
            _ => None,
        }
    }
}

pub(super) fn is_plain_command(ftype: u32, has_submenu: bool, id: u32) -> bool {
    (1..=0x7FFF).contains(&id) && !has_submenu && (ftype & (MFT_SEPARATOR.0 | MFT_OWNERDRAW.0)) == 0
}

/// Replace the Shell's built-in "Open file location" verb (`opencontaining`) when WinRust provides its own tab/window items.
pub(super) fn hide_shell_open_location(cm: &IContextMenu, menu: HMENU) {
    delete_verbs(cm, menu, |v| v.eq_ignore_ascii_case("opencontaining"));
}

/// Replace the Shell's Home pin verbs without probing submenus, separators, or third-party owner-draw entries.
pub(super) fn hide_shell_pins(cm: &IContextMenu, menu: HMENU) {
    delete_verbs(cm, menu, |v| v.eq_ignore_ascii_case("pintohome") || v.eq_ignore_ascii_case("unpinfromhome"));
}

/// Windows' Pin/Unpin from Start verbs belong to appresolver.dll: outside an Explorer shell they fail (access denied),
/// and their state is Windows' Start layout, not WinRust's bar pins. WinRust draws its own Start pin item instead.
pub(super) fn hide_shell_start_pins(cm: &IContextMenu, menu: HMENU) {
    delete_verbs(cm, menu, is_start_pin_verb);
}

fn is_start_pin_verb(verb: &str) -> bool {
    matches!(verb.to_ascii_lowercase().as_str(), "pintostartscreen" | "unpinfromstartscreen" | "pintostart" | "unpinfromstart" | "pin" | "unpin")
}

fn delete_verbs(cm: &IContextMenu, menu: HMENU, matches: impl Fn(&str) -> bool) {
    unsafe {
        for pos in (0..GetMenuItemCount(Some(menu)).max(0)).rev() {
            let mut mi = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE | MIIM_ID | MIIM_SUBMENU, ..Default::default() };
            if GetMenuItemInfoW(menu, pos as u32, true, &mut mi).is_err() { continue; }
            if !is_plain_command(mi.fType.0, !mi.hSubMenu.is_invalid(), mi.wID) { continue; }
            let mut verb = [0u16; 64];
            if cm.GetCommandString((mi.wID - 1) as usize, GCS_VERBW, None, PSTR(verb.as_mut_ptr().cast()), verb.len() as u32).is_err() { continue; }
            let end = verb.iter().position(|&c| c == 0).unwrap_or(verb.len());
            let verb = String::from_utf16_lossy(&verb[..end]);
            if matches(&verb) {
                let _ = DeleteMenu(menu, pos as u32, MF_BYPOSITION);
            }
        }
    }
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    unsafe { (*(lp.0 as *mut Vec<isize>)).push(h.0 as isize); }
    TRUE
}

pub(crate) fn top_windows() -> Vec<isize> {
    let mut v: Vec<isize> = vec![];
    unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize)); }
    v
}

/// OpenWith.exe stays running and shows its old window again, so the chooser is never a "new" window (#3336).
fn is_open_with(h: isize) -> bool {
    let mut class = [0u16; 16];
    let n = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW(h as _, class.as_mut_ptr(), class.len() as i32) };
    String::from_utf16_lossy(&class[..n.max(0) as usize]) == "Open With"
}

/// Dialogs the shell opens for a command ("Open with" > choose another app, Properties) can land partly or fully off
/// screen on some setups. For a few seconds after the command, any new window that sticks out of its monitor is centered
/// back inside the monitor's work area (works on any resolution, DPI, and multi-monitor layout).
pub(crate) fn keep_on_screen(before: Vec<isize>) {
    std::thread::spawn(move || {
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            for h in top_windows().into_iter().filter(|&h| !before.contains(&h) || is_open_with(h)) {
                let _ = winrust_common::place::reposition_dialog(h as _, false);
            }
        }
    });
}

pub enum MenuChoice { Dismissed, Shell { mutates: bool }, Delete, Rename, Paste, EmptyBin, Custom(u32) }

pub(super) fn command_verb(cm: &IContextMenu, id: i32) -> Option<String> {
    unsafe {
        let mut verb = [0u16; 128];
        cm.GetCommandString((id - 1) as usize, GCS_VERBW, None, PSTR(verb.as_mut_ptr().cast()), verb.len() as u32).ok()?;
        let end = verb.iter().position(|&c| c == 0).unwrap_or(verb.len());
        Some(String::from_utf16_lossy(&verb[..end]).to_ascii_lowercase())
    }
}

/// Shell verbs that only open, inspect, print or copy data. Unknown extension verbs are treated as possibly
/// changing files: clearing undo history is safer than later undoing an operation older than such a change.
pub(super) fn shell_verb_is_read_only(verb: &str) -> bool {
    matches!(verb,
        "open" | "openas" | "openwith" | "opennew" | "opencontaining" | "explore" | "find" |
        "properties" | "copy" | "cut" | "copyaspath" | "print" | "printto" | "preview" | "share" |
        "pintohome" | "unpinfromhome" | "pintostart" | "unpinfromstart" | "pin" | "unpin" |
        "link" | "edit" | "play" | "browse" | "select" | "view" | "refresh" | "customize" | "tiles" | "window"
    )
}

pub(super) unsafe extern "system" fn menu_host_proc(h: windows_sys::Win32::Foundation::HWND, m: u32, wp: windows_sys::Win32::Foundation::WPARAM, lp: windows_sys::Win32::Foundation::LPARAM) -> windows_sys::Win32::Foundation::LRESULT {
    unsafe {
        match m {
            crate::WM_DRAWITEM | crate::WM_MEASUREITEM if crate::menu::message(h, m, lp) => 1,
            crate::WM_INITMENUPOPUP => {
                let res = menu_msg(m, wp, lp);
                // leave the rows of "Send to" alone: its handler finds the chosen one by position, one row less and it takes the next (#4086)
                if crate::menu::themed_shell_active() { crate::menu::init_shell_popup(wp as _); }
                res.unwrap_or_else(|| windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, wp, lp))
            }
            crate::WM_MENUCHAR if crate::menu::themed_shell_active() => menu_msg(m, wp, lp).filter(|&r| r != 0)
                .or_else(|| crate::menu::menu_char(lp as _, wp as u16))
                .unwrap_or_else(|| windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, wp, lp)),
            crate::WM_DRAWITEM | crate::WM_MEASUREITEM => menu_msg(m, wp, lp)
                .unwrap_or_else(|| windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, wp, lp)),
            _ => windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, wp, lp),
        }
    }
}

/// Finds the menu position of a plain shell command matching `verb` (e.g. `"open"`, `"delete"`, `"properties"`).
unsafe fn find_verb_pos(cm: &IContextMenu, menu: HMENU, target_verb: &str) -> Option<u32> {
    unsafe {
        let count = GetMenuItemCount(Some(menu)).max(0) as u32;
        for pos in 0..count {
            let mut mi = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE | MIIM_ID | MIIM_SUBMENU, ..Default::default() };
            if GetMenuItemInfoW(menu, pos, true, &mut mi).is_err() { continue; }
            if !is_plain_command(mi.fType.0, !mi.hSubMenu.is_invalid(), mi.wID) { continue; }
            if command_verb(cm, mi.wID as i32).is_some_and(|v| v == target_verb) { return Some(pos); }
        }
        None
    }
}

/// Inserts Explorer-equivalent items into their native Windows Explorer positions:
/// `MENU_OPEN_TAB`/`MENU_LOCATION*`/`MENU_PIN`/`MENU_WALLPAPER` right after `Open`,
/// `MENU_RENAME` after `Delete` (or before `Properties`), and remaining WinRust-exclusive tools
/// in a separated group before `Properties` (or at the bottom) so `Open` stays at the top.
pub(super) unsafe fn insert_selection_extras<T: AsRef<str>>(cm: &IContextMenu, menu: HMENU, extra: &[(u32, T)]) {
    if extra.is_empty() { return; }
    let (mut after_open, mut rename, mut other) = (Vec::new(), None, Vec::new());
    for (id, text) in extra {
        match *id {
            crate::MENU_OPEN_TAB | crate::MENU_LOCATION | crate::MENU_LOCATION_WIN
            | crate::MENU_PIN | crate::MENU_WALLPAPER => after_open.push((*id, text.as_ref())),
            crate::MENU_RENAME => rename = Some((*id, text.as_ref())),
            _ => other.push((*id, text.as_ref())),
        }
    }
    let ins = |pos: u32, id: u32, text: &str| unsafe {
        let t: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let _ = InsertMenuW(menu, pos, MF_BYPOSITION | MF_STRING, id as usize, PCWSTR(t.as_ptr()));
    };
    unsafe {
        if let Some((id, text)) = rename {
            let pos = find_verb_pos(cm, menu, "delete").map(|p| p + 1).or_else(|| find_verb_pos(cm, menu, "properties"));
            if let Some(p) = pos { ins(p, id, text); } else { let t: Vec<u16> = text.encode_utf16().chain([0]).collect(); let _ = AppendMenuW(menu, MF_STRING, id as usize, PCWSTR(t.as_ptr())); }
        }
        if !other.is_empty() {
            if let Some(p) = find_verb_pos(cm, menu, "properties") {
                let _ = InsertMenuW(menu, p, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
                for (id, text) in other.into_iter().rev() { ins(p, id, text); }
                let _ = InsertMenuW(menu, p, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
            } else { insert_extra_items(menu, &other, true); }
        }
        if !after_open.is_empty() {
            let p = find_verb_pos(cm, menu, "open").map_or(0, |p| p + 1);
            for (id, text) in after_open.into_iter().rev() { ins(p, id, text); }
        }
    }
}

/// Strips duplicate Shell verbs replaced by WinRust entries and inserts custom items into `menu`.
pub(super) unsafe fn prepare_shell_menu<T: AsRef<str>>(cm: &IContextMenu, menu: HMENU, extra: &[(u32, T)], at_bottom: bool) {
    unsafe {
        if extra.iter().any(|(id, _)| *id == crate::MENU_LOCATION) { hide_shell_open_location(cm, menu); }
        if extra.iter().any(|(id, _)| *id == crate::MENU_PIN) { hide_shell_pins(cm, menu); }
        hide_shell_start_pins(cm, menu);
        if at_bottom { insert_extra_items(menu, extra, true); } else { insert_selection_extras(cm, menu, extra); }
    }
}

/// Adds custom WinRust entries to a Shell menu, either prepended at the top or appended at the bottom.
pub(super) unsafe fn insert_extra_items<T: AsRef<str>>(menu: HMENU, extra: &[(u32, T)], at_bottom: bool) {
    if extra.is_empty() { return; }
    let full_checked = crate::full_menu_marker().exists();
    unsafe {
        if at_bottom {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            for (id, text) in extra {
                let t: Vec<u16> = text.as_ref().encode_utf16().chain([0]).collect();
                let flags = if *id == crate::MENU_BG_FULL && full_checked { MF_STRING | MF_CHECKED } else { MF_STRING };
                let _ = AppendMenuW(menu, flags, *id as usize, PCWSTR(t.as_ptr()));
            }
        } else {
            let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
            for (id, text) in extra.iter().rev() {
                let t: Vec<u16> = text.as_ref().encode_utf16().chain([0]).collect();
                let flags = if *id == crate::MENU_BG_FULL && full_checked { MF_BYPOSITION | MF_STRING | MF_CHECKED } else { MF_BYPOSITION | MF_STRING };
                let _ = InsertMenuW(menu, 0, flags, *id as usize, PCWSTR(t.as_ptr()));
            }
        }
    }
}

pub(super) fn query_populated(hr: HRESULT, items: i32) -> bool { hr.is_ok() || items > 0 }

/// Populates `menu` from `cm`, keeping any items already inserted if a shell extension reports an error afterwards.
pub(super) unsafe fn query_shell_menu(cm: &IContextMenu, menu: HMENU, flags: u32) -> Result<()> {
    let hr = unsafe { cm.QueryContextMenu(menu, 0, 1, 0x7FFF, flags) };
    if !query_populated(hr, unsafe { GetMenuItemCount(Some(menu)) }) { hr.ok()?; }
    Ok(())
}

fn path_to_acp(dir: &Path) -> Vec<u8> {
    use windows_sys::Win32::Globalization::{CP_ACP, WideCharToMultiByte};
    let w: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let len = WideCharToMultiByte(CP_ACP, 0, w.as_ptr(), w.len() as i32, std::ptr::null_mut(), 0, std::ptr::null(), std::ptr::null_mut());
        if len <= 0 { return Vec::new(); }
        let mut out = vec![0u8; len as usize];
        let written = WideCharToMultiByte(CP_ACP, 0, w.as_ptr(), w.len() as i32, out.as_mut_ptr(), len, std::ptr::null(), std::ptr::null_mut());
        if written <= 0 { Vec::new() } else { out.truncate(written as usize); out }
    }
}

/// `wait`: CMIC_MASK_ASYNCOK on a thread with a message loop, CMIC_MASK_NOASYNC on one that ends after the call.
/// When `dir` is `Some`, passes both `lpDirectoryW` (with `CMIC_MASK_UNICODE`) and ANSI `lpDirectory` so
/// `Directory\Background\shell` verbs execute in that folder.
pub(super) unsafe fn invoke_shell_verb(cm: &IContextMenu, hwnd: HWND, id: i32, pt: POINT, wait: u32, dir: Option<&Path>) -> Result<()> {
    let dir_w: Option<Vec<u16>> = dir.map(|d| d.as_os_str().encode_wide().chain([0]).collect());
    let dir_a: Vec<u8> = dir.map(path_to_acp).unwrap_or_default();
    let offset = (id - 1) as usize;
    let mut ci = CMINVOKECOMMANDINFOEX {
        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: CMIC_MASK_PTINVOKE | wait,
        hwnd,
        lpVerb: PCSTR(offset as *const u8),
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: pt,
        ..Default::default()
    };
    if let Some(ref w) = dir_w {
        ci.fMask |= CMIC_MASK_UNICODE;
        ci.lpVerbW = PCWSTR(offset as *const u16);
        ci.lpDirectoryW = PCWSTR(w.as_ptr());
        if !dir_a.is_empty() { ci.lpDirectory = PCSTR(dir_a.as_ptr()); }
    }
    let before = top_windows();
    let res = unsafe { cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO) };
    if res.is_ok() { keep_on_screen(before); }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_pin_verbs_are_hidden_and_home_pins_are_not() {
        assert!(is_start_pin_verb("PinToStartScreen"));
        assert!(is_start_pin_verb("UnpinFromStartScreen"));
        assert!(is_start_pin_verb("PinToStart"));
        assert!(is_start_pin_verb("unpinfromstart"));
        assert!(is_start_pin_verb("pin"));
        assert!(is_start_pin_verb("unpin"));
        assert!(!is_start_pin_verb("pintohome"));
        assert!(!is_start_pin_verb("unpinfromhome"));
        assert!(!is_start_pin_verb("taskbarpin"));
    }
}
