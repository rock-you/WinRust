//! Secondary bar click handling and WndProc.

use super::*;
use super::HOT;
use super::draw::paint;
use super::layout::*;
use super::layout::clock_w;
use super::layout::hit;

/// Start and the calendar open next to this bar instead of the primary one.
pub(super) unsafe fn panel(hwnd: HWND, kind: fly::Kind) {
    fly::toggle_click(kind);
    fly::move_to_bar(kind, hwnd, at_top());
}

/// The windows button `i` stands for on this bar.
unsafe fn wins_here(hwnd: HWND, i: i32) -> Vec<HWND> {
    let mut wins = BTNS.with_borrow(|b| b.get(i as usize).map(|b| b.wins.clone())).unwrap_or_default();
    if crate::opt(crate::Opt::OwnMonitor) != 0 {
        wins.retain(|&w| MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
    }
    wins
}

pub(super) unsafe fn press_button(hwnd: HWND, i: i32, msg: u32, wp: WPARAM) {
    let press = TogglePress::begin(hwnd, i);
    match i {
        CLOCK if msg == WM_LBUTTONDOWN => panel(hwnd, fly::Kind::Cal),
        CHEV if msg == WM_LBUTTONDOWN => choose(hwnd),
        0 if msg == WM_LBUTTONDOWN => if !crate::start_program::open_chosen() { panel(hwnd, fly::Kind::Start) },
        1.. => {
            if msg == WM_MBUTTONDOWN && crate::opt(crate::Opt::MidNew) == 2 { return; }
            if (shift_click(msg, wp) || (msg == WM_MBUTTONDOWN && crate::opt(crate::Opt::MidNew) == 1)) && let Some(button) = button_key(i) {
                launch_instance(button);
                return;
            }
            let wins = wins_here(hwnd, i);
            match msg {
                // several windows: honor GroupClick if set, otherwise cycle (the list menu belongs to the primary bar)
                WM_LBUTTONDOWN if wins.len() > 1 => {
                    if !crate::click_group(&wins) {
                        if let Some(w) = crate::buttons::next_in_group(&wins, GetForegroundWindow()) {
                            bring(w);
                        }
                    }
                }
                // idle here but maybe open elsewhere: launch, and never touch that monitor's windows
                WM_LBUTTONDOWN | WM_MBUTTONDOWN if wins.is_empty() && crate::opt(crate::Opt::OwnMonitor) != 0 => {
                    if msg == WM_LBUTTONDOWN {
                        let pin = BTNS.with_borrow(|b| b.get(i as usize).and_then(|b| b.pin));
                        if let Some(l) = pin.and_then(|p| PINS.with_borrow(|v| v.get(p).map(|x| x.lnk.clone()))) {
                            crate::open(&l);
                        }
                    }
                }
                WM_LBUTTONDOWN => click_after_press(i, true, false, Some(press)),
                WM_MBUTTONDOWN => click(i, false, true),
                _ => {}
            }
        }
        _ => {}
    }
}

/// Screen x of the middle of button `i` on this bar, when the bar shows it.
unsafe fn button_cx(hwnd: HWND, i: i32) -> Option<i32> {
    let (mut r, mut b): (RECT, RECT) = (zeroed(), zeroed());
    if GetClientRect(hwnd, &mut r) == 0 || GetWindowRect(hwnd, &mut b) == 0 {
        return None;
    }
    let list = shown(hwnd);
    let slot = list.iter().position(|&x| x as i32 == i)?;
    let (sx, sw) = *slots(r.right, &list, right(hwnd).0.width()).get(slot)?;
    Some(b.left + sx + sw / 2)
}

/// Right click on this bar: the primary bar's menus, opened over this bar at the click. What the click hit is looked up in
/// this bar's real pixels; the menu is made by the rest of the bar and then moved here (`fly::move_menu`).
unsafe fn right_click(hwnd: HWND, x: i32) {
    let (h, cx) = at_monitor(hwnd, || {
        let h = hit(hwnd, x);
        let mut b: RECT = zeroed();
        GetWindowRect(hwnd, &mut b);
        let cx = match h {
            CLOCK => b.right - clock_w() / 2,
            0.. => button_cx(hwnd, h).unwrap_or(b.left + x),
            _ => b.left + x,
        };
        (h, cx)
    });
    let top = at_top();
    match h {
        NONE => fly::context_menu(cx),
        CHEV => return choose(hwnd),
        CLOCK => clock_menu(cx),
        0 => start_menu(cx),
        i if i > 0 => return app_menu_on(hwnd, i, Some((cx, hwnd, top))),
        _ => return, // a tray icon: its own menu comes from the icon itself on WM_RBUTTONUP
    }
    fly::move_menu(cx, hwnd, top);
}

pub(super) unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp & 0xffff) as i16 as i32;
    if matches!(msg, WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN | WM_DESTROY) {
        tray::hover::leave(hwnd);
    }
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP) { drop_target::bar_press(msg == WM_LBUTTONDOWN); } // a held click of our own is no file drag
    // the pointer's x is in this bar's real pixels: the buttons are looked up at its monitor's own scale
    let over = || at_monitor(hwnd, || hit(hwnd, x));
    match msg {
        WM_PAINT => at_monitor(hwnd, || paint(hwnd)),
        WM_DROPFILES => {
            let hd = wp as HDROP;
            let mut pt: POINT = zeroed();
            // The point is in this bar's real pixels, but the shell's own verdict (DragQueryPoint's result) compares it with the
            // client size at another scale: on a 175 % monitor every drop was called "outside". Judge it by the real client size.
            DragQueryPoint(hd, &mut pt);
            let (h, inside) = at_monitor(hwnd, || {
                let mut r: RECT = zeroed();
                GetClientRect(hwnd, &mut r);
                (hit(hwnd, pt.x), dropopen::inside(r.right, r.bottom, pt.x, pt.y))
            });
            // Only app buttons gain a drop handler here. Never pin a miss or a drop over this bar's tray.
            let files = if inside && button_key(h).is_some() { pins::dropped_files(hd) } else { Vec::new() };
            DragFinish(hd);
            if !files.is_empty() {
                pins::drop_files(hwnd, h, files);
            }
        }
        WM_ERASEBKGND => return 1,
        WM_TIMER if wp == dock::FOLLOW_TIMER => dock::follow(hwnd),
        WM_TIMER if wp == dock::FRAME_TIMER => {
            KillTimer(hwnd, wp);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_TIMER if wp == dock::EDGE_TIMER => update(BAR.load(Relaxed) as HWND),
        WM_TIMER if wp == dock::WALL_TIMER => dock::refresh(hwnd),
        WM_SETTINGCHANGE if wp == 0x14 && crate::mac_dock() => _ = SetTimer(hwnd, dock::WALL_TIMER, 700, None), // the wallpaper, once it is on screen
        WM_DISPLAYCHANGE if crate::mac_dock() => dock::refresh(hwnd),
        WM_MOUSEWHEEL if crate::mac_dock() => dock_mouse::wheel(hwnd, (wp >> 16) as i16 > 0),
        WM_LBUTTONUP if crate::mac_dock() => dock_mouse::release_at(hwnd, x),
        WM_LBUTTONDOWN | WM_MBUTTONDOWN if crate::mac_dock() => dock_mouse::press_at(hwnd, x, msg, wp),
        WM_RBUTTONDOWN if crate::mac_dock() => dock_mouse::right_click(hwnd, x),
        WM_RBUTTONUP if crate::mac_dock() => {}
        WM_MOUSEMOVE => {
            if crate::dim::amount(hwnd) > 0 {
                crate::dim::wake(BAR.load(Relaxed) as HWND);
            }
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            let now = (hwnd, over());
            if HOT.replace(now) != now {
                tray::hover::leave(hwnd);
                if (TAPP..TAPP + 64).contains(&now.1) || matches!(now.1, CLOCK | CHEV) {
                    let mut cr = RECT::default();
                    GetClientRect(hwnd, &mut cr);
                    let (side, shown) = right(hwnd);
                    if matches!(now.1, CLOCK | CHEV) {
                        let cell = if now.1 == CLOCK {
                            RECT { left: cr.right - side.clock_w, right: cr.right - sc(6), ..cr }
                        } else {
                            let left = side.tray_x(cr.right, 0);
                            RECT { left, right: left + side.cell, ..cr }
                        };
                        tray::hover::start(hwnd, None, if now.1 == CHEV { TAPP } else { CLOCK }, cell);
                    } else {
                        let slot = (now.1 - TAPP) as usize;
                        let cell = tray_icon_bounds(cr, &side, slot, sc(tray::tray_px()));
                        tray::hover::start(hwnd, shown.get(slot).copied(), NONE, cell);
                    }
                }
                InvalidateRect(hwnd, null(), 0);
            } else { tray::hover::moved(hwnd); }
        }
        WM_MOUSELEAVE => {
            HOT.set((null_mut(), NONE));
            InvalidateRect(hwnd, null(), 0);
        }
        WM_LBUTTONUP | WM_RBUTTONUP if (TAPP..TAPP + 64).contains(&over()) => {
            let k = (over() - TAPP) as usize;
            if let Some(&i) = right(hwnd).1.get(k) {
                let t = TAPPS.with_borrow(|t| t.get(i).map(|x| (x.hwnd, x.uid, x.cb, x.ver)));
                t.into_iter().for_each(|t| tray_click(t, msg == WM_LBUTTONUP));
            }
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
            let h = over();
            press_button(hwnd, h, msg, wp);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_MOUSEWHEEL if crate::opt(crate::Opt::WheelWindow) != 0 => {
            let h = if HOT.get().0 == hwnd { HOT.get().1 } else { NONE };
            let wins = if h > 0 { wins_here(hwnd, h) } else { Vec::new() };
            let steps = crate::bar_input::wheel_notches(if wins.is_empty() { NONE } else { h }, wp);
            crate::wheel_window(&wins, steps);
        }
        WM_RBUTTONDOWN => {
            TogglePress::cancel();
            right_click(hwnd, x);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_DPICHANGED => {
            clear_icons();
            sync();
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

