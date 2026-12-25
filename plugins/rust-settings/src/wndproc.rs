//! Main Win32 window procedure (`proc`) handling paint, timers, input, gestures, and async notifications.

use crate::*;
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    NetworkManagement::WiFi::wlan_notification_acm_connection_complete,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub(crate) unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if let Some(r) = chrome::message(hwnd, msg, wp, lp) {
            return r;
        }
        let r = handle(hwnd, msg, wp, lp);
        // everything but a hover, a scroll or a paint may have changed what the rows show
        let quiet = matches!(msg, WM_PAINT | WM_ERASEBKGND | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_SETCURSOR | WM_CTLCOLOREDIT | frame::WM_ANIM_TICK) || (msg == WM_TIMER && wp == 4);
        if !quiet {
            stale();
        }
        r
    }
}

unsafe fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == winrust_common::style::msg() {
            winrust_common::style::reload(); // the style or UI font changed: repaint in it
            frame(hwnd);
            winrust_common::icons::apply(hwnd, 1);
            sync_ui_font_row(hwnd);
            return 0;
        }
        if msg == winrust_common::shortcuts::msg() {
            winrust_common::shortcuts::reload();
            if APP.with_borrow(|a| a.page == SHORTCUTS_PAGE) {
                refresh_page(hwnd);
            } else {
                InvalidateRect(hwnd, null(), 0);
            }
            return 0;
        }
        match msg {
            WM_PAINT => {
                paint(hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            overview::WM_SNAP => {
                overview::take(APP.with_borrow(|a| a.drag.is_some()));
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_DISPLAYCHANGE => {
                overview::read_display();
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_SIZE | WM_SETTINGCHANGE => {
                APP.with_borrow_mut(|a| a.pick = None);
                clamp_scroll(hwnd, 0);
                let (ed, dpi) = APP.with_borrow(|a| (a.edit, a.dpi));
                let search = GetDlgItem(hwnd, APP_SEARCH);
                if ed != 0 || !search.is_null() {
                    let mut rc: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut rc);
                    let (field, e) = if ed != 0 { (ed as HWND, bar(rc.right, rc.bottom, dpi).1) } else { (search, search_rect(rc.right, dpi).1) };
                    MoveWindow(field, e.left, e.top, e.right - e.left, e.bottom - e.top, 1);
                }
                InvalidateRect(hwnd, null(), 0); // a changed theme repaints in it
                0
            }
            WM_COMMAND if wp & 0xffff == APP_SEARCH as usize && wp >> 16 == EN_CHANGE as usize && lp != 0 && GetDlgItem(hwnd, APP_SEARCH) == lp as HWND => {
                let text = edit_text(lp);
                APP.with_borrow_mut(|a| filter_apps(a, &text));
                refresh_page(hwnd);
                0
            }
            WM_COMMAND if wp & 0xffff == sidebar::NAV_SEARCH as usize && lp != 0 => {
                match (wp >> 16) as u32 {
                    EN_CHANGE => {
                        let text = edit_text(lp);
                        APP.with_borrow_mut(|a| (a.nav_query, a.nav_scroll, a.nav_hover) = (text, 0, None));
                        InvalidateRect(hwnd, null(), 0);
                    }
                    // left empty: the hint comes back (posted, the field is still in use here)
                    EN_KILLFOCUS if GetWindowTextLengthW(lp as HWND) == 0 => _ = PostMessageW(hwnd, WM_NAV_KEY, VK_ESCAPE as usize, 0),
                    _ => {}
                }
                0
            }
            WM_NAV_KEY => {
                sidebar::key(hwnd, wp as u16);
                0
            }
            WM_CTLCOLOREDIT => {
                let t = theme();
                SetTextColor(wp as HDC, t.fg);
                let bg = if matches!(GetDlgCtrlID(lp as HWND), APP_SEARCH | sidebar::NAV_SEARCH) { t.card } else { t.bg };
                SetBkColor(wp as HDC, bg);
                SetDCBrushColor(wp as HDC, bg);
                GetStockObject(DC_BRUSH) as LRESULT
            }
            WM_EDIT_KEY => {
                if wp == VK_RETURN as usize {
                    submit_prompt(hwnd);
                } else {
                    close_prompt(hwnd);
                    APP.with_borrow_mut(|a| a.msg = None);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            wifi::WM_WIFI => {
                if wp as i32 == wlan_notification_acm_connection_complete && lp != 0 {
                    let (reason, profile) = *Box::from_raw(lp as *mut (u32, String));
                    // only the connection this window started: Windows also reports its own automatic ones
                    if let Some((ssid, prof, new)) = APP.with_borrow_mut(|a| a.connecting.take_if(|c| c.1 == profile)) {
                        KillTimer(hwnd, 3);
                        let m = (reason != 0).then(|| {
                            if new {
                                wifi::forget(&prof); // a wrong password is not kept: the next click asks again
                            }
                            tf!("Не удалось подключиться к «{}»: {}", "Could not connect to \"{}\": {}", ja: "「{}」に接続できませんでした: {}", pt: "Não foi possível conectar a \"{}\": {}", zh: "无法连接到“{}”：{}", es: "No se pudo conectar a «{}»: {}", de: "Verbindung mit „{}“ nicht möglich: {}", fr: "Impossible de se connecter à « {} » : {}", tr: "\"{}\" ağına bağlanılamadı: {}", tw: "無法連線至「{}」：{}", uk: "Не вдалося підключитися до «{}»: {}", ssid, wifi::reason_text(reason))
                        });
                        APP.with_borrow_mut(|a| a.msg = m);
                    }
                }
                if APP.with_borrow(|a| a.page == NET_PAGE) {
                    refresh_page(hwnd);
                }
                0
            }
            WM_NOTE => {
                let m = *Box::from_raw(lp as *mut String);
                APP.with_borrow_mut(|a| a.msg = Some(m));
                SetTimer(hwnd, MSG_TIMER, MSG_MS, None);
                refresh_page(hwnd);
                0
            }
            WM_REFRESH => {
                if let Some(m) = bt::take_note() {
                    APP.with_borrow_mut(|a| a.msg = Some(m));
                    SetTimer(hwnd, MSG_TIMER, MSG_MS, None);
                }
                refresh_page(hwnd);
                overview::refresh();
                0
            }
            frame::WM_ANIM_TICK => {
                frame::ack_tick();
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_TIMER if wp == MSG_TIMER => {
                KillTimer(hwnd, MSG_TIMER);
                let cleared = APP.with_borrow_mut(|a| a.prompt.is_none() && a.connecting.is_none() && a.msg.take().is_some());
                if cleared {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_TIMER if wp == 3 => {
                KillTimer(hwnd, 3);
                if let Some((ssid, ..)) = APP.with_borrow_mut(|a| a.connecting.take()) {
                    APP.with_borrow_mut(|a| a.msg = Some(tf!("«{}» не ответила за 30 с", "\"{}\" did not answer in 30 s", ja: "「{}」が 30 秒以内に応答しませんでした", pt: "\"{}\" não respondeu em 30 s", zh: "“{}”在 30 s 内未响应", es: "«{}» no respondió en 30 s", de: "„{}“ hat nicht innerhalb von 30 s geantwortet", fr: "« {} » n’a pas répondu en 30 s", tr: "\"{}\" 30 saniyede yanıt vermedi", tw: "「{}」在 30 秒內未回應", uk: "«{}» не відповіла за 30 с", ssid)));
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_TIMER if wp == 4 => {
                if APP.with_borrow(|a| a.pick.as_ref().is_none_or(|pk| pk.t0.elapsed().as_millis() > 220)) {
                    KillTimer(hwnd, 4);
                } else {
                    winrust_common::frames::next(hwnd, 4);
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_MOUSEWHEEL => on_wheel(hwnd, wp, lp),
            winrust_common::touch::WM_GESTURENOTIFY => {
                winrust_common::touch::allow_vertical_pan(hwnd);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            winrust_common::touch::WM_GESTURE => on_gesture(hwnd, wp, lp),
            WM_TIMER if wp == 2 => on_refresh_timer(hwnd),
            WM_TIMER => {
                // the countdown of an unconfirmed display change: at 0 it goes back by itself
                if APP.with_borrow_mut(|a| (a.pending > 0).then(|| a.pending -= 1).is_some_and(|_| a.pending == 0)) {
                    finish_confirm(hwnd, false);
                } else {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSEMOVE => on_mousemove(hwnd, lp),
            WM_MOUSELEAVE => {
                let back = fx::FX.with_borrow_mut(|f| std::mem::take(&mut f.back_hover));
                let cleared = APP.with_borrow_mut(|a| a.hover.take().is_some() | a.nav_hover.take().is_some());
                if cleared || back {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONUP => on_lbuttonup(hwnd),
            WM_LBUTTONDOWN => on_lbuttondown(hwnd, lp),
            WM_RBUTTONUP => {
                wifi_menu(hwnd, (lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                0
            }
            WM_KEYDOWN => on_keydown(hwnd, wp),
            WM_DESTROY => {
                frame::shutdown();
                KillTimer(hwnd, 4);
                // closed during the countdown: nobody confirmed the new display settings
                if APP.with_borrow(|a| a.pending > 0) {
                    display::revert();
                }
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
