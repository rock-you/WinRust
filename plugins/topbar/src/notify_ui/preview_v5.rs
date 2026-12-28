//! Headless V5 liquid dock-connection exporter (`--export-v5 <dir>`).
//! Uses the exact same `DockCapState` and `render_stack_rgba` path as production `topbar`,
//! emits 60 fps + 240 Hz slow-mo sequences, close-up theme/DPI/square/reduced stills, and real frame timings.

use super::anim::CardAnim;
use super::card::CardFonts;
use super::draw::{CardTheme, RenderCard, with_stack_rgba};
use super::liquid::{AnchorSample, DockCapState};
use super::liquid_draw::with_cap_recoil;
use super::measure::{CardMeasure, measure_card};
use super::model::{DEFAULT_TIMEOUT_MS, MAX_VISIBLE, SHOT_TIMEOUT_MS, ToastCard, ToastSource};
use super::place::{AnchorInput, BarEdge, NotifySide, PresentMode, card_width, fit_active_with_leaving, stack_rects};
use super::preview_export::{make_app_icon, make_thumb, promote_fitting_in, prune_stale, theme_of};
use super::queue::NotifyQueue;
use super::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(super) const BTNS: [(usize, &str); 12] = [
    (101, "App"), (102, "Shot OK"), (103, "Shot Fail"), (104, "Burst x4"),
    (105, "Reminder"), (106, "Battery"), (107, "Long"), (108, "Side: R/L"),
    (109, "Theme"), (110, "Mode"), (111, "Dock"), (112, "Clear All"),
];

pub(super) fn ensure_english_env() {
    let dir = std::env::temp_dir().join("winrust-notify-preview-root");
    let _ = std::fs::create_dir_all(dir.join("WinRust"));
    let _ = std::fs::write(dir.join("WinRust").join("lang.txt"), "en");
    unsafe { std::env::set_var("WINRUST_TEST_ROOT", &dir); }
    winrust_common::reload_lang();
}

struct SeqCfg<'a> {
    name: &'a str,
    theme: CardTheme,
    inp: AnchorInput,
    bounds: [i32; 4],
    hz: usize,
    total: usize,
    reduced: bool,
}

