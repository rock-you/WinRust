//! Non-activating layered host window and display-paced frame scheduler for `notify_ui`.

use super::*;
use super::anim::CardAnim;
use super::draw::{CardTheme, RenderCard, with_stack_rgba};
use super::input::PressTarget;
use super::liquid::{DockCapState, LiquidGeom};
use super::liquid_draw::with_cap_recoil;
use super::measure::{CardMeasure, fallback_measure};
use super::model::{CardAction, ToastCard, ToastSource};
use super::place::{AnchorInput, BarEdge, PresentMode, StackLayout, card_width, mode_for, notify_side_from_opt};
use super::queue::{DeferredQueue, NotifyQueue};
use super::wnd_sync::{ensure_measures, promote_fitting, rebalance_to_work, sync_anims};
use std::time::Instant;

pub(super) const FRAME_TIMER: usize = 1; // DwmFlush-paced one-shot while springs/fades move
pub(super) const COUNT_TIMER: usize = 2; // Event-driven one-shot expiry timer (0 repaints while idle)
const CLASS: &str = "topbar_notify";

pub(super) struct PresentDib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl PresentDib {
    unsafe fn new(screen: HDC, w: i32, h: i32) -> Option<Self> {
        let dc = CreateCompatibleDC(screen);
        if dc.is_null() { return None; }
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            if !bmp.is_null() { DeleteObject(bmp); }
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bmp);
        Some(Self { dc, bmp, old, bits: bits as *mut u32, w, h })
    }
}

impl Drop for PresentDib {
    fn drop(&mut self) {
        unsafe { SelectObject(self.dc, self.old); DeleteObject(self.bmp); DeleteDC(self.dc); }
    }
}

pub(super) struct Host {
    pub(super) hwnd: HWND,
    pub(super) queue: NotifyQueue,
    pub(super) anims: HashMap<u64, CardAnim>,
    pub(super) dock_cap: DockCapState,
    pub(super) present: Option<PresentDib>,
    pub(super) measures: HashMap<u64, (u64, CardMeasure)>,
    pub(super) deferred: DeferredQueue,
    pub(super) thumbs: HashMap<PathBuf, HBITMAP>,
    pub(super) hover_uid: Option<u64>,
    pub(super) hot: Option<(u64, CardAction)>,
    pub(super) pressed: Option<PressTarget>,
    pub(super) chip_hot: bool,
    pub(super) focus_idx: Option<usize>,
    pub(super) last_layout: Option<StackLayout>,
    pub(super) last_count: Option<Instant>,
    pub(super) tracking: bool,
    pub(super) shown: bool,
    pub(super) dirty: bool,
}

impl Host {
    fn new() -> Self {
        Self { hwnd: null_mut(), queue: NotifyQueue::new(), anims: HashMap::new(), dock_cap: DockCapState::new(), present: None, measures: HashMap::new(), deferred: DeferredQueue::new(), thumbs: HashMap::new(), hover_uid: None, hot: None, pressed: None, chip_hot: false, focus_idx: None, last_layout: None, last_count: None, tracking: false, shown: false, dirty: false }
    }

    /// Deducts elapsed unpaused notification lifetime exactly once before any state update or timer reschedule.
    pub(super) fn flush_elapsed(&mut self, now: Instant) {
        if let Some(last) = self.last_count.take() {
            let dt_ms = now.saturating_duration_since(last).as_secs_f32() * 1000.0;
            if dt_ms > 0.0 {
                let _ = self.queue.tick(dt_ms);
            }
        }
    }
}

thread_local! {
    pub(super) static HOST: RefCell<Host> = RefCell::new(Host::new());
}

