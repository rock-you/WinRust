//! Shared SDF blending helpers and row-hoisted liquid / cap-only rasterizers.

use super::cache::{RenderScratch, SCRATCH};
use super::draw::{CardTheme, RenderCard};
use super::liquid::{CapPose, LiquidGeom, sd_from_q, smin_poly, smoothstep};
use super::place::{DockBridge, content_rect_for_frame};

#[inline]
pub(super) fn rgb_of(colorref: u32) -> u32 { (colorref & 255) << 16 | (colorref & 0xFF00) | ((colorref >> 16) & 255) }

#[inline]
pub(super) fn premul_pixel(src_rgb: u32, a: u32) -> u32 {
    a << 24 | (((src_rgb >> 16) & 255) * a / 255) << 16 | (((src_rgb >> 8) & 255) * a / 255) << 8 | ((src_rgb & 255) * a / 255)
}

#[inline]
pub(super) fn lerp_ch(bg: u32, fg: u32, a: i32) -> u32 { (bg as i32 + (fg as i32 - bg as i32) * a / 255).clamp(0, 255) as u32 }

#[inline]
pub(super) fn lerp_rgb(a: u32, b: u32, t: f32) -> u32 {
    let k = (t.clamp(0.0, 1.0) * 255.0).round() as i32;
    lerp_ch((a >> 16) & 255, (b >> 16) & 255, k) << 16 | lerp_ch((a >> 8) & 255, (b >> 8) & 255, k) << 8 | lerp_ch(a & 255, b & 255, k)
}

#[inline]
pub(super) fn scale_premul(px: u32, k: u32) -> u32 {
    if k >= 255 { return px; }
    if k == 0 { return 0; }
    let a = ((px >> 24) * k + 127) / 255;
    let r = (((px >> 16) & 255) * k + 127) / 255;
    let g = (((px >> 8) & 255) * k + 127) / 255;
    let b = ((px & 255) * k + 127) / 255;
    a << 24 | r << 16 | g << 8 | b
}

/// Evaluates Lagoon/Sakura radial glow tint in `0x00RRGGBB`, matching `common/src/style/backdrop.rs`.
#[inline]
pub(super) fn eval_glow_rgb(base_rgb: u32, glows: [u32; 3], u: f32, v: f32, w: f32, h: f32) -> u32 {
    let rad = (w.max(h) * 0.6).max(1.0);
    let inv_rad = 1.0 / rad;
    let (mut r, mut g, mut b) = (((base_rgb >> 16) & 255) as f32, ((base_rgb >> 8) & 255) as f32, (base_rgb & 255) as f32);
    for (col, (ax, ay)) in glows.into_iter().zip([(0.05_f32, 0.0_f32), (1.0, 0.3), (0.35, 1.05)]) {
        let (dx, dy) = ((u - ax) * w, (v - ay) * h);
        let d2 = dx * dx + dy * dy;
        if d2 >= rad * rad { continue; }
        let a = 0.34 * (1.0 - d2.sqrt() * inv_rad);
        r += (((col >> 16) & 255) as f32 - r) * a;
        g += (((col >> 8) & 255) as f32 - g) * a;
        b += ((col & 255) as f32 - b) * a;
    }
    ((r.round().clamp(0.0, 255.0) as u32) << 16) | ((g.round().clamp(0.0, 255.0) as u32) << 8) | (b.round().clamp(0.0, 255.0) as u32)
}

#[inline]
pub(super) fn over_pixel(dst: u32, src: u32) -> u32 {
    let sa = src >> 24;
    if sa == 0 { return dst; }
    if sa == 255 || dst == 0 { return src; }
    let inv = 255 - sa;
    let da = sa + ((dst >> 24) * inv + 127) / 255;
    let dr = ((src >> 16) & 255) + (((dst >> 16) & 255) * inv + 127) / 255;
    let dg = ((src >> 8) & 255) + (((dst >> 8) & 255) * inv + 127) / 255;
    let db = (src & 255) + ((dst & 255) * inv + 127) / 255;
    da.min(255) << 24 | dr.min(255) << 16 | dg.min(255) << 8 | db.min(255)
}

