//! Dismissing foreign tray menus on an empty-area click of either bar (#4209).
//! Both bars are `WS_EX_NOACTIVATE`, so such a click does not deactivate a custom popup menu's
//! owner. Take the foreground briefly only when the foreground plausibly is a foreign menu,
//! then hand it straight back to where the user was typing.

use super::*;
use windows_sys::Win32::Graphics::Dwm::DWMWA_CLOAKED;

thread_local! {
    static LAST_APP: Cell<HWND> = const { Cell::new(null_mut()) }; // last ordinary app window in front
}

/// Facts collected from Win32, judged by `foreign_menu_open` and `is_app_window` so the rules stay testable.
pub(super) struct MenuSignals {
    pub skip: bool,
    pub menu_mode: bool,
    pub menu_class: bool,
    pub popup: bool,
    pub owned: bool,
    pub tool_or_topmost: bool,
    pub caption: bool,
    pub owned_popup: bool,
}

/// Only churn the foreground when it looks like a foreign popup/menu; a plain click in an app,
/// a fullscreen game, RDP or the desktop must never deactivate anything.
pub(super) fn foreign_menu_open(s: MenuSignals) -> bool {
    if s.skip { return false; }
    let fg_menu = s.menu_class || (s.popup && !s.caption && (s.tool_or_topmost || s.owned));
    s.menu_mode || fg_menu || s.owned_popup
}

/// Whether a foreground window is an app frame worth restoring (not a menu, tooltip or hidden tray owner).
/// Borderless (`WS_EX_APPWINDOW`) and caption-bearing owned windows count as app frames.
pub(super) fn is_app_window(style: u32, ex: u32, menu_class: bool) -> bool {
    !menu_class && (style & WS_POPUP == 0 || ex & WS_EX_APPWINDOW != 0 || (style & WS_CAPTION != 0 && ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0))
}

/// Where to return the foreground after dismissing a menu: the app the user was in before it
/// (even when that is also the current foreground), the menu's visible owner, the current
/// foreground if it is a real app window rather than the popup, and finally the shell.
/// Null means there is nowhere safe to return to.
pub(super) fn restore_target(last_app: (HWND, bool), owner: (HWND, bool), shell: (HWND, bool), fg: HWND, fg_is_popup: bool) -> HWND {
    if last_app.1 && !last_app.0.is_null() { return last_app.0; }
    if owner.1 && !owner.0.is_null() { return owner.0; }
    if !fg_is_popup && !fg.is_null() { return fg; }
    if shell.1 && !shell.0.is_null() { return shell.0; }
    null_mut()
}

/// A menu or menu-like popup, never to be remembered as the app the user was typing in.
pub(super) fn is_menu_window(menu_class: bool, style: u32, ex: u32) -> bool {
    menu_class || menu_like_popup(style, ex)
}

/// Which window `note_foreground` should remember; `None` leaves LAST_APP untouched.
fn remember_target(current: bool, shown: bool, menu: bool, app_frame: bool, w: HWND, root: HWND, root_usable: bool) -> Option<HWND> {
    if !current || !shown || menu { return None; }
    if app_frame { return Some(w); }
    root_usable.then_some(root)
}

unsafe fn class_is(w: HWND, name: &str) -> bool {
    let mut cls = [0u16; 64];
    let n = GetClassNameW(w, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&cls[..n]) == name
}

unsafe fn cloaked(w: HWND) -> bool {
    let mut v = 0u32;
    DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, &mut v as *mut _ as *mut _, 4) == 0 && v != 0
}

/// Alive, shown, not minimized, not cloaked onto another desktop or suspended.
fn usable(alive: bool, shown: bool, iconic: bool, cloaked: bool) -> bool {
    alive && shown && !iconic && !cloaked
}

pub(super) unsafe fn restorable(w: HWND) -> bool {
    usable(!w.is_null() && IsWindow(w) != 0, IsWindowVisible(w) != 0, IsIconic(w) != 0, cloaked(w))
}

pub(super) unsafe fn forget_foreground(w: HWND) {
    if LAST_APP.get() == w { LAST_APP.set(null_mut()); }
}

/// Remember the ordinary app window in front, for restoring after a menu dismissal.
pub(super) unsafe fn note_foreground(w: HWND) {
    if w.is_null() || w != GetForegroundWindow() || !restorable(w) { return; }
    let style = GetWindowLongW(w, GWL_STYLE) as u32;
    let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
    let owned_popup = style & WS_POPUP != 0 && style & WS_CAPTION == 0 && ex & WS_EX_APPWINDOW == 0 && !GetWindow(w, GW_OWNER).is_null();
    let menu = is_menu_window(class_is(w, "#32768"), style, ex) || owned_popup;
    let root = GetAncestor(w, GA_ROOTOWNER);
    let root_usable = !root.is_null() && root != w && root != GetDesktopWindow() && restorable(root);
    let Some(app) = remember_target(true, true, menu, is_app_window(style, ex, false), w, root, root_usable) else { return };
    LAST_APP.set(app);
}

