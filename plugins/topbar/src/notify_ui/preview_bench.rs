//! Release/debug multi-DPI frame-time benchmark driven by `notify-preview --bench-v5 <path>`.
//! Measures active-bridge, settled-idle, cap-only recoil, and full-sequence timings at 100/125/150/200% DPI.

use super::anim::CardAnim;
use super::card::CardFonts;
use super::draw::{RenderCard, with_stack_rgba};
use super::liquid::{AnchorSample, DockCapState, LiquidGeom};
use super::liquid_draw::with_cap_recoil;
use super::measure::{CardMeasure, measure_card};
use super::model::{DEFAULT_TIMEOUT_MS, MAX_VISIBLE, ToastCard, ToastSource};
use super::place::{AnchorInput, BarEdge, NotifySide, PresentMode, card_width, fit_active_with_leaving, stack_rects};
use super::preview_export::{make_app_icon, make_thumb, prune_stale, theme_of};
use super::preview_v5::ensure_english_env;
use super::queue::NotifyQueue;
use super::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn stats(label: &str, mut ms: Vec<f64>) -> String {
    if ms.is_empty() { return format!("{label}: n=0"); }
    ms.sort_by(|a, b| a.total_cmp(b));
    let avg = ms.iter().sum::<f64>() / ms.len() as f64;
    let p95 = ms[((ms.len() as f64 * 0.95) as usize).min(ms.len() - 1)];
    format!("{label}: n={} avg={avg:.3}ms p95={p95:.3}ms max={:.3}ms", ms.len(), ms[ms.len() - 1])
}

