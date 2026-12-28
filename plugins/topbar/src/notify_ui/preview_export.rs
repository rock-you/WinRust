//! Headless English-language still and 60 fps sequence exporter driven by `notify-preview --export-v4 <dir>`.

use super::anim::{CardAnim, ShapeFrame};
use super::card::CardFonts;
use super::draw::{CardTheme, RenderCard, render_stack_rgba};
use super::measure::{CardMeasure, measure_card};
use super::model::{CardAction, DEFAULT_TIMEOUT_MS, MAX_VISIBLE, SHOT_TIMEOUT_MS, ToastCard, ToastSource};
use super::place::{AnchorInput, BarEdge, NotifySide, PresentMode, card_width, fit_active_with_leaving, fit_visible_count, stack_rects};
use super::queue::NotifyQueue;
use super::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Removes stale cached measurements and animations for cards that were evicted or expired.
pub(super) fn prune_stale(measures: &mut HashMap<u64, CardMeasure>, anims: &mut HashMap<u64, CardAnim>, removed: &[ToastCard]) {
    for c in removed {
        measures.remove(&c.uid);
        anims.remove(&c.uid);
    }
}

/// Promotes pending cards only when their measured height fits alongside all visible (including leaving) cards.
pub(super) fn promote_fitting_in(q: &mut NotifyQueue, measures: &HashMap<u64, CardMeasure>, work: [i32; 4], scale: f32) {
    while q.visible.len() < MAX_VISIBLE {
        let Some(next) = q.pending.front() else { break };
        let next_h = measures.get(&next.uid).map_or(96, |m| m.height);
        let mut trial: Vec<(i32, bool)> = q.visible.iter().map(|c| (measures.get(&c.uid).map_or(96, |m| m.height), c.leaving)).collect();
        let active_after = trial.iter().filter(|(_, l)| !*l).count() + 1;
        trial.push((next_h, false));
        let still_overflow = q.pending.len() > 1 || q.dropped_overflow > 0;
        if fit_active_with_leaving(work, &trial, scale, still_overflow) >= active_after {
            q.promote(active_after);
        } else {
            break;
        }
    }
}

/// Simulates successful body-click activation without launching external apps or opening editors.
pub(super) fn body_click_dismisses(src: &ToastSource) -> bool {
    matches!(src, ToastSource::App { .. } | ToastSource::ScreenshotAuto { has_bmp: true, .. } | ToastSource::ScreenshotSaved { .. })
}

pub(super) fn mk_demo_card(n: u32, id: usize) -> ToastCard {
    let tm = clock::short_time_now();
    match id {
        102 => ToastCard::new(ToastSource::ScreenshotAuto { capture_id: n as u64, copied: true, w: 1920, h: 1080, has_bmp: true }, "Screenshot".into(), "Screenshot copied".into(), "1920 × 1080 · Click to edit".into(), tm, SHOT_TIMEOUT_MS),
        103 => ToastCard::new(ToastSource::ScreenshotAuto { capture_id: n as u64, copied: false, w: 1280, h: 720, has_bmp: true }, "Screenshot".into(), "Could not copy screenshot to clipboard".into(), "1280 × 720 · Retry available".into(), tm, SHOT_TIMEOUT_MS),
        105 => ToastCard::new(ToastSource::Reminder, "Reminder".into(), "Stand up & stretch".into(), "".into(), tm, DEFAULT_TIMEOUT_MS),
        106 => ToastCard::new(ToastSource::LowBattery { pct: 12 }, "Battery".into(), "Low battery".into(), "12% left, plug in the charger".into(), tm, DEFAULT_TIMEOUT_MS),
        107 => ToastCard::new(ToastSource::App { notif_id: n, aumid: "Mail!App".into() }, "Mail".into(), "Build review complete".into(), "The updated notification layout aligns icons, metadata, titles, body text, and action buttons consistently across every theme.\nClick More to expand or collapse details.".into(), tm, DEFAULT_TIMEOUT_MS),
        _ => ToastCard::new(ToastSource::App { notif_id: n, aumid: "Discord!App".into() }, "Discord".into(), format!("Alex in #winrust (#{n})"), "Continuous dock emergence with zero countdown clutter.".into(), tm, DEFAULT_TIMEOUT_MS),
    }
}

