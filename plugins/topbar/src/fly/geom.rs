//! Flyout geometry and hit-testing (split out of fly.rs).
use super::*;

// ---------- geometry ----------

pub(super) const CAL_H: i32 = 340; // the month
pub(super) const REM_ROWS: usize = 3; // the reminders of the picked day that fit under the month
pub(super) const REM_H: i32 = 76 + 30 * REM_ROWS as i32 + 8; // the reminders: title, input, rows
pub(super) const NOTE_Y: i32 = CAL_H + REM_H; // the notifications start below the reminders

/// The notification block's height from its grouped slots: the 40 px title band, 56 px per slot, the bottom pad.
pub(super) fn notes_h() -> i32 { 40 + 56 * crate::notif::slots_now().len() as i32 + 8 }

/// The top of notification slot `i`; headers, rows and the more line share the 56 px pitch.
pub(super) fn note_top(i: i32) -> i32 { NOTE_Y + 40 + 56 * i }

/// The dismiss (or clear-group) button of slot `i`.
pub(super) fn note_x(w: i32, i: i32) -> RECT {
    r(w - 48, note_top(i) + 8, w - 20, note_top(i) + 36)
}

/// The local HH:MM of a notification's unix time, for its row.
pub(super) fn note_time(ts: i64) -> String {
    if ts <= 0 { return String::new(); }
    let ft = (ts + 11_644_473_600) * 10_000_000;
    let f = FILETIME { dwLowDateTime: (ft & 0xFFFF_FFFF) as u32, dwHighDateTime: ((ft >> 32) & 0xFFFF_FFFF) as u32 };
    unsafe {
        let (mut st, mut loc): (SYSTEMTIME, SYSTEMTIME) = (zeroed(), zeroed());
        if FileTimeToSystemTime(&f, &mut st) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &st, &mut loc) == 0 {
            return String::new();
        }
        format!("{:02}:{:02}", loc.wHour, loc.wMinute)
    }
}

/// Monday-first column of the 1st, and the days in month `m` of year `y`.
pub(super) fn cal_grid(y: i32, m: i32) -> (i32, i32) {
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let yy = if m < 3 { y - 1 } else { y };
    let first = ((yy + yy / 4 - yy / 100 + yy / 400 + t[m as usize - 1] + 1) % 7 + 6) % 7;
    let dim = match m {
        2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 },
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (first, dim)
}

/// The day the reminders are for: the one clicked in the month, else today.
pub(super) fn pick_day() -> (i32, i32, i32) {
    let p = SELDAY.get();
    if p.0 == 0 { let n = crate::rem::now(); (n.0, n.1, n.2) } else { p }
}

/// The input pill, its Add button, and the delete button of reminder row `i`.
pub(super) fn rem_input(w: i32) -> RECT { r(16, CAL_H + 38, w - 72, CAL_H + 68) }
pub(super) fn rem_add(w: i32) -> RECT { r(w - 66, CAL_H + 38, w - 16, CAL_H + 68) }
pub(super) fn rem_del(w: i32, i: i32) -> RECT { r(w - 44, CAL_H + 74 + 30 * i, w - 18, CAL_H + 100 + 30 * i) }

pub(super) const ID_REM_EDIT: usize = 201;

pub(super) fn rem_pill_bg() -> u32 {
    mix(card(), pal().text, 0.06)
}

pub(super) fn rem_placeholder() -> &'static str {
    t!(
        "Напр. 15:30 позвонить — Enter",
        "e.g. 15:30 call mum, then Enter",
        ja: "例: 15:30 電話 — Enter",
        pt: "ex.: 15:30 ligar — Enter",
        zh: "例如 15:30 打电话，回车"
    )
}

pub(super) fn rem_edit_rect(w: i32) -> RECT {
    let inp = rem_input(w);
    RECT {
        left: inp.left + sc(10),
        top: inp.top + sc(6),
        right: inp.right - sc(8),
        bottom: inp.bottom - sc(6),
    }
}

