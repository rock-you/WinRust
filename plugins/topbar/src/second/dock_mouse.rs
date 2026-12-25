//! The mouse on another monitor's Oxid dock: the main dock's own actions, with the panels and menus they open brought here.

use super::dock::{button_cx, hit, press};
use super::wnd::press_button;
use super::*;
use crate::{BELL, TASKVIEW, VOL_I};

thread_local! {
    static HELD: RefCell<Option<(isize, String)>> = const { RefCell::new(None) }; // the tray icon pressed, and on which dock
}

/// The panel, menu or tray flyout a click here opened comes to this dock: the main dock's code opens it at the main one.
unsafe fn bring_here(hwnd: HWND, h: i32, cx: i32) {
    match fly::open_kind() {
        Some(fly::Kind::Menu) => fly::move_menu(cx, hwnd, at_top()),
        Some(k) => fly::move_to_bar(k, hwnd, at_top()),
        None if h == TAPP => crate::popups::fly_over(hwnd, cx),
        None => {}
    }
}

pub(super) unsafe fn press_at(hwnd: HWND, x: i32, msg: u32, wp: WPARAM) {
    let h = hit(hwnd, x);
    HELD.set(None);
    if h == NONE {
        return;
    }
    press(hwnd, h);
    if h >= 0 {
        return press_button(hwnd, h, msg, wp);
    }
    // a tray icon's click waits for the release, as on the main dock
    if let Some(key) = crate::tray_key(h).filter(|_| msg == WM_LBUTTONDOWN) {
        return HELD.set(Some((hwnd as isize, key)));
    }
    click(h, msg == WM_LBUTTONDOWN, msg == WM_MBUTTONDOWN);
    bring_here(hwnd, h, screen_x(hwnd, x));
}

pub(super) unsafe fn release_at(hwnd: HWND, x: i32) {
    let Some((on, key)) = HELD.take() else { return };
    let h = hit(hwnd, x);
    if on == hwnd as isize && crate::tray_key(h).as_ref() == Some(&key) {
        click(h, true, false);
    }
}

pub(super) unsafe fn right_click(hwnd: HWND, x: i32) {
    let h = hit(hwnd, x);
    let cx = button_cx(hwnd, h).unwrap_or_else(|| screen_x(hwnd, x));
    if h != NONE {
        press(hwnd, h);
    }
    match h {
        NONE => fly::context_menu(cx),
        0 => start_menu(cx),
        i if i > 0 => return app_menu_on(hwnd, i, Some((cx, hwnd, at_top()))),
        CLOCK | BELL => clock_menu(cx),
        _ => click(h, false, false),
    }
    bring_here(hwnd, h, cx);
}

unsafe fn screen_x(hwnd: HWND, x: i32) -> i32 {
    let mut b: RECT = zeroed();
    GetWindowRect(hwnd, &mut b);
    b.left + x
}

/// The wheel: the sound's volume, as on the main dock.
pub(super) unsafe fn wheel(hwnd: HWND, up: bool) {
    if HOT.get() == (hwnd, TASKVIEW) {
        return; // the main dock steps through the desktops there; not a place to change the volume by accident
    }
    crate::status::add_volume(if up { 2 } else { -2 });
    press(hwnd, VOL_I);
}