pub(super) fn blit_premul(dst: &mut [u32], cw: i32, ch: i32, px: &[u32], rw: i32, rh: i32, ox: i32, oy: i32) {
    for y in 0..rh {
        let dy = oy + y;
        if dy < 0 || dy >= ch { continue; }
        for x in 0..rw {
            let dx = ox + x;
            if dx < 0 || dx >= cw { continue; }
            let s = px[(y * rw + x) as usize];
            let sa = s >> 24;
            if sa == 0 { continue; }
            let bg = dst[(dy * cw + dx) as usize];
            let inv = 255 - sa;
            let r = ((s >> 16) & 255) + (((bg >> 16) & 255) * inv + 127) / 255;
            let g = ((s >> 8) & 255) + (((bg >> 8) & 255) * inv + 127) / 255;
            let b = (s & 255) + ((bg & 255) * inv + 127) / 255;
            dst[(dy * cw + dx) as usize] = 0xFF00_0000 | r.min(255) << 16 | g.min(255) << 8 | b.min(255);
        }
    }
}

pub(super) fn theme_of(key: &str) -> CardTheme {
    match key {
        "lagoon" => CardTheme { bg: rgb(6, 30, 34), line: rgb(24, 74, 80), hover: rgb(12, 48, 54), accent: rgb(45, 212, 191), on_accent: rgb(6, 30, 34), text: rgb(226, 250, 247), dim: rgb(128, 176, 178), good: winrust_common::style::GOOD, warn: winrust_common::style::WARN, bad: winrust_common::style::BAD, square: false, glass: false, light: false, opacity: 94, glows: winrust_common::style::Style::Lagoon.glows() },
        "oxid" => CardTheme { bg: rgb(22, 22, 26), line: rgb(72, 72, 80), hover: rgb(44, 44, 52), accent: rgb(10, 132, 255), on_accent: rgb(255, 255, 255), text: rgb(246, 246, 250), dim: rgb(172, 172, 182), good: winrust_common::style::GOOD, warn: winrust_common::style::WARN, bad: winrust_common::style::BAD, square: false, glass: true, light: false, opacity: 94, glows: None },
        "normal" => CardTheme { bg: rgb(24, 26, 32), line: rgb(56, 62, 76), hover: rgb(38, 42, 52), accent: rgb(96, 165, 250), on_accent: rgb(8, 16, 28), text: rgb(236, 240, 248), dim: rgb(156, 164, 182), good: winrust_common::style::GOOD, warn: winrust_common::style::WARN, bad: winrust_common::style::BAD, square: false, glass: false, light: false, opacity: 95, glows: None },
        "win11-light" => CardTheme { bg: rgb(246, 246, 248), line: rgb(206, 208, 214), hover: rgb(232, 234, 240), accent: rgb(0, 103, 192), on_accent: rgb(255, 255, 255), text: rgb(24, 24, 28), dim: rgb(98, 102, 112), good: rgb(16, 132, 72), warn: rgb(194, 120, 3), bad: rgb(196, 43, 28), square: false, glass: false, light: true, opacity: 97, glows: None },
        _ => CardTheme { bg: rgb(32, 32, 32), line: rgb(62, 62, 66), hover: rgb(48, 48, 52), accent: rgb(96, 205, 255), on_accent: rgb(8, 18, 24), text: rgb(255, 255, 255), dim: rgb(186, 186, 192), good: winrust_common::style::GOOD, warn: winrust_common::style::WARN, bad: winrust_common::style::BAD, square: false, glass: false, light: false, opacity: 95, glows: None },
    }
}