pub(super) unsafe fn read_rem_edit() -> Option<String> {
    let ed = REM_EDIT.get();
    if ed.is_null() || IsWindow(ed) == 0 {
        return None;
    }
    let len = GetWindowTextLengthW(ed).max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    let got = GetWindowTextW(ed, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    Some(String::from_utf16_lossy(&buf[..got]))
}

pub(super) unsafe fn set_rem_edit_text(s: &str) {
    let ed = REM_EDIT.get();
    if ed.is_null() || IsWindow(ed) == 0 {
        return;
    }
    SetWindowTextW(ed, wide(s).as_ptr());
    InvalidateRect(ed, null(), 1);
}

pub(super) unsafe fn focus_rem_edit() {
    let ed = REM_EDIT.get();
    if ed.is_null() || IsWindow(ed) == 0 {
        return;
    }
    SetFocus(ed);
    let len = GetWindowTextLengthW(ed).max(0) as isize;
    SendMessageW(ed, 0x00B1 /* EM_SETSEL */, len as usize, len);
}

pub(super) unsafe fn destroy_rem_edit() {
    let ed = REM_EDIT.replace(null_mut());
    let old = REM_EDIT_OLD.replace(0);
    if !ed.is_null() && IsWindow(ed) != 0 {
        if old != 0 {
            SetWindowLongPtrW(ed, GWLP_WNDPROC, old);
        }
        DestroyWindow(ed);
    }
    let f = REM_FONT.replace(null_mut());
    if !f.is_null() {
        DeleteObject(f as _);
    }
    let (_, b) = REM_BRUSH.replace((0, null_mut()));
    if !b.is_null() {
        DeleteObject(b as _);
    }
}

pub(super) unsafe extern "system" fn rem_edit_proc(ed: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { rem_edit_body(ed, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(ed, msg, wp, lp) })
}

pub(super) unsafe fn rem_edit_body(ed: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old = REM_EDIT_OLD.get();
    let call_old = |m: u32, w: WPARAM, l: LPARAM| -> LRESULT {
        if old != 0 {
            CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(old), ed, m, w, l)
        } else {
            DefWindowProcW(ed, m, w, l)
        }
    };
    match msg {
        WM_MOUSEACTIVATE => return MA_ACTIVATE as LRESULT,
        WM_LBUTTONDOWN => {
            let parent = FH.get();
            if !parent.is_null() && GetForegroundWindow() != parent {
                force_fg(parent);
            }
            SetFocus(ed);
            return call_old(msg, wp, lp);
        }
        WM_KEYDOWN => match wp as u16 {
            VK_RETURN => {
                REM_PAST.set(false);
                rem_commit();
                focus_rem_edit();
                let parent = FH.get();
                if !parent.is_null() {
                    InvalidateRect(parent, null(), 0);
                }
                return 0;
            }
            VK_ESCAPE => {
                if read_rem_edit().is_some_and(|s| !s.is_empty()) {
                    REM_TEXT.set(String::new());
                    REM_PAST.set(false);
                    set_rem_edit_text("");
                    let parent = FH.get();
                    if !parent.is_null() {
                        InvalidateRect(parent, null(), 0);
                    }
                } else {
                    close();
                }
                return 0;
            }
            _ => {}
        },
        WM_CHAR => {
            if wp == 13 || wp == 27 {
                return 0;
            }
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            let r = call_old(msg, wp, lp);
            InvalidateRect(ed, null(), 1);
            let parent = FH.get();
            if !parent.is_null() {
                InvalidateRect(parent, null(), 0);
            }
            return r;
        }
        WM_PAINT => {
            let r = call_old(msg, wp, lp);
            if GetWindowTextLengthW(ed) == 0 {
                let dc = GetDC(ed);
                if !dc.is_null() {
                    let mut rc: RECT = zeroed();
                    GetClientRect(ed, &mut rc);
                    rc.left += sc(2);
                    let f = REM_FONT.get();
                    let of = if !f.is_null() { SelectObject(dc, f as _) } else { null_mut() };
                    SetBkMode(dc, TRANSPARENT as i32);
                    winrust_common::dwrite::draw_text(dc, rem_placeholder(), rc, pal().dim, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                    if !of.is_null() {
                        SelectObject(dc, of);
                    }
                    ReleaseDC(ed, dc);
                }
            }
            return r;
        }
        _ => {}
    }
    call_old(msg, wp, lp)
}

pub(super) unsafe fn create_rem_edit(hw: HWND) {
    destroy_rem_edit();
    let rc = rem_edit_rect(size(Kind::Cal).0);
    let hi = GetModuleHandleW(null());
    let ed = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        null(),
        WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
        rc.left,
        rc.top,
        (rc.right - rc.left).max(20),
        (rc.bottom - rc.top).max(16),
        hw,
        ID_REM_EDIT as HMENU,
        hi,
        null(),
    );
    if ed.is_null() {
        return;
    }
    let font = CreateFontW(
        -sc(13),
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        wide(ui_face()).as_ptr(),
    );
    REM_FONT.set(font);
    if !font.is_null() {
        SendMessageW(ed, WM_SETFONT, font as usize, 1);
    }
    SendMessageW(ed, 0x00C5 /* EM_LIMITTEXT */, 80, 0);
    let cue = wide(rem_placeholder());
    SendMessageW(ed, 0x1501 /* EM_SETCUEBANNER */, 1, cue.as_ptr() as isize);
    let old = SetWindowLongPtrW(ed, GWLP_WNDPROC, rem_edit_proc as *const () as isize);
    REM_EDIT_OLD.set(old);
    REM_EDIT.set(ed);
}

