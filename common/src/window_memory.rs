//! The size and place a program's window had when it closed, for the next time it opens.
use std::mem::size_of;

use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint, MonitorFromRect},
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

/// `max` = it was maximized; the rectangle is the one it has when it is not.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Saved { max: bool, x: i32, y: i32, w: i32, h: i32, dpi: i32 }

/// A value for each program: `max|normal x y width height dpi`. Not a file: some of them run elevated, and in a folder the user
/// can write to, a link could lead such a write anywhere.
const KEY: &str = r"HKCU\Software\WinRust\Windows";

fn parse(s: &str) -> Option<Saved> {
    let mut it = s.split_whitespace();
    let max = match it.next()? { "max" => true, "normal" => false, _ => return None };
    let n: Vec<i32> = it.map(str::parse).collect::<Result<_, _>>().ok()?;
    let [x, y, w, h, dpi] = n[..] else { return None };
    let sane = (200..=32_000).contains(&w) && (150..=32_000).contains(&h) && (48..=960).contains(&dpi) && x.abs() < 100_000 && y.abs() < 100_000;
    sane.then_some(Saved { max, x, y, w, h, dpi })
}

/// Where the window goes now. `work` is the work area of its monitor; `reachable` = its title bar is still on a screen.
/// Another scaling keeps the size it looked like; a window that no longer fits is maximized, as Windows' own do.
fn fit(s: Saved, dpi: i32, work: (i32, i32, i32, i32), reachable: bool) -> Saved {
    let (left, top, aw, ah) = (work.0, work.1, work.2 - work.0, work.3 - work.1);
    let (w, h) = (s.w * dpi / s.dpi, s.h * dpi / s.dpi);
    let edge = 16 * dpi / 96; // the invisible borders of a window that fills the work area lie outside of it
    if w > aw + edge || h > ah + edge {
        let (w, h) = (w.min(aw * 9 / 10), h.min(ah * 9 / 10)); // what un-maximizing gives
        return Saved { max: true, x: left + (aw - w) / 2, y: top + (ah - h) / 2, w, h, dpi };
    }
    let (x, y) = if reachable { (s.x, s.y) } else { (left + (aw - w) / 2, top + (ah - h) / 2) };
    Saved { max: s.max, x, y, w, h, dpi }
}

fn work_of(m: HMONITOR) -> Option<(i32, i32, i32, i32)> {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..unsafe { std::mem::zeroed() } };
    (unsafe { GetMonitorInfoW(m, &mut mi) } != 0).then_some((mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom))
}

/// Gives a window that is not shown yet the size and place it closed with. Returns what `ShowWindow` is to be called with.
pub fn restore(h: HWND, name: &str) -> SHOW_WINDOW_CMD {
    let Some(s) = crate::reg::get_text(KEY, name).and_then(|t| parse(&t)) else { return SW_SHOW };
    unsafe {
        let title = RECT { left: s.x, top: s.y, right: s.x + s.w, bottom: s.y + 32 };
        let mut monitor = MonitorFromRect(&title, MONITOR_DEFAULTTONULL);
        let reachable = !monitor.is_null();
        if !reachable { // its monitor is gone: the one under the pointer, as for a first start
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        }
        let Some(work) = work_of(monitor) else { return SW_SHOW };
        let p = fit(s, (GetDpiForWindow(h) as i32).max(48), work, reachable);
        let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
        wp.length = size_of::<WINDOWPLACEMENT>() as u32;
        wp.showCmd = SW_HIDE as u32; // the caller shows it, once
        wp.rcNormalPosition = RECT { left: p.x, top: p.y, right: p.x + p.w, bottom: p.y + p.h };
        SetWindowPlacement(h, &wp);
        if p.max { SW_SHOWMAXIMIZED } else { SW_SHOW }
    }
}

/// Keeps the size and place of a window that closes (in its WM_DESTROY). Not those of a full screen picture or video.
pub fn save(h: HWND, name: &str) {
    let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    let framed = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32 & WS_THICKFRAME != 0;
    if !framed || unsafe { GetWindowPlacement(h, &mut wp) } == 0 { return; }
    let max = wp.showCmd == SW_SHOWMAXIMIZED as u32 || wp.showCmd == SW_SHOWMINIMIZED as u32 && wp.flags & WPF_RESTORETOMAXIMIZED != 0;
    let r = wp.rcNormalPosition;
    crate::reg::set_text(KEY, name, &format!("{} {} {} {} {} {}", if max { "max" } else { "normal" }, r.left, r.top, r.right - r.left, r.bottom - r.top, unsafe { GetDpiForWindow(h) }));
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: (i32, i32, i32, i32) = (0, 0, 1920, 1040);
    const S: Saved = Saved { max: false, x: 100, y: 50, w: 1200, h: 800, dpi: 96 };

    #[test]
    fn a_saved_window_is_read_and_junk_is_not() {
        assert_eq!(parse("normal 100 50 1200 800 96"), Some(S));
        assert_eq!(parse("max -1900 50 1200 800 96"), Some(Saved { max: true, x: -1900, ..S }));
        for junk in ["", "normal", "normal 1 2 3", "big 100 50 1200 800 96", "normal 100 50 20 10 96", "normal 100 50 1200 800 0", "normal 100 50 1200 800 96 7", "normal 100 50 2147483647 800 96"] {
            assert_eq!(parse(junk), None, "{junk}");
        }
    }

    #[test]
    fn it_opens_as_it_closed_and_in_the_middle_when_its_screen_is_gone() {
        assert_eq!(fit(S, 96, WORK, true), S);
        assert_eq!(fit(Saved { max: true, ..S }, 96, WORK, true), Saved { max: true, ..S });
        assert_eq!(fit(Saved { x: 5000, ..S }, 96, WORK, false), Saved { x: 360, y: 120, ..S });
    }

    #[test]
    fn a_window_too_big_for_the_screen_is_maximized() {
        let small = (1920, 0, 1920 + 1280, 720);
        assert_eq!(fit(S, 96, small, false), Saved { max: true, x: 1984, y: 36, w: 1152, h: 648, dpi: 96 });
        // filling the work area is not too big: the borders are outside
        let full = Saved { x: -8, y: 0, w: 1936, h: 1048, ..S };
        assert_eq!(fit(full, 96, WORK, true), full);
    }

    #[test]
    fn another_scaling_keeps_the_size_it_looked_like() {
        assert_eq!(fit(S, 144, (0, 0, 3840, 2080), true), Saved { w: 1800, h: 1200, dpi: 144, ..S });
    }
}
