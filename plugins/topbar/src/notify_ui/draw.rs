//! Theme-synced layered stack compositor for `notify_ui`.
//! Caches card content bitmaps, font handles, and DIB surfaces per thread with row-hoisted SDF fast spans.

use super::*;
use super::anim::ShapeFrame;
use super::icons::{argb, clear_all_label, island_rrect, island_rrect_stroke, more_label};
use super::liquid::{CapPose, sd_from_q};
use super::cache::{RenderScratch, SCRATCH};
use super::liquid_draw::{ThemeColors, eval_glow_rgb, lerp_ch, lerp_rgb, over_pixel, premul_pixel, rasterize_liquid_card, rgb_of, scale_premul, sdf_shadow_from_d_inv};
#[cfg(test)]
pub(crate) use super::liquid_draw::sdf_shadow_alpha;
use super::measure::CardMeasure;
use super::model::{CardAction, ToastCard};
use super::place::{DockBridge, content_rect_for_frame, s};

#[derive(Clone, Copy)]
pub(crate) struct CardTheme {
    pub(crate) bg: u32,
    pub(crate) line: u32,
    pub(crate) hover: u32,
    pub(crate) accent: u32,
    pub(crate) on_accent: u32,
    pub(crate) text: u32,
    pub(crate) dim: u32,
    pub(crate) good: u32,
    pub(crate) warn: u32,
    pub(crate) bad: u32,
    pub(crate) square: bool,
    pub(crate) glass: bool,
    pub(crate) light: bool,
    pub(crate) opacity: u8,
    pub(crate) glows: Option<[u32; 3]>,
}

impl CardTheme {
    pub(crate) fn live() -> Self {
        let (p, is_mac, st) = (pal(), mac(), style());
        let mac_dark = is_mac && !i18n::style::mac_light();
        Self {
            bg: if mac_dark { rgb(22, 22, 26) } else { p.bg },
            line: if mac_dark { rgb(72, 72, 80) } else { p.line },
            hover: if mac_dark { rgb(44, 44, 52) } else { p.hover },
            accent: p.accent,
            on_accent: on_accent(),
            text: if mac_dark { rgb(246, 246, 250) } else { p.text },
            dim: if mac_dark { rgb(164, 164, 174) } else { p.dim },
            good: winrust_common::style::GOOD,
            warn: winrust_common::style::WARN,
            bad: winrust_common::style::BAD,
            square: st.square(),
            glass: is_mac,
            light: if is_mac { i18n::style::mac_light() } else { st.light() },
            opacity: if is_mac { 92 } else { i18n::style::bar_opacity() },
            glows: if is_mac { None } else { st.glows() },
        }
    }
}

pub(crate) struct RenderCard<'a> {
    pub(crate) card: &'a ToastCard,
    pub(crate) frame: ShapeFrame,
    pub(crate) anchor: (f32, f32),
    pub(crate) target: [i32; 4],
    pub(crate) bridge: Option<DockBridge>,
    pub(crate) cap: Option<CapPose>,
    pub(crate) thumb: Option<HBITMAP>,
    pub(crate) app_icon: Option<HICON>,
    pub(crate) measure: &'a CardMeasure,
    pub(crate) hot: Option<CardAction>,
    pub(crate) pressed: Option<CardAction>,
    pub(crate) focused: bool,
}