/// Adds what is typed as a reminder for the picked day (Enter / the Add button).
pub(super) fn rem_commit() {
    let text = unsafe { read_rem_edit() }.unwrap_or_else(|| REM_TEXT.take());
    let now = crate::rem::now();
    match crate::rem::parse(&text, pick_day(), now) {
        // a time already gone would fire at once and vanish: refuse it and say so
        Some(r) if r.at <= now => {
            REM_TEXT.set(text);
            REM_PAST.set(true);
        }
        Some(r) => {
            crate::rem::add(r);
            REM_TEXT.set(String::new());
            unsafe { set_rem_edit_text("") };
        }
        None => REM_TEXT.set(text),
    }
}

pub(super) fn size(k: Kind) -> (i32, i32) {
    match k {
        Kind::Quick => (360, SL_TOP + 44 * sliders() + OUTPUT_H + 12 + (MEDIA_H - 8) + 12 + 48),
        Kind::Cal => (330, CAL_H + REM_H + notes_h()),
        Kind::Wifi => (360, wifi_rows().2),
        Kind::Bt => (360, bt_rows().2),
        Kind::Start => (560, start_h()),
        Kind::Menu => (MW, menu_rows().1),
    }
}

/// Wi-Fi panel rows in logical px: (top, bottom) per network (the connected one is a taller card),
/// y of the "Other networks" label, and the panel height.
/// How long the refresh arrow turns: a scan has reported its networks by then.
pub(super) const SCAN_MS: u64 = 4000;

/// Three quarters of a ring, starting at `angle` degrees, in the middle of `b`.
pub(super) unsafe fn spinner(dc: HDC, b: RECT, color: u32, angle: f32) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1(0xFF00_0000 | (color & 255) << 16 | (color & 0xFF00) | (color >> 16 & 255), sc(2) as f32, UnitPixel, &mut pen);
    GdipSetPenStartCap(pen, LineCapRound);
    GdipSetPenEndCap(pen, LineCapRound);
    let d = sc(16) as f32;
    GdipDrawArc(g, pen, (b.left + b.right) as f32 / 2.0 - d / 2.0, (b.top + b.bottom) as f32 / 2.0 - d / 2.0, d, d, angle, 270.0);
    GdipDeletePen(pen);
    GdipDeleteGraphics(g);
}

pub(super) fn wifi_rows() -> (Vec<(i32, i32)>, Option<i32>, i32) {
    NETS.with_borrow(|n| {
        let (mut y, mut rows, mut label) = (64, vec![], None);
        for net in n.iter() {
            if net.connected {
                rows.push((y, y + 60));
                y += 74;
            } else {
                if label.is_none() {
                    label = Some(y);
                    y += 26;
                }
                rows.push((y, y + 46));
                y += 46;
            }
        }
        (rows, label, y + if n.is_empty() { 70 } else { 10 } + 44)
    })
}

/// Quick settings: how many slider rows (volume, plus brightness on a laptop).
pub(super) const TILES: u8 = 9; // a 3x3 grid

