//! Flyout GDI painting helpers (split out of fly.rs).
use super::*;

// ---------- painting ----------

/// A slider: a thick rounded track filled in the accent up to `frac`, and a white knob with a soft shadow.
pub(super) unsafe fn track(dc: HDC, rc: RECT, frac: f32) {
    let (l, rr, m, th) = (rc.left + sc(10), rc.right - sc(10), (rc.top + rc.bottom) / 2, sc(3));
    fill(dc, RECT { left: l, top: m - th, right: rr, bottom: m + th }, mix(card(), pal().text, 0.12), 2 * th);
    let x = l + ((rr - l) as f32 * frac.clamp(0.0, 1.0)) as i32;
    fill(dc, RECT { left: l, top: m - th, right: x.max(l + 2 * th), bottom: m + th }, pal().accent, 2 * th);
    let kr = sc(10);
    fill(dc, RECT { left: x - kr - 1, top: m - kr, right: x + kr + 1, bottom: m + kr + sc(2) }, mix(card(), 0, 0.22), 2 * kr + 2);
    fill(dc, RECT { left: x - kr, top: m - kr, right: x + kr, bottom: m + kr }, if style().light() { rgb(255, 255, 255) } else { mix(pal().text, card(), 0.04) }, 2 * kr);
}

/// A raised rounded surface: a hairline edge (a soft shadow on the light style) around `base`.
pub(super) unsafe fn surface(dc: HDC, rc: RECT, base: u32, rad: i32) {
    let light = style().light();
    if light {
        fill(dc, RECT { top: rc.top + sc(1), bottom: rc.bottom + sc(2), ..rc }, mix(pal().bg, pal().dim, 0.16), rad);
    }
    fill(dc, rc, if light { mix(pal().bg, pal().line, 0.9) } else { mix(base, pal().text, 0.07) }, rad);
    fill(dc, RECT { left: rc.left + 1, top: rc.top + 1, right: rc.right - 1, bottom: rc.bottom - 1 }, base, rad - 2);
}

/// The hairline edge of a card: the light style draws a line, the dark one lifts the base a little.
pub(super) fn edge(base: u32) -> u32 {
    if style().light() { mix(pal().bg, pal().line, 0.9) } else { mix(base, pal().text, 0.07) }
}

/// A raised rounded surface with an explicit edge: the tiles of the quick panel turn their edge accent-coloured
/// when the switch is on.
pub(super) unsafe fn panel(dc: HDC, rc: RECT, base: u32, edge: u32, rad: i32) {
    if style().light() {
        fill(dc, RECT { top: rc.top + sc(1), bottom: rc.bottom + sc(2), ..rc }, mix(pal().bg, pal().dim, 0.16), rad);
    }
    fill(dc, rc, edge, rad);
    fill(dc, inset(rc, 1), base, (rad - 2).max(2));
}

pub(super) fn inset(rc: RECT, d: i32) -> RECT {
    RECT { left: rc.left + d, top: rc.top + d, right: rc.right - d, bottom: rc.bottom - d }
}

pub(super) unsafe fn drain_ready_icons() -> bool {
    let ready: Vec<(Vec<u16>, isize)> = {
        let mut g = ICON_DONE.lock().unwrap();
        if g.is_empty() {
            return false;
        }
        std::mem::take(&mut *g)
    };
    ICONS.with_borrow_mut(|m| {
        if m.len() + ready.len() > ICON_CACHE_CAP {
            for (_, ic) in m.drain() {
                if !ic.is_null() {
                    DestroyIcon(ic);
                }
            }
        }
        for (path, raw) in ready {
            let ic = raw as HICON;
            if let Some(old) = m.insert(path, ic) {
                if !old.is_null() && old != ic {
                    DestroyIcon(old);
                }
            }
        }
    });
    true
}

#[derive(Clone, Copy)]
pub(super) struct QuickState {
    pub(super) access: bool,
    pub(super) saver: bool,
    pub(super) night_light: Option<bool>,
}

impl QuickState {
    pub(super) fn read() -> Self {
        use crate::quick;
        Self {
            access: quick::accessibility_on(),
            saver: quick::energy_saver(),
            night_light: quick::night_light(),
        }
    }
}