unsafe fn make_dib(w: i32, h: i32, fill: impl FnOnce(&mut [u32])) -> Option<HBITMAP> {
    let len = (w > 0 && h > 0).then(|| (w as usize).checked_mul(h as usize)).flatten()?;
    let screen = GetDC(null_mut());
    if screen.is_null() { return None; }
    let dc = CreateCompatibleDC(screen);
    if dc.is_null() { ReleaseDC(null_mut(), screen); return None; }
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
    let mut bits: *mut std::ffi::c_void = null_mut();
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        if !bmp.is_null() { DeleteObject(bmp); }
        DeleteDC(dc); ReleaseDC(null_mut(), screen);
        return None;
    }
    fill(std::slice::from_raw_parts_mut(bits as *mut u32, len));
    DeleteDC(dc); ReleaseDC(null_mut(), screen);
    Some(bmp)
}

pub(super) unsafe fn make_app_icon(bg_rgb: (u8, u8, u8), fg_rgb: (u8, u8, u8)) -> Option<HICON> {
    let sz = 32i32;
    let color_bmp = make_dib(sz, sz, |px| {
        let c = (sz as f32 - 1.0) * 0.5;
        for y in 0..sz {
            for x in 0..sz {
                let (fx, fy) = (x as f32 - c, y as f32 - c);
                let d_box = (fx.abs() - 10.0).max(0.0).hypot((fy.abs() - 10.0).max(0.0)) + (fx.abs() - 10.0).max(fy.abs() - 10.0).min(0.0);
                let cov = (5.0 - d_box).clamp(0.0, 1.0);
                let dot = ((fx * fx + fy * fy).sqrt() < 5.5) && (fx + 2.2).hypot(fy + 1.0) >= 1.8 && (fx - 2.2).hypot(fy + 1.0) >= 1.8;
                let col = if dot { fg_rgb } else { bg_rgb };
                let a = (cov * 255.0).round() as u32;
                px[(y * sz + x) as usize] = a << 24 | ((col.0 as u32) * a / 255) << 16 | ((col.1 as u32) * a / 255) << 8 | ((col.2 as u32) * a / 255);
            }
        }
    })?;
    let mask_bmp = CreateBitmap(sz, sz, 1, 1, null());
    if mask_bmp.is_null() { DeleteObject(color_bmp); return None; }
    let ii = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask_bmp, hbmColor: color_bmp };
    let hi = CreateIconIndirect(&ii);
    DeleteObject(color_bmp);
    DeleteObject(mask_bmp);
    (!hi.is_null()).then_some(hi)
}

pub(super) unsafe fn make_thumb() -> Option<HBITMAP> {
    let (w, h) = (320i32, 180i32);
    make_dib(w, h, |px| {
        for y in 0..h {
            for x in 0..w {
                let ty = y as f32 / h as f32;
                let (mut r, mut g, mut b) = ((18.0 + ty * 34.0) as u32, (38.0 + ty * 66.0) as u32, (62.0 + ty * 58.0) as u32);
                if x > 42 && x < 278 && y > 30 && y < 148 {
                    (r, g, b) = (26, 36, 48);
                    if y < 44 { (r, g, b) = (44, 62, 78); }
                    if x > 62 && x < 168 && y > 62 && y < 78 { (r, g, b) = (45, 212, 191); }
                    if x > 62 && x < 236 && y > 92 && y < 104 { (r, g, b) = (96, 134, 158); }
                    if x > 62 && x < 194 && y > 114 && y < 124 { (r, g, b) = (74, 108, 128); }
                }
                px[(y * w + x) as usize] = 0xFF00_0000 | r << 16 | g << 8 | b;
            }
        }
    })
}