// the tiles can be dragged into another order (#166)
thread_local! {
    pub(super) static ORDER: Cell<Option<[u8; TILES as usize]>> = const { Cell::new(None) }; // tile ids by place, read on first use
    // the tile the button went down on, where it went down and where the pointer is now (client px)
    pub(super) static TILE_GRAB: Cell<Option<(u8, (i32, i32), (i32, i32))>> = const { Cell::new(None) };
    pub(super) static TILE_POS: Cell<[(f32, f32); TILES as usize]> = const { Cell::new([(0.0, 0.0); TILES as usize]) }; // where each is drawn, unscaled
    pub(super) static TILE_T: Cell<u64> = const { Cell::new(0) }; // when they were last drawn
}

pub(super) fn order_file() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"WinRust\tiles.txt")
}

/// The saved order; unknown and repeated ids are skipped and tiles it does not name follow in their usual order.
pub(super) fn parse_order(s: &str) -> [u8; TILES as usize] {
    let mut v: Vec<u8> = vec![];
    for id in s.split_whitespace().filter_map(|w| w.parse().ok()).chain(0..TILES) {
        if id < TILES && !v.contains(&id) {
            v.push(id);
        }
    }
    std::array::from_fn(|i| v[i])
}

// One quick-settings tile: 104 x 84, and the 8 px gap between tiles.
pub(super) const TILE_W: i32 = 104;
pub(super) const TILE_H: i32 = 84;
pub(super) const TILE_DX: i32 = TILE_W + 8;
pub(super) const TILE_DY: i32 = TILE_H + 8;

/// The dragged tile takes the target's place; the ones in between move up.
pub(super) fn moved(mut o: [u8; TILES as usize], tile: u8, onto: u8) -> [u8; TILES as usize] {
    let at = |id: u8| o.iter().position(|&x| x == id);
    if let (Some(a), Some(b)) = (at(tile), at(onto)) {
        if a < b { o[a..=b].rotate_left(1) } else { o[b..=a].rotate_right(1) }
    }
    o
}

pub(super) fn order() -> [u8; TILES as usize] {
    ORDER.get().unwrap_or_else(|| {
        let o = parse_order(&std::fs::read_to_string(order_file()).unwrap_or_default());
        ORDER.set(Some(o));
        o
    })
}

pub(super) fn set_order(o: [u8; TILES as usize]) {
    ORDER.set(Some(o));
    let f = order_file();
    let _ = f.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(f, o.map(|i| i.to_string()).join(" "));
}

/// Top left of grid place `p`, in unscaled pixels.
pub(super) fn slot(p: usize) -> (i32, i32) {
    (16 + TILE_DX * (p % 3) as i32, 16 + TILE_DY * (p / 3) as i32)
}

/// Top left of a tile, in unscaled pixels.
pub(super) fn tile_at(id: u8) -> (i32, i32) {
    slot(order().iter().position(|&x| x == id).unwrap_or(0))
}

/// The tile whose place is under client point `x, y`.
pub(super) fn tile_under(x: i32, y: i32) -> Option<u8> {
    (0..TILES).find(|&i| {
        let (l, t) = tile_at(i);
        let rc = r(l, t, l + TILE_W, t + TILE_H);
        x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
    })
}

/// The pointer went far enough from where the button went down for a drag, not a click.
pub(super) fn dragging(g: (u8, (i32, i32), (i32, i32))) -> bool {
    let (_, (dx, dy), (x, y)) = g;
    (x - dx).abs().max((y - dy).abs()) > sc(4)
}

/// One step of a glide toward `to`: frame-rate independent, about 90% of the way in 160 ms.
pub(super) fn glide(from: f32, to: f32, dt: f32) -> f32 {
    if dt > 100.0 { to } else { to + (from - to) * (-dt / 70.0).exp() }
}

