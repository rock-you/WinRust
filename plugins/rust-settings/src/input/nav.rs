//! Page navigation, slider grabs, and scroll clamping.

use super::*;

/// Reads the rows of the page on screen again (not while a list is open or something is being dragged). The rows are read
/// outside the borrow of the state: the Win32/COM calls that read them can run the window procedure (STA message pumping).
pub(crate) unsafe fn refresh_page(hwnd: HWND) {
    if APP.with_borrow(|a| a.page == NET_PAGE) {
        netdata::read(); // `net_arrived` shows what it found
    }
    unsafe { show_page(hwnd) }
}

/// Builds the rows of a page that does not have them yet (the start skips what is not on screen).
pub(crate) fn fill(i: usize) {
    if APP.with_borrow(|a| a.pages.get(i).is_none_or(|p| !p.rows.is_empty())) {
        return;
    }
    if i == NET_PAGE {
        netdata::read();
    }
    let rows = pages_for(|j| j == i).swap_remove(i).rows; // outside the borrow, as in show_page
    APP.with_borrow_mut(|a| a.pages[i].rows = rows);
}

/// The connection this window started has come up in the fresh network list (its completion notice can be lost if
/// it arrived before the WLAN watch was registered). Same SSID under another profile is a different connection.
pub(crate) fn connecting_finished(connecting: Option<&(String, String, bool)>, networks: &[wifi::Net]) -> bool {
    let Some((ssid, profile, _)) = connecting else { return false };
    networks.iter().any(|n| n.connected && n.ssid == *ssid && n.profile.as_deref() == Some(profile.as_str()))
}

/// The network was read in its thread.
pub(crate) unsafe fn net_arrived(hwnd: HWND) {
    let data = netdata::get();
    let connecting = APP.with_borrow(|a| a.connecting.clone());
    if data.as_ref().is_some_and(|d| connecting_finished(connecting.as_ref(), &d.networks)) {
        APP.with_borrow_mut(|a| (a.connecting, a.msg) = (None, None));
        unsafe { KillTimer(hwnd, 3) };
    }
    if APP.with_borrow(|a| a.page == NET_PAGE && !a.home) {
        let offline = data.is_some_and(|d| wifi_offline(&d.adapters, &d.networks));
        winrust_common::portal::update(offline);
        unsafe { show_page(hwnd) }
    } else {
        let rows = network_rows();
        APP.with_borrow_mut(|a| if let Some(p) = a.pages.get_mut(NET_PAGE) { p.rows = rows });
    }
}

unsafe fn show_page(hwnd: HWND) {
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
                // the overview and the pages of cards light up a card, not a row
                let cards = a.home || a.page == SECURITY_PAGE && security::is_home() || a.page == TOPBAR_PAGE && topbar_opts::is_home();
                a.hover = a.hover.filter(|&i| cards || a.pages.get(a.page).is_some_and(|p| i < p.rows.len()));
            }
        });
        clamp_scroll(hwnd, 0);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Opens page `i` (the pages that change by themselves are read fresh).
