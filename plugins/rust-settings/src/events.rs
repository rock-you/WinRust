//! Window messages: the wheel, touch, the periodic refresh, and the end of a drag.

use crate::*;
use std::ptr::null;
use winrust_common::touch::WM_GESTURE;

/// Scrolls the open list, the sidebar or the page.
pub(crate) unsafe fn on_wheel(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if APP.with_borrow(|a| a.pick.is_some()) {
            // the wheel scrolls an open list instead of the page
            let up = (wp >> 16) as i16 > 0;
            APP.with_borrow_mut(|a| {
                if let Some(pk) = a.pick.as_mut() {
                    let max = pk.items.len().saturating_sub(PICK_MAX);
                    pk.top = if up { pk.top.saturating_sub(1) } else { (pk.top + 1).min(max) };
                }
            });
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        let delta = (wp >> 16) as i16;
        let on_sidebar = {
            let mut pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
            ScreenToClient(hwnd, &mut pt);
            let dpi = APP.with_borrow(|a| a.dpi.max(1));
            pt.x >= 0 && pt.x < SIDE * dpi / 96
        };
        if on_sidebar {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let step = -((delta as i32) * sidebar::NAV_H / 120);
            APP.with_borrow_mut(|a| {
                let max = sidebar::max_scroll(sidebar::entries(&a.pages, &a.nav_query).len(), rc.bottom * 96 / a.dpi.max(1));
                a.nav_scroll = (a.nav_scroll + step).clamp(0, max);
                a.nav_hover = None;
            });
        } else {
            let by = fx::FX.with_borrow_mut(|f| f.wheel(delta));
            APP.with_borrow_mut(|a| a.hover = None);
            clamp_scroll(hwnd, by);
        }
        InvalidateRect(hwnd, null(), 0);
        0
    }
}

/// A finger dragged over the open list or the page.
pub(crate) unsafe fn on_gesture(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if APP.with_borrow(|a| a.pick.is_some()) {
            let step = (28 * APP.with_borrow(|a| a.dpi.max(96)) / 96).max(1);
            return if let Some(steps) = winrust_common::touch::vertical_pan_steps(hwnd, lp, step) {
                if steps != 0 {
                    APP.with_borrow_mut(|a| {
                        if let Some(pk) = a.pick.as_mut() {
                            let max = pk.items.len().saturating_sub(PICK_MAX);
                            pk.top = if steps < 0 {
                                pk.top.saturating_sub(steps.unsigned_abs() as usize)
                            } else {
                                (pk.top + steps as usize).min(max)
                            };
                        }
                    });
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            } else {
                DefWindowProcW(hwnd, WM_GESTURE, wp, lp)
            };
        }
        let dpi = APP.with_borrow(|a| a.dpi.max(96) as u32);
        if let Some(dy) = winrust_common::touch::vertical_pan_logical(hwnd, lp, dpi) {
            if dy != 0 {
                APP.with_borrow_mut(|a| a.hover = None);
                clamp_scroll(hwnd, dy);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        } else {
            DefWindowProcW(hwnd, WM_GESTURE, wp, lp)
        }
    }
}

/// Every 4 s: what changes by itself is read again.
pub(crate) unsafe fn on_refresh_timer(hwnd: HWND) -> LRESULT {
    unsafe {
        let (page, n) = APP.with_borrow_mut(|a| {
            a.ticks += 1;
            (a.page, a.ticks)
        });
        if page == NET_PAGE && n % 8 == 0 {
            wifi::scan(); // about every 30 s; the result arrives as an event
        }
        let home = APP.with_borrow(|a| a.home);
        if IsIconic(hwnd) == 0 {
            if (page == BT_PAGE && !home) || n % 8 == 0 {
                bt::refresh(ping);
            }
            overview::refresh();
            if display::internal() {
                bright::refresh(ping); // the keys and the bar change it too; a monitor on a cable is not polled
            }
        }
        // not in the middle of a scroll: reading the rows would stall a frame
        if page != APPS_PAGE && !home && !fx::FX.with_borrow(|f| f.moving()) {
            refresh_page(hwnd); // the pages whose values change by themselves
        }
        SetTimer(hwnd, 2, 4000, None);
        0
    }
}

/// Lets go of a slider, the scroll thumb or a display of the arrangement picture.
pub(crate) unsafe fn on_lbuttonup(hwnd: HWND) -> LRESULT {
    unsafe {
        ReleaseCapture();
        let dropped = APP.with_borrow_mut(|a| {
            (a.drag, a.thumb) = (None, None);
            a.arr.take().map(|d| (d, a.layout.clone()))
        });
        if let Some((d, mons)) = dropped {
            let m = mons[d.idx];
            if d.moved {
                // flush against the nearest edge of another display; Windows refuses gaps and overlaps
                let others: Vec<_> = mons.iter().enumerate().filter(|(j, _)| *j != d.idx).map(|(_, m)| *m).collect();
                let (x, y) = display::snap(d.cur.0, d.cur.1, m.w, m.h, &others);
                if (x, y) != (m.x, m.y) && !display::move_monitor(d.idx, x, y) {
                    APP.with_borrow_mut(|a| a.msg = Some(t!("Windows не приняла такое расположение", "Windows did not accept that arrangement", ja: "Windows がその配置を受け付けませんでした", pt: "O Windows não aceitou essa disposição", zh: "Windows 未接受该排列", es: "Windows no aceptó esa disposición", de: "Windows hat diese Anordnung nicht akzeptiert", fr: "Windows n’a pas accepté cette disposition", tr: "Windows bu ekran düzenini kabul etmedi", tw: "Windows 未接受該排列方式", uk: "Windows не прийняла таке розташування").into()));
                }
            } else {
                if APP.with_borrow(|a| a.pending == 0) { display::select_monitor(d.idx); } // a click picks the display the rows below act on
            }
            refresh_page(hwnd);
            InvalidateRect(hwnd, null(), 0);
        }
        0
    }
}