unsafe fn ensure_hwnd() -> HWND {
    let cur = HOST.with_borrow(|h| h.hwnd);
    if !cur.is_null() && IsWindow(cur) != 0 {
        return cur;
    }
    let hi = GetModuleHandleW(null());
    let cls = wide(CLASS);
    let wc = WNDCLASSW { lpfnWndProc: Some(super::input::proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: cls.as_ptr(), ..zeroed() };
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED, cls.as_ptr(), wide("").as_ptr(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null());
    HOST.with_borrow_mut(|h| h.hwnd = hwnd);
    hwnd
}

unsafe fn current_anchor() -> AnchorInput {
    let mon = barmon::rect();
    let mut work = mon;
    let bar_hwnd = BAR.load(Relaxed) as HWND;
    if !bar_hwnd.is_null() {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(bar_hwnd, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
            work = [mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom];
        }
    }
    let mut br: RECT = zeroed();
    let bar_visible = !bar_hwnd.is_null() && IsWindowVisible(bar_hwnd) != 0 && GetWindowRect(bar_hwnd, &mut br) != 0;
    let edge = match i18n::style::side() {
        i18n::style::Side::Top => BarEdge::Top,
        i18n::style::Side::Left => BarEdge::Left,
        i18n::style::Side::Right => BarEdge::Right,
        i18n::style::Side::Bottom if at_top() => BarEdge::Top,
        i18n::style::Side::Bottom => BarEdge::Bottom,
    };
    let mode = mode_for(mac_dock(), dock(), opt(Opt::FitContent) != 0, opt(Opt::FloatDock) != 0);
    let scale = SCALE.get().max(0.5);
    let bh = (br.bottom - br.top).max(0);
    let square = style().square();
    let dock_r = if square { 0.0 } else if mac_dock() { mac::radius(bh) as f32 } else if i18n::win11() { (8.0 * scale).min(bh as f32 * 0.5) } else { bh as f32 * 0.5 };
    AnchorInput { mon, work, bar: [br.left, br.top, br.right, br.bottom], bar_visible, edge, mode, side: notify_side_from_opt(opt(Opt::NotifySide)), scale, square, dock_r }
}

pub(super) unsafe fn free_card(card: ToastCard) {
    match card.source {
        ToastSource::ScreenshotAuto { capture_id, .. } => shot::auto_copy::forget_id(capture_id),
        ToastSource::ScreenshotSaved { path, .. } => HOST.with_borrow_mut(|h| { if let Some(hb) = h.thumbs.remove(&path) { DeleteObject(hb); } }),
        _ => {}
    }
}

unsafe fn load_thumb(path: &PathBuf) -> Option<HBITMAP> {
    if let Some(hb) = HOST.with_borrow(|h| h.thumbs.get(path).copied()) {
        return Some(hb);
    }
    use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateBitmapFromFile, GdipCreateHBITMAPFromBitmap, GdipDisposeImage, GpBitmap};
    let mut bm: *mut GpBitmap = null_mut();
    if GdipCreateBitmapFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut bm) != 0 || bm.is_null() {
        return None;
    }
    let mut hb: HBITMAP = null_mut();
    let ok = GdipCreateHBITMAPFromBitmap(bm as _, &mut hb, 0xFF00_0000) == 0 && !hb.is_null();
    GdipDisposeImage(bm as _);
    if !ok { return None; }
    HOST.with_borrow_mut(|h| h.thumbs.insert(path.clone(), hb));
    Some(hb)
}

unsafe fn allow_card(card: &ToastCard) -> bool {
    if card.source.is_screenshot() {
        return opt(Opt::ShotHint) != 1 && !popups::osd_suppressed();
    }
    let (no_toasts, is_quiet, quns) = (!crate::toast_enabled(opt(Opt::NoToasts)), quiet::on(), notif::current_quns());
    if !gate::cheap_allows(no_toasts, is_quiet, quns) { return false; }
    let fs_now = FULLSCREEN.load(Relaxed) || { let bar = BAR.load(Relaxed) as HWND; !bar.is_null() && fullscreen_now(bar) };
    // Follow the #4025 kernel policy: do not poll D3DKMTCheckExclusiveOwnership on every toast while the desktop is
    // idle. Only an ambiguous QUNS state or an already fullscreen window makes the kernel answer able to change ours.
    let exclusive_owner = !fs_now && should_query_kernel_ownership(quns, fs_now) && exclusive_ownership();
    if exclusive_owner { on_fullscreen(true); }
    gate::toast_allowed(no_toasts, is_quiet, quns, fs_now, exclusive_owner)
}

