use super::actions::{
    apply_shortcut, record_key, reset_caret_blink, scroll_list, set_search_focus, show_row_menu,
    start_recording, stop_recording,
};
use crate::APP;
use crate::state::*;
use std::{mem::zeroed, ptr::null};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::InvalidateRect,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use winrust_common::shortcuts as sc;

pub(super) unsafe fn on_lbutton_up(hwnd: HWND, lp: LPARAM) -> LRESULT {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let h = APP.with_borrow(|a| {
                let s = a.dpi as f64 / 96.0;
                hit_test(a, (rc.right as f64 / s).round() as i32, (rc.bottom as f64 / s).round() as i32, (x as f64 / s).round() as i32, (y as f64 / s).round() as i32)
            });
            match h {
                Some(Hit::Search) => {
                    stop_recording();
                    APP.with_borrow_mut(|a| a.armed_reset = false);
                    set_search_focus(hwnd, true);
                }
                Some(Hit::RecWin) => {
                    set_search_focus(hwnd, false);
                    APP.with_borrow_mut(|a| a.rec_win = !a.rec_win);
                    InvalidateRect(hwnd, null(), 0);
                }
                Some(Hit::RecDisable) => {
                    set_search_focus(hwnd, false);
                    if let Some(act) = APP.with_borrow(|a| a.recording) {
                        stop_recording();
                        apply_shortcut(hwnd, act, sc::NONE);
                    }
                }
                Some(Hit::RecCancel) => {
                    set_search_focus(hwnd, false);
                    stop_recording();
                    InvalidateRect(hwnd, null(), 0);
                }
                Some(Hit::Row(act)) => start_recording(hwnd, act),
                Some(Hit::RowReset(act)) => {
                    set_search_focus(hwnd, false);
                    stop_recording();
                    apply_shortcut(hwnd, act, act.default());
                }
                Some(Hit::Nav(idx)) => {
                    set_search_focus(hwnd, false);
                    stop_recording();
                    APP.with_borrow_mut(|a| {
                        let tools = sidebar_tools(&a.installed, a.show_all);
                        a.nav = if idx == 0 { None } else { tools.get(idx - 1).copied() };
                        a.scroll = 0;
                        a.armed_reset = false;
                    });
                    InvalidateRect(hwnd, null(), 0);
                }
                Some(Hit::ShowAll) => {
                    set_search_focus(hwnd, false);
                    stop_recording();
                    APP.with_borrow_mut(|a| {
                        a.show_all = !a.show_all;
                        if let Some(tl) = a.nav {
                            if !a.show_all && !a.installed[tool_idx(tl)] {
                                a.nav = None;
                            }
                        }
                        a.scroll = 0;
                    });
                    InvalidateRect(hwnd, null(), 0);
                }
                Some(Hit::ResetScope) => {
                    set_search_focus(hwnd, false);
                    stop_recording();
                    let armed = APP.with_borrow_mut(|a| {
                        let was = a.armed_reset;
                        a.armed_reset = !was;
                        was
                    });
                    if armed {
                        let nav = APP.with_borrow(|a| a.nav);
                        let res = match nav {
                            Some(tl) => sc::reset_tool(tl),
                            None => sc::reset_all(),
                        };
                        let t = sc::snapshot();
                        APP.with_borrow_mut(|a| {
                            a.table = t;
                            a.status = Some(match res {
                                Ok(()) => (t!("Горячие клавиши сброшены", "Shortcuts reset to defaults", ja: "ショートカットを既定に戻しました", pt: "Atalhos restaurados para o padrão", zh: "已恢复默认快捷键", es: "Atajos restablecidos a los valores predeterminados", tw: "已將快速鍵重設為預設值", uk: "Гарячі клавіші скинуто").into(), false),
                                Err(e) => (e, true),
                            });
                        });
                    }
                    InvalidateRect(hwnd, null(), 0);
                }
                _ => {
                    set_search_focus(hwnd, false);
                    stop_recording();
                    APP.with_borrow_mut(|a| a.armed_reset = false);
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
}

pub(super) unsafe fn on_rbutton_up(hwnd: HWND, lp: LPARAM) -> LRESULT {
            set_search_focus(hwnd, false);
            stop_recording();
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let h = APP.with_borrow(|a| {
                let s = a.dpi as f64 / 96.0;
                hit_test(a, (rc.right as f64 / s).round() as i32, (rc.bottom as f64 / s).round() as i32, (x as f64 / s).round() as i32, (y as f64 / s).round() as i32)
            });
            if let Some(Hit::Row(act)) = h {
                show_row_menu(hwnd, act, x, y);
            }
            0
}

pub(super) unsafe fn on_char(hwnd: HWND, wp: WPARAM) -> LRESULT {
            if !APP.with_borrow(accepts_search_char) {
                return 0;
            }
            let ch = char::from_u32(wp as u32);
            match ch {
                Some('\x08') => {
                    APP.with_borrow_mut(|a| { a.query.pop(); a.scroll = 0; });
                    reset_caret_blink(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                }
                Some('\x7F') => {
                    APP.with_borrow_mut(|a| { a.query.clear(); a.scroll = 0; });
                    reset_caret_blink(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                }
                Some(c) if !c.is_control() => {
                    APP.with_borrow_mut(|a| { if a.query.len() < 48 { a.query.push(c); } a.scroll = 0; });
                    reset_caret_blink(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                }
                _ => {}
            }
            0
}

pub(super) unsafe fn on_keydown(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            if let Some(act) = APP.with_borrow(|a| a.recording) {
                record_key(hwnd, act, wp as u32);
                return 0;
            }
            if msg == WM_SYSKEYDOWN {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            if wp as u32 == b'F' as u32 && sc::current_mods() == sc::MOD_CONTROL {
                set_search_focus(hwnd, true);
                return 0;
            }
            match wp as u16 {
                VK_ESCAPE => {
                    let (focused, had_query) = APP.with_borrow_mut(|a| {
                        let focused = a.search_focused;
                        let had = !a.query.is_empty();
                        if had {
                            a.query.clear();
                            a.scroll = 0;
                        }
                        (focused, had)
                    });
                    if focused {
                        if had_query {
                            reset_caret_blink(hwnd);
                            InvalidateRect(hwnd, null(), 0);
                        } else {
                            set_search_focus(hwnd, false);
                        }
                    } else if had_query {
                        InvalidateRect(hwnd, null(), 0);
                    } else {
                        DestroyWindow(hwnd);
                    }
                    0
                }
                VK_NEXT | VK_PRIOR | VK_UP | VK_DOWN => {
                    let delta = match wp as u16 { VK_UP => -ROW_H, VK_DOWN => ROW_H, VK_PRIOR => -220, _ => 220 };
                    scroll_list(hwnd, |pos, _| pos + delta);
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
}

pub(super) unsafe fn on_keyup(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            if let Some(act) = APP.with_borrow(|a| a.recording) {
                if wp as u32 == VK_SNAPSHOT as u32 {
                    // Windows only delivers WM_KEYUP (not WM_KEYDOWN) for PrintScreen
                    record_key(hwnd, act, VK_SNAPSHOT as u32);
                } else {
                    APP.with_borrow_mut(|a| a.rec_mods = sc::current_mods());
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
}
