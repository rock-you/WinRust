//! The Caelestia side bar (our own file, so WinRust updates rarely touch it).

use super::*;
use super::caelestia;

/// The side bar: the same layout as the bottom one, run along the height (top to bottom: gear, search, Start, pins and windows,
/// tray, system, clock), icons only, or with the windows' titles (side_titles).
pub(super) unsafe fn paint_bar(dc: HDC, cr: RECT, fonts: [HFONT; 4]) {
    let [f_txt, _, f_glyph, f_bold] = fonts;
    let l = layout(cr.bottom);
    tray::note_notify_span(argus::tray_start(l.apps.0, l.sys.0), l.power.1, cr.bottom, true);
    let fg = GetForegroundWindow();
    let (lft, rgt) = (sc(6), cr.right - sc(6));
    let cx = (lft + rgt) / 2;
    let left = i18n::style::side() == i18n::style::Side::Left;
    let hot = HOT.get();
    let active_bg = mix(pal().active, pal().accent, 0.12);
    let cell = |y: i32, len: i32| RECT { left: lft, top: y, right: rgt, bottom: y + len };
    let titles = side_titles();

    paint_lead(dc, &l, hot, f_glyph, cell);

    // Caelestia-style capsules: one behind the app buttons, one behind the status icons and clock
    let pill = mix(pal().bg, pal().text, 0.08);
    let round = rgt - lft; // fill() takes the corner's diameter: this makes the ends fully round
    let shown = BTNS.with_borrow(|b| b.len().min(PRIMARY_N.get()));
    let mut runs: Vec<(i32, i32)> = Vec::new();
    // a Start button pinned to the corner stands bare
    for i in i32::from(i18n::style::start_left())..shown as i32 {
        let top = l.btn_pos(i);
        match runs.last_mut() {
            Some(run) if (top - run.1).abs() <= sc(8) => run.1 = top + l.bw,
            _ => runs.push((top, top + l.bw)),
        }
    }
    for (top, end) in runs {
        fill(dc, cell(top - sc(3), end - top + sc(6)), pill, round);
    }
    caelestia::paint_label(dc, cr, &l, shown as i32);
    // the status capsule starts above the chevron and the tray icons, when there are any
    let tray_on = tray::chevron_shown() || !bar_idx().is_empty();
    // padding above the first icon and below the last one
    let (head, foot) = (if tray_on { l.apps.0 } else { l.sys.0 } - sc(10), l.sys.1 + sc(10));
    fill(dc, cell(head, foot - head), pill, round);

    BTNS.with_borrow(|btns| {
        for (i, b) in btns.iter().take(PRIMARY_N.get()).enumerate() {
            let y = l.btn_pos(i as i32);
            let r = cell(y, l.bw);
            let mid = y + l.bw / 2;
            let act = b.wins.contains(&fg);
            let att = !act && flash_phase() && flashing_in(&b.wins); // flashing: blinks until it is activated (#129)
            let (th, ta, tp) = (hv(i as i32, hot == i as i32), hv(2000 + i as i32, act), press_t(i as i32));
            if th > 0.01 || ta > 0.01 || tp > 0.0 {
                fill(dc, r, mix(mix(mix(pill, pal().hover, th), active_bg, ta), pal().accent, 0.5 * tp), round);
            }
            if att {
                fill(dc, r, mix(pill, pal().accent, 0.4), round);
            }
            if i == 0 {
                start_logo(dc, r, th, tp);
                continue;
            }
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic }; // a pin whose icon failed to load (#91)
            // no pop-in: an icon is always drawn at the size it was loaded at (the 260 ms zoom read as "the icons
            // changed size when the app opened")
            let want = bar_compact_icon();
            let full = fit::side_compact_icon(want, l.bw, rgt - lft, fit::side_paint_air(want, l.bw, icon_air()), sc(12));
            let isz = (full as f32 * (1.0 - 0.10 * tp)) as i32;
            let (pl, gl) = bar_label_pad();
            let icx = if titles { lft + pl + full / 2 } else { cx };
            // with a logo drawn, task_icon still adds the badges and progress bar
            let logo = super::app_logo::draw(dc, b, icx - isz / 2, mid - isz / 2, isz);
            let quiet = super::app_logo::is_discord(b); // no badge and no dot
            task_icon(dc, if logo { null_mut() } else { ic }, icx - isz / 2, mid - isz / 2, isz, att && !quiet, if quiet { &[] } else { &b.wins });
            if titles && !b.wins.is_empty() {
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let tc = if act || att { pal().text } else if min { mix(pal().dim, pal().text, 0.3) } else { mix(pal().text, pal().dim, 0.15) };
                SelectObject(dc, f_txt);
                text(dc, &b.title, RECT { left: lft + pl + full + gl, right: rgt - pl, ..r }, tc, DT_LEFT);
            }
            if !b.wins.is_empty() {
                // the running-app pill stands on the edge facing the screen's border
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let pl = sc(6) + (sc(12) as f32 * ta) as i32;
                let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                let px = if left { lft + sc(2) } else { rgt - sc(5) }; // inside the capsule
                app_mark(dc, RECT { left: px, top: mid - pl / 2, right: px + sc(3), bottom: mid + pl / 2 }, l.bw, &b.wins, col, act || att, true);
            }
        }
    });

    let has_chevron = tray::chevron_shown();
    let bar = bar_idx();
    // the same grid that layout and hit testing use
    let grid = titles.then(|| tray::Rows::side(cr.right, bar.len() + usize::from(has_chevron)));
    let tray_cell = |k: usize| grid.map_or_else(|| cell(l.apps.0 + k as i32 * sc(24), sc(24)), |g| g.bounds(l.apps.0, k));
    if has_chevron {
        let c = tray_cell(0);
        glow(dc, TAPP, hot == TAPP, c, pill, pal().hover, sc(8));
        let turn = hv(TF_KEY, IsWindowVisible(TRAYFLY.get()) != 0);
        let open = turn > 0.5;
        let shape = if open == left { symbols::KEYBOARD_ARROW_LEFT } else { symbols::KEYBOARD_ARROW_RIGHT };
        symbol(dc, (c.left + c.right) / 2, (c.top + c.bottom) / 2, symbol_px(), shape, mix(caelestia::secondary(), pal().accent, turn));
    }
    SelectObject(dc, f_txt);
    TAPPS.with_borrow(|t| {
        for (k, &ix) in bar.iter().enumerate() {
            let (id, ti) = (k + 1, &t[ix]);
            let slot = tray::tray_slot(k, has_chevron);
            glow(dc, TAPP + id as i32, hot == TAPP + id as i32, tray_cell(slot), pill, pal().hover, sc(8));
            if !ti.icon.is_null() {
                let r = tray::slot_bounds(cr, l.apps.0, slot, grid);
                let size = r.right - r.left;
                icon_contrast::draw_tray(dc, r.left, r.top, ti.icon, size);
                tray_attention(dc, ix, r.left, r.top, size);
            }
        }
    });

    paint_power(dc, &l, hot, f_glyph, cell);
    if lang_slot() > 0 {
        glow(dc, LANG, hot == LANG, cell(l.sys.0, sc(lang_slot())), pal().bg, pal().hover, sc(8));
    }
    let has_grp = net_slot() > 0 || vol_slot() > 0 || BAT.get().0 >= 0;
    let grp = cell(l.sys.0 + sc(lang_slot() + 2), l.sys.1 - l.sys.0 - sc(lang_slot() + 2));
    let (tg, pg) = (hv(SYS_GRP, matches!(hot, WIFI_I | VOL_I | BAT_I | DEV_I) || matches!(fly::open_kind(), Some(fly::Kind::Quick | fly::Kind::Volume | fly::Kind::Wifi))), press_t(WIFI_I).max(press_t(VOL_I)).max(press_t(BAT_I)));
    if has_grp && (tg > 0.01 || pg > 0.0) {
        fill(dc, grp, mix(mix(pill, tray::hover::color(), tg), pal().accent, 0.5 * pg), round);
    }
    SelectObject(dc, f_bold);
    if lang_slot() > 0 {
        paint_language(dc, cell(l.sys.0, sc(lang_slot())), caelestia::secondary());
    }
    let y0 = l.sys.0 + sc(lang_slot());
    // every status icon sits in the middle of an equal slot
    if net_slot() > 0 {
        caelestia::network(dc, cx, y0 + sc(net_slot()) / 2);
    }
    let y1 = y0 + sc(net_slot());
    if vol_slot() > 0 {
        caelestia::volume(dc, cx, y1 + sc(vol_slot()) / 2);
    }
    let (pct, ac) = BAT.get();
    if pct >= 0 {
        let col = atmosphere::signal(battery_color(pct, ac, SAVER.load(Relaxed), pal().text));
        caelestia::battery(dc, cx, y1 + sc(vol_slot()) + sc(caelestia::STATUS_SLOT) / 2, pct, ac, col);
    }

    if l.clock.1 <= l.clock.0 { return; }
    let cb = side_clock_rect(cr.right, l.clock.0, l.clock.1, titles, sc(NARROW_PAD_X), sc(6));
    glow(dc, CLOCK, hot == CLOCK || fly::is_open(fly::Kind::Cal) && !fly::month_only(), cb, pal().bg, pal().hover, sc(8));
    caelestia::paint_stacked_clock(dc, cb, f_bold);
}

