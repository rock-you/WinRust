//! Isolated interactive preview executable (`--notify-preview` / `--export-v4 <dir>`).
//! Uses the real `notify_ui` renderer, springs, measurement, and queue without touching the live shell.

use super::anim::{CardAnim, ShapeFrame};
use super::card::CardFonts;
use super::draw::{RenderCard, with_stack_rgba};
use super::input::{PressTarget, hit_test_card, match_press_release, pointer_in_frame};
use super::measure::{CardMeasure, measure_card};
use super::model::{CardAction, MAX_VISIBLE, ToastSource};
use super::place::{AnchorInput, BarEdge, NotifySide, PresentMode, StackLayout, card_width, fit_active_with_leaving, stack_rects};
use super::preview_export::{blit_premul, body_click_dismisses, make_app_icon, make_thumb, mk_demo_card, promote_fitting_in, prune_stale, theme_of};
use super::queue::NotifyQueue;
use super::*;
use std::time::Instant;

use super::preview_v5::{BTNS, ensure_english_env};
const TIMER_FRAME: usize = 1;
const TIMER_EXPIRE: usize = 2;
const THEMES: [&str; 5] = ["lagoon", "oxid", "normal", "win11-light", "win11-dark"];

struct Demo {
    queue: NotifyQueue,
    anims: HashMap<u64, CardAnim>,
    dock_cap: super::liquid::DockCapState,
    measures: HashMap<u64, CardMeasure>,
    layout: Option<StackLayout>,
    theme_idx: usize,
    side: NotifySide,
    mode: PresentMode,
    long_dock: bool,
    seq: u32,
    hover_uid: Option<u64>,
    hot: Option<(u64, CardAction)>,
    pressed: Option<PressTarget>,
    chip_hot: bool,
    last_count: Option<Instant>,
    tracking: bool,
    discord_ic: Option<HICON>,
    mail_ic: Option<HICON>,
    thumb: Option<HBITMAP>,
}

thread_local! {
    static DEMO: RefCell<Option<Demo>> = const { RefCell::new(None) };
}

pub(crate) fn run() {
    ensure_english_env();
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--export-v4") && let Some(dir) = args.get(pos + 1) { return unsafe { super::preview_export::export_all(dir) }; }
    if let Some(pos) = args.iter().position(|a| a == "--export-v5") && let Some(dir) = args.get(pos + 1) { return unsafe { super::preview_v5::export_v5(dir) }; }
    if let Some(pos) = args.iter().position(|a| a == "--bench-v5") && let Some(out) = args.get(pos + 1) { return unsafe { super::preview_bench::bench_v5(out) }; }
    if let Some(pos) = args.iter().position(|a| a == "--export-v5_4") && let Some(dir) = args.get(pos + 1) { return unsafe { super::preview_v5_4::export_v5_4(dir) }; }
    unsafe {
        let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, zeroed());
        inp.GdiplusVersion = 1;
        let _ = GdiplusStartup(&mut tok, &inp, null_mut());
        let hi = GetModuleHandleW(null());
        let cls = wide("topbar_notify_preview");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: cls.as_ptr(), ..zeroed() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, cls.as_ptr(), wide("WinRust Notification Preview (Isolated)").as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 120, 80, 1300, 740, null_mut(), null_mut(), hi, null());
        let mut bx = 12;
        for (id, label) in BTNS {
            let bw = (label.len() as i32 * 8 + 20).max(66);
            CreateWindowExW(0, wide("BUTTON").as_ptr(), wide(label).as_ptr(), WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON as u32, bx, 10, bw, 28, hwnd, id as _, hi, null());
            bx += bw + 6;
        }
        DEMO.with_borrow_mut(|slot| {
            *slot = Some(Demo { queue: NotifyQueue::new(), anims: HashMap::new(), dock_cap: super::liquid::DockCapState::new(), measures: HashMap::new(), layout: None, theme_idx: 0, side: NotifySide::Right, mode: PresentMode::Floating, long_dock: false, seq: 1, hover_uid: None, hot: None, pressed: None, chip_hot: false, last_count: None, tracking: false, discord_ic: make_app_icon((88, 101, 242), (255, 255, 255)), mail_ic: make_app_icon((14, 165, 233), (255, 255, 255)), thumb: make_thumb() });
        });
        push_demo(hwnd, 101);
        push_demo(hwnd, 102);
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        DEMO.with_borrow_mut(|s| if let Some(d) = s.take() {
            for ic in [d.discord_ic, d.mail_ic].into_iter().flatten() { DestroyIcon(ic); }
            if let Some(tb) = d.thumb { DeleteObject(tb); }
        });
        windows_sys::Win32::Graphics::GdiPlus::GdiplusShutdown(tok);
    }
}

