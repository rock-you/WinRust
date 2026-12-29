//! Caelestia-style pieces of the side bar: window label, stacked clock, upright battery.

use super::*;
use windows_sys::Win32::Graphics::{Gdi as g, GdiPlus as gp};

/// The focused window's title, "Desktop" when nothing is. The bar's own windows keep the last one.
pub(crate) unsafe fn window_label() -> String {
    thread_local! { static LAST: RefCell<String> = const { RefCell::new(String::new()) }; }
    let fg = GetForegroundWindow();
    let mut pid = 0u32;
    if !fg.is_null() {
        GetWindowThreadProcessId(fg, &mut pid);
    }
    if pid == std::process::id() {
        let last = LAST.with_borrow(|l| l.clone());
        return if last.is_empty() { super::caelestia_text::desktop().into() } else { last };
    }
    let mut buf = [0u16; 256];
    let n = if fg.is_null() { 0 } else { GetWindowTextW(fg, buf.as_mut_ptr(), 256).max(0) as usize };
    let own = String::from_utf16_lossy(&buf[..n]);
    // asking about the program is dear: only when the focus or the title changed
    thread_local! { static SEEN: RefCell<(isize, String)> = const { RefCell::new((-1, String::new())) }; }
    if SEEN.with_borrow(|s| s.0 == fg as isize && s.1 == own) {
        return LAST.with_borrow(|l| l.clone());
    }
    SEEN.set((fg as isize, own.clone()));
    let mut title = String::new();
    if !fg.is_null() {
        let n = GetClassNameW(fg, buf.as_mut_ptr(), 256).max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..n]);
        if !matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            let exe = exe_of(fg);
            // a Store app lives in Windows' frame window, whose title is the app's name
            if !exe.is_empty() && !crate::grouping::is_host(&exe) {
                title = crate::mac::real_name(&exe, fg, "");
                if title.is_empty() {
                    title = crate::mac::app_name(&exe);
                }
            }
            if title.is_empty() {
                title = own;
            }
        }
    }
    if title.trim().is_empty() {
        title = super::caelestia_text::desktop().into();
    }
    LAST.with_borrow_mut(|l| l.clone_from(&title));
    title
}

/// The title written top to bottom: above the apps when they are centred, mid-bar when they start at the top.
pub(crate) unsafe fn paint_label(dc: HDC, cr: RECT, l: &Layout, shown: i32) {
    let pad = sc(12);
    let at_top_apps = i18n::style::align_left();
    let (from, to) = if at_top_apps {
        let end = (0..shown).map(|i| l.btn_pos(i) + l.bw).max().unwrap_or(0);
        (end + pad, l.clock.0 - pad)
    } else {
        let start = if i18n::style::start_left() { l.start_x + l.bw } else { 0 };
        let gear = if gear_on_bar() { l.gear_x + sc(GEAR_X.1) } else { 0 };
        (start.max(gear) + pad, l.x0 - pad)
    };
    if to - from < sc(40) {
        return;
    }
    let face = wide(ui_face());
    // escapement 2700: turned a quarter clockwise
    let font = g::CreateFontW(-sc(13), 0, 2700, 2700, 500, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr());
    let old = SelectObject(dc, font);
    let mut s: Vec<u16> = window_label().encode_utf16().collect();
    let max = (to - from).min(sc(300));
    let width = |s: &[u16]| {
        let mut size: SIZE = zeroed();
        g::GetTextExtentPoint32W(dc, s.as_ptr(), s.len() as i32, &mut size);
        size.cx
    };
    let mut len = width(&s);
    if len > max {
        while len > max && s.len() > 1 {
            s.pop();
            while matches!(s.last(), Some(&(0xD800..=0xDBFF))) {
                s.pop();
            }
            s.push(0x2026);
            len = width(&s);
            if len > max {
                s.pop();
            }
        }
    }
    let mid = if at_top_apps {
        (cr.bottom / 2).clamp(from + len / 2, (to - len / 2).max(from + len / 2))
    } else {
        (from + to) / 2
    };
    let align = g::SetTextAlign(dc, g::TA_CENTER | g::TA_BASELINE);
    let color = g::SetTextColor(dc, secondary());
    g::TextOutW(dc, cr.right / 2 - sc(5), mid, s.as_ptr(), s.len() as i32);
    g::SetTextColor(dc, color);
    g::SetTextAlign(dc, align);
    SelectObject(dc, old);
    g::DeleteObject(font);
}