pub(super) unsafe fn paint(hw: HWND, k: Kind) {
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hw, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hw, &mut cr);
    BUSY.set(false);
    let (dc, bmp) = (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, cr.right, cr.bottom));
    let old = SelectObject(dc, bmp);
    fill(dc, cr, if style().light() { mix(pal().bg, pal().dim, 0.3) } else { mix(pal().bg, pal().text, 0.12) }, sc(16));
    fill(dc, inset(cr, 1), pal().bg, sc(16));
    winrust_common::style::backdrop(dc, inset(cr, 1), sc(100) as f32 / 100.0);
    SetBkMode(dc, TRANSPARENT as i32);
    let (face, gface) = (wide(ui_face()), wide(winrust_common::style::icon_face()));
    let font = |f: &[u16], px: i32, wt: i32| CreateFontW(-sc(px), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
    let (f_txt, f_small, f_glyph, f_title, f_big) = (font(&face, 13, 400), font(&face, 12, 400), font(&gface, 16, 400), font(&face, 15, 600), font(&face, 34, 600));
    let (f_semi, f_head, f_gs, f_label, f_tiny) = (font(&face, 13, 600), font(&face, 18, 700), font(&gface, 11, 400), font(&face, 12, 600), font(&face, 11, 400));
    let card = card();
    let of = SelectObject(dc, f_txt);
    let (w, h) = size(k);
    let over = OVER.get();
    let hot = |a: Act| over == Some(a);
    // hover highlight that fades; the key is the element's position (flyout keys start at 1_000_000)
    let g = |a: Act, rc: RECT, from: u32, to: u32, rad: i32| glow(dc, rc.top * 4096 + rc.left + 1_000_000, hot(a), rc, from, to, rad);
    let (vol, muted) = VOL.get();

    match k {
        Kind::Quick => {
            let rs = rects(k);
            let q = WIFI.get();
            let ssid = NETS.with_borrow(|n| n.iter().find(|n| n.connected).map(|n| n.ssid.clone()));
            let wsub = match (q >= 0, ssid) {
                (true, Some(s)) => s,
                (true, None) => t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線").into(),
                _ if NETS.with_borrow(|n| n.is_empty()) => t!("Выключен", "Off", ja: "オフ", pt: "Desligado", zh: "关", es: "Desactivado", de: "Aus", fr: "Désactivé", tr: "Kapalı", tw: "關閉").into(),
                _ => t!("Не подключено", "Not connected", ja: "未接続", pt: "Não conectado", zh: "未连接", es: "No conectado", de: "Nicht verbunden", fr: "Non connecté", tr: "Bağlı değil", tw: "未連線").into(),
            };
            let QuickState { access: acc, saver: eco, night_light: night } = QUICK_CACHE.get();
            let (bt, air) = (crate::quick::bluetooth(), crate::quick::airplane());
            let onoff = |b: Option<bool>| match b {
                Some(true) => t!("Вкл.", "On", ja: "オン", pt: "Ligado", zh: "开", es: "Activado", de: "Ein", fr: "Activé", tr: "Açık", tw: "開啟").to_string(),
                Some(false) => t!("Выкл.", "Off", ja: "オフ", pt: "Desligado", zh: "关", es: "Desactivado", de: "Aus", fr: "Désactivé", tr: "Kapalı", tw: "關閉").to_string(),
                None => t!("Нет", "None", ja: "なし", pt: "Nenhum", zh: "无", es: "Ninguno", de: "Keine", fr: "Aucun", tr: "Yok", tw: "無").to_string(),
            };
            let hot = crate::quick::hotspot();
            let states = [q >= 0, bt == Some(true), air == Some(true), acc, eco, false, hot == Some(true), night == Some(true), false];
            let tiles = [
                ("\u{E701}", "Wi‑Fi".to_string(), wsub),
                ("\u{E702}", t!("Bluetooth", "Bluetooth", ja: "Bluetooth", pt: "Bluetooth", zh: "蓝牙", tw: "藍牙").to_string(), onoff(bt)),
                ("\u{E709}", t!("Авиарежим", "Airplane mode", ja: "機内モード", pt: "Modo avião", zh: "飞行模式", es: "Modo avión", de: "Flugzeugmodus", fr: "Mode avion", tr: "Uçak modu", tw: "飛航模式").to_string(), onoff(air)),
                ("\u{E776}", t!("Спец. возможности", "Accessibility", ja: "アクセシビリティ", pt: "Acessibilidade", zh: "辅助功能", es: "Accesibilidad", de: "Barrierefreiheit", fr: "Accessibilité", tr: "Erişilebilirlik", tw: "協助工具").to_string(), onoff(Some(acc))),
                ("\u{E945}", t!("Экономия энергии", "Energy saver", ja: "省エネ", pt: "Economia de energia", zh: "节能模式", es: "Modo ahorro", de: "Energiesparmodus", fr: "Économiseur d’énergie", tr: "Enerji tasarrufu", tw: "省電模式").to_string(), onoff(Some(eco))),
                ("\u{E7F0}", t!("Субтитры", "Live captions", ja: "ライブ キャプション", pt: "Legendas ao vivo", zh: "实时字幕", es: "Subtítulos", de: "Live-Untertitel", fr: "Sous-titres en direct", tr: "Canlı altyazılar", tw: "即時字幕").to_string(), String::new()),
                ("\u{E704}", t!("Точка доступа", "Mobile hotspot", ja: "モバイル ホットスポット", pt: "Hotspot móvel", zh: "移动热点", es: "Zona Wi-Fi", de: "Mobiler Hotspot", fr: "Point d’accès mobile", tr: "Mobil erişim noktası", tw: "行動熱點").to_string(), onoff(hot)),
                ("\u{E708}", t!("Ночной свет", "Night light", ja: "夜間モード", pt: "Luz noturna", zh: "夜间模式", es: "Luz nocturna", de: "Nachtlicht", fr: "Éclairage nocturne", tr: "Gece ışığı", tw: "夜間光線", ko: "야간 모드").to_string(), onoff(night)),
                ("\u{E7F4}", t!("Проецировать", "Project", ja: "表示", pt: "Projetar", zh: "投影", es: "Proyectar", de: "Projizieren", fr: "Projeter", tr: "Yansıt", tw: "投影").to_string(), String::new()),
            ];
            let drawn = tiles_drawn();
            let lifted = TILE_GRAB.get().filter(|&g| dragging(g)).map(|g| g.0 as usize);
            // the dragged tile last, so it passes over the others
            let mut ids: Vec<usize> = (0..tiles.len()).filter(|&i| Some(i) != lifted).collect();
            ids.extend(lifted);
            for i in ids {
                let (glyph, label, sub) = &tiles[i];
                let (tl, tt) = drawn[i];
                let full = r(tl, tt, tl + TILE_W, tt + TILE_H);
                if lifted == Some(i) {
                    // lifted off the grid: a soft shadow under it
                    fill(dc, RECT { left: full.left - sc(2), top: full.top + sc(4), right: full.right + sc(2), bottom: full.bottom + sc(8) }, mix(pal().bg, 0, if style().light() { 0.12 } else { 0.5 }), sc(20));
                }
                let on = states[i];
                // the whole tile takes a hint of the accent when the switch is on, and its edge follows suit
                let base = if on { mix(card, pal().accent, 0.2) } else { card };
                panel(dc, full, base, if on { mix(base, pal().accent, 0.6) } else { edge(base) }, sc(20));
                g(Act::Tile(i as u8), inset(full, 2), base, mix(base, pal().text, 0.05), sc(18));
                // the round icon badge: lit in the accent when on
                let badge = r(tl + 10, tt + 10, tl + 44, tt + 44);
                fill(dc, badge, if on { pal().accent } else { mix(base, pal().text, 0.12) }, sc(34));
                let ink = if on { on_accent() } else { pal().text };
                if i == 0 {
                    // the same arcs as the bar: lit by the signal, a cross when not connected
                    wifi_glyph(dc, (badge.left + badge.right) / 2, (badge.top + badge.bottom) / 2 - sc(1), sc(16), if q >= 0 { arcs_lit(q) } else { 0 }, ink, mix(ink, if on { pal().accent } else { card }, 0.55), if q < 0 { 1 } else { 0 });
                } else {
                    SelectObject(dc, f_glyph);
                    text(dc, glyph, badge, ink, DT_CENTER);
                }
                if let Some(m) = more(i as u8) {
                    // the corner button is quiet until the pointer is on it
                    let mr = r(tl + 66, tt + 8, tl + 96, tt + 38);
                    if over == Some(m) {
                        g(m, mr, base, mix(base, pal().text, 0.12), sc(28));
                    }
                    SelectObject(dc, f_gs);
                    text(dc, "\u{E76C}", mr, if over == Some(m) { pal().text } else { mix(pal().text, base, 0.45) }, DT_CENTER);
                }
                SelectObject(dc, f_semi);
                text(dc, label.as_str(), r(tl + 12, tt + 47, tl + 100, tt + 63), pal().text, DT_LEFT);
                if !sub.is_empty() {
                    SelectObject(dc, f_tiny);
                    text(dc, sub, r(tl + 12, tt + 62, tl + 100, tt + 76), pal().dim, DT_LEFT);
                }
            }
            // sliders sit together on one card
            let n = sliders();
            panel(dc, r(16, SL_TOP - 4, w - 16, SL_TOP + 4 + 44 * n + OUTPUT_H), card, edge(card), sc(24));
            let mut y = SL_TOP;
            let b = BRIGHT.get();
            if b >= 0 {
                SelectObject(dc, f_glyph);
                text(dc, "\u{E706}", r(24, y, 60, y + 40), mix(pal().dim, pal().text, 0.5), DT_CENTER);
                track(dc, rs.iter().find(|(_, a)| *a == Act::BrightSlide).unwrap().0, b as f32 / 100.0);
                y += 44;
            }
            g(Act::Mute, r(24, y + 2, 60, y + 38), card, mix(card, pal().text, 0.08), sc(36));
            SelectObject(dc, f_glyph);
            text(dc, if muted || vol == 0 { "\u{E74F}" } else { "\u{E767}" }, r(24, y, 60, y + 40), if muted { BAD } else { mix(pal().dim, pal().text, 0.5) }, DT_CENTER);
            track(dc, rs.iter().find(|(_, a)| *a == Act::VolSlide).unwrap().0, if muted { 0.0 } else { vol.max(0) as f32 / 100.0 });
            let row = rs.iter().find(|(_, a)| *a == Act::Outputs).unwrap().0;
            g(Act::Outputs, row, card, mix(card, pal().text, 0.08), sc(12));
            SelectObject(dc, f_txt);
            OUTPUT_NAME.with_borrow(|name| {
                let label = if name.is_empty() { output_title() } else { name.as_str() };
                text(dc, label, RECT { left: row.left + sc(10), right: row.right - sc(36), ..row }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
            });
            SelectObject(dc, f_glyph);
            text(dc, "\u{E76C}", RECT { left: row.right - sc(36), ..row }, pal().dim, DT_CENTER);
            // the player: what plays now, previous / play-pause / next
            let mc = media_card(w);
            panel(dc, mc, card, edge(card), sc(24));
            let m = crate::quick::MEDIA.lock().unwrap().clone();
            let tr = RECT { left: mc.left + sc(16), top: mc.top + sc(9), right: mc.right - sc(16 + 40 * 3 + 4), bottom: mc.top + sc(29) };
            SelectObject(dc, f_semi);
            match &m {
                Some(m) => {
                    text(dc, if m.title.is_empty() { t!("Без названия", "Untitled", ja: "タイトルなし", pt: "Sem título", zh: "无标题", es: "Sin título", de: "Ohne Titel", fr: "Sans titre", tr: "Başlıksız", tw: "未命名") } else { m.title.as_str() }, tr, pal().text, DT_LEFT | DT_END_ELLIPSIS);
                    SelectObject(dc, f_small);
                    text(dc, &m.artist, RECT { top: tr.bottom, bottom: tr.bottom + sc(18), ..tr }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
                }
                None => text(dc, t!("Ничего не воспроизводится", "Nothing playing", ja: "再生中のメディアはありません", pt: "Nada em reprodução", zh: "没有正在播放的内容", es: "Nada en reproducción", de: "Keine Wiedergabe", fr: "Aucune lecture en cours", tr: "Bir şey çalmıyor", tw: "目前沒有播放任何內容"), RECT { bottom: mc.bottom - sc(9), ..tr }, pal().dim, DT_LEFT | DT_VCENTER | DT_SINGLELINE),
            }
            SelectObject(dc, f_glyph);
            let playing = m.as_ref().is_some_and(|m| m.playing);
            // with a track playing, the play / pause button is the one lit control of the card
            if let Some((rc, _)) = rs.iter().find(|(_, a)| *a == Act::Media(1)) {
                if playing {
                    let (cx, cy) = ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
                    let d = sc(15);
                    fill(dc, RECT { left: cx - d, top: cy - d, right: cx + d, bottom: cy + d }, pal().accent, 2 * d);
                }
            }
            for (rc, a) in rs.iter().filter(|(_, a)| matches!(a, Act::Media(_))) {
                let Act::Media(j) = *a else { continue };
                if m.is_some() && !(playing && j == 1) {
                    g(*a, *rc, card, mix(card, pal().text, 0.08), sc(36));
                }
                let glyph = match j { 0 => "\u{E892}", 2 => "\u{E893}", _ if playing => "\u{E769}", _ => "\u{E768}" };
                let ink = match (m.is_some(), playing && j == 1) {
                    (false, _) => pal().dim,
                    (true, true) => on_accent(),
                    (true, false) => pal().text,
                };
                text(dc, glyph, *rc, ink, DT_CENTER);
            }
            // footer: the battery in a pill, the settings gear in a circle
            let (pct, ac) = BAT.get();
            if pct >= 0 {
                let pill = r(16, h - 48, 102, h - 12);
                panel(dc, pill, card, edge(card), sc(36));
                SelectObject(dc, f_glyph);
                text(dc, if ac { "\u{E83E}" } else { "\u{E83F}" }, r(26, h - 48, 50, h - 12), if ac { GOOD } else if pct <= 15 { BAD } else { pal().text }, DT_CENTER);
                SelectObject(dc, f_semi);
                text(dc, &format!("{pct}%"), r(54, h - 48, 98, h - 12), pal().text, DT_LEFT);
            }
            let gear = r(w - 54, h - 50, w - 14, h - 10);
            let hg = over == Some(Act::Settings("ms-settings:"));
            panel(dc, gear, card, edge(card), sc(40));
            g(Act::Settings("ms-settings:"), inset(gear, 1), card, if hg { mix(card, pal().accent, 0.18) } else { mix(card, pal().text, 0.08) }, sc(38));
            SelectObject(dc, f_glyph);
            text(dc, "\u{E713}", gear, if hg { pal().accent } else { pal().text }, DT_CENTER);
        }
        Kind::Cal => {
            let (y, m) = CAL.get();
            SelectObject(dc, f_title);
            text(dc, &month_title(y, m), r(16, 10, w - 100, 42), pal().text, DT_LEFT);
            SelectObject(dc, f_glyph);
            text(dc, "\u{E70E}", r(w - 84, 10, w - 52, 42), pal().text, DT_CENTER);
            text(dc, "\u{E70D}", r(w - 48, 10, w - 16, 42), pal().text, DT_CENTER);
            SelectObject(dc, f_small);
            for (i, d) in weekday_initials().iter().enumerate() {
                text(dc, d, r(18 + 42 * i as i32, 54, 60 + 42 * i as i32, 78), pal().dim, DT_CENTER);
            }
            let (first, dim) = cal_grid(y, m);
            let n = crate::rem::now();
            let picked = pick_day();
            // the lunar line under each solar day: the festival / solar term wins, the 1st shows the lunar
            // month's name, else the lunar day's name (winrust_common::lunar)
            let lunar_line = |yy: i32, mm: i32, dd: i32| -> (String, bool) {
                let Some(l) = winrust_common::lunar::from_ymd(yy, mm, dd) else { return (String::new(), false) };
                if let Some(f) = winrust_common::lunar::lunar_festival(l.month, l.day, l.leap) { return (f.to_string(), true); }
                if let Some(f) = winrust_common::lunar::solar_festival(mm, dd) { return (f.to_string(), true); }
                if let Some(t) = winrust_common::lunar::solar_term(yy, mm, dd) { return (t.to_string(), true); }
                (if l.day == 1 { winrust_common::lunar::month_name(l.month, l.leap) } else { winrust_common::lunar::day_name(l.day) }, false)
            };
            SelectObject(dc, f_txt);
            for d in 1..=dim {
                let (col, row) = ((first + d - 1) % 7, (first + d - 1) / 7);
                // keep the split rects in logical px: r() scales, so feeding it cell's scaled numbers
                // again stretches the two lines off their cell while the today fill stays put
                let (cl, ct, cr, cb) = (18 + 42 * col, 84 + 40 * row, 60 + 42 * col, 120 + 40 * row);
                let cell = r(cl, ct, cr, cb);
                let up = r(cl, ct + 2, cr, ct + 21);
                let lo = r(cl, ct + 21, cr, cb - 2);
                let today = (n.0, n.1, n.2) == (y, m, d);
                if today {
                    fill(dc, cell, pal().accent, sc(18));
                } else if picked == (y, m, d) {
                    fill(dc, cell, mix(pal().bg, pal().text, 0.14), sc(18)); // the day the reminders below are for
                } else {
                    g(Act::CalDay(d), cell, pal().bg, mix(pal().bg, pal().text, 0.07), sc(18));
                }
                let (line, special) = lunar_line(y, m, d);
                text(dc, &d.to_string(), up, if today { pal().bg } else { pal().text }, DT_CENTER);
                SelectObject(dc, f_small);
                text(dc, &line, lo, if today { pal().bg } else if special { pal().accent } else { pal().dim }, DT_CENTER);
                SelectObject(dc, f_txt);
                if !crate::rem::on_day((y, m, d)).is_empty() {
                    let (dx, dy) = (cell.right - sc(9), cell.top + sc(5)); // corner dot: avoids overlapping lunar label
                    fill(dc, RECT { left: dx, top: dy, right: dx + sc(4), bottom: dy + sc(4) }, if today { pal().bg } else { pal().accent }, sc(4));
                }
            }
            // reminders for the picked day
            fill(dc, r(16, CAL_H - 2, w - 16, CAL_H - 1), pal().line, 0);
            SelectObject(dc, f_semi);
            let rems = crate::rem::on_day(picked);
            text(dc, &format!("{} · {} {}", t!("Напоминания", "Reminders", ja: "リマインダー", pt: "Lembretes", zh: "提醒"), picked.2, month_title(picked.0, picked.1)), r(20, CAL_H + 6, w - 20, CAL_H + 34), pal().text, DT_LEFT);
            let (inp, add) = (rem_input(w), rem_add(w));
            fill(dc, inp, rem_pill_bg(), sc(10));
            let ed = REM_EDIT.get();
            if !ed.is_null() && GetFocus() == ed {
                let pen = CreatePen(PS_SOLID, sc(1).max(1), pal().accent);
                let op = SelectObject(dc, pen as _);
                let ob = SelectObject(dc, GetStockObject(NULL_BRUSH as _));
                RoundRect(dc, inp.left, inp.top, inp.right, inp.bottom, sc(10), sc(10));
                SelectObject(dc, ob);
                SelectObject(dc, op);
                DeleteObject(pen as _);
            }
            SelectObject(dc, f_small);
            if ed.is_null() {
                let typed = REM_TEXT.with_borrow(|t| t.clone());
                let inner = RECT { left: inp.left + sc(10), right: inp.right - sc(8), ..inp };
                if typed.is_empty() {
                    text(dc, rem_placeholder(), inner, pal().dim, DT_LEFT);
                } else {
                    text(dc, &format!("{typed}|"), inner, pal().text, DT_LEFT);
                }
            }
            fill(dc, add, pal().accent, sc(10)); // g() only paints while hovered, so the button itself is drawn first
            g(Act::RemAdd, add, pal().accent, mix(pal().accent, pal().text, 0.25), sc(10));
            text(dc, t!("Добавить", "Add", ja: "追加", pt: "Add", zh: "添加"), add, pal().bg, DT_CENTER);
            if REM_PAST.get() {
                text(dc, t!("Это время уже прошло: выберите другое", "That time has already passed: pick a later one", ja: "その時刻は過ぎています: 後の時刻を指定してください", pt: "Esse horário já passou: escolha um mais tarde", zh: "该时间已过：请选择之后的时间"), r(20, CAL_H + 74, w - 20, CAL_H + 100), WARN, DT_LEFT);
            }
            for (i, rm) in rems.iter().take(REM_ROWS).enumerate() {
                let top = CAL_H + 74 + 30 * i as i32;
                fill(dc, rem_del(w, i as i32), mix(card, pal().text, 0.08), sc(13)); // the delete button, visible without hover
                text(dc, &format!("{:02}:{:02}", rm.at.3, rm.at.4), r(20, top, 64, top + 26), pal().accent, DT_LEFT);
                text(dc, &rm.text, r(66, top, w - 48, top + 26), pal().text, DT_LEFT);
                let x = rem_del(w, i as i32);
                g(Act::RemDel(i), x, pal().bg, mix(pal().bg, pal().text, 0.12), sc(13));
                SelectObject(dc, f_gs);
                text(dc, "\u{E711}", x, pal().dim, DT_CENTER);
                SelectObject(dc, f_small);
            }
            if rems.len() > REM_ROWS {
                text(dc, &format!("+{}", rems.len() - REM_ROWS), r(20, CAL_H + 74 + 30 * REM_ROWS as i32 - 4, w - 20, CAL_H + REM_H), pal().dim, DT_RIGHT);
            }
            // notifications, grouped by app: a header per app (chevron folds it), its newest rows under it
            fill(dc, r(16, NOTE_Y - 2, w - 16, NOTE_Y - 1), pal().line, 0);
            SelectObject(dc, f_semi);
            text(dc, t!("Уведомления", "Notifications", ja: "通知", pt: "Notificações", zh: "通知", es: "Notificaciones", de: "Benachrichtigungen", tr: "Bildirimler", tw: "通知", ko: "알림"), r(20, NOTE_Y + 6, w - 120, NOTE_Y + 34), pal().text, DT_LEFT);
            let list = crate::notif::LIST.lock().unwrap().clone();
            match list.as_deref() {
                Some([_, ..]) => {
                    let clear = r(w - 110, NOTE_Y + 6, w - 16, NOTE_Y + 34);
                    g(Act::NoteClear, clear, pal().bg, pal().hover, sc(8));
                    SelectObject(dc, f_small);
                    text(dc, t!("Очистить", "Clear all", ja: "すべて消去", pt: "Limpar tudo", zh: "全部清除", es: "Borrar todo", de: "Alle löschen", fr: "Tout effacer", tr: "Hepsini temizle", tw: "全部清除"), clear, pal().dim, DT_CENTER);
                    for (i, slot) in crate::notif::slots_now().iter().enumerate() {
                        let top = note_top(i as i32);
                        match slot {
                            crate::notif::Slot::Header { key, app, count, latest, expanded } => {
                                g(Act::NoteGroup(*key), r(14, top, w - 56, top + 50), card, mix(card, pal().text, 0.06), sc(10));
                                SelectObject(dc, f_label);
                                text(dc, app, r(24, top + 6, w - 150, top + 24), pal().text, DT_LEFT);
                                SelectObject(dc, f_small);
                                if *count > 1 {
                                    text(dc, &format!("×{count}"), r(w - 150, top + 6, w - 104, top + 24), pal().dim, DT_RIGHT);
                                }
                                if !expanded {
                                    text(dc, latest, r(24, top + 26, w - 60, top + 44), pal().dim, DT_LEFT);
                                }
                                SelectObject(dc, f_gs);
                                text(dc, if *expanded { "\u{E70E}" } else { "\u{E70D}" }, r(w - 104, top + 8, w - 80, top + 36), pal().dim, DT_CENTER);
                                let x = note_x(w, i as i32);
                                g(Act::NoteClearApp(*key), x, card, mix(card, pal().text, 0.12), sc(14));
                                text(dc, "\u{E711}", x, pal().dim, DT_CENTER);
                            }
                            crate::notif::Slot::Note(n) => {
                                g(Act::NoteOpen(n.id), r(14, top, w - 14, top + 50), card, mix(card, pal().text, 0.06), sc(10));
                                SelectObject(dc, f_small);
                                text(dc, &n.text, r(34, top + 15, w - 84, top + 37), pal().text, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                                let tm = note_time(n.ts);
                                if !tm.is_empty() {
                                    text(dc, &tm, r(w - 84, top + 15, w - 56, top + 37), pal().dim, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                                }
                                let x = note_x(w, i as i32);
                                g(Act::Note(n.id), x, card, mix(card, pal().text, 0.12), sc(14));
                                SelectObject(dc, f_gs);
                                text(dc, "\u{E711}", x, pal().dim, DT_CENTER);
                            }
                            crate::notif::Slot::More(h) => {
                                SelectObject(dc, f_small);
                                text(dc, &tf!("И ещё {} …", "{} more …", ja: "他 {} 件 …", pt: "{} mais …", zh: "还有 {} 条…", es: "{} más …", de: "{} weitere …", fr: "{} de plus …", tr: "{} daha …", tw: "還有 {} 條…", h), r(16, top, w - 16, top + 50), pal().dim, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                            }
                        }
                    }
                }
                other => {
                    SelectObject(dc, f_small);
                    let msg = if other.is_some() { t!("Новых уведомлений нет", "No new notifications", ja: "新しい通知はありません", pt: "Nenhuma notificação nova", zh: "没有新通知", es: "No hay notificaciones nuevas", de: "Keine neuen Benachrichtigungen", fr: "Aucune nouvelle notification", tr: "Yeni bildirim yok", tw: "沒有新通知") } else { t!("Windows не отдаёт уведомления", "Windows does not share notifications", ja: "Windows が通知を共有していません", pt: "O Windows não compartilha as notificações", zh: "Windows 未提供通知", es: "Windows no comparte las notificaciones", de: "Windows gibt keine Benachrichtigungen weiter", fr: "Windows ne partage pas les notifications", tr: "Windows bildirimleri paylaşmıyor", tw: "Windows 未提供通知") };
                    text(dc, msg, r(16, NOTE_Y + 72, w - 16, NOTE_Y + 100), pal().dim, DT_CENTER);
                }
            }
        }
        Kind::Wifi => {
            let on = NETS.with_borrow(|n| !n.is_empty()) || WIFI.get() >= 0;
            let state = net();
            // header: the title, and a status line only when it says something the list does not
            let note = NOTE.with_borrow(|n| n.clone());
            let sub = if !note.is_empty() {
                Some((note, pal().dim))
            } else if !NET_READY.get() {
                None
            } else if NO_ACCESS.get() {
                Some((t!("Список сетей: включите геолокацию в Windows", "Turn on Windows location to see networks", ja: "一覧には Windows の位置情報が必要です", pt: "Ative a localização para ver as redes", zh: "请开启 Windows 定位以查看网络", es: "Activa la ubicación de Windows para ver las redes", de: "Standort in Windows aktivieren, um Netzwerke zu sehen", fr: "Activez la localisation Windows pour voir les réseaux", tr: "Ağları görmek için Windows konum hizmetini aç", tw: "請開啟 Windows 定位以檢視網路").into(), pal().dim))
            } else {
                match state {
                    Link::Wifi(_) => None,
                    Link::NoInternet(_) => Some((t!("Подключено, но интернета нет", "Connected, no internet", ja: "接続済み、インターネットなし", pt: "Conectado, sem internet", zh: "已连接，无 Internet", es: "Conectado, sin internet", de: "Verbunden, kein Internet", fr: "Connecté, sans accès à Internet", tr: "Bağlı, internet yok", tw: "已連線，沒有網際網路").to_string(), WARN)),
                    Link::Cable => Some((t!("Интернет по кабелю", "Online over a cable", ja: "有線でオンライン", pt: "Online por cabo", zh: "有线联网", es: "En línea por cable", de: "Online über Kabel", fr: "Connecté par câble", tr: "Kablolu bağlantı çevrimiçi", tw: "有線網路連線").into(), pal().dim)),
                    Link::Offline if on => Some((t!("Не подключено", "Not connected", ja: "未接続", pt: "Não conectado", zh: "未连接", es: "No conectado", de: "Nicht verbunden", fr: "Non connecté", tr: "Bağlı değil", tw: "未連線").into(), pal().dim)),
                    Link::Offline => Some((t!("Выключен", "Turned off", ja: "オフ", pt: "Desligado", zh: "已关闭", es: "Apagado", de: "Ausgeschaltet", fr: "Désactivé", tr: "Kapatıldı", tw: "已關閉").into(), pal().dim)),
                }
            };
            SelectObject(dc, f_title);
            match &sub {
                Some((s, c)) => {
                    text(dc, "Wi‑Fi", r(18, 13, w - 100, 33), pal().text, DT_LEFT);
                    SelectObject(dc, f_small);
                    text(dc, s, r(18, 33, w - 100, 51), *c, DT_LEFT);
                }
                None => text(dc, "Wi‑Fi", r(18, 18, w - 100, 42), pal().text, DT_LEFT),
            }
            // refresh: the arrow turns while Windows looks for networks
            if on {
                let b = r(w - 96, 14, w - 64, 46);
                g(Act::WifiScan, b, card, mix(card, pal().text, 0.1), sc(32));
                let since = now_ms().saturating_sub(SCAN_SPIN.get());
                if since < SCAN_MS {
                    spinner(dc, b, pal().accent, (since % 900) as f32 * 0.4);
                    BUSY.set(true);
                } else {
                    SelectObject(dc, f_glyph);
                    text(dc, "\u{E72C}", b, pal().text, DT_CENTER);
                }
            }
            // switch: the track fades to the accent, a white knob glides across
            let sw = r(w - 58, 18, w - 16, 42);
            let ts = ease(hv(1_500_000, on));
            let swh = sw.bottom - sw.top;
            fill(dc, sw, mix(mix(card, pal().text, 0.18), pal().accent, ts), swh);
            let kr = swh / 2 - sc(2);
            let kx = sw.left + swh / 2 + ((sw.right - sw.left - swh) as f32 * ts) as i32;
            let ky = (sw.top + sw.bottom) / 2;
            fill(dc, RECT { left: kx - kr, top: ky - kr, right: kx + kr, bottom: ky + kr }, rgb(255, 255, 255), 2 * kr);
            let rs = rects(k);
            let pass = PASS.with_borrow(|p| p.clone());
            if let Some((i, p)) = pass {
                let name = NETS.with_borrow(|n| n.get(i).map(|n| n.ssid.clone()).unwrap_or_default());
                SelectObject(dc, f_txt);
                text(dc, &tf!("Пароль для «{name}»", "Password for “{name}”", ja: "「{name}」のパスワード", pt: "Senha de “{name}”", zh: "“{name}”的密码", es: "Contraseña para «{name}»", de: "Kennwort für „{name}“", fr: "Mot de passe de « {name} »", tr: "\"{name}\" parolası", tw: "「{name}」的密碼"), r(18, 62, w - 18, 84), pal().text, DT_LEFT);
                fill(dc, r(16, 90, w - 16, 128), pal().accent, sc(10));
                fill(dc, r(18, 92, w - 18, 126), card, sc(8));
                let dots = "•".repeat(p.chars().count());
                text(dc, &dots, r(30, 90, w - 30, 128), pal().text, DT_LEFT);
                // a blinking caret after the dots
                if (now_ms() / 530).is_multiple_of(2) {
                    let cw = winrust_common::dwrite::measure_text(dc, &dots, 0, DT_SINGLELINE | DT_NOPREFIX).0;
                    let cx = sc(30) + cw + sc(2);
                    fill(dc, RECT { left: cx, top: sc(100), right: cx + sc(2), bottom: sc(118) }, pal().accent, 0);
                }
                BUSY.set(true);
                SelectObject(dc, f_small);
                text(dc, t!("Enter — подключиться · Esc — отмена", "Enter — connect · Esc — cancel", ja: "Enter — 接続 · Esc — キャンセル", pt: "Enter — conectar · Esc — cancelar", zh: "Enter — 连接 · Esc — 取消", es: "Enter — conectar · Esc — cancelar", de: "Enter — verbinden · Esc — abbrechen", fr: "Entrée — connecter · Échap — annuler", tr: "Enter - bağlan · Esc - iptal", tw: "Enter — 連線 · Esc — 取消"), r(18, 136, w - 18, 156), pal().dim, DT_LEFT);
            } else {
                let (rows, label, _) = wifi_rows();
                let conn = CONN.with_borrow(|c| c.as_ref().map(|c| (c.q, c.phy, c.rx, c.tx)));
                let joining = CONNECTING.with_borrow(|c| c.as_ref().map(|c| c.0.clone()));
                let age = now_ms().saturating_sub(T0.get()) as f32;
                let now = now_ms();
                NETS.with_borrow(|nets| {
                    if nets.is_empty() {
                        SelectObject(dc, f_txt);
                        let label = if !NET_READY.get() {
                            t!("Поиск сетей…", "Looking for networks…", ja: "ネットワークを検索中…", pt: "Procurando redes…", zh: "正在查找网络…")
                        } else if on {
                            t!("Рядом нет сетей", "No networks nearby", ja: "近くにネットワークがありません", pt: "Nenhuma rede por perto", zh: "附近没有网络", es: "No hay redes cerca", de: "Keine Netzwerke in der Nähe", fr: "Aucun réseau à proximité", tr: "Yakında ağ yok", tw: "附近沒有網路")
                        } else {
                            t!("Включите Wi‑Fi, чтобы увидеть сети", "Turn Wi‑Fi on to see networks", ja: "ネットワークを表示するには Wi‑Fi をオンにしてください", pt: "Ative o Wi‑Fi para ver as redes", zh: "开启 Wi‑Fi 以查看网络", es: "Activa el Wi‑Fi para ver las redes", de: "Wi‑Fi einschalten, um Netzwerke zu sehen", fr: "Activez le Wi‑Fi pour voir les réseaux", tr: "Ağları görmek için Wi-Fi'yi aç", tw: "開啟 Wi‑Fi 以檢視網路")
                        };
                        text(dc, label, r(18, 70, w - 18, 110), pal().dim, DT_LEFT);
                    }
                    if let Some(ly) = label {
                        SelectObject(dc, f_small);
                        text(dc, t!("Другие сети", "Other networks", ja: "その他のネットワーク", pt: "Outras redes", zh: "其他网络", es: "Otras redes", de: "Weitere Netzwerke", fr: "Autres réseaux", tr: "Diğer ağlar", tw: "其他網路"), r(20, ly + 2, w - 16, ly + 22), pal().dim, DT_LEFT);
                    }
                    // the connected network on its own card, the others together on one, split by hairlines
                    let others: Vec<usize> = (0..nets.len()).filter(|&i| !nets[i].connected).collect();
                    if let (Some(&a), Some(&b)) = (others.first(), others.last()) {
                        surface(dc, r(12, rows[a].0, w - 12, rows[b].1), card, sc(14));
                    }
                    for (i, n) in nets.iter().enumerate() {
                        let rc = rs[i].0;
                        // rows fade in one after another when the panel opens
                        let t = ease(((age - 40.0 * i as f32) / 220.0).clamp(0.0, 1.0));
                        if t < 1.0 {
                            BUSY.set(true);
                        }
                        let ink = |c: u32| mix(card, c, t);
                        let busy = joining.as_deref() == Some(n.ssid.as_str());
                        if n.connected {
                            surface(dc, rc, card, sc(14));
                        } else if others.last() != Some(&i) {
                            fill(dc, RECT { left: rc.left + sc(48), top: rc.bottom - 1, right: rc.right - sc(14), bottom: rc.bottom }, mix(card, pal().text, 0.08), 0);
                        }
                        let open = hot(Act::Net(i)) || (n.connected && hot(Act::NetOff(i)));
                        g(Act::Net(i), RECT { left: rc.left + sc(4), top: rc.top + sc(4), right: rc.right - sc(4), bottom: rc.bottom - sc(4) }, card, mix(card, pal().text, 0.045), sc(10));
                        // signal arcs; while joining they sweep up one after another
                        let lit = if busy { BUSY.set(true); (now / 230 % 4) as i32 } else { arcs_lit(n.q) };
                        let online = !matches!(state, Link::NoInternet(_));
                        let cy = (rc.top + rc.bottom) / 2;
                        let arc = if n.connected || busy { pal().accent } else { pal().text };
                        wifi_glyph(dc, rc.left + sc(26), cy - sc(1), sc(16), lit, ink(arc), ink(mix(pal().dim, card, 0.55)), if n.connected && !online { 2 } else { 0 });
                        let saved = n.profile.is_some();
                        let (sub, sub_c) = if busy {
                            (format!("{}{}", t!("Подключение", "Connecting", ja: "接続中", pt: "Conectando", zh: "正在连接", es: "Conectando", de: "Verbindung wird hergestellt", fr: "Connexion en cours", tr: "Bağlanıyor", tw: "正在連線"), &"...."[..(now / 400 % 4) as usize]), pal().accent)
                        } else if n.connected {
                            let q = conn.map(|c| c.0).unwrap_or(n.q);
                            match conn {
                                _ if !online => (t!("Подключено, без интернета", "Connected, no internet", ja: "接続済み、インターネットなし", pt: "Conectado, sem internet", zh: "已连接，无 Internet", es: "Conectado, sin internet", de: "Verbunden, kein Internet", fr: "Connecté, sans accès à Internet", tr: "Bağlı, internet yok", tw: "已連線，沒有網際網路").into(), WARN),
                                // under the pointer the line shows the link details instead
                                Some((_, _, rx, tx)) if open => (format!("↓{rx} ↑{tx} {} · {}", t!("Мбит/с", "Mbps", ja: "Mbps", pt: "Mbps", zh: "Mbps", de: "Mbit/s", fr: "Mbit/s"), auth_name(n.auth)), pal().dim),
                                Some((_, phy, ..)) => (format!("{} · {phy} · {q}%", t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線")), pal().dim),
                                None => (format!("{} · {q}%", t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線")), pal().dim),
                            }
                        } else if !n.secure {
                            (t!("Открытая сеть", "Open network", ja: "オープン ネットワーク", pt: "Rede aberta", zh: "开放网络", es: "Red abierta", de: "Offenes Netzwerk", fr: "Réseau ouvert", tr: "Açık ağ", tw: "開放式網路").into(), WARN)
                        } else if saved {
                            (t!("Сохранена", "Saved", ja: "保存済み", pt: "Salva", zh: "已保存", es: "Guardada", de: "Gespeichert", fr: "Enregistré", tr: "Kaydedildi", tw: "已儲存").into(), pal().dim)
                        } else {
                            (String::new(), pal().dim)
                        };
                        let right = rc.right - sc(118);
                        SelectObject(dc, if n.connected { f_semi } else { f_txt });
                        if sub.is_empty() {
                            text(dc, &n.ssid, RECT { left: rc.left + sc(48), right, ..rc }, ink(pal().text), DT_LEFT);
                        } else {
                            text(dc, &n.ssid, RECT { left: rc.left + sc(48), top: cy - sc(19), right, bottom: cy + sc(1) }, ink(pal().text), DT_LEFT);
                            SelectObject(dc, f_small);
                            text(dc, &sub, RECT { left: rc.left + sc(48), top: cy, right, bottom: cy + sc(18) }, ink(sub_c), DT_LEFT);
                        }
                        if busy {
                            // an indeterminate bar sliding along the row's bottom edge
                            let (l, rr) = (rc.left + sc(48), rc.right - sc(16));
                            let span = rr - l;
                            let p = (now % 1300) as f32 / 1300.0;
                            let a = l + ((span as f32) * (ease(p) * 1.3 - 0.3)) as i32;
                            let b = a + span * 3 / 10;
                            fill(dc, RECT { left: l, top: rc.bottom - sc(5), right: rr, bottom: rc.bottom - sc(3) }, mix(card, pal().accent, 0.18), sc(2));
                            fill(dc, RECT { left: a.max(l), top: rc.bottom - sc(5), right: b.min(rr), bottom: rc.bottom - sc(3) }, pal().accent, sc(2));
                        }
                        if n.connected {
                            if open {
                                if let Some(&(ob, Act::NetOff(k))) = rs.iter().find(|(_, a)| matches!(a, Act::NetOff(_))) {
                                    g(Act::NetOff(k), ob, card, mix(card, BAD, 0.14), ob.bottom - ob.top);
                                    SelectObject(dc, f_semi);
                                    text(dc, t!("Отключиться", "Disconnect", ja: "切断", pt: "Desconectar", zh: "断开连接", es: "Desconectar", de: "Trennen", fr: "Déconnecter", tr: "Bağlantıyı kes", tw: "中斷連線"), ob, if hot(Act::NetOff(k)) { BAD } else { pal().dim }, DT_CENTER);
                                }
                            } else {
                                SelectObject(dc, f_glyph);
                                text(dc, "\u{E73E}", RECT { left: rc.right - sc(44), right: rc.right - sc(14), ..rc }, ink(pal().accent), DT_CENTER); // check mark
                            }
                        } else if open && !busy {
                            SelectObject(dc, f_semi);
                            let action = if saved || !n.secure { t!("Подключить", "Connect", ja: "接続", pt: "Conectar", zh: "连接", es: "Conectar", de: "Verbinden", fr: "Connecter", tr: "Bağlan", tw: "連線") } else { t!("Ввести пароль", "Enter password", ja: "パスワードを入力", pt: "Digite a senha", zh: "输入密码", es: "Escribe la contraseña", de: "Kennwort eingeben", fr: "Saisissez le mot de passe", tr: "Parolayı gir", tw: "輸入密碼") };
                            text(dc, action, RECT { left: rc.right - sc(130), right: rc.right - sc(16), ..rc }, pal().accent, DT_RIGHT);
                        } else if n.secure && !busy {
                            SelectObject(dc, f_gs);
                            text(dc, "\u{E72E}", RECT { left: rc.right - sc(42), right: rc.right - sc(14), ..rc }, ink(mix(pal().dim, card, 0.35)), DT_CENTER); // lock
                        }
                    }
                });
            }
            if let Some(&(lr, la)) = rs.iter().find(|(_, a)| matches!(a, Act::Settings(_))) {
                g(la, lr, pal().bg, mix(pal().bg, pal().text, 0.05), sc(10));
                SelectObject(dc, f_txt);
                text(dc, t!("Параметры сети", "Network settings", ja: "ネットワーク設定", pt: "Configurações de rede", zh: "网络设置", es: "Configuración de red", de: "Netzwerkeinstellungen", fr: "Paramètres réseau", tr: "Ağ ayarları", tw: "網路設定"), RECT { left: lr.left + sc(8), ..lr }, pal().accent, DT_LEFT);
                SelectObject(dc, f_gs);
                text(dc, "\u{E76C}", RECT { left: lr.right - sc(34), ..lr }, pal().dim, DT_CENTER); // chevron right
            }
            if let Some(&(vr, va)) = rs.iter().find(|(_, a)| matches!(a, Act::Settings("ms-settings:network-vpn"))) {
                g(va, vr, pal().bg, mix(pal().bg, pal().text, 0.05), sc(10));
                SelectObject(dc, f_txt);
                text(dc, "VPN", vr, pal().accent, DT_CENTER);
            }
            // the right-click menu unfolds downward from where it was opened
            if let Some((ssid, mx, my, t0)) = CTX.with_borrow(|c| c.clone()) {
                let items = ctx_items(&ssid);
                let t = ease((now_ms().saturating_sub(t0) as f32 / 150.0).min(1.0));
                if t < 1.0 {
                    BUSY.set(true);
                }
                let full = sc(12 + CTX_ROW * items.len() as i32);
                let mr = RECT { left: mx, top: my, right: mx + sc(CTX_W), bottom: my + (full as f32 * (0.4 + 0.6 * t)) as i32 };
                fill(dc, RECT { left: mr.left - 1, top: mr.top + sc(2), right: mr.right + 1, bottom: mr.bottom + sc(4) }, mix(pal().bg, 0, if style().light() { 0.12 } else { 0.5 }), sc(14));
                surface(dc, mr, card, sc(12));
                for ((ir, a), (label, what)) in ctx_rects().iter().zip(&items) {
                    if ir.bottom > mr.bottom - sc(4) {
                        break; // still unfolding
                    }
                    g(*a, *ir, card, if *what == 2 { mix(card, BAD, 0.12) } else { mix(card, pal().text, 0.06) }, sc(8));
                    SelectObject(dc, f_txt);
                    text(dc, label, RECT { left: ir.left + sc(12), ..*ir }, if *what == 2 { BAD } else { pal().text }, DT_LEFT);
                }
            }
        }
        Kind::Bt => paint_bt(dc, k, w, f_txt, f_small, f_glyph, f_title, f_semi, f_gs),
        Kind::Menu => {
            // header: the app's icon on an accent-tinted tile, its name, and what is open
            MHEAD.with_borrow(|hd| {
                if let Some((ic, glyph, title, sub)) = hd {
                    let tile = r(14, 12, 48, 46);
                    fill(dc, tile, mix(pal().bg, pal().accent, 0.16), sc(10));
                    if !ic.is_null() {
                        DrawIconEx(dc, tile.left + sc(5), tile.top + sc(5), *ic, sc(24), sc(24), 0, null_mut(), DI_NORMAL);
                    } else {
                        SelectObject(dc, f_glyph); // no app icon (Style, Language): the menu's own symbol
                        text(dc, glyph, tile, pal().accent, DT_CENTER);
                    }
                    SelectObject(dc, f_title);
                    text(dc, title, r(60, 10, w - 14, 32), pal().text, DT_LEFT);
                    SelectObject(dc, f_small);
                    text(dc, sub, r(60, 30, w - 14, 48), pal().dim, DT_LEFT);
                    fill(dc, r(12, MHEAD_H + 4, w - 12, MHEAD_H + 5), pal().line, 0);
                }
            });
            let rs = rects(k);
            MITEMS.with_borrow(|items| {
                for (rc, a) in rs.iter() {
                    let Act::Menu(i) = *a else { continue };
                    let it = &items[i as usize];
                    if it.sep {
                        fill(dc, RECT { left: rc.left + sc(6), top: rc.top - sc(5), right: rc.right - sc(6), bottom: rc.top - sc(5) + 1 }, pal().line, 0);
                    }
                    let col = if it.danger { BAD } else { pal().text };
                    // the row stays lit while the pointer is on its ×
                    let lit = hot(*a) || hot(Act::MenuClose(i));
                    glow(dc, rc.top * 4096 + rc.left + 1_000_000, lit, *rc, pal().bg, if it.danger { mix(pal().bg, BAD, 0.22) } else { pal().hover }, sc(8));
                    // plain text rows: a window's own icon is the only picture; the current choice gets an accent dot
                    let mut lx = rc.left + sc(14);
                    if !it.icon.is_null() {
                        DrawIconEx(dc, lx, (rc.top + rc.bottom) / 2 - sc(8), it.icon, sc(16), sc(16), 0, null_mut(), DI_NORMAL);
                        lx += sc(26);
                    }
                    let mut rx = rc.right - sc(14);
                    if let Some(&(xr, xa)) = rs.iter().find(|(_, b)| *b == Act::MenuClose(i)) {
                        if lit {
                            g(xa, xr, pal().hover, mix(pal().hover, BAD, 0.3), sc(6));
                            SelectObject(dc, f_gs);
                            text(dc, "\u{E711}", xr, if hot(xa) { BAD } else { pal().dim }, DT_CENTER);
                        }
                        rx = xr.left - sc(6);
                    }
                    if it.on {
                        let (cy, d) = ((rc.top + rc.bottom) / 2, sc(4));
                        fill(dc, RECT { left: rx - 2 * d, top: cy - d, right: rx, bottom: cy + d }, pal().accent, 2 * d);
                        rx -= sc(18);
                    }
                    SelectObject(dc, f_small);
                    if !it.hint.is_empty() {
                        text(dc, &it.hint, RECT { left: lx, right: rx, ..*rc }, mix(pal().dim, pal().bg, 0.25), DT_RIGHT);
                    }
                    SelectObject(dc, f_txt);
                    text(dc, &it.label, RECT { left: lx, right: rx - match it.hint.chars().count() { 0 => 0, 1..=2 => sc(20), _ => sc(96) }, ..*rc }, if it.on { pal().accent } else { col }, DT_LEFT);
                }
            });
        }
        Kind::Start => {
            surface(dc, r(20, 20, w - 20, 56), card, sc(36));
            SelectObject(dc, f_glyph);
            text(dc, "\u{E721}", r(28, 20, 56, 56), pal().dim, DT_CENTER);
            SelectObject(dc, f_txt);
            let q = QUERY.with_borrow(|q| q.clone());
            if q.is_empty() {
                text(dc, t!("Введите для поиска", "Type to search apps", ja: "アプリを検索", pt: "Digite para pesquisar apps", zh: "输入以搜索应用", es: "Escribe para buscar aplicaciones", de: "Zum Suchen nach Apps tippen", fr: "Saisissez du texte pour rechercher des applications", tr: "Uygulama aramak için yaz", tw: "輸入以搜尋應用程式"), r(64, 20, w - 64, 56), pal().dim, DT_LEFT);
            } else {
                text(dc, &q, r(64, 20, w - 64, 56), if SELALL.get() { pal().accent } else { pal().text }, DT_LEFT);
            }
            // a still caret: shows where the typing goes (#235)
            let qw = if q.is_empty() { 0 } else { winrust_common::dwrite::measure_text(dc, &q, 0, DT_SINGLELINE | DT_NOPREFIX).0 };
            let cx = (sc(64) + qw).min(sc(w - 64)) + sc(1);
            fill(dc, RECT { left: cx, top: sc(28), right: cx + sc(1).max(1), bottom: sc(48) }, pal().accent, 0);
            if let Some((kr, ka)) = rects(k).into_iter().find(|(_, a)| *a == Act::Keyboard) {
                g(ka, kr, card, mix(card, pal().text, 0.1), sc(14));
                SelectObject(dc, f_glyph);
                text(dc, "\u{E765}", kr, if hot(ka) { pal().text } else { pal().dim }, DT_CENTER); // keyboard
                SelectObject(dc, f_txt);
            }
            if let Some((sr, sa)) = rects(k).into_iter().find(|(_, a)| *a == Act::Store) {
                let tint = mix(card, pal().accent, 0.16);
                g(sa, sr, tint, mix(tint, pal().accent, 0.12), sc(12));
                fill(dc, RECT { left: sr.left, top: sr.top + sc(12), right: sr.left + sc(3), bottom: sr.bottom - sc(12) }, pal().accent, sc(3));
                SelectObject(dc, f_glyph);
                text(dc, "\u{E719}", RECT { left: sr.left + sc(14), right: sr.left + sc(46), ..sr }, pal().accent, DT_CENTER); // shopping bag
                SelectObject(dc, f_txt);
                text(dc, t!("Магазин модов", "Mod store", ja: "MOD ストア", pt: "Loja de mods", zh: "模组商店", es: "Tienda de mods", de: "Mod-Store", fr: "Boutique de mods", tr: "Mod mağazası", tw: "模組商店"), RECT { left: sr.left + sc(56), top: sr.top + sc(6), right: sr.right - sc(40), bottom: sr.top + sc(28) }, pal().text, DT_LEFT);
                SelectObject(dc, f_small);
                text(dc, t!("Фишки от сообщества, проверенные модератором", "Features from the community, checked by a moderator", ja: "コミュニティ製の機能、モデレーター確認済み", pt: "Recursos da comunidade, verificados por um moderador", zh: "社区制作的功能，经审核员审核", es: "Funciones de la comunidad, revisadas por un moderador", de: "Funktionen aus der Community, von einem Moderator geprüft", fr: "Fonctionnalités proposées par la communauté et vérifiées par un modérateur", tr: "Topluluk özellikleri, moderatör kontrolünden geçmiş", tw: "社群製作的功能，經審核員審查"), RECT { left: sr.left + sc(56), top: sr.top + sc(27), right: sr.right - sc(40), bottom: sr.bottom - sc(6) }, pal().dim, DT_LEFT);
                SelectObject(dc, f_txt);
                text(dc, "›", RECT { left: sr.right - sc(36), right: sr.right - sc(12), ..sr }, pal().dim, DT_CENTER);
            }
            let f = filtered();
            if f.is_empty() {
                if q.is_empty() {
                    text(dc, t!("Здесь пока пусто", "Nothing here yet", ja: "まだ何もありません", pt: "Nada aqui ainda", zh: "这里还什么都没有", es: "Todavía no hay nada aquí", de: "Hier ist noch nichts", fr: "Rien pour le moment", tr: "Şimdilik burada bir şey yok", tw: "這裡還沒有任何項目"), r(24, list_y(), w - 24, list_y() + 30), pal().text, DT_LEFT);
                    text(dc, t!("Перетащите приложение или файл на кнопку «Пуск», чтобы добавить", "Drag an app or file onto the Start button to add it", ja: "スタート ボタンにアプリやファイルをドラッグして追加します", pt: "Arraste um app ou arquivo para o botão Iniciar para adicionar", zh: "把应用或文件拖到“开始”按钮即可添加", es: "Arrastra una aplicación o un archivo al botón Inicio para agregarlo", de: "Ziehen Sie eine App oder Datei auf die Start-Schaltfläche, um sie hinzuzufügen", fr: "Faites glisser une application ou un fichier sur le bouton Démarrer pour l’ajouter", tr: "Eklemek için bir uygulamayı veya dosyayı Başlat düğmesine sürükle", tw: "將應用程式或檔案拖曳到「開始」按鈕即可新增"), r(24, list_y() + 30, w - 24, list_y() + 58), pal().dim, DT_LEFT);
                    text(dc, t!("Или найдите приложение и добавьте его из меню по правой кнопке", "Or search an app and right-click it → Add to Start", ja: "またはアプリを検索し、右クリックして「スタートに追加」を選びます", pt: "Ou pesquise um app e use o menu do botão direito → Adicionar ao Iniciar", zh: "或者搜索应用，右键点击 → 添加到开始菜单", es: "O busca una aplicación y haz clic derecho → Agregar a Inicio", de: "Oder suchen Sie eine App und klicken Sie mit der rechten Maustaste darauf → Zu Start hinzufügen", fr: "Ou recherchez une application et faites un clic droit dessus → Ajouter à Démarrer", tr: "Ya da uygulamayı ara ve sağ tıkla → Başlat'a ekle", tw: "或搜尋應用程式並按一下右鍵 → 新增至「開始」"), r(24, list_y() + 58, w - 24, list_y() + 86), pal().dim, DT_LEFT);
                } else {
                    text(dc, t!("Приложения не найдены", "No apps found", ja: "アプリが見つかりません", pt: "Nenhum app encontrado", zh: "未找到应用", es: "No se encontraron aplicaciones", de: "Keine Apps gefunden", fr: "Aucune application trouvée", tr: "Uygulama bulunamadı", tw: "找不到應用程式"), r(24, list_y(), w - 24, list_y() + 40), pal().dim, DT_LEFT);
                }
            }
            let rs = rects(k);
            let apps = APPS.lock().unwrap();
            for (rc, a) in &rs {
                match *a {
                    Act::App(i) => {
                        // the list is reloaded on a background thread: an index from a moment ago may be gone
                        let Some(app) = f.get(i).and_then(|&ai| apps.get(ai)) else { continue };
                        // the row that was just pinned pulses in the accent colour for a moment
                        let pulse = JUST.with_borrow(|j| {
                            let age = now_ms().saturating_sub(j.1) as f32 / 1200.0;
                            if age < 1.0 && !j.0.is_empty() && app.path == wide(&j.0) { (1.0 - age) * (1.0 - age) } else { 0.0 }
                        });
                        let sel = i == SEL.get(); // what Enter opens
                        if pulse > 0.0 || sel {
                            BUSY.set(BUSY.get() || pulse > 0.0);
                            fill(dc, *rc, mix(if sel { mix(pal().bg, pal().accent, 0.14) } else { pal().bg }, pal().accent, 0.45 * pulse), sc(8));
                        }
                        g(*a, *rc, if sel { mix(pal().bg, pal().accent, 0.14) } else { pal().bg }, if sel { mix(pal().hover, pal().accent, 0.18) } else { pal().hover }, sc(8));
                        if sel {
                            fill(dc, RECT { left: rc.left, top: rc.top + sc(10), right: rc.left + sc(3), bottom: rc.bottom - sc(10) }, pal().accent, sc(3));
                        }
                        let folder = app.path_str.strip_prefix(GROUP);
                        if folder.is_some() {
                            SelectObject(dc, f_glyph);
                            text(dc, if folder == Some(OPEN_GROUP.lock().unwrap().as_str()) { "\u{E70D}" } else { "\u{E8B7}" }, RECT { left: rc.left + sc(8), right: rc.left + sc(44), ..*rc }, pal().accent, DT_CENTER);
                            SelectObject(dc, f_txt);
                        } else {
                            // Never extract icons synchronously in WM_PAINT: queue missing ones to the background worker.
                            let px = icon_px();
                            let ic = ICONS.with_borrow_mut(|m| {
                                if let Some(&ic) = m.get(&app.path) {
                                    ic
                                } else {
                                    m.insert(app.path.clone(), null_mut());
                                    enqueue_icon(app.path.clone(), px);
                                    null_mut()
                                }
                            });
                            if !ic.is_null() {
                                DrawIconEx(dc, rc.left + sc(13), (rc.top + rc.bottom - px) / 2, ic, px, px, 0, null_mut(), DI_NORMAL); // at its loaded size: no stretching
                            }
                        }
                        text(dc, &app.name, RECT { left: rc.left + sc(52), top: rc.top, right: rc.right - sc(110), bottom: rc.bottom }, pal().text, DT_LEFT);
                        SelectObject(dc, f_small);
                        let kind = if sel && !q.is_empty() { "Enter ↵" } else if app.is_store { t!("Приложение", "App", ja: "アプリ", pt: "App", zh: "应用", es: "Aplicación", fr: "Application", tr: "Uygulama", tw: "應用程式") } else { "" };
                        text(dc, kind, RECT { left: rc.right - sc(110), top: rc.top, right: rc.right - sc(14), bottom: rc.bottom }, pal().dim, DT_RIGHT);
                        SelectObject(dc, f_txt);
                    }
                    Act::Power(p) => {
                        glow(dc, rc.top * 4096 + rc.left + 1_000_000, hot(*a), *rc, pal().bg, pal().hover, sc(8));
                        SelectObject(dc, f_glyph);
                        text(dc, ["\u{E72E}", "\u{E708}"][(p as usize).min(1)], *rc, pal().text, DT_CENTER);
                    }
                    _ => {}
                }
            }
            SelectObject(dc, f_small);
            let note = NOTE.with_borrow(|n| n.clone());
            let hint = if !note.is_empty() { note } else { std::env::var("USERNAME").unwrap_or_default() };
            text(dc, &hint, r(24, h - 52, w - 200, h - 12), pal().dim, DT_LEFT);
        }
    }

    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, of);
    for f in [f_txt, f_small, f_glyph, f_title, f_big, f_semi, f_head, f_gs, f_label] {
        DeleteObject(f);
    }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    if BUSY.get() {
        SetTimer(hw, 2, 16, None); // next animation frame
    } else {
        KillTimer(hw, 2);
    }
    EndPaint(hw, &ps);
}

/// The Bluetooth panel: the radio switch and refresh up top, a card per paired device (connected ones can
/// disconnect, the rest connect), and the settings row at the bottom (#768).
pub(super) unsafe fn paint_bt(dc: HDC, k: Kind, w: i32, f_txt: HFONT, f_small: HFONT, f_glyph: HFONT, f_title: HFONT, f_semi: HFONT, f_gs: HFONT) {
    let card = card();
    let over = OVER.get();
    let hot = |a: Act| over == Some(a);
    let g = |a: Act, rc: RECT, from: u32, to: u32, rad: i32| glow(dc, rc.top * 4096 + rc.left + 1_000_000, hot(a), rc, from, to, rad);
    let on = BT_ON.get() == Some(true);
    let ready = BT_READY.get();
    let note = NOTE.with_borrow(|n| n.clone());
    let sub = if !note.is_empty() {
        Some((note, pal().dim))
    } else if !ready {
        None
    } else if !on {
        Some((t!("Выключен", "Turned off", ja: "オフ", pt: "Desligado", zh: "已关闭", es: "Apagado", de: "Ausgeschaltet", fr: "Désactivé", tr: "Kapatıldı", tw: "已關閉").into(), pal().dim))
    } else {
        None
    };
    SelectObject(dc, f_title);
    match &sub {
        Some((s, c)) => {
            text(dc, "Bluetooth", r(18, 13, w - 100, 33), pal().text, DT_LEFT);
            SelectObject(dc, f_small);
            text(dc, s, r(18, 33, w - 100, 51), *c, DT_LEFT);
        }
        None => text(dc, "Bluetooth", r(18, 18, w - 100, 42), pal().text, DT_LEFT),
    }
    if on {
        let b = r(w - 96, 14, w - 64, 46);
        g(Act::BtScan, b, card, mix(card, pal().text, 0.1), sc(32));
        let since = now_ms().saturating_sub(BT_SCAN_SPIN.get());
        if since < 1500 {
            spinner(dc, b, pal().accent, (since % 900) as f32 * 0.4);
            BUSY.set(true);
        } else {
            SelectObject(dc, f_glyph);
            text(dc, "\u{E72C}", b, pal().text, DT_CENTER);
        }
    }
    let sw = r(w - 58, 18, w - 16, 42);
    let ts = ease(hv(1_500_001, on));
    let swh = sw.bottom - sw.top;
    fill(dc, sw, mix(mix(card, pal().text, 0.18), pal().accent, ts), swh);
    let kr = swh / 2 - sc(2);
    let kx = sw.left + swh / 2 + ((sw.right - sw.left - swh) as f32 * ts) as i32;
    let ky = (sw.top + sw.bottom) / 2;
    fill(dc, RECT { left: kx - kr, top: ky - kr, right: kx + kr, bottom: ky + kr }, rgb(255, 255, 255), 2 * kr);

    let rs = rects(k);
    let (rows, label, _) = bt_rows();
    let busy_state = BT_BUSY.with_borrow(|b| b.clone());
    let age = now_ms().saturating_sub(T0.get()) as f32;
    let now = now_ms();
    BT_DEVS.with_borrow(|devs| {
        if devs.is_empty() {
            SelectObject(dc, f_txt);
            let msg = if !ready {
                t!("Поиск устройств…", "Looking for devices…", ja: "デバイスを検索中…", pt: "Procurando dispositivos…", zh: "正在查找设备…", es: "Buscando dispositivos…", de: "Suche nach Geräten…", fr: "Recherche d’appareils…", tr: "Cihazlar aranıyor…", tw: "正在尋找裝置…")
            } else if on {
                t!("Нет сопряжённых устройств", "No paired devices", ja: "ペアリング済みデバイスはありません", pt: "Nenhum dispositivo pareado", zh: "没有已配对的设备", es: "No hay dispositivos emparejados", de: "Keine gekoppelten Geräte", fr: "Aucun appareil associé", tr: "Eşleştirilmiş cihaz yok", tw: "沒有已配對的裝置")
            } else {
                t!("Включите Bluetooth, чтобы увидеть устройства", "Turn Bluetooth on to see devices", ja: "デバイスを表示するには Bluetooth をオンにしてください", pt: "Ative o Bluetooth para ver os dispositivos", zh: "开启 Bluetooth 以查看设备", es: "Activa el Bluetooth para ver los dispositivos", de: "Bluetooth einschalten, um Geräte zu sehen", fr: "Activez le Bluetooth pour voir les appareils", tr: "Cihazları görmek için Bluetooth'u aç", tw: "開啟藍牙以檢視裝置")
            };
            text(dc, msg, r(18, 70, w - 18, 110), pal().dim, DT_LEFT);
        }
        if let Some(ly) = label {
            SelectObject(dc, f_small);
            text(dc, t!("Сопряжённые устройства", "Paired devices", ja: "ペアリング済みデバイス", pt: "Dispositivos pareados", zh: "已配对设备", es: "Dispositivos emparejados", de: "Gekoppelte Geräte", fr: "Appareils associés", tr: "Eşleştirilmiş cihazlar", tw: "已配對裝置"), r(20, ly + 2, w - 16, ly + 22), pal().dim, DT_LEFT);
        }
        let others: Vec<usize> = (0..devs.len()).filter(|&i| !devs[i].connected).collect();
        if let (Some(&a), Some(&b)) = (others.first(), others.last()) {
            surface(dc, r(12, rows[a].0, w - 12, rows[b].1), card, sc(14));
        }
        for (i, d) in devs.iter().enumerate() {
            let Some(&(rc, _)) = rs.iter().find(|(_, a)| *a == Act::BtDev(i)) else { continue };
            let t = ease(((age - 40.0 * i as f32) / 220.0).clamp(0.0, 1.0));
            if t < 1.0 {
                BUSY.set(true);
            }
            let ink = |c: u32| mix(card, c, t);
            let dev_busy = busy_state.as_ref().filter(|(id, _, _)| *id == d.id).map(|(_, want, _)| *want);
            if d.connected {
                surface(dc, rc, card, sc(14));
            } else if others.last() != Some(&i) {
                fill(dc, RECT { left: rc.left + sc(48), top: rc.bottom - 1, right: rc.right - sc(14), bottom: rc.bottom }, mix(card, pal().text, 0.08), 0);
            }
            let open = hot(Act::BtDev(i)) || (d.connected && hot(Act::BtOff(i)));
            g(Act::BtDev(i), RECT { left: rc.left + sc(4), top: rc.top + sc(4), right: rc.right - sc(4), bottom: rc.bottom - sc(4) }, card, mix(card, pal().text, 0.045), sc(10));
            let cy = (rc.top + rc.bottom) / 2;
            SelectObject(dc, f_glyph);
            let gc = if d.connected || dev_busy.is_some() { pal().accent } else { pal().text };
            text(dc, "\u{E702}", RECT { left: rc.left + sc(12), right: rc.left + sc(42), ..rc }, ink(gc), DT_CENTER);
            let (st_text, st_col) = match dev_busy {
                Some(true) => {
                    BUSY.set(true);
                    (format!("{}{}", t!("Подключение", "Connecting", ja: "接続中", pt: "Conectando", zh: "正在连接", es: "Conectando", de: "Verbindung wird hergestellt", fr: "Connexion en cours", tr: "Bağlanıyor", tw: "正在連線"), &"...."[..(now / 400 % 4) as usize]), pal().accent)
                }
                Some(false) => {
                    BUSY.set(true);
                    (format!("{}{}", t!("Отключение", "Disconnecting", ja: "切断中", pt: "Desconectando", zh: "正在断开", es: "Desconectando", de: "Wird getrennt", fr: "Déconnexion en cours", tr: "Bağlantı kesiliyor", tw: "正在中斷連線"), &"...."[..(now / 400 % 4) as usize]), pal().dim)
                }
                None if d.connected => (t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線").into(), pal().dim),
                None => (t!("Сопряжено", "Paired", ja: "ペアリング済み", pt: "Pareado", zh: "已配对", es: "Emparejado", de: "Gekoppelt", fr: "Associé", tr: "Eşleştirildi", tw: "已配對").into(), pal().dim),
            };
            let right = rc.right - sc(118);
            SelectObject(dc, if d.connected { f_semi } else { f_txt });
            text(dc, &d.name, RECT { left: rc.left + sc(48), top: cy - sc(19), right, bottom: cy + sc(1) }, ink(pal().text), DT_LEFT);
            SelectObject(dc, f_small);
            text(dc, &st_text, RECT { left: rc.left + sc(48), top: cy, right, bottom: cy + sc(18) }, ink(st_col), DT_LEFT);
            if dev_busy.is_some() {
                let (l, rr) = (rc.left + sc(48), rc.right - sc(16));
                let span = rr - l;
                let p = (now % 1300) as f32 / 1300.0;
                let a = l + ((span as f32) * (ease(p) * 1.3 - 0.3)) as i32;
                let b = a + span * 3 / 10;
                fill(dc, RECT { left: l, top: rc.bottom - sc(5), right: rr, bottom: rc.bottom - sc(3) }, mix(card, pal().accent, 0.18), sc(2));
                fill(dc, RECT { left: a.max(l), top: rc.bottom - sc(5), right: b.min(rr), bottom: rc.bottom - sc(3) }, pal().accent, sc(2));
            }
            if d.connected {
                if open && dev_busy.is_none() {
                    if let Some(&(ob, _)) = rs.iter().find(|(_, a)| *a == Act::BtOff(i)) {
                        g(Act::BtOff(i), ob, card, mix(card, BAD, 0.14), ob.bottom - ob.top);
                        SelectObject(dc, f_semi);
                        text(dc, t!("Отключиться", "Disconnect", ja: "切断", pt: "Desconectar", zh: "断开连接", es: "Desconectar", de: "Trennen", fr: "Déconnecter", tr: "Bağlantıyı kes", tw: "中斷連線"), ob, if hot(Act::BtOff(i)) { BAD } else { pal().dim }, DT_CENTER);
                    }
                } else if dev_busy.is_none() {
                    SelectObject(dc, f_glyph);
                    text(dc, "\u{E73E}", RECT { left: rc.right - sc(44), right: rc.right - sc(14), ..rc }, ink(pal().accent), DT_CENTER);
                }
            } else if open && dev_busy.is_none() {
                SelectObject(dc, f_semi);
                text(dc, t!("Подключить", "Connect", ja: "接続", pt: "Conectar", zh: "连接", es: "Conectar", de: "Verbinden", fr: "Connecter", tr: "Bağlan", tw: "連線"), RECT { left: rc.right - sc(130), right: rc.right - sc(16), ..rc }, pal().accent, DT_RIGHT);
            }
        }
    });
    if let Some(&(lr, la)) = rs.iter().find(|(_, a)| matches!(a, Act::Settings(_))) {
        g(la, lr, pal().bg, mix(pal().bg, pal().text, 0.05), sc(10));
        SelectObject(dc, f_txt);
        text(dc, t!("Параметры Bluetooth", "Bluetooth settings", ja: "Bluetooth 設定", pt: "Configurações de Bluetooth", zh: "蓝牙设置", es: "Configuración de Bluetooth", de: "Bluetooth-Einstellungen", fr: "Paramètres Bluetooth", tr: "Bluetooth ayarları", tw: "藍牙設定"), RECT { left: lr.left + sc(8), ..lr }, pal().accent, DT_LEFT);
        SelectObject(dc, f_gs);
        text(dc, "\u{E76C}", RECT { left: lr.right - sc(34), ..lr }, pal().dim, DT_CENTER);
    }
}