struct HiddenLayered {
    hwnd: HWND,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl HiddenLayered {
    unsafe fn new() -> Option<Self> {
        let hi = GetModuleHandleW(null());
        let cls = wide("topbar_notify_bench");
        let wc = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: hi, lpszClassName: cls.as_ptr(), ..zeroed() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, cls.as_ptr(), wide("").as_ptr(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null());
        (!hwnd.is_null()).then_some(Self { hwnd, dc: null_mut(), bmp: null_mut(), old: null_mut(), bits: null_mut(), w: 0, h: 0 })
    }

    unsafe fn present(&mut self, px: &[u32], w: i32, h: i32, x: i32, y: i32) -> bool {
        let screen = GetDC(null_mut());
        if screen.is_null() { return false; }
        if self.w != w || self.h != h || self.bmp.is_null() {
            if !self.bmp.is_null() { SelectObject(self.dc, self.old); DeleteObject(self.bmp); DeleteDC(self.dc); self.bmp = null_mut(); }
            let dc = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
            let mut bits: *mut std::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                if !bmp.is_null() { DeleteObject(bmp); }
                if !dc.is_null() { DeleteDC(dc); }
                ReleaseDC(null_mut(), screen);
                return false;
            }
            self.old = SelectObject(dc, bmp);
            (self.dc, self.bmp, self.bits, self.w, self.h) = (dc, bmp, bits as *mut u32, w, h);
        }
        std::ptr::copy_nonoverlapping(px.as_ptr(), self.bits, (w * h) as usize);
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let (dst, size, src) = (POINT { x, y }, SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
        let ok = UpdateLayeredWindow(self.hwnd, screen, &dst, &size, self.dc, &src, 0, &blend, ULW_ALPHA) != 0;
        ReleaseDC(null_mut(), screen);
        ok
    }
}

impl Drop for HiddenLayered {
    fn drop(&mut self) {
        unsafe {
            if !self.bmp.is_null() { SelectObject(self.dc, self.old); DeleteObject(self.bmp); DeleteDC(self.dc); }
            if !self.hwnd.is_null() { DestroyWindow(self.hwnd); }
        }
    }
}

unsafe fn bench_dpi(scale: f32, discord_ic: Option<HICON>, thumb: Option<HBITMAP>, pres: &mut Option<HiddenLayered>) -> Vec<String> {
    let mon_w = (1920.0 * scale.max(1.0)).round() as i32;
    let mon_h = (1080.0 * scale.max(1.0)).round() as i32;
    let bar_h = (52.0 * scale).round() as i32;
    let bar_w = (720.0 * scale).round() as i32;
    let bar_b = mon_h - (12.0 * scale).round() as i32;
    let bar_l = (mon_w - bar_w) / 2;
    let inp = AnchorInput {
        mon: [0, 0, mon_w, mon_h],
        work: [0, 0, mon_w, mon_h - (48.0 * scale).round() as i32],
        bar: [bar_l, bar_b - bar_h, bar_l + bar_w, bar_b],
        bar_visible: true,
        edge: BarEdge::Bottom,
        mode: PresentMode::Floating,
        side: NotifySide::Right,
        scale,
        square: false,
        dock_r: bar_h as f32 * 0.5,
    };
    let theme = theme_of("lagoon");
    let t0 = Instant::now();
    let mut q = NotifyQueue::new();
    let mut anims: HashMap<u64, CardAnim> = HashMap::new();
    let mut measures: HashMap<u64, CardMeasure> = HashMap::new();
    let mut dock_cap = DockCapState::new();
    let screen = GetDC(null_mut());
    if screen.is_null() { return Vec::new(); }
    let fonts = CardFonts::new(scale);
    let cw = card_width(inp.work[2] - inp.work[0], scale);
    // Warm up caches once before timing.
    let warm_c = ToastCard::new(ToastSource::App { notif_id: 99, aumid: "Discord!App".into() }, "Discord".into(), "Warmup".into(), "Cache warmup.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS);
    let warm_m = measure_card(screen, &fonts, &warm_c, cw, scale);
    let warm_lay = stack_rects(&inp, &[warm_m.height], 0);
    let warm_anim = CardAnim::spawn(t0, warm_lay.cards[0].seed, warm_lay.cards[0].target_shape, warm_lay.cards[0].anchor, true, true);
    let warm_item = RenderCard { card: &warm_c, frame: warm_anim.sample(t0), anchor: warm_lay.cards[0].anchor, target: warm_lay.cards[0].target, bridge: warm_lay.cards[0].bridge, cap: None, thumb, app_icon: discord_ic, measure: &warm_m, hot: None, pressed: None, focused: false };
    let _ = with_stack_rgba(&theme, scale, &[warm_item], None, warm_lay.bounds, |_, w, h| (w, h));

    let (mut active_ms, mut idle_ms, mut recoil_ms, mut full_ms) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut active_pres_ms, mut full_pres_ms, mut ulw_ok) = (Vec::new(), Vec::new(), true);
    let (mut idle_moving_after_settle, mut post_dismiss_moving, mut cap_recoil_frames) = (0usize, 0usize, 0usize);
    let mut sink = 0u64;
    for f in 0..180usize {
        let now = t0 + Duration::from_secs_f32(f as f32 / 60.0);
        if f == 0 {
            let c = ToastCard::new(ToastSource::App { notif_id: 1, aumid: "Discord!App".into() }, "Discord".into(), "Alex in #winrust".into(), "Liquid dock endpoint connection.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS);
            let m = measure_card(screen, &fonts, &c, cw, scale);
            let ev = q.push(c, MAX_VISIBLE);
            measures.insert(q.last_uid(), m);
            prune_stale(&mut measures, &mut anims, &ev);
        }
        if f == 84 && let Some(u) = q.visible.first().map(|c| c.uid) { let _ = q.begin_dismiss(u); }
        let removed = q.remove_finished(|u, _| anims.get(&u).is_none_or(|a| a.exit_done(now, false)), 0);
        prune_stale(&mut measures, &mut anims, &removed);
        let ih: Vec<(i32, bool)> = q.visible.iter().map(|c| (measures.get(&c.uid).map_or(84, |m| m.height), c.leaving)).collect();
        let demoted = q.rebalance_visible(fit_active_with_leaving(inp.work, &ih, scale, q.overflow_count() > 0));
        prune_stale(&mut measures, &mut anims, &demoted);
        let hs: Vec<i32> = q.visible.iter().map(|c| measures.get(&c.uid).map_or(84, |m| m.height)).collect();
        let lay = stack_rects(&inp, &hs, q.overflow_count());
        for (c, sl) in q.visible.iter().zip(lay.cards.iter()) {
            match anims.get_mut(&c.uid) {
                Some(a) if c.leaving => a.retarget_exit(now, sl.seed, false),
                Some(a) => a.retarget_open(now, sl.target_shape, false),
                None => { anims.insert(c.uid, CardAnim::spawn(now, sl.seed, sl.target_shape, sl.anchor, true, false)); }
            }
        }
        let cap_s = q.visible.first().zip(lay.cards.first()).and_then(|(c, sl)| {
            Some(AnchorSample { uid: c.uid, shape: anims.get(&c.uid)?.sample(now).shape, target_w: sl.target_shape.w, target_gap: 10.0 * scale, bridge: sl.bridge?, exiting: c.leaving })
        });
        dock_cap.update(now, cap_s, scale, false, false);
        let pose = dock_cap.pose(now, scale);
        let mut moving = if q.visible.is_empty() { dock_cap.cap_only_moving(now) } else { dock_cap.is_moving(now) };
        let items: Vec<RenderCard<'_>> = q.visible.iter().zip(lay.cards.iter()).filter_map(|(c, sl)| {
            let a = anims.get(&c.uid)?;
            moving |= a.is_moving(now);
            Some(RenderCard { card: c, frame: a.sample(now), anchor: sl.anchor, target: sl.target, bridge: sl.bridge, cap: sl.bridge.map(|_| pose), thumb: None, app_icon: discord_ic, measure: measures.get(&c.uid)?, hot: None, pressed: None, focused: false })
        }).collect();
        if (48..80).contains(&f) && moving { idle_moving_after_settle += 1; }
        if f >= 140 && moving { post_dismiss_moving += 1; }
        let st = Instant::now();
        if items.is_empty() {
            if let Some((br, cp)) = dock_cap.active_bridge(now, scale) {
                let cb = LiquidGeom::cap_only_bounds(br, cp, scale, inp.mon);
                let mut r_ms = 0.0;
                with_cap_recoil(&theme, scale, br, cp, cb, |px, rw, rh| {
                    r_ms = st.elapsed().as_secs_f64() * 1000.0;
                    sink = sink.wrapping_add(px.first().copied().unwrap_or(0) as u64);
                    if let Some(p) = pres.as_mut() { ulw_ok &= p.present(px, rw, rh, cb[0], cb[1]); }
                });
                let tot_ms = st.elapsed().as_secs_f64() * 1000.0;
                recoil_ms.push(r_ms);
                full_ms.push(r_ms);
                full_pres_ms.push(tot_ms);
                cap_recoil_frames += 1;
            }
        } else {
            let mut r_ms = 0.0;
            let _ = with_stack_rgba(&theme, scale, &items, None, lay.bounds, |px, rw, rh| {
                r_ms = st.elapsed().as_secs_f64() * 1000.0;
                sink = sink.wrapping_add(px.first().copied().unwrap_or(0) as u64);
                if let Some(p) = pres.as_mut() { ulw_ok &= p.present(px, rw, rh, lay.bounds[0], lay.bounds[1]); }
            });
            let tot_ms = st.elapsed().as_secs_f64() * 1000.0;
            full_ms.push(r_ms);
            full_pres_ms.push(tot_ms);
            if pose.is_active() && f < 40 { active_ms.push(r_ms); active_pres_ms.push(tot_ms); }
            if (48..80).contains(&f) { idle_ms.push(r_ms); }
        }
    }
    ReleaseDC(null_mut(), screen);
    let pct = (scale * 100.0).round() as i32;
    let _ = sink;
    vec![
        format!("--- DPI {pct}% (mon={}x{}, bar_h={bar_h}, ulw_ok={ulw_ok}) ---", mon_w, mon_h),
        stats(&format!("dpi{pct}_active_bridge_raster"), active_ms),
        stats(&format!("dpi{pct}_active_bridge_plus_present"), active_pres_ms),
        stats(&format!("dpi{pct}_settled_single_draw_raster"), idle_ms),
        stats(&format!("dpi{pct}_cap_only_recoil_raster"), recoil_ms),
        stats(&format!("dpi{pct}_full_raster"), full_ms),
        stats(&format!("dpi{pct}_full_plus_present"), full_pres_ms),
        format!("dpi{pct}_idle: cap_recoil_frames={cap_recoil_frames} idle_moving_48_80={idle_moving_after_settle} post_dismiss_moving_140_180={post_dismiss_moving}"),
    ]
}