unsafe fn write_raw(path: &Path, theme: &CardTheme, inp: AnchorInput, cards: &[(ToastCard, Option<HICON>, bool, Option<CardAction>, Option<CardAction>)], overflow: usize, thumb: Option<HBITMAP>) {
    let screen = GetDC(null_mut());
    let fonts = CardFonts::new(inp.scale);
    let w = card_width(inp.work[2] - inp.work[0], inp.scale);
    let measures: Vec<CardMeasure> = cards.iter().map(|(c, ..)| measure_card(screen, &fonts, c, w, inp.scale)).collect();
    ReleaseDC(null_mut(), screen);
    let heights: Vec<i32> = measures.iter().map(|m| m.height).collect();
    let lay = stack_rects(&inp, &heights, overflow);
    let items: Vec<RenderCard<'_>> = cards.iter().zip(measures.iter()).zip(lay.cards.iter()).map(|(((c, icon, has_thumb, hot, pressed), m), slot)| {
        RenderCard { card: c, frame: ShapeFrame { shape: slot.target_shape, opacity: 1.0, content_alpha: 1.0 }, anchor: slot.anchor, target: slot.target, bridge: slot.bridge, cap: None, thumb: if *has_thumb { thumb } else { None }, app_icon: *icon, measure: m, hot: *hot, pressed: *pressed, focused: false }
    }).collect();
    let chip = lay.chip.zip(lay.chip_clear).map(|(r, cr)| (r, cr, overflow, false));
    let (px, rw, rh) = render_stack_rgba(theme, inp.scale, &items, chip, lay.bounds).expect("render");
    let mut buf = Vec::with_capacity(40 + px.len() * 4);
    for v in [rw, rh, lay.bounds[0], lay.bounds[1], lay.bounds[2], lay.bounds[3], inp.bar[0], inp.bar[1], inp.bar[2], inp.bar[3]] { buf.extend_from_slice(&v.to_le_bytes()); }
    for p in px { buf.extend_from_slice(&p.to_le_bytes()); }
    std::fs::write(path, buf).expect("write raw");
}

