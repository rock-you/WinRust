//! Headless V5.4 theme-sync exporter (`--export-v5_4 <dir>`).
//! Exports real Lagoon 40% (no `.max(78)` clamp) plus Oxid, Win11 Light, and Win11 Dark
//! settled + active-bridge frames for bright/dark wallpaper contrast verification.

use super::anim::CardAnim;
use super::card::CardFonts;
use super::draw::{CardTheme, RenderCard, with_stack_rgba};
use super::liquid::{AnchorSample, DockCapState};
use super::measure::{CardMeasure, measure_card};
use super::model::{DEFAULT_TIMEOUT_MS, SHOT_TIMEOUT_MS, ToastCard, ToastSource};
use super::place::{AnchorInput, BarEdge, NotifySide, PresentMode, card_width, stack_rects};
use super::preview_export::{make_app_icon, make_thumb, theme_of};
use super::preview_v5::ensure_english_env;
use super::queue::NotifyQueue;
use super::*;
use std::path::Path;
use std::time::{Duration, Instant};

unsafe fn write_raw(path: &Path, px: &[u32], rw: i32, rh: i32, bounds: [i32; 4]) {
    let mut buf = Vec::with_capacity(24 + px.len() * 4);
    for v in [rw, rh, bounds[0], bounds[1], 0, 0] {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    for p in px {
        buf.extend_from_slice(&p.to_le_bytes());
    }
    let _ = std::fs::write(path, buf);
}

fn lagoon_40() -> CardTheme {
    let mut th = theme_of("lagoon");
    th.opacity = 40;
    th.glows = winrust_common::style::Style::Lagoon.glows();
    th
}

unsafe fn dump_scene(
    dir: &Path,
    name: &str,
    theme: &CardTheme,
    inp: AnchorInput,
    liquid_at_s: Option<f32>,
    cards: Vec<(ToastCard, Option<HICON>, Option<HBITMAP>)>,
    overflow: usize,
) {
    let screen = GetDC(null_mut());
    if screen.is_null() { return; }
    let fonts = CardFonts::new(inp.scale);
    let cw = card_width(inp.work[2] - inp.work[0], inp.scale);
    let t0 = Instant::now();
    let mut q = NotifyQueue::new();
    let mut measures: HashMap<u64, CardMeasure> = HashMap::new();
    let mut anims: HashMap<u64, CardAnim> = HashMap::new();
    let mut icons: HashMap<u64, Option<HICON>> = HashMap::new();
    let mut thumbs: HashMap<u64, Option<HBITMAP>> = HashMap::new();
    for (c, ic, th) in cards {
        let m = measure_card(screen, &fonts, &c, cw, inp.scale);
        let _ = q.push(c, 4);
        if let Some(last) = q.visible.first() {
            measures.insert(last.uid, m);
            icons.insert(last.uid, ic);
            thumbs.insert(last.uid, th);
        }
    }
    q.dropped_overflow = overflow;
    let hs: Vec<i32> = q.visible.iter().map(|c| measures[&c.uid].height).collect();
    let lay = stack_rects(&inp, &hs, q.overflow_count());
    let reduced = liquid_at_s.is_none();
    for (c, sl) in q.visible.iter().zip(lay.cards.iter()) {
        anims.insert(c.uid, CardAnim::spawn(t0, sl.seed, sl.target_shape, sl.anchor, inp.mode == PresentMode::Floating, reduced));
    }
    let mut dock_cap = DockCapState::new();
    let mut now = t0;
    if let Some(at_s) = liquid_at_s {
        let steps = (at_s * 120.0).round() as usize;
        for i in 0..=steps {
            now = t0 + Duration::from_secs_f32(i as f32 / 120.0);
            if let (Some(c), Some(sl)) = (q.visible.first(), lay.cards.first()) && let Some(br) = sl.bridge {
                let s = AnchorSample { uid: c.uid, shape: anims[&c.uid].sample(now).shape, target_w: sl.target_shape.w, target_gap: 10.0 * inp.scale, bridge: br, exiting: false };
                dock_cap.update(now, Some(s), inp.scale, inp.square, false);
            }
        }
    }
    let cap_pose = dock_cap.pose(now, inp.scale);
    let items: Vec<RenderCard<'_>> = q.visible.iter().zip(lay.cards.iter()).map(|(c, sl)| {
        RenderCard {
            card: c, frame: anims[&c.uid].sample(now), anchor: sl.anchor, target: sl.target,
            bridge: if liquid_at_s.is_some() { sl.bridge } else { None },
            cap: if liquid_at_s.is_some() { sl.bridge.map(|_| cap_pose) } else { None },
            thumb: thumbs[&c.uid], app_icon: icons[&c.uid], measure: &measures[&c.uid],
            hot: None, pressed: None, focused: false,
        }
    }).collect();
    let chip = lay.chip.zip(lay.chip_clear).map(|(r, cr)| (r, cr, q.overflow_count(), false));
    let _ = with_stack_rgba(theme, inp.scale, &items, chip, lay.bounds, |px, rw, rh| {
        write_raw(&dir.join(format!("{name}.raw")), px, rw, rh, lay.bounds);
    });
    ReleaseDC(null_mut(), screen);
}

pub(super) unsafe fn export_v5_4(dir_s: &str) {
    ensure_english_env();
    let (mut tok, mut inp_g): (usize, GdiplusStartupInput) = (0, zeroed());
    inp_g.GdiplusVersion = 1;
    let _ = GdiplusStartup(&mut tok, &inp_g, null_mut());
    let dir = Path::new(dir_s);
    let _ = std::fs::create_dir_all(dir);
    let discord_ic = make_app_icon((0x58, 0x65, 0xF2), (255, 255, 255));
    let thumb = make_thumb();
    let inp = AnchorInput { mon: [0, 0, 1920, 1080], work: [0, 0, 1920, 1080], bar: [446, 1016, 1474, 1072], bar_visible: true, edge: BarEdge::Bottom, mode: PresentMode::Floating, side: NotifySide::Right, scale: 1.0, square: false, dock_r: 28.0 };
    let pair = || vec![
        (ToastCard::new(ToastSource::App { notif_id: 1, aumid: "Discord!App".into() }, "Discord".into(), "Alex in #winrust".into(), "Lagoon 40% opacity synced directly to bar.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS), discord_ic, None),
        (ToastCard::new(ToastSource::ScreenshotAuto { capture_id: 2, copied: true, w: 1920, h: 1080, has_bmp: true }, "Screenshot".into(), "Screenshot copied".into(), "1920 × 1080 · Click to edit".into(), "22:18".into(), SHOT_TIMEOUT_MS), None, thumb),
    ];
    let l40 = lagoon_40();
    let l94 = theme_of("lagoon");
    dump_scene(dir, "lagoon40-settled", &l40, inp, None, pair(), 1);
    dump_scene(dir, "lagoon40-bridge", &l40, inp, Some(0.11), vec![pair().remove(0)], 0);
    dump_scene(dir, "lagoon94-settled", &l94, inp, None, pair(), 1);
    dump_scene(dir, "oxid-settled", &theme_of("oxid"), inp, None, pair(), 1);
    dump_scene(dir, "win11-light-settled", &theme_of("win11-light"), inp, None, pair(), 1);
    dump_scene(dir, "win11-dark-settled", &theme_of("win11-dark"), inp, None, pair(), 1);
    if let Some(h) = discord_ic { DestroyIcon(h); }
    if let Some(h) = thumb { DeleteObject(h); }
}
