//! Secondary bar painting.

use super::*;
use super::HOT;
use super::layout::*;

pub(super) unsafe fn paint(hwnd: HWND) {
    if use_dock(hwnd) {
        return dock::paint(hwnd);
    }
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    if cr.right <= 0 || cr.bottom <= 0 {
        EndPaint(hwnd, &ps);
        return;
    }
    let alpha = bar_alpha_for(hwnd);
    let per_pixel = alpha < 255;
    let dib = per_pixel || crate::dim::enabled();
    let (dc, bits) = FRAMES.with_borrow_mut(|frames| {
        let slot = frames.entry(hwnd).or_insert_with(|| Cell::new(FrameBuf::EMPTY));
        frame_buffer(slot, wdc, cr.right, cr.bottom, dib)
    });
    if dc.is_null() {
        EndPaint(hwnd, &ps);
        return;
    }
    let _pm = winrust_common::dwrite::premultiplied_scope(per_pixel); // as the main bar: `present` reads the alpha
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_txt, f_small, f_glyph, f_bold] = bar_fonts();
    let of = SelectObject(dc, f_txt);
    let p = pal();
    if crate::win7() {
        crate::paint::win7_layer(dc, cr); // the same Windows 7 pane as the main bar's, hairline included
    } else {
        if i18n::style::atmos::current().is_some() {
            i18n::style::atmos::fill(dc, 0, 0, cr.right, cr.bottom, p.bg);
        } else {
            fill(dc, cr, p.bg, 0);
        }
        if crate::opt(crate::Opt::FlatBar) == 0 {
            let line = match edge_of(hwnd) {
                workarea::Edge::Top => RECT { left: 0, top: cr.bottom - 1, right: cr.right, bottom: cr.bottom },
                workarea::Edge::Bottom => RECT { left: 0, top: 0, right: cr.right, bottom: 1 },
                workarea::Edge::Left => RECT { left: cr.right - 1, top: 0, right: cr.right, bottom: cr.bottom },
                workarea::Edge::Right => RECT { left: 0, top: 0, right: 1, bottom: cr.bottom },
            };
            fill(dc, line, p.line, 0);
        }
    }
    winrust_common::dwrite::begin_text_frame(dc, cr.right, cr.bottom);
    let bg = if per_pixel { take_background(bits, cr.right, cr.bottom) } else { Vec::new() };

    fades::with(hwnd, || if edge_of(hwnd).is_vert() {
        vertical::paint_vert(hwnd, dc, cr, [f_txt, f_small, f_glyph, f_bold]);
    } else {
        paint_horiz(hwnd, dc, cr, [f_txt, f_small, f_glyph, f_bold], alpha);
    });

    winrust_common::dwrite::finish_text_frame();
    if per_pixel {
        present(hwnd, wdc, dc, bits, &bg, cr, alpha, per_pixel, crate::dim::amount(hwnd));
        BG_SNAP.set(bg);
    } else {
        present(hwnd, wdc, dc, bits, &[], cr, alpha, per_pixel, crate::dim::amount(hwnd));
    }
    SelectObject(dc, of);
    EndPaint(hwnd, &ps);
}