fn anchor_for(d: &Demo, cw: i32, ch: i32) -> AnchorInput {
    let (bar_w, bar_h) = if d.mode == PresentMode::Standard { (cw, 48) } else if d.long_dock { ((cw - 220).max(520), 50) } else { (440.min((cw - 440).max(320)), 50) };
    let bar_l = (cw - bar_w) / 2;
    let bar_b = ch - if d.mode == PresentMode::Standard { 0 } else { 12 };
    AnchorInput { mon: [0, 0, cw, ch], work: [0, 48, cw, ch - 52], bar: [bar_l, bar_b - bar_h, bar_l + bar_w, bar_b], bar_visible: true, edge: BarEdge::Bottom, mode: d.mode, side: d.side, scale: 1.0, square: false, dock_r: if d.mode == PresentMode::Floating { 24.0 } else { 0.0 } }
}

impl Demo {
    fn flush_elapsed(&mut self, now: Instant) {
        if let Some(last) = self.last_count.take() {
            let dt_ms = now.saturating_duration_since(last).as_secs_f32() * 1000.0;
            if dt_ms > 0.0 {
                let _ = self.queue.tick(dt_ms);
            }
        }
    }
}

unsafe fn push_demo(hwnd: HWND, id: usize) {
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let now = Instant::now();
    DEMO.with_borrow_mut(|slot| {
        let Some(d) = slot.as_mut() else { return };
        d.flush_elapsed(now);
        let items = if id == 104 { vec![101, 102, 105, 106] } else { vec![id] };
        let anc = anchor_for(d, rc.right.max(400), rc.bottom.max(300));
        let w = card_width(anc.work[2] - anc.work[0], 1.0);
        let screen = GetDC(hwnd);
        let fonts = CardFonts::new(1.0);
        for k in items {
            let n = d.seq;
            d.seq += 1;
            let c = mk_demo_card(n, k);
            let m = measure_card(screen, &fonts, &c, w, 1.0);
            let evicted = d.queue.push(c, MAX_VISIBLE);
            let uid = d.queue.last_uid();
            d.measures.insert(uid, m);
            prune_stale(&mut d.measures, &mut d.anims, &evicted);
        }
        ReleaseDC(hwnd, screen);
        let items_h: Vec<(i32, bool)> = d.queue.visible.iter().map(|c| (d.measures.get(&c.uid).map_or(96, |m| m.height), c.leaving)).collect();
        let demoted = d.queue.rebalance_visible(fit_active_with_leaving(anc.work, &items_h, 1.0, d.queue.overflow_count() > 0));
        prune_stale(&mut d.measures, &mut d.anims, &demoted);
        sync_demo(d, &anc, now);
    });
    InvalidateRect(hwnd, null(), 0);
}