#[inline]
pub(crate) fn sdf_shadow_from_d_inv(d: f32, inv_reach: f32, inv_tight: f32, strength_255: f32) -> u32 {
    let u = (d * inv_reach + 0.12).clamp(0.0, 1.0);
    let s1 = 1.0 - u;
    let v = (d * inv_tight).clamp(0.0, 1.0);
    let s2 = 1.0 - v;
    ((s1 * s1 * s1 * 0.62 + s2 * s2 * 0.30) * strength_255).round().clamp(0.0, 255.0) as u32
}

#[cfg(test)]
pub(crate) fn sdf_shadow_alpha(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32, reach: f32, strength: f32) -> u32 {
    let d = super::liquid::sd_round_box(px, py, cx, cy, hw, hh, r);
    if d >= reach { 0 } else { sdf_shadow_from_d_inv(d, 1.0 / reach, 1.0 / (reach * 0.24).max(1.0), strength * 255.0) }
}

pub(super) struct ThemeColors {
    pub(super) bg_rgb: u32,
    pub(super) rim_top: u32,
    pub(super) rim_bot: u32,
    pub(super) surf_a: f32,
    pub(super) card_a: f32,
    pub(super) mask_boost: f32,
    pub(super) sh_strength: f32,
    pub(super) sh_reach: f32,
    pub(super) inv_reach: f32,
    pub(super) inv_tight: f32,
    pub(super) sh_dy: f32,
    pub(super) glows: Option<[u32; 3]>,
}

/// Smooth readability veil for translucent dark themes (60% at 0% -> ~66% at 40% -> 70% at 70%),
/// preserving visible wallpaper translucency while keeping foam-white ink >= 4.5:1 on white backgrounds.
pub(crate) fn readability_alpha(opacity: u8, light: bool) -> f32 {
    let op = opacity.min(100);
    let surf_a = ((op as f32 / 100.0) * 255.0).max(1.0);
    if light || op >= 70 { surf_a } else { 153.0 + (op as f32 / 70.0) * (178.5 - 153.0) }
}