/// Row-hoisted dual-falloff rounded-box shadow; skips interior fill when `cut_interior` is set (translucent cards).
#[allow(clippy::too_many_arguments)]
fn draw_shadow_rrect(out: &mut [u32], bw: i32, bh: i32, ox: i32, oy: i32, sw: i32, sh: i32, scx: f32, scy: f32, hw: f32, hh: f32, r: f32, reach: f32, inv_reach: f32, inv_tight: f32, strength: f32, cut_interior: bool, dy: f32) {
    let r = r.max(0.0).min(hw).min(hh);
    let (x0, y0, x1, y1) = (ox.max(0), oy.max(0), (ox + sw).min(bw), (oy + sh).min(bh));
    let (s255, s_const) = (strength * 255.0, 0.12 * reach);
    let sh_const = if cut_interior { 0 } else { (0.92 * s255).round().clamp(0.0, 255.0) as u32 };
    let c_px = sh_const << 24;
    for y in y0..y1 {
        let sy = (y - oy) as f32 + 0.5;
        let qy = (sy - scy).abs() - hh + r;
        let cqy = (sy - (scy - dy)).abs() - hh + r;
        if qy - r >= reach { continue; }
        let row = (y * bw) as usize;
        let ay = (sy - scy).abs();
        let (fx0, fx1) = if ay <= hh - s_const && (!cut_interior || (sy - (scy - dy)).abs() <= hh - 1.5) {
            let x_half = if ay <= hh - r { hw - s_const } else { hw - r };
            if x_half > 0.0 {
                let lx = (ox + (scx - x_half - 0.5).ceil() as i32).max(x0);
                let rx = (ox + (scx + x_half - 0.5).floor() as i32 + 1).min(x1);
                if lx < rx { (lx, rx) } else { (x1, x1) }
            } else { (x1, x1) }
        } else { (x1, x1) };
        let eval = |out: &mut [u32], x: i32| {
            let qx = ((x - ox) as f32 + 0.5 - scx).abs() - hw + r;
            let d = sd_from_q(qx, qy, r);
            if d >= reach { return; }
            let mut a = sdf_shadow_from_d_inv(d, inv_reach, inv_tight, s255);
            if cut_interior && a > 0 {
                let dc = sd_from_q(qx, cqy, r);
                if dc <= -1.0 { return; }
                if dc < 1.0 { a = (a as f32 * ((dc + 1.0) * 0.5)).round() as u32; }
            }
            if a > 0 { out[row + x as usize] = over_pixel(out[row + x as usize], a << 24); }
        };
        for x in x0..fx0.min(x1) { eval(out, x); }
        if fx0 < fx1 {
            if sh_const > 0 { for x in fx0..fx1 { out[row + x as usize] = over_pixel(out[row + x as usize], c_px); } }
            for x in fx1..x1 { eval(out, x); }
        }
    }
}