fn menu_like_popup(style: u32, ex: u32) -> bool {
    style & WS_POPUP != 0 && style & WS_CAPTION == 0 && ex & WS_EX_APPWINDOW == 0
        && ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST) != 0
}

struct PopupSearch { pid: u32, found: bool }

/// A visible topmost/tool popup owned by `pid` (a custom menu that did not take the foreground itself).
unsafe extern "system" fn find_owned_popup(w: HWND, l: LPARAM) -> i32 {
    let s = &mut *(l as *mut PopupSearch);
    let mut p = 0u32;
    GetWindowThreadProcessId(w, &mut p);
    if p == s.pid && restorable(w) {
        let style = GetWindowLongW(w, GWL_STYLE) as u32;
        let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
        if menu_like_popup(style, ex) && !GetWindow(w, GW_OWNER).is_null() {
            s.found = true;
            return 0;
        }
    }
    1
}

unsafe fn signals(bar: HWND, fg: HWND, pid: u32) -> MenuSignals {
    let none = MenuSignals { skip: true, menu_mode: false, menu_class: false, popup: false, owned: false, tool_or_topmost: false, caption: false, owned_popup: false };
    let skip = pid == std::process::id() || !restorable(fg) || desktop_class(fg) || fg == GetShellWindow()
        || fg == BAR.load(Relaxed) as HWND || second::is_bar(fg)
        || FULLSCREEN.load(Relaxed) || popups::osd_suppressed() || fullscreen_now(bar);
    if skip { return none; }
    let style = GetWindowLongW(fg, GWL_STYLE) as u32;
    let ex = GetWindowLongW(fg, GWL_EXSTYLE) as u32;
    let mut gi: GUITHREADINFO = zeroed();
    gi.cbSize = size_of::<GUITHREADINFO>() as u32;
    let tid = GetWindowThreadProcessId(fg, null_mut());
    let menu_mode = tid != 0 && GetGUIThreadInfo(tid, &mut gi) != 0 && gi.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE) != 0;
    let owned_popup = if !menu_mode && style & WS_POPUP == 0 && pid != 0 {
        let mut search = PopupSearch { pid, found: false };
        EnumWindows(Some(find_owned_popup), &mut search as *mut PopupSearch as LPARAM);
        search.found
    } else {
        false
    };
    MenuSignals {
        skip: false,
        menu_mode,
        menu_class: class_is(fg, "#32768"),
        popup: style & WS_POPUP != 0,
        owned: !GetWindow(fg, GW_OWNER).is_null(),
        tool_or_topmost: ex & WS_EX_APPWINDOW == 0 && ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST) != 0,
        caption: style & WS_CAPTION != 0,
        owned_popup,
    }
}