unsafe fn write_frame(path: &Path, px: &[u32], rw: i32, rh: i32, bounds: [i32; 4], pull_dx: f32, neck_k: f32) {
    let mut buf = Vec::with_capacity(24 + px.len() * 4);
    for v in [rw, rh, bounds[0], bounds[1]] {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    buf.extend_from_slice(&pull_dx.to_le_bytes());
    buf.extend_from_slice(&neck_k.to_le_bytes());
    for p in px {
        buf.extend_from_slice(&p.to_le_bytes());
    }
    let _ = std::fs::write(path, buf);
}

unsafe fn render_seq(
    dir: &Path,
    cfg: &SeqCfg<'_>,
    discord_ic: Option<HICON>,
    mail_ic: Option<HICON>,
    thumb: Option<HBITMAP>,
    mut script: impl FnMut(usize, f32, Instant, &mut NotifyQueue, &mut HashMap<u64, CardMeasure>, &mut HashMap<u64, CardAnim>, HDC, &CardFonts, i32),
    bench: bool,
) -> (Vec<f64>, Vec<(f32, f32, bool)>) {
    let sub = dir.join(cfg.name);
    let _ = std::fs::create_dir_all(&sub);
    let t0 = Instant::now();
    let mut q = NotifyQueue::new();
    let mut anims: HashMap<u64, CardAnim> = HashMap::new();
    let mut measures: HashMap<u64, CardMeasure> = HashMap::new();
    let mut dock_cap = DockCapState::new();
    let screen = GetDC(null_mut());
    if screen.is_null() { return (Vec::new(), Vec::new()); }
    let fonts = CardFonts::new(cfg.inp.scale);
    let cw = card_width(cfg.inp.work[2] - cfg.inp.work[0], cfg.inp.scale);
    let mut times = Vec::new();
    let mut trace = Vec::new();
    for f in 0..cfg.total {
        let sec = f as f32 / cfg.hz as f32;
        let now = t0 + Duration::from_secs_f32(sec);
        script(f, sec, now, &mut q, &mut measures, &mut anims, screen, &fonts, cw);
        let removed = q.remove_finished(|u, _| anims.get(&u).is_none_or(|a| a.exit_done(now, cfg.reduced)), 0);
        prune_stale(&mut measures, &mut anims, &removed);
        let ih: Vec<(i32, bool)> = q.visible.iter().map(|c| (measures.get(&c.uid).map_or(84, |m| m.height), c.leaving)).collect();
        let demoted = q.rebalance_visible(fit_active_with_leaving(cfg.inp.work, &ih, cfg.inp.scale, q.overflow_count() > 0));
        prune_stale(&mut measures, &mut anims, &demoted);
        promote_fitting_in(&mut q, &measures, cfg.inp.work, cfg.inp.scale);
        let hs: Vec<i32> = q.visible.iter().map(|c| measures.get(&c.uid).map_or(84, |m| m.height)).collect();
        let lay = stack_rects(&cfg.inp, &hs, q.overflow_count());
        for (c, sl) in q.visible.iter().zip(lay.cards.iter()) {
            match anims.get_mut(&c.uid) {
                Some(a) if c.leaving => a.retarget_exit(now, sl.seed, cfg.reduced),
                Some(a) => a.retarget_open(now, sl.target_shape, cfg.reduced),
                None => { anims.insert(c.uid, CardAnim::spawn(now, sl.seed, sl.target_shape, sl.anchor, true, cfg.reduced)); }
            }
        }
        let cap_s = q.visible.first().zip(lay.cards.first()).and_then(|(c, sl)| {
            Some(AnchorSample { uid: c.uid, shape: anims.get(&c.uid)?.sample(now).shape, target_w: sl.target_shape.w, target_gap: 10.0 * cfg.inp.scale, bridge: sl.bridge?, exiting: c.leaving })
        });
        dock_cap.update(now, cap_s, cfg.inp.scale, cfg.inp.square, cfg.reduced);
        let pose = dock_cap.pose(now, cfg.inp.scale);
        let mut moving = if q.visible.is_empty() { dock_cap.cap_only_moving(now) } else { dock_cap.is_moving(now) };
        let items: Vec<RenderCard<'_>> = q.visible.iter().zip(lay.cards.iter()).filter_map(|(c, sl)| {
            let is_shot = c.source.is_screenshot();
            let ic = if matches!(c.source, ToastSource::App { .. }) { if c.app == "Mail" { mail_ic } else { discord_ic } } else { None };
            let a = anims.get(&c.uid)?;
            moving |= a.is_moving(now);
            Some(RenderCard { card: c, frame: a.sample(now), anchor: sl.anchor, target: sl.target, bridge: sl.bridge, cap: sl.bridge.map(|_| pose), thumb: if is_shot { thumb } else { None }, app_icon: ic, measure: measures.get(&c.uid)?, hot: None, pressed: None, focused: false })
        }).collect();
        let chip = lay.chip.zip(lay.chip_clear).map(|(r, cr)| (r, cr, q.overflow_count(), false));
        let st_t = Instant::now();
        let cap_only = items.is_empty().then(|| dock_cap.active_bridge(now, cfg.inp.scale)).flatten();
        let wrote = if let Some((br, cp)) = cap_only {
            with_cap_recoil(&cfg.theme, cfg.inp.scale, br, cp, cfg.bounds, |px, rw, rh| {
                let ms = st_t.elapsed().as_secs_f64() * 1000.0;
                if bench { times.push(ms); }
                trace.push((cp.pull_dx, cp.neck_k, moving));
                write_frame(&sub.join(format!("f_{f:04}.raw")), px, rw, rh, cfg.bounds, cp.pull_dx, cp.neck_k);
            });
            true
        } else {
            with_stack_rgba(&cfg.theme, cfg.inp.scale, &items, chip, cfg.bounds, |px, rw, rh| {
                let ms = st_t.elapsed().as_secs_f64() * 1000.0;
                if bench { times.push(ms); }
                trace.push((pose.pull_dx, pose.neck_k, moving));
                write_frame(&sub.join(format!("f_{f:04}.raw")), px, rw, rh, cfg.bounds, pose.pull_dx, pose.neck_k);
            }).is_some()
        };
        if !wrote { continue; }
    }
    ReleaseDC(null_mut(), screen);
    (times, trace)
}

unsafe fn push_c(q: &mut NotifyQueue, measures: &mut HashMap<u64, CardMeasure>, anims: &mut HashMap<u64, CardAnim>, screen: HDC, fonts: &CardFonts, cw: i32, scale: f32, c: ToastCard) {
    let m = measure_card(screen, fonts, &c, cw, scale);
    let ev = q.push(c, MAX_VISIBLE);
    measures.insert(q.last_uid(), m);
    prune_stale(measures, anims, &ev);
}