impl ThemeColors {
    pub(super) fn from_theme(theme: &CardTheme, scale: f32) -> Self {
        let mix = winrust_common::style::mix;
        let rim_top = rgb_of(if theme.glass { mix(theme.bg, theme.line, 0.72) } else if theme.light { mix(theme.bg, theme.line, 0.48) } else { mix(theme.bg, theme.line, 0.62) });
        let rim_bot = rgb_of(if theme.light { mix(theme.bg, theme.line, 0.28) } else if theme.glass { mix(theme.bg, theme.line, 0.36) } else { mix(theme.bg, theme.line, 0.34) });
        let sh_reach = 18.0 * scale;
        let surf_a = ((theme.opacity.min(100) as f32 / 100.0) * 255.0).max(1.0);
        let card_a = readability_alpha(theme.opacity, theme.light);
        let mask_boost = ((surf_a - 180.0) / 60.0).clamp(0.0, 1.0);
        Self { bg_rgb: rgb_of(theme.bg), rim_top, rim_bot, surf_a, card_a, mask_boost, sh_strength: if theme.light { 0.24 } else { 0.50 }, sh_reach, inv_reach: 1.0 / sh_reach, inv_tight: 1.0 / (sh_reach * 0.24).max(1.0), sh_dy: if theme.light { 3.5 * scale } else { 5.0 * scale }, glows: theme.glows.map(|g| g.map(rgb_of)) }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn rasterize_liquid_card(out: &mut [u32], bw: i32, bh: i32, bounds: [i32; 4], item: &RenderCard<'_>, theme: &CardTheme, tc: &ThemeColors, scale: f32, br: DockBridge, cap: CapPose, r_corner: f32, rim_w: f32, pad: i32, content_px: Option<&[u32]>) {
    let (sf, op) = (item.frame.shape, item.frame.opacity);
    let (tw, th) = ((item.target[2] - item.target[0]).max(1), (item.target[3] - item.target[1]).max(1));
    let geom = LiquidGeom::new(sf, r_corner, br, cap, scale, theme.square);
    let [mx0, my0, mx1, my1] = geom.region(pad, bounds, br.right_side, br.edge_x);
    let (x0, y0, x1, y1) = ((mx0 - bounds[0]).max(0), (my0 - bounds[1]).max(0), (mx1 - bounds[0]).min(bw), (my1 - bounds[1]).min(bh));
    let cr = content_rect_for_frame(sf, item.anchor, item.target);
    let (cox, coy, ca) = (cr[0], cr[1], (item.frame.content_alpha.clamp(0.0, 1.0) * 255.0).round() as i32);
    let (focus_c, inv_sf_w, inv_sf_h, inv_rim_den) = (rgb_of(theme.accent), 1.0 / sf.w.max(1.0), 1.0 / sf.h.max(1.0), 1.0 / (rim_w * 0.5 + 0.5));
    let (sc, rim_half, sh_s255, cut_sh) = (geom.scale, rim_w * 0.5, tc.sh_strength * 255.0, tc.card_a < 235.0);
    let (s_const, fast_in) = (0.12 * tc.sh_reach, (rim_w + 0.5).max(2.5 * sc).max(0.12 * tc.sh_reach));
    let fg_a_const = (tc.card_a * op).round().clamp(0.0, 255.0) as u32;
    let sh_a_const = if cut_sh { 0 } else { (0.92 * sh_s255 * op).round().clamp(0.0, 255.0) as u32 };
    let da_const = (fg_a_const + (sh_a_const * (255 - fg_a_const) + 127) / 255).min(255) << 24;
    let solid_px = da_const | (premul_pixel(tc.bg_rgb, fg_a_const) & 0x00FF_FFFF);
    let (c_lim_x, d_far) = (geom.c_hw - geom.c_r, 14.0 * sc);
    let sh_skip = tc.sh_reach + tc.sh_dy.abs();
    let neck_k = geom.neck_k;
    for y in y0..y1 {
        let py = (bounds[1] + y) as f32 + 0.5;
        let pys = py - tc.sh_dy;
        let (dqy_r, dqy_t, dqy_c) = ((py - geom.dock_cy).abs() - geom.dock_hh + geom.dock_r, (py - geom.dock_cy).abs() - geom.dock_hh + geom.tip_r, (py - geom.c_cy).abs() - geom.c_hh + geom.c_r);
        let (sqy_t, sqy_c) = ((pys - geom.dock_cy).abs() - geom.dock_hh + geom.tip_r, (pys - geom.c_cy).abs() - geom.c_hh + geom.c_r);
        let v_norm = ((py - sf.y) * inv_sf_h).clamp(0.0, 1.0);
        let border_c = if item.focused { focus_c } else { lerp_rgb(tc.rim_top, tc.rim_bot, v_norm) };
        let (bc_r, bc_g, bc_b) = ((border_c >> 16) & 255, (border_c >> 8) & 255, border_c & 255);
        let (cy_idx, cy_ok) = ((bounds[1] + y) - coy, (bounds[1] + y) >= coy && (bounds[1] + y) < coy + th);
        let row = (y * bw) as usize;
        // Compute exact uniform interior span where SDF/rim/shadow/bridge are guaranteed constant.
        let (ay_c, ay_s) = ((py - geom.c_cy).abs(), (pys - geom.c_cy).abs());
        let (fx0, fx1) = if tc.glows.is_none() && ay_c <= geom.c_hh - fast_in && ay_s <= geom.c_hh - fast_in {
            let x_half = if ay_c <= geom.c_hh - geom.c_r && ay_s <= geom.c_hh - geom.c_r { geom.c_hw - fast_in } else { c_lim_x };
            if x_half > 0.0 {
                let mut lx = ((geom.c_cx - x_half - 0.5).ceil() as i32) - bounds[0];
                let mut rx = ((geom.c_cx + x_half - 0.5).floor() as i32) - bounds[0] + 1;
                if br.right_side { lx = lx.max(((br.edge_x + d_far - 0.5).ceil() as i32) - bounds[0]); } else { rx = rx.min(((br.edge_x - d_far - 0.5).floor() as i32) - bounds[0] + 1); }
                if content_px.is_some() && ca > 0 && cy_ok { lx = lx.max(cox - bounds[0]); rx = rx.min(cox + tw - bounds[0]); }
                let (lx, rx) = (lx.max(x0), rx.min(x1));
                if lx < rx { (lx, rx) } else { (x1, x1) }
            } else { (x1, x1) }
        } else { (x1, x1) };
        let row_shadow = sqy_t - geom.tip_r < tc.sh_reach || sqy_c - geom.c_r < tc.sh_reach;
        let eval_x = |out: &mut [u32], x: i32| {
            let sx = bounds[0] + x;
            let px = sx as f32 + 0.5;
            let d_card = sd_from_q((px - geom.c_cx).abs() - geom.c_hw + geom.c_r, dqy_c, geom.c_r);
            let d_tip = sd_from_q((px - geom.tip_cx).abs() - geom.tip_hw + geom.tip_r, dqy_t, geom.tip_r);
            let d_union = smin_poly(d_tip, d_card, neck_k);
            if d_union >= sh_skip { return; }
            let d_rest = sd_from_q((px - geom.dock_cx).abs() - geom.dock_hw + geom.dock_r, dqy_r, geom.dock_r);
            let delta = (d_rest - d_union).max(0.0);
            let mouth = smoothstep(0.03 * sc, 0.55 * sc, delta);
            let sh_cut = if cut_sh { smoothstep(-sc, sc, d_union) } else { 1.0 };
            let shadow_allow = if row_shadow && sh_cut > 0.001 && d_rest > 0.5 * sc { sh_cut * smoothstep(0.5 * sc, 4.5 * sc, d_rest) * mouth.max(1.0 - smoothstep(0.0, 18.0 * sc, d_card)) } else { 0.0 };
            let cov = if d_union >= 0.5 { 0.0 } else {
                let inward = smoothstep(-2.4 * sc, -sc, d_rest);
                let dock_allow = (if d_rest >= 0.0 { mouth } else { inward * mouth }).max((1.0 - smoothstep(0.0, 2.5 * sc, d_card)) * inward);
                (0.5 - d_union).clamp(0.0, 1.0) * dock_allow
            };
            if cov <= 0.001 && shadow_allow <= 0.005 { return; }
            let bridge_op = if d_rest >= d_far { 0.0 } else { mouth * (1.0 - smoothstep(0.5 * sc, d_far, d_rest.max(0.0))) };
            let eff_op = op.max(bridge_op);
            let sh_a = if shadow_allow > 0.005 && d_union < sh_skip {
                let sd_t = sd_from_q((px - geom.tip_cx).abs() - geom.tip_hw + geom.tip_r, sqy_t, geom.tip_r);
                let sd_c = sd_from_q((px - geom.c_cx).abs() - geom.c_hw + geom.c_r, sqy_c, geom.c_r);
                let sdu = smin_poly(sd_t, sd_c, neck_k);
                if sdu >= tc.sh_reach { 0 } else if sdu <= -s_const { (0.92 * sh_s255 * eff_op * shadow_allow).round().clamp(0.0, 255.0) as u32 } else { sdf_shadow_from_d_inv(sdu, tc.inv_reach, tc.inv_tight, sh_s255 * eff_op * shadow_allow) }
            } else { 0 };
            if cov <= 0.001 { if sh_a > 0 { let idx = row + x as usize; out[idx] = over_pixel(out[idx], sh_a << 24); } return; }
            let mut surf_rgb = match tc.glows {
                Some(gl) => eval_glow_rgb(tc.bg_rgb, gl, ((px - sf.x) * inv_sf_w).clamp(0.0, 1.0), v_norm, sf.w, sf.h),
                None => tc.bg_rgb,
            };
            let rim_t = (1.0 - (d_union + rim_half).abs() * inv_rim_den).clamp(0.0, 1.0) * smoothstep(-0.45 * sc, 0.35 * sc, d_rest);
            if rim_t > 0.001 {
                let rk = (rim_t * 255.0).round() as i32;
                surf_rgb = lerp_ch((surf_rgb >> 16) & 255, bc_r, rk) << 16 | lerp_ch((surf_rgb >> 8) & 255, bc_g, rk) << 8 | lerp_ch(surf_rgb & 255, bc_b, rk);
            }
            let border_hide = if d_rest >= 0.85 * sc || d_rest <= -2.4 * sc { 0.0 } else { smoothstep(0.02 * sc, 0.45 * sc, delta) * smoothstep(-2.4 * sc, -sc, d_rest) * (1.0 - smoothstep(-0.15 * sc, 0.85 * sc, d_rest)) };
            // Smoothly ramp surface opacity from the dock's bar_opacity() at d_rest=0 to card_a at the card body.
            let body_t = 1.0 - smoothstep(0.0, 12.0 * sc, d_card.max(0.0));
            let base_a = tc.surf_a + (tc.card_a - tc.surf_a) * body_t.max(smoothstep(0.0, 12.0 * sc, d_rest.max(0.0)));
            let eff_a = (base_a * eff_op).max(255.0 * border_hide * tc.mask_boost);
            let mut fg = premul_pixel(surf_rgb, (cov * eff_a).round().clamp(0.0, 255.0) as u32);
            let inn = (0.5 - d_card - rim_w).clamp(0.0, 1.0);
            if inn > 0.001 && ca > 0 && cy_ok && let Some(cpx) = content_px {
                let cx = sx - cox;
                if cx >= 0 && cx < tw {
                    let sp = cpx[(cy_idx * tw + cx) as usize];
                    if sp >> 24 != 0 {
                        let fk = (ca as f32 * op * inn).round().clamp(0.0, 255.0) as u32;
                        fg = over_pixel(fg, scale_premul(sp, fk));
                    }
                }
            }
            let src = if sh_a == 0 { fg } else { over_pixel(sh_a << 24, fg) };
            let idx = row + x as usize;
            out[idx] = over_pixel(out[idx], src);
        };
        for x in x0..fx0.min(x1) { eval_x(out, x); }
        if fx0 < fx1 {
            if let Some(cpx) = content_px && ca > 0 && cy_ok {
                let crow = (cy_idx * tw) as usize;
                let fk = (ca as f32 * op).round().clamp(0.0, 255.0) as u32;
                let base_fg = premul_pixel(tc.bg_rgb, fg_a_const);
                for x in fx0..fx1 {
                    let sp = cpx[crow + ((bounds[0] + x) - cox) as usize];
                    let src = if sp >> 24 == 0 { solid_px } else { over_pixel(sh_a_const << 24, over_pixel(base_fg, scale_premul(sp, fk))) };
                    let idx = row + x as usize;
                    out[idx] = over_pixel(out[idx], src);
                }
            } else {
                for x in fx0..fx1 {
                    let idx = row + x as usize;
                    out[idx] = over_pixel(out[idx], solid_px);
                }
            }
            for x in fx1..x1 { eval_x(out, x); }
        }
    }
}

/// Renders only the retreating dock cap after the final notification exits (zero fonts or card DIBs).
pub(crate) unsafe fn with_cap_recoil<R>(theme: &CardTheme, scale: f32, br: DockBridge, cap: CapPose, bounds: [i32; 4], f: impl FnOnce(&[u32], i32, i32) -> R) -> R {
    let (bw, bh) = ((bounds[2] - bounds[0]).max(2), (bounds[3] - bounds[1]).max(2));
    let tc = ThemeColors::from_theme(theme, scale);
    let geom = LiquidGeom::cap_only(br, cap, scale, theme.square);
    let rim_w = if theme.square { 1.0 } else { 1.0_f32.max(scale * 0.85) };
    let (y_top, hh, rim_half, inv_rim_den, sh_s255, sc) = ((br.cy - br.dock_h * 0.5).max(bounds[1] as f32), br.dock_h.max(1.0), rim_w * 0.5, 1.0 / (rim_w * 0.5 + 0.5), tc.sh_strength * 255.0, geom.scale);
    let sh_skip = tc.sh_reach + tc.sh_dy.abs();
    SCRATCH.with_borrow_mut(|sc_buf| {
        let out = RenderScratch::prep_out(&mut sc_buf.out, bw, bh);
        for y in 0..bh {
            let py = (bounds[1] + y) as f32 + 0.5;
            let (dqy_r, dqy_t, sqy_t) = ((py - geom.dock_cy).abs() - geom.dock_hh + geom.dock_r, (py - geom.dock_cy).abs() - geom.dock_hh + geom.tip_r, (py - tc.sh_dy - geom.dock_cy).abs() - geom.dock_hh + geom.tip_r);
            let border_c = lerp_rgb(tc.rim_top, tc.rim_bot, ((py - y_top) / hh).clamp(0.0, 1.0));
            let (bc_r, bc_g, bc_b) = ((border_c >> 16) & 255, (border_c >> 8) & 255, border_c & 255);
            let row = (y * bw) as usize;
            for x in 0..bw {
                let px = (bounds[0] + x) as f32 + 0.5;
                let d_tip = sd_from_q((px - geom.tip_cx).abs() - geom.tip_hw + geom.tip_r, dqy_t, geom.tip_r);
                if d_tip >= sh_skip { continue; }
                let d_rest = sd_from_q((px - geom.dock_cx).abs() - geom.dock_hw + geom.dock_r, dqy_r, geom.dock_r);
                let delta = (d_rest - d_tip).max(0.0);
                if delta <= 0.02 * sc { continue; }
                let mouth = smoothstep(0.03 * sc, 0.55 * sc, delta);
                let shadow_allow = smoothstep(0.5 * sc, 4.5 * sc, d_rest) * mouth;
                let sh_a = if shadow_allow > 0.005 { let sdu = sd_from_q((px - geom.tip_cx).abs() - geom.tip_hw + geom.tip_r, sqy_t, geom.tip_r); if sdu >= tc.sh_reach { 0 } else { sdf_shadow_from_d_inv(sdu, tc.inv_reach, tc.inv_tight, sh_s255 * shadow_allow) } } else { 0 };
                let inward = smoothstep(-2.4 * sc, -sc, d_rest);
                let cov = (0.5 - d_tip).clamp(0.0, 1.0) * if d_rest >= 0.0 { mouth } else { inward * mouth };
                if cov <= 0.001 { if sh_a > 0 { out[row + x as usize] = sh_a << 24; } continue; }
                let mut rgb_col = tc.bg_rgb;
                let rim_t = (1.0 - (d_tip + rim_half).abs() * inv_rim_den).clamp(0.0, 1.0) * smoothstep(-0.45 * sc, 0.35 * sc, d_rest);
                if rim_t > 0.001 { let rk = (rim_t * 255.0).round() as i32; rgb_col = lerp_ch((rgb_col >> 16) & 255, bc_r, rk) << 16 | lerp_ch((rgb_col >> 8) & 255, bc_g, rk) << 8 | lerp_ch(rgb_col & 255, bc_b, rk); }
                let border_hide = smoothstep(0.02 * sc, 0.45 * sc, delta) * inward * (1.0 - smoothstep(-0.15 * sc, 0.85 * sc, d_rest));
                let fg = premul_pixel(rgb_col, (cov * tc.surf_a.max(255.0 * border_hide * tc.mask_boost)).round().clamp(0.0, 255.0) as u32);
                out[row + x as usize] = if sh_a == 0 { fg } else { ((fg >> 24) + (sh_a * (255 - (fg >> 24)) + 127) / 255).min(255) << 24 | (fg & 0x00FF_FFFF) };
            }
        }
        f(out, bw, bh)
    })
}