/// Where each tile is drawn this frame, unscaled: the dragged one under the pointer, the others gliding to the places
/// they would take if it were dropped now; after the drop it glides into its new place.
pub(super) unsafe fn tiles_drawn() -> [(i32, i32); TILES as usize] {
    let now = now_ms();
    let dt = now.saturating_sub(TILE_T.replace(now)) as f32; // a long gap (the panel just opened) snaps them in place
    let grab = TILE_GRAB.get().filter(|&g| dragging(g));
    let o = match grab {
        Some((t, _, (x, y))) => tile_under(x, y).map_or(order(), |u| moved(order(), t, u)),
        None => order(),
    };
    let mut pos = TILE_POS.get();
    for (id, p) in pos.iter_mut().enumerate() {
        let to = match grab {
            Some((t, (dx, dy), (x, y))) if t as usize == id => {
                let (l, tp) = tile_at(t);
                let s = sc(100) as f32 / 100.0;
                (l as f32 + (x - dx) as f32 / s, tp as f32 + (y - dy) as f32 / s)
            }
            _ => {
                let (l, tp) = slot(o.iter().position(|&x| x as usize == id).unwrap_or(0));
                (l as f32, tp as f32)
            }
        };
        if grab.is_some_and(|g| g.0 as usize == id) {
            *p = to;
        } else {
            *p = (glide(p.0, to.0, dt), glide(p.1, to.1, dt));
            if (p.0 - to.0).abs() > 0.3 || (p.1 - to.1).abs() > 0.3 {
                BUSY.set(true);
            } else {
                *p = to;
            }
        }
    }
    TILE_POS.set(pos);
    pos.map(|(x, y)| (x.round() as i32, y.round() as i32))
}
pub(super) const SL_TOP: i32 = 16 + TILE_DY * 3 + 4; // the sliders' first row, under the tiles
pub(super) const OUTPUT_H: i32 = 36;
pub(super) const MEDIA_H: i32 = 68; // the player card (and its gap) under the sliders

/// The player card: under the sliders, above the footer.
pub(super) fn media_card(w: i32) -> RECT {
    let t = SL_TOP + 44 * sliders() + OUTPUT_H + 12;
    r(16, t, w - 16, t + MEDIA_H - 8)
}

pub(super) fn sliders() -> i32 {
    if BRIGHT.get() >= 0 { 2 } else { 1 }
}

pub(super) const CTX_W: i32 = 196; // right-click menu width, logical px
pub(super) const CTX_ROW: i32 = 34;

/// The right-click menu's items for a network: (label, what it does: 0 connect, 1 disconnect, 2 forget, 3 known networks).
pub(super) fn ctx_items(ssid: &str) -> Vec<(&'static str, u8)> {
    NETS.with_borrow(|n| {
        let Some(n) = n.iter().find(|n| n.ssid == ssid) else { return vec![] };
        let mut v = vec![if n.connected { (t!("Отключиться", "Disconnect", ja: "切断", pt: "Desconectar", zh: "断开连接", es: "Desconectar", de: "Trennen", fr: "Déconnecter", tr: "Bağlantıyı kes", tw: "中斷連線"), 1) } else { (t!("Подключиться", "Connect", ja: "接続", pt: "Conectar", zh: "连接", es: "Conectar", de: "Verbinden", fr: "Connecter", tr: "Bağlan", tw: "連線"), 0) }];
        if n.profile.is_some() {
            v.push((t!("Забыть сеть", "Forget network", ja: "ネットワークを削除", pt: "Esquecer rede", zh: "忘记网络", es: "Olvidar red", de: "Netzwerk entfernen", fr: "Oublier le réseau", tr: "Ağı unut", tw: "忘記網路"), 2));
        }
        v.push((t!("Известные сети…", "Known networks…", ja: "既知のネットワーク…", pt: "Redes conhecidas…", zh: "已知网络…", es: "Redes conocidas…", de: "Bekannte Netzwerke …", fr: "Réseaux connus…", tr: "Bilinen ağlar…", tw: "已知網路…"), 3));
        v
    })
}

pub(super) fn ctx_rects() -> Vec<(RECT, Act)> {
    CTX.with_borrow(|c| match c {
        Some((ssid, x, y, _)) => (0..ctx_items(ssid).len() as i32).map(|j| (RECT { left: x + sc(6), top: y + sc(6 + CTX_ROW * j), right: x + sc(CTX_W - 6), bottom: y + sc(6 + CTX_ROW * (j + 1)) }, Act::Ctx(j as u8))).collect(),
        None => vec![],
    })
}