unsafe fn export_60fps_story(dir: &Path, theme: &CardTheme, inp: AnchorInput, discord_ic: Option<HICON>, mail_ic: Option<HICON>, thumb: Option<HBITMAP>) {
    let adir = dir.join("anim_60fps");
    let _ = std::fs::create_dir_all(&adir);
    let t0 = Instant::now();
    let mut q = NotifyQueue::new();
    let mut anims: HashMap<u64, CardAnim> = HashMap::new();
    let mut measures: HashMap<u64, CardMeasure> = HashMap::new();
    let screen = GetDC(null_mut());
    let fonts = CardFonts::new(inp.scale);
    let cw = card_width(inp.work[2] - inp.work[0], inp.scale);
    let add = |q: &mut NotifyQueue, measures: &mut HashMap<u64, CardMeasure>, anims: &mut HashMap<u64, CardAnim>, c: ToastCard| {
        let m = measure_card(screen, &fonts, &c, cw, inp.scale);
        let evicted = q.push(c, MAX_VISIBLE);
        measures.insert(q.last_uid(), m);
        prune_stale(measures, anims, &evicted);
    };
    let fixed_bounds = [580, 380, 1740, 1080];
    let mut dock_cap = super::liquid::DockCapState::new();
    let total_frames = 360usize; // 6.0 s @ 60 fps
    for f in 0..total_frames {
        let sec = f as f32 / 60.0;
        let now = t0 + Duration::from_secs_f32(sec);
        match f {
            0 => add(&mut q, &mut measures, &mut anims, ToastCard::new(ToastSource::App { notif_id: 1, aumid: "Discord!App".into() }, "Discord".into(), "Alex in #winrust".into(), "Continuous surface emergence from the dock edge.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS)),
            52 => add(&mut q, &mut measures, &mut anims, ToastCard::new(ToastSource::ScreenshotAuto { capture_id: 1, copied: true, w: 1920, h: 1080, has_bmp: true }, "Screenshot".into(), "Screenshot copied".into(), "1920 × 1080 · Click to edit".into(), "22:18".into(), SHOT_TIMEOUT_MS)),
            122 => add(&mut q, &mut measures, &mut anims, ToastCard::new(ToastSource::Reminder, "Reminder".into(), "Stand up & stretch".into(), "".into(), "22:18".into(), DEFAULT_TIMEOUT_MS)),
            138 => add(&mut q, &mut measures, &mut anims, ToastCard::new(ToastSource::App { notif_id: 2, aumid: "Mail!App".into() }, "Mail".into(), "Build review complete".into(), "All checks passed cleanly.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS)),
            152 => add(&mut q, &mut measures, &mut anims, ToastCard::new(ToastSource::LowBattery { pct: 12 }, "Battery".into(), "Low battery".into(), "12% left, plug in the charger".into(), "22:18".into(), DEFAULT_TIMEOUT_MS)),
            275 => { let dropped = q.dismiss_all(); prune_stale(&mut measures, &mut anims, &dropped); }
            _ => {}
        }
        let removed = q.remove_finished(|u, _| anims.get(&u).is_none_or(|a| a.exit_done(now, false)), 0);
        prune_stale(&mut measures, &mut anims, &removed);
        let items_h: Vec<(i32, bool)> = q.visible.iter().map(|c| (measures.get(&c.uid).map_or(84, |m| m.height), c.leaving)).collect();
        let demoted = q.rebalance_visible(fit_active_with_leaving(inp.work, &items_h, inp.scale, q.overflow_count() > 0));
        prune_stale(&mut measures, &mut anims, &demoted);
        promote_fitting_in(&mut q, &measures, inp.work, inp.scale);
        let hs: Vec<i32> = q.visible.iter().map(|c| measures.get(&c.uid).map_or(84, |m| m.height)).collect();
        let lay = stack_rects(&inp, &hs, q.overflow_count());
        for (c, sl) in q.visible.iter().zip(lay.cards.iter()) {
            match anims.get_mut(&c.uid) {
                Some(a) if c.leaving => a.retarget_exit(now, sl.seed, false),
                Some(a) => a.retarget_open(now, sl.target_shape, false),
                None => { anims.insert(c.uid, CardAnim::spawn(now, sl.seed, sl.target_shape, sl.anchor, true, false)); }
            }
        }
        let cap_s = q.visible.first().zip(lay.cards.first()).and_then(|(c, sl)| Some(super::liquid::AnchorSample { uid: c.uid, shape: anims.get(&c.uid)?.sample(now).shape, target_w: sl.target_shape.w, target_gap: 10.0 * inp.scale, bridge: sl.bridge?, exiting: c.leaving }));
        dock_cap.update(now, cap_s, inp.scale, inp.square, false);
        let cap_pose = dock_cap.pose(now, inp.scale);
        let hover_edit = (205..265).contains(&f);
        let press_edit = (230..248).contains(&f);
        let items: Vec<RenderCard<'_>> = q.visible.iter().zip(lay.cards.iter()).filter_map(|(c, sl)| {
            let is_shot = c.source.is_screenshot();
            let ic = if matches!(c.source, ToastSource::App { .. }) { if c.app == "Mail" { mail_ic } else { discord_ic } } else { None };
            Some(RenderCard { card: c, frame: anims.get(&c.uid)?.sample(now), anchor: sl.anchor, target: sl.target, bridge: sl.bridge, cap: sl.bridge.map(|_| cap_pose), thumb: if is_shot { thumb } else { None }, app_icon: ic, measure: measures.get(&c.uid)?, hot: (is_shot && hover_edit).then_some(CardAction::EditShot), pressed: (is_shot && press_edit).then_some(CardAction::EditShot), focused: false })
        }).collect();
        let chip = lay.chip.zip(lay.chip_clear).map(|(r, cr)| (r, cr, q.overflow_count(), false));
        let (px, rw, rh) = render_stack_rgba(theme, inp.scale, &items, chip, fixed_bounds).expect("frame");
        let mut buf = Vec::with_capacity(16 + px.len() * 4);
        for v in [rw, rh, fixed_bounds[0], fixed_bounds[1]] { buf.extend_from_slice(&v.to_le_bytes()); }
        for p in px { buf.extend_from_slice(&p.to_le_bytes()); }
        std::fs::write(adir.join(format!("f_{f:04}.raw")), buf).expect("frame write");
    }
    ReleaseDC(null_mut(), screen);
}

pub(crate) unsafe fn export_all(out_arg: &str) {
    let dir = PathBuf::from(out_arg);
    let _ = std::fs::create_dir_all(&dir);
    let (mut tok, mut gin): (usize, GdiplusStartupInput) = (0, zeroed());
    gin.GdiplusVersion = 1;
    let _ = GdiplusStartup(&mut tok, &gin, null_mut());
    let discord_ic = make_app_icon((88, 101, 242), (255, 255, 255));
    let mail_ic = make_app_icon((14, 165, 233), (255, 255, 255));
    let thumb = make_thumb();
    let mk_pair = |hot: Option<CardAction>, press: Option<CardAction>| {
        let shot = ToastCard::new(ToastSource::ScreenshotAuto { capture_id: 1, copied: true, w: 1920, h: 1080, has_bmp: true }, "Screenshot".into(), "Screenshot copied".into(), "1920 × 1080 · Click to edit".into(), "22:18".into(), SHOT_TIMEOUT_MS);
        let msg = ToastCard::new(ToastSource::App { notif_id: 1, aumid: "Discord!App".into() }, "Discord".into(), "Alex in #winrust".into(), "Side emergence aligns cleanly with the dock.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS);
        vec![(shot, None, true, hot, press), (msg, discord_ic, false, None, None)]
    };
    let short_bar = AnchorInput { mon: [0, 0, 1920, 1080], work: [0, 0, 1920, 1032], bar: [600, 1016, 1320, 1068], bar_visible: true, edge: BarEdge::Bottom, mode: PresentMode::Floating, side: NotifySide::Right, scale: 1.0, square: false, dock_r: 26.0 };
    let short_left = AnchorInput { side: NotifySide::Left, ..short_bar };
    let long_bar = AnchorInput { bar: [160, 1016, 1760, 1068], ..short_bar };
    let std_bar = AnchorInput { bar: [0, 1032, 1920, 1080], mode: PresentMode::Standard, dock_r: 0.0, ..short_bar };

    write_raw(&dir.join("right-short.raw"), &theme_of("lagoon"), short_bar, &mk_pair(None, None), 1, thumb);
    write_raw(&dir.join("left-short.raw"), &theme_of("oxid"), short_left, &mk_pair(None, None), 1, thumb);
    write_raw(&dir.join("right-fallback.raw"), &theme_of("win11-dark"), long_bar, &mk_pair(None, None), 2, thumb);
    write_raw(&dir.join("standard.raw"), &theme_of("win11-dark"), std_bar, &mk_pair(None, None), 0, thumb);
    write_raw(&dir.join("hover-pressed.raw"), &theme_of("lagoon"), short_bar, &mk_pair(Some(CardAction::EditShot), Some(CardAction::EditShot)), 1, thumb);

    let showcase = || {
        let shot_ok = ToastCard::new(ToastSource::ScreenshotAuto { capture_id: 1, copied: true, w: 1920, h: 1080, has_bmp: true }, "Screenshot".into(), "Screenshot copied".into(), "1920 × 1080\nClick to edit".into(), "22:18".into(), SHOT_TIMEOUT_MS);
        let shot_fail = ToastCard::new(ToastSource::ScreenshotAuto { capture_id: 2, copied: false, w: 1280, h: 720, has_bmp: true }, "Screenshot".into(), "Could not copy screenshot to clipboard".into(), "1280 × 720 · Retry available".into(), "22:17".into(), SHOT_TIMEOUT_MS);
        let compact = ToastCard::new(ToastSource::Reminder, "Reminder".into(), "Stand up & stretch".into(), "".into(), "22:15".into(), DEFAULT_TIMEOUT_MS);
        let app = ToastCard::new(ToastSource::App { notif_id: 3, aumid: "Discord!App".into() }, "Discord".into(), "Alex in #winrust".into(), "Aligned icons, metadata, titles, body text, and action pills.".into(), "22:14".into(), DEFAULT_TIMEOUT_MS);
        vec![(shot_ok, None, true, None, None), (shot_fail, None, true, None, None), (compact, None, false, None, None), (app, discord_ic, false, None, None)]
    };
    for tkey in ["lagoon", "oxid", "normal", "win11-light", "win11-dark"] {
        write_raw(&dir.join(format!("theme-{tkey}.raw")), &theme_of(tkey), short_bar, &showcase(), 3, thumb);
    }
    for (lbl, sc, bl, br) in [("100", 1.0f32, 600, 1320), ("125", 1.25, 620, 1260), ("150", 1.5, 660, 1200)] {
        let inp = AnchorInput { mon: [0, 0, 1920, 1080], work: [0, 0, 1920, 1032], bar: [bl, 1016, br, 1068], bar_visible: true, edge: BarEdge::Bottom, mode: PresentMode::Floating, side: NotifySide::Right, scale: sc, square: false, dock_r: 26.0 };
        write_raw(&dir.join(format!("dpi-{lbl}.raw")), &theme_of("win11-light"), inp, &mk_pair(None, None), 2, thumb);
    }
    let inp_720 = AnchorInput { mon: [0, 0, 1280, 720], work: [0, 0, 1280, 648], bar: [340, 652, 940, 708], bar_visible: true, edge: BarEdge::Bottom, mode: PresentMode::Floating, side: NotifySide::Right, scale: 1.5, square: false, dock_r: 28.0 };
    let sh = showcase();
    let screen = GetDC(null_mut());
    let fonts = CardFonts::new(1.5);
    let w720 = card_width(inp_720.work[2] - inp_720.work[0], 1.5);
    let hs720: Vec<i32> = sh.iter().map(|(c, ..)| measure_card(screen, &fonts, c, w720, 1.5).height).collect();
    ReleaseDC(null_mut(), screen);
    let keep720 = fit_visible_count(inp_720.work, &hs720, 1.5, false);
    write_raw(&dir.join("fit-720p-150dpi.raw"), &theme_of("lagoon"), inp_720, &sh[..keep720], sh.len() - keep720, thumb);
    let narrow_inp = AnchorInput { mon: [0, 0, 268, 420], work: [0, 0, 268, 380], bar: [0, 380, 268, 420], bar_visible: true, edge: BarEdge::Bottom, mode: PresentMode::Standard, side: NotifySide::Right, scale: 1.0, square: false, dock_r: 0.0 };
    let wrap_card = ToastCard::new(ToastSource::ScreenshotSaved { path: PathBuf::from("shot.png"), size: "1.4 MB".into(), video: false }, "Screenshot".into(), "Screenshot saved".into(), "1920 × 1080 · 1.4 MB".into(), "22:18".into(), SHOT_TIMEOUT_MS);
    write_raw(&dir.join("wrapped-buttons.raw"), &theme_of("win11-light"), narrow_inp, &[(wrap_card, None, true, None, None)], 0, thumb);

    let mut long_de = ToastCard::new(ToastSource::App { notif_id: 10, aumid: "Mail!App".into() }, "Benachrichtigungen".into(), "Bildschirmfoto konnte nicht kopiert werden".into(), "Die automatische Synchronisierung wurde erfolgreich abgeschlossen. Öffnen Sie die Einstellungen, um weitere Details zu prüfen.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS);
    long_de.expanded = true;
    let tw = ToastCard::new(ToastSource::App { notif_id: 11, aumid: "Discord!App".into() }, "Discord".into(), "新訊息來自 #winrust".into(), "動態卡片高度會依照實際文字自動調整，不會重疊或留白。".into(), "22:17".into(), DEFAULT_TIMEOUT_MS);
    let ru = ToastCard::new(ToastSource::App { notif_id: 12, aumid: "Mail!App".into() }, "Почта".into(), "Обновление готово к проверке".into(), "Проверена вёрстка длинных русских строк и кнопок действий.".into(), "22:16".into(), DEFAULT_TIMEOUT_MS);
    let en = ToastCard::new(ToastSource::LowBattery { pct: 12 }, "Battery".into(), "Low battery".into(), "12% left, plug in the charger".into(), "22:15".into(), DEFAULT_TIMEOUT_MS);
    write_raw(&dir.join("multilingual.raw"), &theme_of("lagoon"), short_bar, &[(en, None, false, None, None), (ru, mail_ic, false, None, None), (tw, discord_ic, false, None, None), (long_de, mail_ic, false, None, None)], 4, thumb);

    export_60fps_story(&dir, &theme_of("lagoon"), short_bar, discord_ic, mail_ic, thumb);
    if let Some(ic) = discord_ic { DestroyIcon(ic); }
    if let Some(ic) = mail_ic { DestroyIcon(ic); }
    if let Some(tb) = thumb { DeleteObject(tb); }
    windows_sys::Win32::Graphics::GdiPlus::GdiplusShutdown(tok);
}