/// Calendar icon, hours, minutes.
pub(crate) unsafe fn paint_stacked_clock(dc: HDC, cb: RECT, f_bold: HFONT) {
    let (time, _) = clock_texts_on(true);
    let (h, m) = time.split_once([':', '.']).unwrap_or((&time, ""));
    let digits = |s: &str| s.chars().skip_while(|c| !c.is_numeric()).take_while(|c| c.is_numeric()).collect::<String>();
    let line = |top: i32, height: i32| RECT { top: cb.top + sc(top), bottom: cb.top + sc(top + height), ..cb };
    symbol(dc, (cb.left + cb.right) / 2, cb.top + sc(11), symbol_px(), symbols::CALENDAR_MONTH, pal().accent);
    SelectObject(dc, f_bold);
    text(dc, &digits(h), line(24, 16), pal().accent, DT_CENTER);
    text(dc, &digits(m), line(40, 16), pal().accent, DT_CENTER);
}

/// A Material Symbols Rounded outline, `size` px square, centred on (cx, cy).
pub(crate) unsafe fn symbol(dc: HDC, cx: i32, cy: i32, size: i32, shape: &[(f32, f32, u8)], col: u32) {
    let pts: Vec<gp::PointF> = shape.iter().map(|&(x, y, _)| gp::PointF { X: cx as f32 + (x - 0.5) * size as f32, Y: cy as f32 + (y - 0.5) * size as f32 }).collect();
    let types: Vec<u8> = shape.iter().map(|p| p.2).collect();
    let argb = 0xFF00_0000 | (col & 255) << 16 | (col & 0xFF00) | (col >> 16 & 255);
    let mut gfx: *mut gp::GpGraphics = null_mut();
    if gp::GdipCreateFromHDC(dc, &mut gfx) != 0 || gfx.is_null() {
        return;
    }
    gp::GdipSetSmoothingMode(gfx, gp::SmoothingModeAntiAlias);
    let mut path: *mut gp::GpPath = null_mut();
    gp::GdipCreatePath2(pts.as_ptr(), types.as_ptr(), pts.len() as i32, gp::FillModeWinding, &mut path);
    let mut brush: *mut gp::GpSolidFill = null_mut();
    gp::GdipCreateSolidFill(argb, &mut brush);
    gp::GdipFillPath(gfx, brush as *mut gp::GpBrush, path);
    gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
    gp::GdipDeletePath(path);
    gp::GdipDeleteGraphics(gfx);
}

/// The height of one status icon's slot on the side bar, in logical px.
pub(crate) const STATUS_SLOT: i32 = 30;

/// The one size every icon of the side bar's own is drawn at.
pub(crate) fn symbol_px() -> i32 {
    sc(21)
}

/// The quieter accent the status icons are drawn in.
pub(crate) fn secondary() -> u32 {
    mix(pal().accent, pal().text, 0.45)
}

pub(crate) unsafe fn network(dc: HDC, cx: i32, cy: i32) {
    let by_level = |q| match arcs_lit(q) {
        0 | 1 => symbols::WIFI_1_BAR,
        2 => symbols::WIFI_2_BAR,
        _ => symbols::WIFI,
    };
    let (shape, col) = match net() {
        Link::Wifi(q) => (by_level(q), secondary()),
        Link::NoInternet(q) => (by_level(q), mix(pal().text, pal().bg, 0.4)),
        Link::Offline => (symbols::WIFI_OFF, pal().dim),
        Link::Cable => (symbols::LAN, secondary()),
    };
    symbol(dc, cx, cy, symbol_px(), shape, col);
}

pub(crate) unsafe fn volume(dc: HDC, cx: i32, cy: i32) {
    let (vol, muted) = VOL.get();
    let shape = match vol {
        _ if muted => symbols::VOLUME_OFF,
        0 => symbols::VOLUME_MUTE,
        1..50 => symbols::VOLUME_DOWN,
        _ => symbols::VOLUME_UP,
    };
    symbol(dc, cx, cy, symbol_px(), shape, if muted { BAD } else { secondary() });
}

pub(crate) unsafe fn battery(dc: HDC, cx: i32, cy: i32, pct: i32, ac: bool, col: u32) {
    let shape = match pct {
        _ if ac => symbols::BATTERY_CHARGING_FULL,
        ..=10 => symbols::BATTERY_ALERT,
        11..=20 => symbols::BATTERY_1_BAR,
        21..=35 => symbols::BATTERY_2_BAR,
        36..=50 => symbols::BATTERY_3_BAR,
        51..=65 => symbols::BATTERY_4_BAR,
        66..=80 => symbols::BATTERY_5_BAR,
        81..=92 => symbols::BATTERY_6_BAR,
        _ => symbols::BATTERY_FULL,
    };
    let col = if pct <= 20 && !ac { col } else { secondary() };
    symbol(dc, cx, cy, symbol_px(), shape, col);
}