pub(super) fn r(l: i32, t: i32, rr: i32, b: i32) -> RECT {
    RECT { left: sc(l), top: sc(t), right: sc(rr), bottom: sc(b) }
}

/// The tile's corner button: Wi-Fi's network list, the Bluetooth panel, the hotspot's settings page.
pub(super) fn more(tile: u8) -> Option<Act> {
    match tile {
        0 => Some(Act::WifiMore),
        1 => Some(Act::BtMore),
        6 => Some(Act::Settings("ms-settings:network-mobilehotspot")),
        _ => None,
    }
}

/// Human-readable label for a panel element, for the UIA tree. Pragmatic: covers the common
/// cases with localized names, falls back to a generic descriptor for the rest.
pub(super) fn act_label(act: &Act, _k: Kind) -> String {
    match act {
        Act::Tile(i) => match i {
            0 => t!("Wi-Fi", "Wi-Fi", zh: "Wi-Fi", tw: "Wi-Fi").to_string(),
            1 => t!("Bluetooth", "Bluetooth", zh: "蓝牙", tw: "藍牙").to_string(),
            2 => t!("飞行模式", "Airplane mode", zh: "飞行模式", tw: "飛航模式").to_string(),
            3 => t!("省电模式", "Battery saver", zh: "省电模式", tw: "省電模式").to_string(),
            4 => t!("夜灯", "Night light", zh: "夜灯", tw: "夜間模式").to_string(),
            5 => t!("辅助功能", "Accessibility", zh: "辅助功能", tw: "協助工具").to_string(),
            6 => t!("热点", "Hotspot", zh: "热点", tw: "熱點").to_string(),
            7 => t!("投影", "Cast", zh: "投影", tw: "投影").to_string(),
            8 => t!("附近共享", "Nearby sharing", zh: "附近共享", tw: "附近共用").to_string(),
            _ => format!("Tile {i}"),
        },
        Act::Media(0) => t!("上一首", "Previous track", zh: "上一首", tw: "上一首").to_string(),
        Act::Media(1) => t!("播放 / 暂停", "Play / pause", zh: "播放 / 暂停", tw: "播放 / 暫停").to_string(),
        Act::Media(2) => t!("下一首", "Next track", zh: "下一首", tw: "下一首").to_string(),
        Act::BrightSlide => t!("亮度", "Brightness", zh: "亮度", tw: "亮度").to_string(),
        Act::Mute => t!("静音", "Mute", zh: "静音", tw: "靜音").to_string(),
        Act::VolSlide => t!("音量", "Volume", zh: "音量", tw: "音量").to_string(),
        Act::Outputs => t!("音频输出", "Audio outputs", zh: "音频输出", tw: "音訊輸出").to_string(),
        Act::CalPrev => t!("上个月", "Previous month", zh: "上个月", tw: "上個月").to_string(),
        Act::CalNext => t!("下个月", "Next month", zh: "下个月", tw: "下個月").to_string(),
        Act::CalToday => t!("今天", "Today", zh: "今天", tw: "今天").to_string(),
        Act::CalDay(d) => format!("{} {d}", t!("日", "Day", zh: "日", tw: "日")),
        Act::Net(i) => NETS.with_borrow(|n| n.get(*i).map(|n| n.ssid.clone()).unwrap_or_default()),
        Act::NetOff(_) => t!("断开连接", "Disconnect", zh: "断开连接", tw: "中斷連線").to_string(),
        Act::WifiMore => t!("Wi-Fi 设置", "Wi-Fi settings", zh: "Wi-Fi 设置", tw: "Wi-Fi 設定").to_string(),
        Act::NoteClear => t!("清除通知", "Clear notifications", zh: "清除通知", tw: "清除通知").to_string(),
        Act::NoteOpen(id) => crate::notif::text_of(*id).unwrap_or_else(|| t!("通知", "Notification", zh: "通知", tw: "通知").to_string()),
        Act::Note(_) => t!("关闭这条通知", "Dismiss notification", zh: "关闭这条通知", tw: "關閉這條通知").to_string(),
        Act::NoteGroup(_) => t!("展开或折叠这一组", "Expand or collapse the group", zh: "展开或折叠这一组", tw: "展開或摺疊這一組").to_string(),
        Act::NoteClearApp(_) => t!("清除这个应用的通知", "Clear this app's notifications", zh: "清除这个应用的通知", tw: "清除這個應用的通知").to_string(),
        Act::Settings(s) => format!("Settings: {s}"),
        Act::Power(0) => t!("锁屏", "Lock", zh: "锁屏", tw: "鎖定").to_string(),
        Act::Power(1) => t!("睡眠", "Sleep", zh: "睡眠", tw: "睡眠").to_string(),
        Act::Keyboard => t!("触摸键盘", "Touch keyboard", zh: "触摸键盘", tw: "觸控鍵盤").to_string(),
        _ => String::new(),
    }
}