/// Renders the stack into a reused per-thread premultiplied BGRA buffer without heap-allocating per frame.
pub(crate) unsafe fn with_stack_rgba<R>(theme: &CardTheme, scale: f32, items: &[RenderCard<'_>], chip: Option<([i32; 4], [i32; 4], usize, bool)>, bounds: [i32; 4], consume: impl FnOnce(&[u32], i32, i32) -> R) -> Option<R> {
    let (bw, bh) = ((bounds[2] - bounds[0]).max(2), (bounds[3] - bounds[1]).max(2));
    let screen = GetDC(null_mut());
    if screen.is_null() { return None; }
    let tc = ThemeColors::from_theme(theme, scale);
    let mix = winrust_common::style::mix;
    let res = SCRATCH.with_borrow_mut(|sc| {
        let out = RenderScratch::prep_out(&mut sc.out, bw, bh);
        let fonts = RenderScratch::ensure_fonts(&mut sc.fonts, scale);
        for item in items.iter().rev() {
            let (sf, op) = (item.frame.shape, item.frame.opacity);
            if op <= 0.01 || sf.w < 2.0 || sf.h < 2.0 { continue; }
            let r_corner = if theme.square { 0.25 } else { sf.r.min(sf.w * 0.5).min(sf.h * 0.5) };
            let pad = (tc.sh_reach + 6.0 * scale).ceil() as i32;
            let (tw, th) = ((item.target[2] - item.target[0]).max(1), (item.target[3] - item.target[1]).max(1));
            let rim_w = if theme.square { 1.0 } else { 1.0_f32.max(scale * 0.85) };
            let content_px = if item.frame.content_alpha > 0.01 {
                RenderScratch::cached_card(&mut sc.cards, screen, item, theme, fonts, scale, tw, th)
            } else { None };
            if let (Some(br), Some(cap)) = (item.bridge, item.cap.filter(|c| c.is_active())) {
                rasterize_liquid_card(out, bw, bh, bounds, item, theme, &tc, scale, br, cap, r_corner, rim_w, pad, content_px);
                continue;
            }
            let (lx, ly) = (sf.x - bounds[0] as f32, sf.y - bounds[1] as f32);
            let (mx0, my0, mx1, my1) = ((lx.floor() as i32 - pad).max(0), (ly.floor() as i32 - pad).max(0), ((lx + sf.w).ceil() as i32 + pad).min(bw), ((ly + sf.h).ceil() as i32 + pad).min(bh));
            let (mw, mh) = ((mx1 - mx0).max(1), (my1 - my0).max(1));
            let cut_sh = tc.card_a < 235.0;
            draw_shadow_rrect(out, bw, bh, mx0, my0, mw, mh, lx - mx0 as f32 + sf.w * 0.5, ly - my0 as f32 + sf.h * 0.5 + tc.sh_dy, sf.w * 0.5, sf.h * 0.5, r_corner, tc.sh_reach, tc.inv_reach, tc.inv_tight, tc.sh_strength * op, cut_sh, tc.sh_dy);
            let (Some(mask_dib), Some(inner_dib)) = (RenderScratch::ensure_dib(&mut sc.mask_dib, screen, mw, mh), RenderScratch::ensure_dib(&mut sc.inner_dib, screen, mw, mh)) else { continue };
            let (rx, ry, d) = (lx - mx0 as f32, ly - my0 as f32, (r_corner * 2.0).max(0.5));
            island_rrect(mask_dib.dc, rx, ry, sf.w, sf.h, d, 0xFFFF_FFFF);
            island_rrect(inner_dib.dc, rx + rim_w, ry + rim_w, (sf.w - rim_w * 2.0).max(0.5), (sf.h - rim_w * 2.0).max(0.5), (d - rim_w * 2.0).max(0.5), 0xFFFF_FFFF);
            let (mask_px, inner_px) = (mask_dib.slice(), inner_dib.slice());
            let cr = content_rect_for_frame(sf, item.anchor, item.target);
            let (cox, coy, ca) = (cr[0] - bounds[0] - mx0, cr[1] - bounds[1] - my0, (item.frame.content_alpha.clamp(0.0, 1.0) * op * 255.0).round() as u32);
            let (a_surf, focus_c, inv_sf_w, inv_sf_h) = ((tc.card_a * op).round().clamp(0.0, 255.0) as u32, rgb_of(theme.accent), 1.0 / sf.w.max(1.0), 1.0 / sf.h.max(1.0));
            let (x0, y0, x1, y1) = (mx0.max(0), my0.max(0), (mx0 + mw).min(bw), (my0 + mh).min(bh));
            for y in y0..y1 {
                let sy = y - my0;
                let v_norm = ((sy as f32 - ry) * inv_sf_h).clamp(0.0, 1.0);
                let border_c = if item.focused { focus_c } else { lerp_rgb(tc.rim_top, tc.rim_bot, v_norm) };
                let (bc_r, bc_g, bc_b) = ((border_c >> 16) & 255, (border_c >> 8) & 255, border_c & 255);
                let (cy, mrow, drow) = (sy - coy, (sy * mw) as usize, (y * bw) as usize);
                let cy_ok = cy >= 0 && cy < th;
                for x in x0..x1 {
                    let sx = x - mx0;
                    let idx = mrow + sx as usize;
                    let m = (mask_px[idx] >> 8) & 255;
                    if m == 0 { continue; }
                    let inn = ((inner_px[idx] >> 8) & 255) as i32;
                    let mut surf_rgb = match tc.glows {
                        Some(gl) => eval_glow_rgb(tc.bg_rgb, gl, ((sx as f32 - rx) * inv_sf_w).clamp(0.0, 1.0), v_norm, sf.w, sf.h),
                        None => tc.bg_rgb,
                    };
                    let rim_k = (m as i32 - inn).clamp(0, 255);
                    if rim_k > 0 {
                        let rk = rim_k * 255 / m as i32;
                        surf_rgb = lerp_ch((surf_rgb >> 16) & 255, bc_r, rk) << 16 | lerp_ch((surf_rgb >> 8) & 255, bc_g, rk) << 8 | lerp_ch(surf_rgb & 255, bc_b, rk);
                    }
                    let mut px = premul_pixel(surf_rgb, m * a_surf / 255);
                    if inn > 0 && ca > 0 && cy_ok && let Some(cpx) = content_px {
                        let cx = sx - cox;
                        if cx >= 0 && cx < tw {
                            let sp = cpx[(cy * tw + cx) as usize];
                            if sp >> 24 != 0 {
                                px = over_pixel(px, scale_premul(sp, (ca * inn as u32) / 255));
                            }
                        }
                    }
                    let di = drow + x as usize;
                    out[di] = over_pixel(out[di], px);
                }
            }
        }
        if let Some((chip_r, clear_r, count, clear_hot)) = chip {
            let (cw, ch) = ((chip_r[2] - chip_r[0]).max(2), (chip_r[3] - chip_r[1]).max(2));
            let spad = (tc.sh_reach * 0.65).ceil() as i32;
            let (sx0, sy0, sx1, sy1) = ((chip_r[0] - bounds[0] - spad).max(0), (chip_r[1] - bounds[1] - spad).max(0), (chip_r[2] - bounds[0] + spad).min(bw), (chip_r[3] - bounds[1] + spad).min(bh));
            let cr_c = if theme.square { 0.25 } else { 9.0 * scale };
            let c_reach = tc.sh_reach * 0.65;
            draw_shadow_rrect(out, bw, bh, sx0, sy0, (sx1 - sx0).max(1), (sy1 - sy0).max(1), (chip_r[0] - bounds[0] - sx0) as f32 + cw as f32 * 0.5, (chip_r[1] - bounds[1] - sy0) as f32 + ch as f32 * 0.5 + tc.sh_dy * 0.6, cw as f32 * 0.5, ch as f32 * 0.5, cr_c, c_reach, 1.0 / c_reach, 1.0 / (c_reach * 0.24).max(1.0), tc.sh_strength * 0.72, tc.card_a < 235.0, tc.sh_dy * 0.6);
            if let (Some(mdib), Some(cdib)) = (RenderScratch::ensure_dib(&mut sc.mask_dib, screen, cw, ch), RenderScratch::ensure_dib(&mut sc.inner_dib, screen, cw, ch)) {
                let chip_d = (cr_c * 2.0).max(0.5);
                island_rrect(mdib.dc, 0.0, 0.0, cw as f32, ch as f32, chip_d, 0xFFFF_FFFF);
                let (chip_bg, chip_rim) = (mix(theme.bg, theme.hover, 0.42), if theme.light { mix(theme.bg, theme.line, 0.44) } else { mix(theme.bg, theme.line, 0.58) });
                let (chip_rgb, chip_a) = (rgb_of(chip_bg), tc.card_a.round().clamp(0.0, 255.0) as u32);
                let lift = !theme.light && theme.opacity < 75;
                let (more_fg, clr_fg) = (if lift { mix(theme.dim, theme.text, 0.78) } else { theme.dim }, if lift { mix(theme.accent, theme.text, 0.50) } else { theme.accent });
                cdib.slice_mut().fill(0);
                island_rrect_stroke(cdib.dc, 0.5, 0.5, cw as f32 - 1.0, ch as f32 - 1.0, chip_d, argb(chip_rim, 255), 1.0);
                let clr_l = clear_r[0] - chip_r[0];
                island_rrect(cdib.dc, clr_l as f32, s(6, scale) as f32, 1.0, (ch - s(12, scale)).max(2) as f32, 0.5, argb(mix(chip_bg, chip_rim, 0.55), 255));
                if clear_hot { island_rrect(cdib.dc, clr_l as f32 + 2.0, 2.0, (clear_r[2] - clear_r[0] - 4) as f32, (ch - 4) as f32, (chip_d - 2.0).max(0.5), argb(theme.hover, 230)); }
                let _pm = winrust_common::dwrite::premultiplied_scope(true);
                winrust_common::dwrite::begin_text_frame(cdib.dc, cw, ch);
                SelectObject(cdib.dc, fonts.meta);
                winrust_common::dwrite::draw_text(cdib.dc, &more_label(count), RECT { left: s(14, scale), top: 0, right: clr_l - s(8, scale), bottom: ch }, more_fg, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
                SelectObject(cdib.dc, fonts.btn);
                winrust_common::dwrite::draw_text(cdib.dc, &clear_all_label(), RECT { left: clr_l + s(2, scale), top: 0, right: cw - s(6, scale), bottom: ch }, clr_fg, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
                winrust_common::dwrite::finish_text_frame();
                let (mask_px, cpx) = (mdib.slice(), cdib.slice());
                let (ox, oy) = (chip_r[0] - bounds[0], chip_r[1] - bounds[1]);
                for y in oy.max(0)..(oy + ch).min(bh) {
                    let (sy, drow) = (y - oy, (y * bw) as usize);
                    for x in ox.max(0)..(ox + cw).min(bw) {
                        let ci = (sy * cw + (x - ox)) as usize;
                        let m = (mask_px[ci] >> 8) & 255;
                        if m > 0 {
                            let mut px = premul_pixel(chip_rgb, m * chip_a / 255);
                            let fg = cpx[ci];
                            if fg >> 24 != 0 { px = over_pixel(px, scale_premul(fg, m)); }
                            out[drow + x as usize] = over_pixel(out[drow + x as usize], px);
                        }
                    }
                }
            }
        }
        consume(out, bw, bh)
    });
    ReleaseDC(null_mut(), screen);
    Some(res)
}

#[cfg(feature = "notify-preview")]
pub(crate) unsafe fn render_stack_rgba(theme: &CardTheme, scale: f32, items: &[RenderCard<'_>], chip: Option<([i32; 4], [i32; 4], usize, bool)>, bounds: [i32; 4]) -> Option<(Vec<u32>, i32, i32)> {
    with_stack_rgba(theme, scale, items, chip, bounds, |px, w, h| (px.to_vec(), w, h))
}