fn sync_demo(d: &mut Demo, anc: &AnchorInput, now: Instant) {
    let reduced = !winrust_common::motion::enabled();
    let hs: Vec<i32> = d.queue.visible.iter().map(|c| d.measures.get(&c.uid).map_or(96, |m| m.height)).collect();
    let lay = stack_rects(anc, &hs, d.queue.overflow_count());
    let floating = anc.mode == PresentMode::Floating;
    for (c, slot) in d.queue.visible.iter().zip(lay.cards.iter()) {
        match d.anims.get_mut(&c.uid) {
            Some(a) if c.leaving => { a.set_anchor(now, slot.anchor); a.retarget_exit(now, slot.seed, reduced); }
            Some(a) => { a.set_anchor(now, slot.anchor); a.retarget_open(now, slot.target_shape, reduced); }
            None => { d.anims.insert(c.uid, CardAnim::spawn(now, slot.seed, slot.target_shape, slot.anchor, floating, reduced)); }
        }
    }
    let cap_s = d.queue.visible.first().zip(lay.cards.first()).and_then(|(c, sl)| Some(super::liquid::AnchorSample { uid: c.uid, shape: d.anims.get(&c.uid)?.sample(now).shape, target_w: sl.target_shape.w, target_gap: 10.0, bridge: sl.bridge?, exiting: c.leaving }));
    d.dock_cap.update(now, cap_s, anc.scale, anc.square, reduced);
    d.layout = Some(lay);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = wp & 0xFFFF;
            match id {
                101..=107 => push_demo(hwnd, id),
                108 => DEMO.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.side = if d.side == NotifySide::Right { NotifySide::Left } else { NotifySide::Right }; }),
                109 => DEMO.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.theme_idx = (d.theme_idx + 1) % THEMES.len(); }),
                110 => DEMO.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.mode = if d.mode == PresentMode::Floating { PresentMode::Standard } else { PresentMode::Floating }; }),
                111 => DEMO.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.long_dock = !d.long_dock; }),
                112 => DEMO.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.pressed = None; let dropped = d.queue.dismiss_all(); prune_stale(&mut d.measures, &mut d.anims, &dropped); }),
                _ => {}
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let (mx, my) = ((lp as usize & 0xFFFF) as u16 as i16 as i32, ((lp as usize >> 16) & 0xFFFF) as u16 as i16 as i32);
            let now = Instant::now();
            DEMO.with_borrow_mut(|slot| {
                let Some(d) = slot.as_mut() else { return };
                let (mut hover, mut hot, mut chip_hot, mut target) = (None, None, false, None);
                if let Some(lay) = &d.layout {
                    chip_hot = lay.chip_clear.is_some_and(|r| mx >= r[0] && mx < r[2] && my >= r[1] && my < r[3]);
                    if chip_hot {
                        target = Some(PressTarget::ClearAll);
                    } else {
                        for (c, sl) in d.queue.visible.iter().zip(lay.cards.iter()) {
                            let fr = d.anims.get(&c.uid).map_or(ShapeFrame { shape: sl.target_shape, opacity: 1.0, content_alpha: 1.0 }, |a| a.sample(now));
                            if hover.is_none() && pointer_in_frame(fr, mx, my) { hover = Some(c.uid); }
                            if let Some(m) = d.measures.get(&c.uid) && let Some(btn) = hit_test_card(fr, c.leaving, sl.anchor, sl.target, mx, my, m.btn_x, &m.btn_widths, 1.0) {
                                hot = btn.map(|a| (c.uid, a));
                                target = Some(match btn { Some(a) => PressTarget::CardBtn(c.uid, a), None => PressTarget::CardBody(c.uid) });
                                break;
                            }
                        }
                    }
                }
                if msg == WM_MOUSEMOVE {
                    if !d.tracking { let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 }; TrackMouseEvent(&mut tme); d.tracking = true; }
                    if d.hover_uid != hover { d.flush_elapsed(now); d.queue.set_hover(hover); }
                    (d.hover_uid, d.hot, d.chip_hot) = (hover, hot, chip_hot);
                    if d.pressed.is_some() && d.pressed != target { d.pressed = None; }
                } else if msg == WM_LBUTTONDOWN {
                    d.pressed = target;
                } else if msg == WM_LBUTTONUP {
                    let down = d.pressed.take();
                    match match_press_release(down, target) {
                        Some(PressTarget::ClearAll) => { let dropped = d.queue.dismiss_all(); prune_stale(&mut d.measures, &mut d.anims, &dropped); }
                        Some(PressTarget::CardBody(u)) if d.queue.find(u).is_some_and(|c| !c.leaving && body_click_dismisses(&c.source)) => { let _ = d.queue.begin_dismiss(u); }
                        Some(PressTarget::CardBtn(u, CardAction::Dismiss | CardAction::OpenApp | CardAction::EditShot)) => { let _ = d.queue.begin_dismiss(u); }
                        Some(PressTarget::CardBtn(u, CardAction::ToggleExpand)) => if d.queue.toggle_expand(u) && let Some(c) = d.queue.find(u).cloned() {
                            let mut rc: RECT = zeroed(); GetClientRect(hwnd, &mut rc);
                            let (anc, screen, fonts) = (anchor_for(d, rc.right.max(400), rc.bottom.max(300)), GetDC(hwnd), CardFonts::new(1.0));
                            d.measures.insert(u, measure_card(screen, &fonts, &c, card_width(anc.work[2] - anc.work[0], 1.0), 1.0)); ReleaseDC(hwnd, screen);
                        }
                        Some(PressTarget::CardBtn(u, CardAction::RetryCopy)) => d.queue.visible.iter_mut().filter(|c| c.uid == u).for_each(|c| if let ToastSource::ScreenshotAuto { copied, .. } = &mut c.source { *copied = true; c.title = "Screenshot copied".into(); }),
                        _ => {}
                    }
                }
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSELEAVE | WM_CANCELMODE | WM_CAPTURECHANGED => {
            let now = Instant::now();
            DEMO.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.flush_elapsed(now); (d.tracking, d.hover_uid, d.hot, d.pressed, d.chip_hot) = (false, None, None, None, false); d.queue.set_hover(None); });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_TIMER if wp == TIMER_FRAME => { KillTimer(hwnd, TIMER_FRAME); InvalidateRect(hwnd, null(), 0); 0 }
        WM_TIMER if wp == TIMER_EXPIRE => { InvalidateRect(hwnd, null(), 0); 0 }
        WM_PAINT => { paint_preview(hwnd); 0 }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn paint_preview(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let (cw, ch) = (rc.right.max(2), rc.bottom.max(2));
    let now = Instant::now();
    let (mut moving, mut next_exp) = (false, None);
    if let Some(mut back) = super::card::Dib::new(hdc, cw, ch) {
        DEMO.with_borrow_mut(|slot| {
            let Some(d) = slot.as_mut() else { return };
            d.flush_elapsed(now);
            let theme = theme_of(THEMES[d.theme_idx]);
            let bg_c = if theme.light { 0xFFCF_DEEF } else if THEMES[d.theme_idx] == "oxid" { 0xFF1D_192B } else if THEMES[d.theme_idx] == "lagoon" { 0xFF0A_242B } else { 0xFF12_1824 };
            back.slice_mut().fill(bg_c);
            let anc = anchor_for(d, cw, ch);
            let bar = anc.bar;
            let bar_r = if d.mode == PresentMode::Floating { 24.0 } else { 0.5 };
            super::icons::island_rrect(back.dc, bar[0] as f32, bar[1] as f32, (bar[2] - bar[0]) as f32, (bar[3] - bar[1]) as f32, bar_r * 2.0, super::icons::argb(theme.bg, 238));
            super::icons::island_rrect_stroke(back.dc, bar[0] as f32 + 0.5, bar[1] as f32 + 0.5, (bar[2] - bar[0]) as f32 - 1.0, (bar[3] - bar[1]) as f32 - 1.0, bar_r * 2.0, super::icons::argb(theme.line, 255), 1.0);
            let reduced = !winrust_common::motion::enabled();
            let removed = d.queue.remove_finished(|u, _| d.anims.get(&u).is_none_or(|a| a.exit_done(now, reduced)), 0);
            prune_stale(&mut d.measures, &mut d.anims, &removed);
            let items_h: Vec<(i32, bool)> = d.queue.visible.iter().map(|c| (d.measures.get(&c.uid).map_or(96, |m| m.height), c.leaving)).collect();
            let demoted = d.queue.rebalance_visible(fit_active_with_leaving(anc.work, &items_h, 1.0, d.queue.overflow_count() > 0));
            prune_stale(&mut d.measures, &mut d.anims, &demoted);
            promote_fitting_in(&mut d.queue, &d.measures, anc.work, 1.0);
            if matches!(d.pressed, Some(PressTarget::CardBody(u) | PressTarget::CardBtn(u, _)) if d.queue.find(u).is_none_or(|c| c.leaving)) { d.pressed = None; }
            sync_demo(d, &anc, now);
            let lay = d.layout.clone().unwrap();
            let cap_pose = d.dock_cap.pose(now, 1.0);
            moving |= d.dock_cap.is_moving(now);
            let items: Vec<RenderCard<'_>> = d.queue.visible.iter().zip(lay.cards.iter()).filter_map(|(c, sl)| {
                let m = d.measures.get(&c.uid)?;
                let a = d.anims.get(&c.uid)?;
                moving |= a.is_moving(now);
                let ic = if matches!(c.source, ToastSource::App { .. }) { if c.app == "Mail" { d.mail_ic } else { d.discord_ic } } else { None };
                let th = if matches!(c.source, ToastSource::ScreenshotAuto { .. } | ToastSource::ScreenshotSaved { .. }) { d.thumb } else { None };
                let p_btn = match d.pressed { Some(PressTarget::CardBtn(u, x)) if u == c.uid => Some(x), _ => None };
                Some(RenderCard { card: c, frame: a.sample(now), anchor: sl.anchor, target: sl.target, bridge: sl.bridge, cap: sl.bridge.map(|_| cap_pose), thumb: th, app_icon: ic, measure: m, hot: d.hot.filter(|(u, _)| *u == c.uid).map(|(_, x)| x), pressed: p_btn, focused: false })
            }).collect();
            if d.queue.visible.is_empty() {
                if let Some((br, pose)) = d.dock_cap.active_bridge(now, 1.0) {
                    let cb = super::liquid::LiquidGeom::cap_only_bounds(br, pose, 1.0, anc.mon);
                    super::liquid_draw::with_cap_recoil(&theme, 1.0, br, pose, cb, |px, rw, rh| blit_premul(back.slice_mut(), cw, ch, px, rw, rh, cb[0], cb[1]));
                    moving = d.dock_cap.cap_only_moving(now);
                }
            } else {
                let chip = lay.chip.zip(lay.chip_clear).map(|(r, cr)| (r, cr, d.queue.overflow_count(), d.chip_hot));
                with_stack_rgba(&theme, 1.0, &items, chip, lay.bounds, |px, rw, rh| blit_premul(back.slice_mut(), cw, ch, px, rw, rh, lay.bounds[0], lay.bounds[1]));
            }
            next_exp = d.queue.next_expiry_ms();
        });
        BitBlt(hdc, 0, 0, cw, ch, back.dc, 0, 0, SRCCOPY);
    }
    EndPaint(hwnd, &ps);
    if moving {
        KillTimer(hwnd, TIMER_EXPIRE);
        DEMO.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.last_count = Some(now); });
        winrust_common::frames::next(hwnd, TIMER_FRAME);
    } else if let Some(ms) = next_exp {
        KillTimer(hwnd, TIMER_FRAME);
        DEMO.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.last_count = Some(now); });
        SetTimer(hwnd, TIMER_EXPIRE, ms.max(16), None);
    } else {
        KillTimer(hwnd, TIMER_FRAME);
        KillTimer(hwnd, TIMER_EXPIRE);
        DEMO.with_borrow_mut(|s| if let Some(d) = s.as_mut() { d.last_count = None; });
    }
}