/// Reports the flyout panel's interactive elements as UIA regions (screen px), so Narrator can
/// read and invoke them. Called after every paint; the rects come from the same `rects(k)` that
/// hit testing uses, so the tree is always in sync with what is on screen.
pub(super) fn fly_uia_regions(hw: HWND, k: Kind) {
    let acts = rects(k);
    let mut org = POINT { x: 0, y: 0 };
    unsafe { ClientToScreen(hw, &mut org) };
    let regions = acts
        .iter()
        .enumerate()
        .map(|(i, (r, act))| winrust_common::uia::Region {
            id: i as i32,
            name: act_label(act, k),
            rect: ((org.x + r.left) as f64, (org.y + r.top) as f64, (r.right - r.left) as f64, (r.bottom - r.top) as f64),
        })
        .collect();
    winrust_common::uia::set_regions(hw, regions);
}

pub(super) fn rects(k: Kind) -> Vec<(RECT, Act)> {
    let (w, h) = size(k);
    match k {
        Kind::Quick => {
            // a 3x3 grid of tiles; Wi-Fi, Bluetooth and the hotspot have a round "more" button in the corner (found first: act_at searches backwards)
            let mut v = vec![];
            for i in 0..TILES {
                let (tl, tt) = tile_at(i);
                v.push((r(tl, tt, tl + TILE_W, tt + TILE_H), Act::Tile(i)));
                if let Some(a) = more(i) {
                    v.push((r(tl + 66, tt + 8, tl + 96, tt + 38), a));
                }
            }
            let mc = media_card(w);
            for j in 0..3u8 {
                let x = mc.right - sc(16 + 40 * (3 - j as i32));
                v.push((RECT { left: x, top: mc.top + sc(10), right: x + sc(36), bottom: mc.bottom - sc(10) }, Act::Media(j)));
            }
            let mut y = SL_TOP;
            if BRIGHT.get() >= 0 {
                v.push((r(64, y, w - 24, y + 40), Act::BrightSlide));
                y += 44;
            }
            v.push((r(24, y, 60, y + 40), Act::Mute));
            v.push((r(64, y, w - 24, y + 40), Act::VolSlide));
            v.push((r(24, y + 44, w - 24, y + 44 + OUTPUT_H), Act::Outputs));
            v.push((r(w - 54, h - 50, w - 14, h - 10), Act::Settings("ms-settings:")));
            v
        }
        Kind::Cal => {
            let mut v = vec![(r(w - 84, 10, w - 52, 42), Act::CalPrev), (r(w - 48, 10, w - 16, 42), Act::CalNext), (r(16, 10, w - 100, 42), Act::CalToday)];
            let (y, m) = CAL.get();
            let (first, dim) = cal_grid(y, m);
            v.extend((1..=dim).map(|d| {
                let (col, row) = ((first + d - 1) % 7, (first + d - 1) / 7);
                (r(18 + 42 * col, 84 + 40 * row, 60 + 42 * col, 120 + 40 * row), Act::CalDay(d))
            }));
            v.push((rem_input(w), Act::RemInput));
            v.push((rem_add(w), Act::RemAdd));
            v.extend((0..crate::rem::on_day(pick_day()).len().min(REM_ROWS)).map(|i| (rem_del(w, i as i32), Act::RemDel(i))));
            if crate::notif::LIST.lock().unwrap().as_ref().is_some_and(|l| !l.is_empty()) {
                v.push((r(w - 110, NOTE_Y + 6, w - 16, NOTE_Y + 34), Act::NoteClear));
                for (i, slot) in crate::notif::slots_now().into_iter().enumerate() {
                    let top = note_top(i as i32);
                    match slot {
                        crate::notif::Slot::Header { key, .. } => {
                            v.push((r(14, top, w - 56, top + 50), Act::NoteGroup(key)));
                            v.push((note_x(w, i as i32), Act::NoteClearApp(key)));
                        }
                        crate::notif::Slot::Note(n) => {
                            v.push((r(14, top, w - 14, top + 50), Act::NoteOpen(n.id)));
                            v.push((note_x(w, i as i32), Act::Note(n.id)));
                        }
                        crate::notif::Slot::More(_) => {}
                    }
                }
            }
            v
        }
        Kind::Wifi => {
            let rows = wifi_rows().0;
            let mut v: Vec<_> = rows.iter().enumerate().map(|(i, &(t, b))| (r(12, t, w - 12, b), Act::Net(i))).collect();
            if let Some(i) = NETS.with_borrow(|n| n.iter().position(|n| n.connected)) {
                let (t, b) = rows[i];
                v.push((r(w - 12 - 108, t + 14, w - 24, b - 14), Act::NetOff(i)));
            }
            v.push((r(w - 58, 18, w - 16, 42), Act::WifiSwitch));
            if NETS.with_borrow(|n| !n.is_empty()) || WIFI.get() >= 0 {
                v.push((r(w - 96, 14, w - 64, 46), Act::WifiScan));
            }
            v.push((r(12, h - 44, w - 84, h - 8), Act::Settings("ms-settings:network-wifi")));
            v.push((r(w - 80, h - 44, w - 12, h - 8), Act::Settings("ms-settings:network-vpn"))); // #340
            v.extend(ctx_rects()); // last: on top of the rows
            v
        }
        Kind::Bt => {
            let rows = bt_rows().0;
            let mut v = Vec::with_capacity(rows.len() + 4);
            BT_DEVS.with_borrow(|devs| {
                for (i, &(t, b)) in rows.iter().enumerate() {
                    v.push((r(12, t, w - 12, b), Act::BtDev(i)));
                    if devs.get(i).is_some_and(|d| d.connected) {
                        v.push((r(w - 12 - 108, t + 14, w - 24, b - 14), Act::BtOff(i)));
                    }
                }
            });
            v.push((r(w - 58, 18, w - 16, 42), Act::BtSwitch));
            if BT_ON.get() == Some(true) {
                v.push((r(w - 96, 14, w - 64, 46), Act::BtScan));
            }
            v.push((r(12, h - 44, w - 12, h - 8), Act::Settings("ms-settings:bluetooth")));
            v
        }
        Kind::Menu => {
            let rows = menu_rows().0;
            let mut v: Vec<_> = rows.iter().enumerate().map(|(i, &(t, b))| (r(6, t, w - 6, b), Act::Menu(i as u8))).collect();
            // after the rows: the × wins over the row it sits on
            MITEMS.with_borrow(|m| {
                let closable = rows.iter().enumerate().filter(|(i, _)| m.get(*i).is_some_and(|it| it.close));
                v.extend(closable.map(|(i, &(t, b))| (close_box(w, t, b), Act::MenuClose(i as u8))));
            });
            v
        }
        Kind::Start => {
            let f = filtered();
            let s = SCROLL.get();
            let mut v: Vec<_> = (0..start_rows()).filter(|i| s + i < f.len()).map(|i| (r(12, list_y() + 40 * i as i32, w - 12, list_y() + 40 * (i as i32 + 1)), Act::App(s + i))).collect();
            if crate::opt(crate::Opt::NoStore) == 0 {
                v.push((r(20, 66, w - 20, 118), Act::Store));
            }
            v.extend((0..2u8).map(|i| (r(w - 16 - 2 * 44 + 44 * i as i32, h - 52, w - 16 - 2 * 44 + 44 * (i as i32 + 1) - 4, h - 12), Act::Power(i))));
            v.push((r(w - 58, 24, w - 26, 52), Act::Keyboard)); // inside the search field, at its right end
            v
        }
    }
}

pub(super) fn act_at(k: Kind, x: i32, y: i32) -> Option<(RECT, Act)> {
    rects(k).into_iter().rev().find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}
