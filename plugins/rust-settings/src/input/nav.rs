//! Page navigation, slider grabs, and scroll clamping.

use super::*;

/// Reads the rows of the page on screen again (not while a list is open or something is being dragged). The rows are read
/// outside the borrow of the state: the Win32/COM calls that read them can run the window procedure (STA message pumping).
pub(crate) unsafe fn refresh_page(hwnd: HWND) {
    unsafe {
        let (page, busy, mut apps) = APP.with_borrow_mut(|a| (a.page, a.pick.is_some() || a.drag.is_some() || a.arr.is_some(), a.apps.take()));
        let (rows, layout) = if busy { (None, None) } else { (dynamic(page, &mut apps), (page == 0).then(display::layout)) };
        APP.with_borrow_mut(|a| {
            a.apps = apps;
            if let Some(l) = layout {
                a.layout = l;
            }
            if let Some(rows) = rows {
                if let Some(p) = a.pages.get_mut(page) {
                    p.rows = rows;
                }
                a.hover = a.hover.filter(|&i| a.pages.get(a.page).is_some_and(|p| i < p.rows.len()));
            }
        });
        clamp_scroll(hwnd, 0);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Opens page `i` (the pages that change by themselves are read fresh).
pub(crate) unsafe fn goto(hwnd: HWND, i: usize) {
    unsafe {
        close_prompt(hwnd);
        let search = GetDlgItem(hwnd, APP_SEARCH);
        if !search.is_null() {
            SetFocus(hwnd);
            DestroyWindow(search);
        }
        APP.with_borrow_mut(|a| {
            (a.pick, a.armed, a.found) = (None, None, None);
            (a.page, a.scroll, a.hover, a.home) = (i, 0, None, false);
            a.app_query.clear();
            if i == APPS_PAGE {
                a.apps = None; // read the programs again
            }
            if i == SECURITY_PAGE {
                security::close_view();
                security::forget();
            }
        });
        // Reads below can pump messages: the first paint of the page must already know that it is new.
        fx::FX.with_borrow_mut(|f| f.enter());
        match i {
            APPS_PAGE => {
                open_app_search(hwnd);
                ext::read_programs(ping);
            }
            0 => bright::refresh(ping),
            NET_PAGE => {
                wifi::scan();
                hotspot::refresh(ping);
            }
            BT_PAGE => bt::refresh(ping),
            WINRUST_UPDATE_PAGE => maybe_auto_check_winrust(),
            2 => {
                if ext::TEMP_BYTES.load(std::sync::atomic::Ordering::Relaxed) == u64::MAX {
                    ext::measure_temp(ping);
                }
                ext::measure_bin(ping);
            }
            _ => {}
        }
        refresh_page(hwnd);
    }
}

/// Grabs the slider `dial` whose bar runs from `l` to `r`, setting it to where it was pressed.
pub(crate) unsafe fn start_drag(hwnd: HWND, dial: Dial, l: i32, r: i32, x: i32) {
    if dial.level().is_none() {
        return; // no such device: the bar is only a track
    }
    dial.set(slider_value(x, l, r));
    APP.with_borrow_mut(|a| a.drag = Some(Drag { dial, l, r }));
    unsafe { SetCapture(hwnd) };
}

/// Back to the overview (or from a Security sub-page to its cards).
pub(crate) unsafe fn go_home(hwnd: HWND) {
    unsafe {
        if APP.with_borrow(|a| !a.home && a.page == SECURITY_PAGE) && !security::is_home() {
            security::close_view();
            APP.with_borrow_mut(|a| { (a.scroll, a.hover, a.armed) = (0, None, None); });
            refresh_page(hwnd);
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        close_prompt(hwnd);
        let search = GetDlgItem(hwnd, APP_SEARCH);
        if !search.is_null() {
            SetFocus(hwnd);
            DestroyWindow(search);
        }
        APP.with_borrow_mut(|a| {
            (a.pick, a.armed) = (None, None);
            (a.scroll, a.hover, a.home) = (0, None, true);
            a.app_query.clear();
        });
        overview::read_display();
        overview::refresh();
        bright::refresh(ping);
        fx::FX.with_borrow_mut(|f| f.enter());
        InvalidateRect(hwnd, null(), 0);
    }
}


/// The most the view on screen (the overview, the Security cards or the rows of a page) can be scrolled (logical px) in a
/// client area `cw` x `ch` (device px).
pub(crate) fn view_max(a: &App, cw: i32, ch: i32) -> i32 {
    if a.home {
        overview::max_scroll(cw, ch, a.dpi)
    } else if a.page == SECURITY_PAGE && security::is_home() {
        security::home_max_scroll(cw, ch, a.dpi.max(1))
    } else {
        max_scroll(a.pages.get(a.page).map_or(0, |p| p.rows.len()), ch * 96 / a.dpi.max(1))
    }
}

pub(crate) unsafe fn clamp_scroll(hwnd: HWND, by: i32) {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        APP.with_borrow_mut(|a| {
            a.scroll = (a.scroll + by).clamp(0, view_max(a, rc.right, rc.bottom));
            a.nav_scroll = a.nav_scroll.clamp(0, sidebar::max_scroll(sidebar::entries(&a.pages, &a.nav_query).len(), rc.bottom * 96 / a.dpi.max(1)));
        });
    }
}