pub(crate) unsafe fn bench_v5(out_arg: &str) {
    ensure_english_env();
    let (mut tok, mut gin): (usize, GdiplusStartupInput) = (0, zeroed());
    gin.GdiplusVersion = 1;
    let _ = GdiplusStartup(&mut tok, &gin, null_mut());
    let discord_ic = make_app_icon((88, 101, 242), (255, 255, 255));
    let thumb = make_thumb();
    let mut pres = HiddenLayered::new();
    let mode = if cfg!(debug_assertions) { "debug (unoptimized)" } else { "release (optimized)" };
    let mut lines = vec![format!("profile={mode}")];
    for sc in [1.0f32, 1.25, 1.5, 2.0] {
        lines.extend(bench_dpi(sc, discord_ic, thumb, &mut pres));
    }
    drop(pres);
    let _ = std::fs::write(PathBuf::from(out_arg), lines.join("\n"));
    if let Some(ic) = discord_ic { DestroyIcon(ic); }
    if let Some(tb) = thumb { DeleteObject(tb); }
    windows_sys::Win32::Graphics::GdiPlus::GdiplusShutdown(tok);
}

pub(super) unsafe fn export_standard_stills(sdir: &std::path::Path, discord_ic: Option<HICON>, thumb: Option<HBITMAP>) {
    let sc = GetDC(null_mut());
    let fnt = CardFonts::new(1.0);
    let shot = ToastCard::new(ToastSource::ScreenshotAuto { capture_id: 1, copied: true, w: 1920, h: 1080, has_bmp: true }, "Screenshot".into(), "Screenshot copied".into(), "1920 × 1080 · Click to edit".into(), "22:18".into(), super::model::SHOT_TIMEOUT_MS);
    let msg = ToastCard::new(ToastSource::App { notif_id: 2, aumid: "Discord!App".into() }, "Discord".into(), "Alex in #winrust".into(), "Standard mode follows Notification position.".into(), "22:18".into(), DEFAULT_TIMEOUT_MS);
    let cw = card_width(1920, 1.0);
    let ms = [measure_card(sc, &fnt, &shot, cw, 1.0), measure_card(sc, &fnt, &msg, cw, 1.0)];
    ReleaseDC(null_mut(), sc);
    let hs = [ms[0].height, ms[1].height];
    let theme = theme_of("lagoon");
    let cases = [
        ("std-bottom-right-settled", BarEdge::Bottom, NotifySide::Right, 1.0f32),
        ("std-bottom-left-settled", BarEdge::Bottom, NotifySide::Left, 1.0),
        ("std-bottom-right-slide", BarEdge::Bottom, NotifySide::Right, 0.08),
        ("std-bottom-left-slide", BarEdge::Bottom, NotifySide::Left, 0.08),
        ("std-top-right-settled", BarEdge::Top, NotifySide::Right, 1.0),
        ("std-top-left-settled", BarEdge::Top, NotifySide::Left, 1.0),
    ];
    let t0 = Instant::now();
    for (name, edge, side, at_s) in cases {
        let (work, bar) = if edge == BarEdge::Top { ([0, 48, 1920, 1080], [0, 0, 1920, 48]) } else { ([0, 0, 1920, 1032], [0, 1032, 1920, 1080]) };
        let inp = AnchorInput { mon: [0, 0, 1920, 1080], work, bar, bar_visible: true, edge, mode: PresentMode::Standard, side, scale: 1.0, square: false, dock_r: 0.0 };
        let lay = stack_rects(&inp, &hs, 0);
        let now = t0 + Duration::from_secs_f32(at_s);
        let items: Vec<RenderCard<'_>> = [(&shot, None, true), (&msg, discord_ic, false)].iter().enumerate().map(|(i, &(c, ic, ht))| {
            let sl = lay.cards[i];
            let anim = CardAnim::spawn(t0, sl.seed, sl.target_shape, sl.anchor, false, at_s >= 1.0);
            RenderCard { card: c, frame: anim.sample(now), anchor: sl.anchor, target: sl.target, bridge: None, cap: None, thumb: if ht { thumb } else { None }, app_icon: ic, measure: &ms[i], hot: None, pressed: None, focused: false }
        }).collect();
        let _ = with_stack_rgba(&theme, 1.0, &items, None, lay.bounds, |px, rw, rh| {
            let mut buf = Vec::with_capacity(24 + px.len() * 4);
            for v in [rw, rh, lay.bounds[0], lay.bounds[1]] { buf.extend_from_slice(&v.to_le_bytes()); }
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            buf.extend_from_slice(&0.0f32.to_le_bytes());
            for p in px { buf.extend_from_slice(&p.to_le_bytes()); }
            let _ = std::fs::write(sdir.join(format!("{name}.raw")), buf);
        });
    }
}
