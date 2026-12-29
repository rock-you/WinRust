//! Vertical bar painting layout.

use super::*;

pub(crate) fn side_button_bg(labeled: bool) -> u32 {
    if labeled { mix(pal().bg, pal().text, 0.05) } else { pal().bg }
}

/// The side bar: the same layout as the bottom one, run along the height (top to bottom: gear, search, Start, pins and windows,
/// tray, system, clock), icons only, or with the windows' titles (side_titles).
pub(super) unsafe fn paint_vert(dc: HDC, cr: RECT, fonts: [HFONT; 4]) {
    if winrust_common::style::caelestia() {
        return super::caelestia_bar::paint_bar(dc, cr, fonts);
    }
    let [f_txt, f_small, f_glyph, f_bold] = fonts;
    let l = client_layout(cr);
    tray::note_notify_span(argus::tray_start(l.apps.0, l.sys.0), l.clock.1, cr.bottom, true);
    let fg = GetForegroundWindow();
    let (lft, rgt) = (sc(6), cr.right - sc(6));
    let cx = (lft + rgt) / 2;
    let left = i18n::style::side() == i18n::style::Side::Left;
    let hot = HOT.get();
    let active_bg = mix(pal().active, pal().accent, 0.12);
    let cell = |y: i32, len: i32| RECT { left: lft, top: y, right: rgt, bottom: y + len };
    let titles = side_titles();

    paint_lead(dc, &l, hot, f_glyph, cell);

    BTNS.with_borrow(|btns| {
        for (i, b) in btns.iter().take(PRIMARY_N.get()).enumerate() {
            let y = l.btn_pos(i as i32);
            let r = cell(y, l.bw);
            let mid = y + l.bw / 2;
            let act = b.wins.contains(&fg);
            let att = !act && flash_phase() && flashing_in(&b.wins); // flashing: blinks until it is activated (#129)
            let (th, ta, tp) = (hv(i as i32, hot == i as i32), hv(2000 + i as i32, act), press_t(i as i32));
            let rest = side_button_bg(titles && i != 0 && !b.wins.is_empty());
            if rest != pal().bg || th > 0.01 || ta > 0.01 || tp > 0.0 {
                fill(dc, r, mix(mix(mix(rest, pal().hover, th), active_bg, ta), pal().accent, 0.5 * tp), bar_btn_rad());
            }
            if att {
                fill(dc, r, mix(pal().bg, pal().accent, 0.4), sc(8));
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
            // titled or not, the icon follows the chosen app-icon size, bounded by its row height and the
            // drawable band (`rgt - lft`, inside the side padding) (#4066)
            let want = bar_compact_icon();
            let full = fit::side_compact_icon(want, l.bw, rgt - lft, fit::side_paint_air(want, l.bw, icon_air()), sc(12));
            let isz = (full as f32 * (1.0 - 0.10 * tp)) as i32;
            let (pl, gl) = bar_label_pad();
            let icx = if titles { lft + pl + full / 2 } else { cx };
            task_icon(dc, ic, icx - isz / 2, mid - isz / 2, isz, att, &b.wins);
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
                let px = if left { sc(1) } else { cr.right - sc(4) };
                app_mark(dc, RECT { left: px, top: mid - pl / 2, right: px + sc(3), bottom: mid + pl / 2 }, l.bw, &b.wins, col, act || att, true);
            }
        }
    });

    if crate::opt(Opt::NoTrayLine) == 0 {
        fill(dc, RECT { left: cx - sc(9), top: l.apps.0 - sc(5), right: cx + sc(9), bottom: l.apps.0 - sc(5) + 1 }, pal().line, 0);
    }

    let has_chevron = tray::chevron_shown();
    let bar = bar_idx();
    let grid = titles.then(|| tray::Rows::side(cr.right, bar.len() + usize::from(has_chevron)));
    let tray_cell = |k: usize| grid.map_or_else(|| cell(l.apps.0 + k as i32 * sc(24), sc(24)), |g| g.bounds(l.apps.0, k));
    if has_chevron {
        let c = tray_cell(0);
        glow(dc, TAPP, hot == TAPP, c, pal().bg, pal().hover, sc(8));
        let turn = hv(TF_KEY, IsWindowVisible(TRAYFLY.get()) != 0);
        let chev_s = tray_grid::glyph_px_for_dpi(display_scale(), (tray_grid::metrics().glyph_box().1 / 2).max(5));
        chevron(dc, (c.left + c.right) / 2, (c.top + c.bottom) / 2, chev_s, if left { 90.0 } else { 270.0 } + 180.0 * turn, mix(icon_ink(), pal().accent, turn));
    }
    SelectObject(dc, f_txt);
    TAPPS.with_borrow(|t| {
        for (k, &ix) in bar.iter().enumerate() {
            let (id, ti) = (k + 1, &t[ix]);
            let slot = tray::tray_slot(k, has_chevron);
            glow(dc, TAPP + id as i32, hot == TAPP + id as i32, tray_cell(slot), pal().bg, pal().hover, sc(8));
            if !ti.icon.is_null() {
                let r = tray::slot_bounds(cr, l.apps.0, slot, grid);
                let size = r.right - r.left;
                icon_contrast::draw_tray(dc, r.left, r.top, ti.icon, size);
                tray_attention(dc, ix, r.left, r.top, size);
            }
        }
    });

    paint_power(dc, &l, hot, f_glyph, cell);
    tray_grid::paint_system_v(dc, l.sys, hot, lft, rgt, f_small, f_bold);

    if l.clock.1 <= l.clock.0 { return; }
    let cb = side_clock_rect(cr.right, l.clock.0, l.clock.1, titles, sc(NARROW_PAD_X), sc(6));
    glow(dc, CLOCK, hot == CLOCK || fly::is_open(fly::Kind::Cal) && !fly::month_only(), cb, pal().bg, pal().hover, sc(8));
    paint_vert_clock(dc, cb, f_bold, f_small);
}