unsafe fn paint_horiz(hwnd: HWND, dc: HDC, cr: RECT, fonts: [HFONT; 4], alpha: u8) {
    let [_, f_small, f_glyph, f_bold] = fonts;

    let (top, bot) = (bar_btn_inset(), cr.bottom - bar_btn_inset());
    let mid = (top + bot) / 2;
    let pv = crate::thumbs::pv_hot_on(hwnd);
    let hot = if pv != NONE { pv } else if HOT.get().0 == hwnd { HOT.get().1 } else { NONE };
    let fg = GetForegroundWindow();
    let list = shown(hwnd);
    let (side, kept) = right(hwnd);
    let slots = slots_for(hwnd, cr.right, &list, side.width());
    let rad = bar_btn_rad();
    let extra = is_extra(hwnd);
    BTNS.with_borrow(|btns| {
        for (slot, &i) in list.iter().enumerate() {
            let Some(b) = btns.get(i) else { continue };
            let (x, bw) = slots[slot];
            let r = RECT { left: x, top, right: x + bw, bottom: bot };
            let away = crate::opt(crate::Opt::OwnMonitor) != 0 && if extra { b.mon != 0 } else { b.mon == 0 };
            let labeled = crate::bar_labels() && i > 0 && !away && !b.wins.is_empty() && bw > sc(60);
            let act = !away && b.wins.contains(&fg);
            let att = !act && flash_phase() && flashing_in(&b.wins);
            if att {
                fill(dc, r, mix(pal().bg, pal().accent, 0.4), rad);
            } else if act {
                fill(dc, r, mix(pal().active, pal().accent, 0.12), rad);
            } else {
                let rest = if labeled { mix(pal().bg, pal().text, 0.05) } else { pal().bg };
                if rest != pal().bg {
                    fill(dc, r, rest, rad);
                }
                glow(dc, i as i32, hot == i as i32, r, rest, pal().hover, rad);
            }
            if i == 0 {
                crate::paint::start_logo(dc, r, hv(0, hot == 0), 0.0);
                continue;
            }
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic };
            let ic = crisp_icon(b, ic);
            if labeled {
                let isz = icon_px().min(labeled_icon_cap()).min((bot - top - sc(8)).max(sc(12)));
                let (pl, gl) = bar_label_pad();
                let ix = x + pl;
                task_icon(dc, ic, ix, mid - isz / 2 - sc(1), isz, att, &b.wins);
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let tc = if act || att { pal().text } else if min { mix(pal().dim, pal().text, 0.3) } else { mix(pal().text, pal().dim, 0.15) };
                text(dc, &b.title, RECT { left: ix + isz + gl, top, right: x + bw - pl, bottom: bot - sc(2) }, tc, DT_LEFT);
                let pw = if act { sc(24) } else { sc(8) };
                let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                app_mark(dc, RECT { left: x + (bw - pw) / 2, top: bot - bar_mark_gap(), right: x + (bw + pw) / 2, bottom: bot - sc(1) }, bw, &b.wins, col, act || att, false);
            } else {
                let isz = bar_compact_icon().min(bw - sc(6));
                task_icon(dc, ic, x + (bw - isz) / 2, mid - isz / 2 - sc(2), isz, att, &b.wins);
                if !away && !b.wins.is_empty() {
                    let pw = if act { sc(18) } else { sc(6) };
                    app_pill(dc, RECT { left: x + (bw - pw) / 2, top: bot - bar_mark_gap(), right: x + (bw + pw) / 2, bottom: bot - sc(1) }, bw, &b.wins, if act || att { pal().accent } else { pal().dim }, act || att);
                }
            }
        }
    });
    if let Some((left, len)) = search::span(&list, &slots) {
        search::paint(dc, RECT { left, top, right: left + len, bottom: bot }, hot == SEARCH, f_glyph);
    }

    if side.tray {
        let cell = |k: usize| {
            let left = side.tray_x(cr.right, k);
            RECT { left, top, right: left + side.cell, bottom: bot }
        };
        glow(dc, CHEV, hot == CHEV, cell(0), pal().bg, tray::hover::color(), sc(8));
        text(dc, if edge_of(hwnd) == workarea::Edge::Top { "⌄" } else { "⌃" }, cell(0), pal().dim, DT_CENTER);
        let size = sc(crate::tray::tray_px());
        TAPPS.with_borrow(|t| {
            for (k, &i) in kept.iter().enumerate() {
                let Some(app) = t.get(i) else { continue };
                if hot == TAPP + k as i32 {
                    fill(dc, cell(k + 1), tray::hover::color(), sc(8));
                }
                let bounds = tray_icon_bounds(cr, &side, k, size);
                icon_contrast::draw_tray(dc, bounds.left, bounds.top, app.icon, size);
                tray_attention(dc, i, bounds.left, bounds.top, size);
            }
        });
    }

    if side.clock {
        let cb = RECT { left: cr.right - side.clock_w, top, right: cr.right - sc(6), bottom: bot };
        glow(dc, CLOCK, hot == CLOCK, cb, pal().bg, tray::hover::color(), sc(8));
        let (tm, dt) = clock_texts();
        SelectObject(dc, f_bold);
        text(dc, &tm, RECT { bottom: if dt.is_empty() { cb.bottom } else { mid + sc(1) }, ..cb }, pal().text, DT_CENTER);
        SelectObject(dc, f_small);
        text(dc, &dt, RECT { top: mid - sc(1), ..cb }, mix(pal().dim, pal().text, 0.35), DT_CENTER);
    }

    if side.widgets_w > 0 {
        crate::widgets::paint(dc, side.widgets_x(cr.right), top, bot, alpha);
    }
}