fn stats(label: &str, mut ms: Vec<f64>) -> String {
    if ms.is_empty() { return format!("{label}: n=0"); }
    ms.sort_by(|a, b| a.total_cmp(b));
    let avg = ms.iter().sum::<f64>() / ms.len() as f64;
    let p95 = ms[((ms.len() as f64 * 0.95) as usize).min(ms.len() - 1)];
    format!("{label}: n={} avg={avg:.3}ms p95={p95:.3}ms max={:.3}ms", ms.len(), ms[ms.len() - 1])
}

unsafe fn save_still(dir: &Path, name: &str, theme: &CardTheme, inp: AnchorInput, bounds: [i32; 4], at_s: f32, exiting: bool, reduced: bool, discord_ic: Option<HICON>, mail_ic: Option<HICON>, thumb: Option<HBITMAP>) {
    let hz = 120usize;
    let target_f = (at_s * hz as f32).round() as usize;
    let _ = render_seq(dir, &SeqCfg { name: "_tmp", theme: *theme, inp, bounds, hz, total: target_f + 1, reduced }, discord_ic, mail_ic, thumb, |f, _, _, q, ms, an, sc, fn_, cw| {
        if f == 0 {
            let c = ToastCard::new(ToastSource::App { notif_id: 1, aumid: "Discord!App".into() }, "Discord".into(), "Alex in #winrust".into(), "Liquid dock endpoint connection.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS);
            push_c(q, ms, an, sc, fn_, cw, inp.scale, c);
        }
        if exiting && f == (0.55 * hz as f32) as usize && let Some(u) = q.visible.first().map(|c| c.uid) { let _ = q.begin_dismiss(u); }
    }, false);
    let src = dir.join("_tmp").join(format!("f_{target_f:04}.raw"));
    if let Ok(b) = std::fs::read(&src) {
        let _ = std::fs::write(dir.join(format!("{name}.raw")), b);
    }
    let _ = std::fs::remove_dir_all(dir.join("_tmp"));
}

pub(crate) unsafe fn export_v5(out_arg: &str) {
    let dir = PathBuf::from(out_arg);
    let _ = std::fs::create_dir_all(&dir);
    let (mut tok, mut gin): (usize, GdiplusStartupInput) = (0, zeroed());
    gin.GdiplusVersion = 1;
    let _ = GdiplusStartup(&mut tok, &gin, null_mut());
    let (discord_ic, mail_ic, thumb) = (make_app_icon((88, 101, 242), (255, 255, 255)), make_app_icon((14, 165, 233), (255, 255, 255)), make_thumb());
    let right_bar = AnchorInput { mon: [0, 0, 1920, 1080], work: [0, 0, 1920, 1032], bar: [600, 1016, 1320, 1068], bar_visible: true, edge: BarEdge::Bottom, mode: PresentMode::Floating, side: NotifySide::Right, scale: 1.0, square: false, dock_r: 26.0 };
    let left_bar = AnchorInput { side: NotifySide::Left, ..right_bar };
    let right_bounds = [1260, 420, 1740, 1080];
    let left_bounds = [180, 420, 660, 1080];
    let mk_discord = |n: u32| ToastCard::new(ToastSource::App { notif_id: n, aumid: "Discord!App".into() }, "Discord".into(), format!("Alex in #winrust (#{n})"), "Continuous liquid dock emergence.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS);
    let mk_shot = |n: u64| ToastCard::new(ToastSource::ScreenshotAuto { capture_id: n, copied: true, w: 1920, h: 1080, has_bmp: true }, "Screenshot".into(), "Screenshot copied".into(), "1920 × 1080 · Click to edit".into(), "22:18".into(), SHOT_TIMEOUT_MS);

    let mut perf = Vec::new();
    // 1. Right Lagoon 60 fps normal + benchmark.
    let (ms_r, tr_r) = render_seq(&dir, &SeqCfg { name: "v5_right_60fps", theme: theme_of("lagoon"), inp: right_bar, bounds: right_bounds, hz: 60, total: 180, reduced: false }, discord_ic, mail_ic, thumb, |f, _, _, q, ms, an, sc, fn_, cw| {
        if f == 0 { push_c(q, ms, an, sc, fn_, cw, 1.0, mk_discord(1)); }
        if f == 84 && let Some(u) = q.visible.first().map(|c| c.uid) { let _ = q.begin_dismiss(u); }
    }, true);
    perf.push(stats("v5_right_100dpi_all", ms_r.clone()));
    if ms_r.len() > 75 {
        perf.push(stats("v5_right_100dpi_active_bridge", ms_r[0..28].to_vec()));
        perf.push(stats("v5_right_100dpi_settled_idle", ms_r[48..80].to_vec()));
        let active_cap = tr_r[0..80].iter().filter(|(p, k, _)| *p > 0.08 || *k > 0.08).count();
        let moving_f = tr_r[0..80].iter().filter(|(_, _, m)| *m).count();
        let idle_moving = tr_r[48..80].iter().filter(|(_, _, m)| *m).count();
        let post_dismiss_active = tr_r[100..].iter().filter(|(p, _, _)| *p > 0.08).count();
        let post_dismiss_idle_moving = tr_r[140..].iter().filter(|(_, _, m)| *m).count();
        let max_p = tr_r[0..80].iter().map(|(p, _, _)| *p).fold(0.0f32, f32::max);
        let max_k = tr_r[0..80].iter().map(|(_, k, _)| *k).fold(0.0f32, f32::max);
        perf.push(format!("v5_right_pose: active_cap_frames={active_cap} moving_frames={moving_f} idle_moving_48_80={idle_moving} post_dismiss_active={post_dismiss_active} post_dismiss_idle_moving_140_end={post_dismiss_idle_moving} max_pull_dx={max_p:.2}px max_neck_k={max_k:.2}"));
    }

    // 2. Right Lagoon 240 Hz (4x slow-motion over 0.0..1.05s + dismissal 0.55s).
    let _ = render_seq(&dir, &SeqCfg { name: "v5_right_slowmo", theme: theme_of("lagoon"), inp: right_bar, bounds: right_bounds, hz: 240, total: 240, reduced: false }, discord_ic, mail_ic, thumb, |f, _, _, q, ms, an, sc, fn_, cw| {
        if f == 0 { push_c(q, ms, an, sc, fn_, cw, 1.0, mk_discord(1)); }
        if f == 120 && let Some(u) = q.visible.first().map(|c| c.uid) { let _ = q.begin_dismiss(u); }
    }, false);

    // 3. Left Oxid translucent glass 60 fps.
    let mut oxid = theme_of("oxid");
    oxid.opacity = 88;
    let _ = render_seq(&dir, &SeqCfg { name: "v5_left_oxid_60fps", theme: oxid, inp: left_bar, bounds: left_bounds, hz: 60, total: 180, reduced: false }, discord_ic, mail_ic, thumb, |f, _, _, q, ms, an, sc, fn_, cw| {
        if f == 0 { push_c(q, ms, an, sc, fn_, cw, 1.0, mk_discord(1)); }
        if f == 84 && let Some(u) = q.visible.first().map(|c| c.uid) { let _ = q.begin_dismiss(u); }
    }, false);

    // 4. Rapid consecutive + real hover-interrupted dismissal reversal 60 fps.
    let _ = render_seq(&dir, &SeqCfg { name: "v5_rapid_interrupt_60fps", theme: theme_of("lagoon"), inp: right_bar, bounds: right_bounds, hz: 60, total: 240, reduced: false }, discord_ic, mail_ic, thumb, |f, _, _, q, ms, an, sc, fn_, cw| {
        if f == 0 { push_c(q, ms, an, sc, fn_, cw, 1.0, mk_discord(1)); }
        if f == 34 && let Some(u) = q.visible.first().map(|c| c.uid) { let _ = q.begin_dismiss(u); }
        if f == 40 && let Some(u) = q.visible.first().map(|c| c.uid) { q.set_hover(Some(u)); }
        if f == 56 { q.set_hover(None); }
        if f == 72 { push_c(q, ms, an, sc, fn_, cw, 1.0, mk_shot(2)); }
        if f == 82 { push_c(q, ms, an, sc, fn_, cw, 1.0, mk_discord(3)); }
        if f == 165 { let dropped = q.dismiss_all(); prune_stale(ms, an, &dropped); }
    }, false);

    // 5. Same timestamps as backed-up V4 story sequence (direct V4 vs V5 comparison!).
    let _ = render_seq(&dir, &SeqCfg { name: "v5_story_cmp", theme: theme_of("lagoon"), inp: right_bar, bounds: [580, 380, 1740, 1080], hz: 60, total: 360, reduced: false }, discord_ic, mail_ic, thumb, |f, _, _, q, ms, an, sc, fn_, cw| {
        match f {
            0 => push_c(q, ms, an, sc, fn_, cw, 1.0, ToastCard::new(ToastSource::App { notif_id: 1, aumid: "Discord!App".into() }, "Discord".into(), "Alex in #winrust".into(), "Continuous surface emergence from the dock edge.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS)),
            52 => push_c(q, ms, an, sc, fn_, cw, 1.0, mk_shot(1)),
            122 => push_c(q, ms, an, sc, fn_, cw, 1.0, ToastCard::new(ToastSource::Reminder, "Reminder".into(), "Stand up & stretch".into(), "".into(), "22:18".into(), DEFAULT_TIMEOUT_MS)),
            138 => push_c(q, ms, an, sc, fn_, cw, 1.0, ToastCard::new(ToastSource::App { notif_id: 2, aumid: "Mail!App".into() }, "Mail".into(), "Build review complete".into(), "All checks passed cleanly.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS)),
            152 => push_c(q, ms, an, sc, fn_, cw, 1.0, ToastCard::new(ToastSource::LowBattery { pct: 12 }, "Battery".into(), "Low battery".into(), "12% left, plug in the charger".into(), "22:18".into(), DEFAULT_TIMEOUT_MS)),
            275 => { let d = q.dismiss_all(); prune_stale(ms, an, &d); }
            _ => {}
        }
    }, false);

    // 6. Close-up stills: emergence, stretch, separation, recoil, dismissal, translucent-78, oxid-left, square, 150% DPI, reduced motion.
    let sdir = dir.join("stills");
    let _ = std::fs::create_dir_all(&sdir);
    let mut t78 = theme_of("lagoon"); t78.opacity = 78;
    let mut sq = theme_of("normal"); sq.square = true;
    let sq_bar = AnchorInput { square: true, dock_r: 0.0, ..right_bar };
    let d150_bar = AnchorInput { bar: [620, 1016, 1200, 1068], scale: 1.5, dock_r: 26.0, ..right_bar };
    let d150_bounds = [1140, 420, 1880, 1080];
    save_still(&sdir, "right-emergence", &theme_of("lagoon"), right_bar, right_bounds, 0.04, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "right-stretch", &theme_of("lagoon"), right_bar, right_bounds, 0.11, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "right-separation", &theme_of("lagoon"), right_bar, right_bounds, 0.21, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "right-recoil", &theme_of("lagoon"), right_bar, right_bounds, 0.30, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "right-dismiss", &theme_of("lagoon"), right_bar, right_bounds, 0.65, true, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "right-dismiss-tail", &theme_of("lagoon"), right_bar, right_bounds, 0.83, true, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "left-oxid-stretch", &oxid, left_bar, left_bounds, 0.10, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "translucent-78", &t78, right_bar, right_bounds, 0.10, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "square-stretch", &sq, sq_bar, right_bounds, 0.10, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "dpi-150-stretch", &theme_of("win11-light"), d150_bar, d150_bounds, 0.10, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "reduced-motion", &theme_of("lagoon"), right_bar, right_bounds, 0.04, false, true, discord_ic, mail_ic, thumb);

    save_still(&sdir, "win11-dark-stretch", &theme_of("win11-dark"), right_bar, right_bounds, 0.10, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "win11-light-stretch", &theme_of("win11-light"), right_bar, right_bounds, 0.10, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "theme-lagoon-settled", &theme_of("lagoon"), right_bar, right_bounds, 0.48, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "theme-oxid-settled", &oxid, left_bar, left_bounds, 0.48, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "theme-light-settled", &theme_of("win11-light"), right_bar, right_bounds, 0.48, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "theme-dark-settled", &theme_of("win11-dark"), right_bar, right_bounds, 0.48, false, false, discord_ic, mail_ic, thumb);
    let long_bar = AnchorInput { bar: [160, 1016, 1760, 1068], ..right_bar };
    let std_bar = AnchorInput { bar: [0, 1032, 1920, 1080], mode: PresentMode::Standard, dock_r: 0.0, ..right_bar };
    save_still(&sdir, "long-dock-fallback", &theme_of("win11-dark"), long_bar, [1340, 420, 1920, 1080], 0.10, false, false, discord_ic, mail_ic, thumb);
    save_still(&sdir, "standard-mode", &theme_of("win11-dark"), std_bar, [0, 420, 520, 1080], 0.10, false, false, discord_ic, mail_ic, thumb);

    // 6b. Stacked feedback verification stills (200% DPI, dismiss hover, long localized timestamp + title).
    let dump_stack = |name: &str, th: &CardTheme, inp: AnchorInput, cards: Vec<(ToastCard, Option<HICON>, bool, Option<super::model::CardAction>)>| {
        let (sc, fnt, cw) = (GetDC(null_mut()), CardFonts::new(inp.scale), card_width(inp.work[2] - inp.work[0], inp.scale));
        let ms: Vec<CardMeasure> = cards.iter().map(|(c, ..)| measure_card(sc, &fnt, c, cw, inp.scale)).collect();
        ReleaseDC(null_mut(), sc);
        let lay = stack_rects(&inp, &ms.iter().map(|m| m.height).collect::<Vec<_>>(), 0);
        let items: Vec<RenderCard<'_>> = cards.iter().zip(ms.iter()).zip(lay.cards.iter()).map(|(((c, ic, ht, hot), m), sl)| {
            RenderCard { card: c, frame: super::anim::ShapeFrame { shape: sl.target_shape, opacity: 1.0, content_alpha: 1.0 }, anchor: sl.anchor, target: sl.target, bridge: sl.bridge, cap: None, thumb: if *ht { thumb } else { None }, app_icon: *ic, measure: m, hot: *hot, pressed: None, focused: false }
        }).collect();
        let _ = with_stack_rgba(th, inp.scale, &items, None, lay.bounds, |px, rw, rh| write_frame(&sdir.join(format!("{name}.raw")), px, rw, rh, lay.bounds, 0.0, 0.0));
    };
    let d200_bar = AnchorInput { mon: [0, 0, 3840, 2160], work: [0, 0, 3840, 2064], bar: [1200, 2032, 2640, 2136], scale: 2.0, dock_r: 52.0, ..right_bar };
    dump_stack("feedback-200dpi-stacked", &theme_of("lagoon"), d200_bar, vec![(mk_shot(1), None, true, None), (mk_discord(2), discord_ic, false, None)]);
    dump_stack("feedback-hover-close", &theme_of("lagoon"), right_bar, vec![(mk_shot(1), None, true, Some(super::model::CardAction::Dismiss)), (mk_discord(2), discord_ic, false, None)]);
    let long_ts_shot = ToastCard::new(ToastSource::ScreenshotAuto { capture_id: 7, copied: true, w: 1920, h: 1080, has_bmp: true }, "Screenshot".into(), "Screenshot copied to clipboard ready to edit".into(), "1920 × 1080 · Click to edit".into(), "10:18 PM GMT+08:00".into(), SHOT_TIMEOUT_MS);
    let long_ts_app = ToastCard::new(ToastSource::App { notif_id: 8, aumid: "Discord!App".into() }, "Very Long Notification Provider Name".into(), "Alex in #winrust".into(), "Localized timestamp spacing check.".into(), "오후 10:18 (KST)".into(), DEFAULT_TIMEOUT_MS);
    dump_stack("feedback-long-ts-title", &theme_of("win11-light"), right_bar, vec![(long_ts_shot, None, true, None), (long_ts_app, discord_ic, false, None)]);
    super::preview_bench::export_standard_stills(&sdir, discord_ic, thumb);

    // 7. 150% DPI perf measurement (active bridge).
    let (ms_150, _) = render_seq(&dir, &SeqCfg { name: "_tmp_150", theme: theme_of("win11-light"), inp: d150_bar, bounds: d150_bounds, hz: 60, total: 30, reduced: false }, discord_ic, mail_ic, thumb, |f, _, _, q, ms, an, sc, fn_, cw| {
        if f == 0 { push_c(q, ms, an, sc, fn_, cw, 1.5, mk_discord(1)); }
    }, true);
    let _ = std::fs::remove_dir_all(dir.join("_tmp_150"));
    perf.push(stats("v5_150dpi_active_bridge", ms_150));
    let _ = std::fs::write(dir.join("perf.txt"), perf.join("\n"));

    for ic in [discord_ic, mail_ic].into_iter().flatten() { DestroyIcon(ic); }
    if let Some(tb) = thumb { DeleteObject(tb); }
    windows_sys::Win32::Graphics::GdiPlus::GdiplusShutdown(tok);
}