pub(crate) unsafe fn goto(hwnd: HWND, i: usize) {
    unsafe {
        cancel_night_drag(hwnd);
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
            a.app_query_auto = false;
            if i == APPS_PAGE {
                a.apps = None; // read the programs again
            }
            if i == SECURITY_PAGE {
                security::close_view();
                security::forget();
            }
            if i == TOPBAR_PAGE {
                topbar_opts::go_cards();
            }
        });
        if i != BT_PAGE {
            bt::fold();
        }
        fill(i);
        // Reads below can pump messages: the first paint of the page must already know that it is new.
        fx::FX.with_borrow_mut(|f| f.enter());
        match i {
            APPS_PAGE => {
                if !mini::active() { open_app_search(hwnd); }
                ext::read_programs(ping);
            }
            0 => bright::refresh(ping),
            NET_PAGE => {
                wifi::scan();
                hotspot::refresh(ping);
            }
            BT_PAGE => bt::refresh(ping),
            WALL_PAGE => wall::lock::refresh(ping),
            WINRUST_UPDATE_PAGE => maybe_auto_check_winrust(),
            2 => {
                ext::measure_temp(ping);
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
    dial.set(slider_value(x, l, r), true);
    APP.with_borrow_mut(|a| a.drag = Some(Drag { dial, l, r }));
    unsafe { SetCapture(hwnd) };
}

/// Closes a Security or Topbar sub-page back to its card grid.
pub(crate) unsafe fn close_subview(hwnd: HWND) -> bool {
    let closed = APP.with_borrow(|a| {
        if a.home {
            return false;
        }
        if a.page == SECURITY_PAGE && !security::is_home() {
            security::close_view();
            return true;
        }
        if a.page == TOPBAR_PAGE && !topbar_opts::is_home() {
            topbar_opts::close_view();
            return true;
        }
        false
    });
    if closed {
        APP.with_borrow_mut(|a| { (a.scroll, a.hover, a.armed) = (0, None, None); });
        unsafe {
            refresh_page(hwnd);
            InvalidateRect(hwnd, null(), 0);
        }
    }
    closed
}

/// Back to the overview (or from a Security / Topbar sub-page to its cards).
pub(crate) unsafe fn go_home(hwnd: HWND) {
    unsafe {
        cancel_night_drag(hwnd);
        if close_subview(hwnd) {
            return;
        }
        if mini::back() { mini::restore_mini(hwnd); return; }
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
            a.app_query_auto = false;
        });
        bt::fold();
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
    } else if a.page == TOPBAR_PAGE && topbar_opts::is_home() {
        topbar_opts::home_max_scroll(cw, ch, a.dpi.max(1))
    } else {
        max_scroll(a.pages.get(a.page).map_or(&[][..], |p| p.rows.as_slice()), ch * 96 / a.dpi.max(1))
    }
}

pub(crate) unsafe fn clamp_scroll(hwnd: HWND, by: i32) {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        APP.with_borrow_mut(|a| {
            a.scroll = (a.scroll + by).clamp(0, view_max(a, rc.right, rc.bottom));
            a.nav_scroll = a.nav_scroll.clamp(0, sidebar::max_scroll(&sidebar::entries(&a.pages, &a.nav_query), rc.bottom * 96 / a.dpi.max(1)));
        });
    }
}

/// Is this WM_APPCOMMAND the back button? The bits above 12 tell the device it comes from.
pub(crate) fn goes_back(lp: LPARAM) -> bool { (lp >> 16) & 0xFFF == 1 /* APPCOMMAND_BROWSER_BACKWARD */ }

#[test]
fn only_the_back_button_goes_back() {
    assert!(goes_back(0x8001_0040)); // a mouse, its button still held
    assert!(goes_back(0x0001_0000)); // a keyboard
    assert!(!goes_back(0x8002_0000)); // forward
}

#[test]
fn a_started_connection_is_cleared_only_when_its_network_and_profile_are_connected() {
    let net = |ssid: &str, connected: bool, profile: Option<&str>| wifi::Net {
        ssid: ssid.into(), raw: ssid.as_bytes().to_vec(), quality: 50, connected,
        profile: profile.map(Into::into), sec: None, eap: None, iface: unsafe { std::mem::zeroed() },
    };
    let connecting = ("Home".to_string(), "Home".to_string(), true);
    assert!(!connecting_finished(None, &[net("Home", true, Some("Home"))]));
    assert!(!connecting_finished(Some(&connecting), &[net("Home", false, Some("Home"))]));
    assert!(!connecting_finished(Some(&connecting), &[net("Other", true, Some("Home"))]));
    assert!(!connecting_finished(Some(&connecting), &[net("Home", true, Some("Home work"))]), "same SSID, another profile");
    assert!(!connecting_finished(Some(&connecting), &[net("Home", true, None)]), "profile unknown: leave the attempt to its timer");
    assert!(connecting_finished(Some(&connecting), &[net("Other", true, Some("Other")), net("Home", true, Some("Home"))]));
}