/// Break the foreign menu's activation on a real empty-area click of `bar` and return the
/// foreground to where the user was typing, so the menu hides and keystrokes still land right.
pub(super) unsafe fn dismiss_foreign_menu(bar: HWND) {
    if bar.is_null() { return; }
    let fg = GetForegroundWindow();
    if fg.is_null() { return; }
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, &mut pid);
    if !foreign_menu_open(signals(bar, fg, pid)) { return; }
    let owner = GetWindow(fg, GW_OWNER);
    let last_app = LAST_APP.get();
    let fg_is_popup = GetWindowLongW(fg, GWL_STYLE) as u32 & WS_POPUP != 0;
    let shell = GetShellWindow();
    let restore = restore_target((last_app, restorable(last_app)), (owner, restorable(owner)), (shell, restorable(shell)), fg, fg_is_popup);
    if restore.is_null() { return; } // nowhere safe to return to: never leave the bar focused
    winrust_common::fg::force(bar);
    if GetForegroundWindow() == bar {
        if SetForegroundWindow(restore) == 0 || GetForegroundWindow() != restore {
            winrust_common::fg::force(restore);
        }
        if GetForegroundWindow() != restore {
            // No SW_RESTORE on a maximized window and no polling on the bar's UI thread (#4209).
            if IsIconic(restore) != 0 { winrust_common::fg::force_restore(restore); } else { SwitchToThisWindow(restore, 1); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CreateWindowExW, DestroyWindow, GetModuleHandleW, ShowWindow, null, wide};
    use super::{HWND, MenuSignals, foreign_menu_open, is_app_window, is_menu_window, null_mut, remember_target, restore_target};
    use windows_sys::Win32::UI::WindowsAndMessaging::{WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP};

    fn signals() -> MenuSignals {
        MenuSignals { skip: false, menu_mode: false, menu_class: false, popup: false, owned: false, tool_or_topmost: false, caption: false, owned_popup: false }
    }

    #[test]
    fn only_a_plausible_foreign_menu_triggers_foreground_churn() {
        assert!(!foreign_menu_open(signals())); // an ordinary app window in front
        assert!(foreign_menu_open(MenuSignals { menu_class: true, ..signals() }));
        assert!(foreign_menu_open(MenuSignals { menu_mode: true, ..signals() }));
        assert!(foreign_menu_open(MenuSignals { owned_popup: true, ..signals() }));
        assert!(foreign_menu_open(MenuSignals { popup: true, tool_or_topmost: true, ..signals() }));
        assert!(foreign_menu_open(MenuSignals { popup: true, owned: true, ..signals() }));
        assert!(!foreign_menu_open(MenuSignals { popup: true, caption: true, owned: true, ..signals() })); // a dialog
        assert!(!foreign_menu_open(MenuSignals { skip: true, menu_class: true, menu_mode: true, owned_popup: true, ..signals() }));
    }

    #[test]
    fn app_frames_include_borderless_and_owned_captioned_windows() {
        assert!(is_app_window(0, 0, false)); // ordinary overlapped window
        assert!(is_app_window(WS_POPUP, WS_EX_APPWINDOW, false)); // borderless main window
        assert!(is_app_window(WS_POPUP | WS_CAPTION, 0, false)); // owned dialog host
        assert!(!is_app_window(WS_POPUP, 0, false)); // custom popup menu
        assert!(!is_app_window(WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, false));
        assert!(!is_app_window(0, 0, true)); // "#32768"
    }

    #[test]
    fn dismiss_prefers_last_app_and_never_restores_the_popup() {
        let (app, owner, popup, shell) = (1 as HWND, 2 as HWND, 3 as HWND, 4 as HWND);
        assert_eq!(restore_target((app, true), (owner, true), (shell, true), popup, true), app);
        assert_eq!(restore_target((app, false), (owner, true), (shell, true), popup, true), owner);
        assert_eq!(restore_target((app, false), (owner, false), (shell, true), popup, true), shell);
        assert_eq!(restore_target((app, false), (owner, false), (shell, false), popup, false), popup);
        assert!(restore_target((app, false), (owner, false), (null_mut(), false), popup, true).is_null());
    }

    #[test]
    fn a_menu_never_overwrites_last_app_and_non_popup_fg_beats_shell() {
        let (app, owner, popup, shell) = (1 as HWND, 2 as HWND, 3 as HWND, 4 as HWND);
        assert!(is_menu_window(true, 0, 0));
        assert!(is_menu_window(false, WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST));
        assert!(!is_menu_window(false, WS_POPUP, WS_EX_APPWINDOW));
        assert_eq!(remember_target(true, true, true, false, popup, owner, true), None); // C's owner must not replace X
        assert_eq!(remember_target(true, true, false, true, app, owner, true), Some(app));
        assert_eq!(remember_target(true, true, false, false, popup, owner, true), Some(owner));
        assert_eq!(remember_target(false, true, false, true, app, owner, true), None);
        // fg is C's real window with its own menu open: stay in C, do not go to the desktop
        assert_eq!(restore_target((app, true), (null_mut(), false), (shell, true), app, false), app);
        assert_eq!(restore_target((app, false), (null_mut(), false), (shell, true), app, false), app);
    }

    #[test]
    fn minimized_and_cloaked_windows_are_not_restorable() {
        assert!(super::usable(true, true, false, false));
        assert!(!super::usable(false, true, false, false)); // recycled handle
        assert!(!super::usable(true, false, false, false)); // hidden
        assert!(!super::usable(true, true, true, false)); // minimized
        assert!(!super::usable(true, true, false, true)); // cloaked / other desktop
    }

    #[test]
    fn hidden_and_non_foreground_windows_are_not_remembered() {
        unsafe {
            super::LAST_APP.set(null_mut());
            super::note_foreground(1 as HWND); // not the foreground window
            assert!(super::LAST_APP.get().is_null());
            let w = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_POPUP, -32000, -32000, 10, 10, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!w.is_null());
            ShowWindow(w, 0); // SW_HIDE
            assert!(!super::restorable(w));
            super::forget_foreground(w);
            DestroyWindow(w);
        }
    }
}