pub(super) unsafe fn present_card(card: ToastCard) {
    if !allow_card(&card) { return free_card(card); }
    if fly::any_open() && !card.source.is_screenshot() {
        let evicted = HOST.with_borrow_mut(|h| h.deferred.push(card));
        if let Some(old) = evicted { free_card(old); }
        return;
    }
    let hwnd = ensure_hwnd();
    if hwnd.is_null() { return free_card(card); }
    let anchor = current_anchor();
    let reduced = !winrust_common::motion::enabled();
    let now = Instant::now();
    let mut evicted = HOST.with_borrow_mut(|h| {
        h.flush_elapsed(now);
        let evicted = h.queue.push(card, super::model::MAX_VISIBLE);
        ensure_measures(h, anchor.work[2] - anchor.work[0], anchor.scale);
        let mut demoted = rebalance_to_work(h, &anchor);
        sync_anims(h, &anchor, now, reduced);
        h.dirty = true;
        let mut all = evicted;
        all.append(&mut demoted);
        for c in &all { h.anims.remove(&c.uid); h.measures.remove(&c.uid); }
        all
    });
    for old in evicted.drain(..) { free_card(old); }
    tick_and_render(hwnd);
}

pub(super) unsafe fn tick_and_render(hwnd: HWND) {
    let anchor = current_anchor();
    let reduced = !winrust_common::motion::enabled();
    let now = Instant::now();
    let mut removed = Vec::new();
    let (moving, cap_only, empty, next_expiry, layout_opt, snap, chip_info) = HOST.with_borrow_mut(|h| {
        h.flush_elapsed(now);
        let w = card_width(anchor.work[2] - anchor.work[0], anchor.scale);
        removed = h.queue.remove_finished(|uid, _| h.anims.get(&uid).is_none_or(|a| a.exit_done(now, reduced)), 0);
        for c in &removed { h.anims.remove(&c.uid); h.measures.remove(&c.uid); }
        ensure_measures(h, anchor.work[2] - anchor.work[0], anchor.scale);
        let mut demoted = rebalance_to_work(h, &anchor);
        removed.append(&mut demoted);
        promote_fitting(h, &anchor);
        if matches!(h.pressed, Some(PressTarget::CardBody(u) | PressTarget::CardBtn(u, _)) if h.queue.find(u).is_none_or(|c| c.leaving)) {
            h.pressed = None;
        }
        if h.queue.visible.is_empty() {
            h.anims.clear();
            h.measures.clear();
            h.dock_cap.update(now, None, anchor.scale, anchor.square, reduced);
            (h.hover_uid, h.hot, h.pressed, h.chip_hot, h.focus_idx, h.last_layout, h.last_count) = (None, None, None, false, None, None, None);
            if let Some(cap_br) = h.dock_cap.active_bridge(now, anchor.scale) {
                return (h.dock_cap.cap_only_moving(now), Some(cap_br), false, None, None, Vec::new(), None);
            }
            return (false, None, true, None, None, Vec::new(), None);
        }
        sync_anims(h, &anchor, now, reduced);
        let layout = h.last_layout.clone().unwrap();
        let cap_pose = h.dock_cap.pose(now, anchor.scale);
        let mut moving = h.dock_cap.is_moving(now);
        let mut snap = Vec::with_capacity(h.queue.visible.len());
        for (idx, (c, slot)) in h.queue.visible.iter().zip(layout.cards.iter()).enumerate() {
            let anim = h.anims.get(&c.uid).copied().unwrap_or_else(|| CardAnim::spawn(now, slot.seed, slot.target_shape, slot.anchor, anchor.mode == PresentMode::Floating, true));
            let m = h.measures.get(&c.uid).map(|(_, m)| m.clone()).unwrap_or_else(|| fallback_measure(c, w, anchor.scale));
            moving |= anim.is_moving(now);
            let p_btn = match h.pressed { Some(PressTarget::CardBtn(u, a)) if u == c.uid => Some(a), _ => None };
            snap.push((c.clone(), m, anim.sample(now), slot.anchor, slot.target, slot.bridge, slot.bridge.map(|_| cap_pose), h.hot.filter(|(u, _)| *u == c.uid).map(|(_, a)| a), p_btn, h.focus_idx == Some(idx)));
        }
        let chip = layout.chip.zip(layout.chip_clear).map(|(r, cr)| (r, cr, h.queue.overflow_count(), h.chip_hot));
        h.dirty = false;
        (moving, None, false, h.queue.next_expiry_ms(), Some(layout), snap, chip)
    });
    for c in removed { free_card(c); }
    if empty {
        KillTimer(hwnd, FRAME_TIMER);
        KillTimer(hwnd, COUNT_TIMER);
        ShowWindow(hwnd, SW_HIDE);
        return HOST.with_borrow_mut(|h| { h.shown = false; h.present = None; });
    }
    let theme = CardTheme::live();
    if let Some((br, pose)) = cap_only {
        let cb = LiquidGeom::cap_only_bounds(br, pose, anchor.scale, anchor.mon);
        with_cap_recoil(&theme, anchor.scale, br, pose, cb, |px, w, h| present_rgba(hwnd, px, w, h, cb[0], cb[1]));
    } else if let Some(layout) = layout_opt {
        let thumbs: Vec<Option<HBITMAP>> = snap.iter().map(|(c, ..)| match &c.source {
            ToastSource::ScreenshotAuto { capture_id, .. } => shot::auto_copy::bmp_for(*capture_id),
            ToastSource::ScreenshotSaved { path, video: false, .. } => load_thumb(path),
            _ => None,
        }).collect();
        let app_icons: Vec<Option<HICON>> = snap.iter().map(|(c, ..)| super::app_icon::lookup_cached(&c.source, &c.app)).collect();
        let items: Vec<RenderCard<'_>> = snap.iter().zip(thumbs.iter().zip(app_icons.iter())).map(|((c, m, frame, anc, target, bridge, cap, hot, pressed, focused), (&thumb, &app_icon))| {
            RenderCard { card: c, frame: *frame, anchor: *anc, target: *target, bridge: *bridge, cap: *cap, thumb, app_icon, measure: m, hot: *hot, pressed: *pressed, focused: *focused }
        }).collect();
        with_stack_rgba(&theme, anchor.scale, &items, chip_info, layout.bounds, |px, w, h| present_rgba(hwnd, px, w, h, layout.bounds[0], layout.bounds[1]));
    } else { return; }
    if moving {
        KillTimer(hwnd, COUNT_TIMER);
        HOST.with_borrow_mut(|h| h.last_count = Some(now));
        winrust_common::frames::next(hwnd, FRAME_TIMER);
    } else if let Some(wait_ms) = next_expiry {
        KillTimer(hwnd, FRAME_TIMER);
        HOST.with_borrow_mut(|h| h.last_count = Some(now));
        SetTimer(hwnd, COUNT_TIMER, wait_ms.max(16), None);
    } else {
        KillTimer(hwnd, FRAME_TIMER);
        KillTimer(hwnd, COUNT_TIMER);
        HOST.with_borrow_mut(|h| h.last_count = None);
    }
}

unsafe fn present_rgba(hwnd: HWND, px: &[u32], w: i32, h: i32, x: i32, y: i32) {
    let screen = GetDC(null_mut());
    if screen.is_null() { return; }
    HOST.with_borrow_mut(|host| {
        if host.present.as_ref().is_none_or(|d| d.w != w || d.h != h) {
            host.present = PresentDib::new(screen, w, h);
        }
        let Some(dib) = host.present.as_ref() else { return };
        std::ptr::copy_nonoverlapping(px.as_ptr(), dib.bits, (w * h) as usize);
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let (dst, size, src) = (POINT { x, y }, SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
        UpdateLayeredWindow(hwnd, screen, &dst, &size, dib.dc, &src, 0, &blend, ULW_ALPHA);
        if !host.shown {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            host.shown = true;
        }
    });
    ReleaseDC(null_mut(), screen);
}
