//! Unit tests for adaptive notification placement, bounded queuing, analytical spring physics,
//! interruptible velocity preservation, reversible dismissal, capture identity, and cleanup.

use super::anim::CardAnim;
use super::app_icon::{exact_stem_matches, resolve_identity};
use super::draw::sdf_shadow_alpha;
use super::measure::{BTN_H, BTN_ROW_GAP, CHIP_GAP, PAD_X, CardMetrics, btn_origin_x, card_button_rects, card_buttons_for_card, compute_card_height, est_btn_widths, est_text_w, estimate_card_height, layout_button_rows};
use super::model::{CardAction, DEFAULT_TIMEOUT_MS, MAX_PENDING, MAX_VISIBLE, SHOT_TIMEOUT_MS, ToastCard, ToastSource, actions_for};
use super::place::{AnchorInput, BarEdge, NotifySide, PresentMode, card_width, fit_active_with_leaving, fit_visible_count, mode_for, notify_side_from_opt, s, stack_rects};
use super::queue::{DeferredQueue, NotifyQueue};
use super::spring::{Animated, PANEL_SPRING, RETREAT_SPRING, Spring};
use super::gate::{cheap_allows, toast_allowed};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[test]
fn app_cards_stay_off_fullscreen_and_exclusive_display_owner() {
    // QUNS_ACCEPTS_NOTIFICATIONS, no fullscreen window, no display owner: the only case that shows a card.
    assert!(toast_allowed(false, false, Some(5), false, false));
    // QUNS_BUSY (borderless fullscreen / topbar's own fullscreen answer): allowed only until a screen signal blocks it.
    assert!(cheap_allows(false, false, Some(2)));
    assert!(!toast_allowed(false, false, Some(2), true, false));
    assert!(!toast_allowed(false, false, Some(2), false, true));
    // QUNS_RUNNING_D3D_FULL_SCREEN and presentation mode are blocked before any Windows call.
    for quns in [Some(3), Some(4)] {
        assert!(!cheap_allows(false, false, quns));
        assert!(!toast_allowed(false, false, quns, false, false));
    }
    // QUNS_NOT_PRESENT and quiet hours block; unknown/other states pass the cheap gate.
    assert!(!cheap_allows(false, false, Some(1)) && !cheap_allows(false, false, Some(6)));
    for quns in [None, Some(0), Some(7)] {
        assert!(cheap_allows(false, false, quns) && toast_allowed(false, false, quns, false, false));
    }
    // Each remaining input alone blocks the card.
    assert!(!toast_allowed(true, false, Some(5), false, false));
    assert!(!toast_allowed(false, true, Some(5), false, false));
    assert!(!toast_allowed(false, false, Some(5), true, false));
    assert!(!toast_allowed(false, false, Some(5), false, true));
}

fn app_card(id: u32, aumid: &str, body: &str) -> ToastCard {
    ToastCard::new(ToastSource::App { notif_id: id, aumid: aumid.into() }, "Mail".into(), format!("Msg {id}"), body.into(), "12:00:00".into(), DEFAULT_TIMEOUT_MS)
}

fn shot_auto(cid: u64, copied: bool, has_bmp: bool) -> ToastCard {
    ToastCard::new(ToastSource::ScreenshotAuto { capture_id: cid, copied, w: 800, h: 600, has_bmp }, "Screenshot".into(), "Shot".into(), "800 × 600".into(), "12:00:01".into(), SHOT_TIMEOUT_MS)
}

fn anchor(mode: PresentMode, edge: BarEdge, scale: f32, bar_visible: bool) -> AnchorInput {
    anchor_side(mode, edge, NotifySide::Right, scale, bar_visible)
}

fn anchor_side(mode: PresentMode, edge: BarEdge, side: NotifySide, scale: f32, bar_visible: bool) -> AnchorInput {
    let mon = [0, 0, 1920, 1080];
    let (work, bar) = match edge {
        BarEdge::Bottom => ([0, 0, 1920, 1032], [560, 1020, 1360, 1076]),
        BarEdge::Top => ([0, 48, 1920, 1080], [560, 4, 1360, 60]),
        BarEdge::Left => ([60, 0, 1920, 1080], [0, 0, 56, 1080]),
        BarEdge::Right => ([0, 0, 1860, 1080], [1864, 0, 1920, 1080]),
    };
    AnchorInput { mon, work, bar, bar_visible, edge, mode, side, scale, square: false, dock_r: 28.0 * scale }
}

#[test]
fn mode_for_selects_standard_only_for_plain_full_bar() {
    assert_eq!(mode_for(false, false, false, false), PresentMode::Standard);
    assert_eq!(mode_for(true, false, false, false), PresentMode::Floating);
    assert_eq!(mode_for(false, true, false, false), PresentMode::Floating);
    assert_eq!(mode_for(false, false, true, false), PresentMode::Floating);
    assert_eq!(mode_for(false, false, false, true), PresentMode::Floating);
}

#[test]
fn standard_mode_honors_left_and_right_across_edges_multimon_and_dpi() {
    for edge in [BarEdge::Bottom, BarEdge::Top, BarEdge::Left, BarEdge::Right] {
        // Left slides inward from left work edge and clips cleanly against vertical left taskbar.
        let l_inp = anchor_side(PresentMode::Standard, edge, NotifySide::Left, 1.0, true);
        let l_lay = stack_rects(&l_inp, &[96, 96], 0);
        let lf = l_lay.cards[0];
        assert_eq!(lf.target[0], l_inp.work[0] + 14, "left target edge {edge:?}");
        assert!(lf.seed.x + lf.seed.w <= l_inp.work[0] as f32, "left seed off left edge {edge:?}");
        assert_eq!(lf.anchor, (0.0, 0.5));
        assert!(lf.bridge.is_none());
        assert!(l_lay.bounds[0] >= l_inp.work[0], "left bounds never cover vertical taskbar");
        if edge == BarEdge::Top {
            assert!(l_lay.cards[1].target[1] > lf.target[1], "top stacks downward");
        } else {
            assert!(l_lay.cards[1].target[1] < lf.target[1], "{edge:?} stacks upward");
        }

        // Right slides inward from right work edge and clips cleanly against vertical right taskbar.
        let r_inp = anchor_side(PresentMode::Standard, edge, NotifySide::Right, 1.0, true);
        let r_lay = stack_rects(&r_inp, &[96, 96], 0);
        let rf = r_lay.cards[0];
        assert_eq!(rf.target[2], r_inp.work[2] - 14, "right target edge {edge:?}");
        assert!(rf.seed.x >= r_inp.work[2] as f32, "right seed off right edge {edge:?}");
        assert_eq!(rf.anchor, (1.0, 0.5));
        assert!(rf.bridge.is_none());
        assert!(r_lay.bounds[2] <= r_inp.work[2], "right bounds never cover vertical taskbar");
        if edge == BarEdge::Top {
            assert!(r_lay.cards[1].target[1] > rf.target[1], "top right stacks downward");
        } else {
            assert!(r_lay.cards[1].target[1] < rf.target[1], "{edge:?} right stacks upward");
        }
    }

    // Multi-monitor negative origin + mixed DPI (125%, 150%, 200%).
    for scale in [1.25f32, 1.5, 2.0] {
        let mon = [-2560, -200, 0, 1240];
        let work = [-2560, -200, 0, 1240 - s(48, scale)];
        for side in [NotifySide::Left, NotifySide::Right] {
            let inp = AnchorInput { mon, work, bar: [-2560, work[3], 0, 1240], bar_visible: true, edge: BarEdge::Bottom, mode: PresentMode::Standard, side, scale, square: false, dock_r: 0.0 };
            let lay = stack_rects(&inp, &[s(96, scale)], 0);
            assert!(lay.bounds[0] >= mon[0] && lay.bounds[2] <= mon[2], "stays on negative-origin monitor at {scale}");
            assert!(lay.bounds[1] >= mon[1] && lay.bounds[3] <= mon[3]);
            let margin = s(14, scale);
            if side == NotifySide::Right {
                assert_eq!(lay.cards[0].target[2], work[2] - margin);
            } else {
                assert_eq!(lay.cards[0].target[0], work[0] + margin);
            }
        }
    }
}

#[test]
fn live_side_change_preserves_continuity_and_shares_preference_key() {
    use super::liquid::{AnchorSample, DockCapState};
    use super::place::DockBridge;

    // Preference key parity between bar_state OPTS and WinRust Settings.
    assert_eq!(crate::OPTS[crate::Opt::NotifySide as usize].1, "topbar-notify-side.txt");

    // Live anchor switch on active CardAnim keeps screen-space card x/y identical with zero jump.
    let t0 = Instant::now();
    let r_inp = anchor_side(PresentMode::Standard, BarEdge::Bottom, NotifySide::Right, 1.0, true);
    let l_inp = anchor_side(PresentMode::Standard, BarEdge::Bottom, NotifySide::Left, 1.0, true);
    let r_slot = stack_rects(&r_inp, &[96], 0).cards[0];
    let l_slot = stack_rects(&l_inp, &[96], 0).cards[0];
    let mut anim = CardAnim::spawn(t0, r_slot.seed, r_slot.target_shape, r_slot.anchor, false, false);
    let t_sw = t0 + Duration::from_millis(80);
    let before = anim.sample(t_sw).shape;
    anim.set_anchor(t_sw, l_slot.anchor);
    anim.retarget_open(t_sw, l_slot.target_shape, false);
    let after = anim.sample(t_sw).shape;
    assert!((before.x - after.x).abs() < 0.05 && (before.y - after.y).abs() < 0.05, "live side switch has no visual jump");

    // Live floating side flip drops old dock-endpoint cap cleanly.
    let mut cap = DockCapState::new();
    let br_r = DockBridge { edge_x: 1320.0, cy: 1042.0, dock_h: 52.0, dock_r: 26.0, right_side: true };
    let br_l = DockBridge { edge_x: 600.0, cy: 1042.0, dock_h: 52.0, dock_r: 26.0, right_side: false };
    cap.update(t0, Some(AnchorSample { uid: 1, shape: super::anim::CardShape { x: 1320.0, y: 1016.0, w: 30.0, h: 52.0, r: 26.0 }, target_w: 364.0, target_gap: 10.0, bridge: br_r, exiting: false }), 1.0, false, false);
    assert!(cap.pose(t_sw, 1.0).pull_dx > 2.0);
    cap.update(t_sw, Some(AnchorSample { uid: 1, shape: super::anim::CardShape { x: 570.0, y: 1016.0, w: 30.0, h: 52.0, r: 26.0 }, target_w: 364.0, target_gap: 10.0, bridge: br_l, exiting: false }), 1.0, false, false);
    assert_eq!(cap.pose(t_sw, 1.0).pull_dx, 0.0);
    assert!(!cap.active_bridge(t_sw + Duration::from_millis(60), 1.0).unwrap().0.right_side);
}

#[test]
fn floating_mode_emerges_horizontally_from_selected_dock_endpoint() {
    // Default Right mode: extends right from dock's right edge, bottom aligned flush with dock bottom.
    assert_eq!(notify_side_from_opt(0), NotifySide::Right);
    assert_eq!(notify_side_from_opt(1), NotifySide::Left);
    assert_eq!(notify_side_from_opt(99), NotifySide::Right);

    let r_inp = anchor_side(PresentMode::Floating, BarEdge::Bottom, NotifySide::Right, 1.0, true);
    let r_lay = stack_rects(&r_inp, &[112, 112], 0);
    assert_eq!(r_lay.cards[0].target[0], r_inp.bar[2] + 10);
    assert_eq!(r_lay.cards[0].target[3], r_inp.bar[3]);
    assert!(r_lay.cards[0].bridge.is_some());
    assert!(!r_lay.cards[0].fallback_stacked);
    assert!(r_lay.cards[1].target[1] < r_lay.cards[0].target[1], "bottom stack goes upward");
    assert_eq!(r_lay.cards[0].anchor, (0.0, 1.0));

    // Left mode mirrors Right mode cleanly.
    let l_inp = anchor_side(PresentMode::Floating, BarEdge::Bottom, NotifySide::Left, 1.0, true);
    let l_lay = stack_rects(&l_inp, &[112, 112], 0);
    assert_eq!(l_lay.cards[0].target[2], l_inp.bar[0] - 10);
    assert_eq!(l_lay.cards[0].target[3], l_inp.bar[3]);
    assert!(l_lay.cards[0].bridge.is_some());
    assert_eq!(l_lay.cards[0].anchor, (1.0, 1.0));

    // Top dock aligns top flush and stacks downward.
    let t_inp = anchor_side(PresentMode::Floating, BarEdge::Top, NotifySide::Right, 1.0, true);
    let t_lay = stack_rects(&t_inp, &[112, 112], 0);
    assert_eq!(t_lay.cards[0].target[0], t_inp.bar[2] + 10);
    assert_eq!(t_lay.cards[0].target[1], t_inp.bar[1]);
    assert!(t_lay.cards[1].target[1] > t_lay.cards[0].target[1], "top stack goes downward");

    // Vertical bars stay outside the bar edge.
    let left_bar = anchor(PresentMode::Floating, BarEdge::Left, 1.0, true);
    assert!(stack_rects(&left_bar, &[112], 0).cards[0].target[0] >= left_bar.bar[2]);
    let right_bar = anchor(PresentMode::Floating, BarEdge::Right, 1.0, true);
    assert!(stack_rects(&right_bar, &[112], 0).cards[0].target[2] <= right_bar.bar[0]);

    // Auto-hidden floating bar aligns to the selected corner edge without crashing.
    let hid_r = anchor_side(PresentMode::Floating, BarEdge::Bottom, NotifySide::Right, 1.0, false);
    assert_eq!(stack_rects(&hid_r, &[112], 0).cards[0].target[2], hid_r.work[2] - 14);
    let hid_l = anchor_side(PresentMode::Floating, BarEdge::Bottom, NotifySide::Left, 1.0, false);
    assert_eq!(stack_rects(&hid_l, &[112], 0).cards[0].target[0], hid_l.work[0] + 14);
}

#[test]
fn long_dock_falls_back_above_endpoint_and_stays_inside_monitor() {
    let long_dock = AnchorInput {
        mon: [1920, 0, 3840, 1080],
        work: [1920, 0, 3840, 1032],
        bar: [2120, 1020, 3680, 1076], // only 160 px free on right, 200 px free on left -> fallback needed!
        bar_visible: true,
        edge: BarEdge::Bottom,
        mode: PresentMode::Floating,
        side: NotifySide::Right,
        scale: 1.5, // mixed-DPI secondary monitor
        square: false,
        dock_r: 28.0,
    };
    let lay = stack_rects(&long_dock, &[168], 0);
    let c = lay.cards[0];
    assert!(c.fallback_stacked);
    assert!(c.bridge.is_none());
    assert!(c.target[3] < long_dock.bar[1], "never covers dock icons/clock/tray");
    assert_eq!(c.target[2], long_dock.bar[2], "preserves Right endpoint alignment");
    // Bounds strictly clamped to secondary monitor so nothing bleeds onto primary.
    assert!(lay.bounds[0] >= long_dock.mon[0] && lay.bounds[2] <= long_dock.mon[2]);
    assert!(lay.bounds[1] >= long_dock.mon[1] && lay.bounds[3] <= long_dock.mon[3]);

    let long_left = AnchorInput { side: NotifySide::Left, ..long_dock };
    let ll = stack_rects(&long_left, &[168], 0);
    assert!(ll.cards[0].fallback_stacked);
    assert_eq!(ll.cards[0].target[0], long_left.bar[0], "preserves Left endpoint alignment");
    assert!(ll.bounds[0] >= long_left.mon[0] && ll.bounds[2] <= long_left.mon[2]);
}

#[test]
fn dpi_scales_layout_and_caps_visible_cards() {
    for scale in [1.0f32, 1.25, 1.5] {
        let inp = anchor(PresentMode::Floating, BarEdge::Bottom, scale, true);
        let w = card_width(inp.work[2] - inp.work[0], scale);
        let h = estimate_card_height(&app_card(1, "", "Body"), w, scale);
        let lay = stack_rects(&inp, &[h, h], 2);
        let rw = lay.cards[0].target[2] - lay.cards[0].target[0];
        assert!(rw >= (360.0 * scale) as i32 && rw <= (370.0 * scale) as i32, "scale {scale}: width {rw}");
        assert!(lay.chip.is_some() && lay.chip_clear.is_some());
    }
    assert_eq!(fit_visible_count([0, 0, 1920, 1080], &[96, 96, 96, 96], 1.0, false), MAX_VISIBLE);
    assert!(fit_visible_count([0, 0, 800, 250], &[96, 96, 96, 96], 1.0, true) <= 2);
}

#[test]
fn bounded_queue_evicts_oldest_pending_and_counts_overflow() {
    let mut q = NotifyQueue::new();
    let mut evicted = Vec::new();
    for i in 0..(MAX_VISIBLE + MAX_PENDING + 5) {
        evicted.extend(q.push(app_card(i as u32, "", "x"), MAX_VISIBLE));
    }
    assert_eq!(q.visible.len(), MAX_VISIBLE);
    assert_eq!(q.pending.len(), MAX_PENDING);
    assert_eq!(q.dropped_overflow, 5);
    assert_eq!(q.overflow_count(), MAX_PENDING + 5);
    assert_eq!(evicted.len(), 5);
}

#[test]
fn hover_pauses_timeout_without_adding_time_and_catches_leaving_card() {
    let mut q = NotifyQueue::new();
    q.push(app_card(1, "a!b", "hello"), MAX_VISIBLE);
    let uid = q.visible[0].uid;
    assert!(!q.tick(2000.0));
    let before = q.visible[0].remaining_ms;
    q.set_hover(Some(uid));
    assert!(!q.tick(10_000.0));
    assert_eq!(q.visible[0].remaining_ms, before);
    q.set_hover(None);
    assert!(q.tick(4500.0));
    assert!(q.visible[0].leaving);
    // Hovering a departing card reverses dismissal safely.
    q.set_hover(Some(uid));
    assert!(!q.visible[0].leaving);
    assert!(q.visible[0].remaining_ms >= 1500.0);
}

#[test]
fn analytical_spring_matches_derivative_and_retreat_has_zero_overshoot() {
    for z in [0.6, 0.8, 1.0, 1.4] {
        let sp = Spring::new(15.0, z);
        let h = 1e-3;
        for t in [0.04f32, 0.15, 0.4] {
            let num_v = (sp.sample(10.0, -30.0, 100.0, t + h).0 - sp.sample(10.0, -30.0, 100.0, t - h).0) / (2.0 * h);
            let (_, ana_v) = sp.sample(10.0, -30.0, 100.0, t);
            assert!((num_v - ana_v).abs() < 0.25, "z={z} t={t} num={num_v} ana={ana_v}");
        }
    }
    assert!(PANEL_SPRING.overshoot() > 0.0 && PANEL_SPRING.overshoot() < 0.03);
    assert_eq!(RETREAT_SPRING.overshoot(), 0.0);
    // Analytical evaluation is identical regardless of frame rate (60/120/144/165 Hz vs delayed frame).
    let at_300ms_direct = PANEL_SPRING.sample(0.0, 0.0, 364.0, 0.3);
    let at_300ms_after_120hz = PANEL_SPRING.sample(0.0, 0.0, 364.0, 36.0 / 120.0);
    assert!((at_300ms_direct.0 - at_300ms_after_120hz.0).abs() < 1e-3);
}

#[test]
fn interrupting_animated_preserves_position_and_velocity() {
    let t0 = Instant::now();
    let mut a = Animated::new(0.0, t0);
    a.go(t0, 200.0, Some(PANEL_SPRING));
    let mid = t0 + Duration::from_millis(80);
    let (x1, v1) = a.at(mid);
    a.go(mid, 40.0, Some(RETREAT_SPRING));
    let (x2, v2) = a.at(mid);
    assert!((x1 - x2).abs() < 1e-3);
    assert!((v1 - v2).abs() < 1e-2 && v1 > 0.0);
}

#[test]
fn card_anim_expands_from_dock_and_reverses_without_overshoot_and_reduced_snaps() {
    let inp = anchor(PresentMode::Floating, BarEdge::Bottom, 1.0, true);
    let slot = stack_rects(&inp, &[96], 0).cards[0];
    let t0 = Instant::now();
    let mut anim = CardAnim::spawn(t0, slot.seed, slot.target_shape, slot.anchor, true, false);
    let f0 = anim.sample(t0);
    assert_eq!(f0.shape.w, slot.seed.w);
    assert_eq!(f0.content_alpha, 0.0, "content stays hidden while card is a tiny capsule");

    let mid = t0 + Duration::from_millis(120);
    let fm = anim.sample(mid);
    assert!(fm.shape.w > slot.seed.w && fm.shape.h > slot.seed.h);
    // Horizontal dock capsule starts rounder (dock height / 2) and morphs down to card radius.
    assert!(fm.shape.r < slot.seed.r && fm.shape.r >= slot.target_shape.r - 2.0);
    let end = t0 + Duration::from_secs(2);
    let fe = anim.sample(end);
    assert!((fe.shape.w - slot.target_shape.w).abs() < 0.5);
    assert_eq!(fe.content_alpha, 1.0);
    assert!(!anim.is_moving(end));

    // Interrupt mid-flight back into the dock: must stay continuous and finish cleanly.
    let before = anim.sample(mid);
    anim.retarget_exit(mid, slot.seed, false);
    let after = anim.sample(mid);
    assert!((before.shape.w - after.shape.w).abs() < 0.5);
    assert!(anim.exit_done(mid + Duration::from_secs(2), false));

    // Reduced motion snaps straight to target.
    let r = CardAnim::spawn(t0, slot.seed, slot.target_shape, slot.anchor, true, true);
    assert_eq!(r.sample(t0).shape, slot.target_shape);
    assert!(!r.is_moving(t0));
}

#[test]
fn screenshot_actions_and_capture_ids_are_strictly_isolated() {
    assert_eq!(actions_for(&shot_auto(1, true, true)), [CardAction::EditShot]);
    assert_eq!(actions_for(&shot_auto(2, false, true)), [CardAction::RetryCopy, CardAction::EditShot]);
    assert!(actions_for(&shot_auto(3, false, false)).is_empty());
    let vid = ToastCard::new(ToastSource::ScreenshotSaved { path: PathBuf::from("a.mp4"), size: "1 MB".into(), video: true }, "S".into(), "R".into(), "".into(), "12:00".into(), SHOT_TIMEOUT_MS);
    assert_eq!(actions_for(&vid), [CardAction::EditShot, CardAction::OpenFolder]);
    // Third-party app cards expose only OpenApp (when AUMID exists) + optional expand.
    let app = app_card(7, "Mail!App", "hi");
    assert_eq!(actions_for(&app), [CardAction::OpenApp]);

    // Consecutive captures remain distinct and removing #1 never removes #2.
    let mut q = NotifyQueue::new();
    q.push(shot_auto(10, false, true), MAX_VISIBLE);
    q.push(shot_auto(11, true, true), MAX_VISIBLE);
    q.mark_shot_copied(10);
    assert_eq!(q.visible.iter().find(|c| c.source.capture_id() == Some(10)).map(|c| matches!(c.source, ToastSource::ScreenshotAuto { copied: true, .. })), Some(true));
    assert_eq!(q.take_by_capture_id(10).unwrap().source.capture_id(), Some(10));
    assert_eq!(q.visible.len(), 1);
    assert_eq!(q.visible[0].source.capture_id(), Some(11));
}

#[test]
fn clear_non_screenshots_preserves_screenshot_cards_for_fullscreen() {
    let mut q = NotifyQueue::new();
    q.push(app_card(1, "a", "x"), MAX_VISIBLE);
    q.push(shot_auto(2, true, true), MAX_VISIBLE);
    let dropped = q.clear_non_screenshots();
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].source, ToastSource::App { notif_id: 1, aumid: "a".into() });
    assert_eq!(q.visible.len(), 1);
    assert_eq!(q.visible[0].source.capture_id(), Some(2));
}

#[test]
fn app_activation_dismisses_only_on_success_and_retains_or_expands_on_failure() {
    use super::input::{AppOutcome, app_activation_outcome};
    // Successful activation (via body click, Open button, or Enter/Space) dismisses the card.
    assert_eq!(app_activation_outcome(true, false, false), AppOutcome::Dismiss);
    assert_eq!(app_activation_outcome(true, true, false), AppOutcome::Dismiss);
    // Failed activation retains the notification, and expands long/multiline content once.
    assert_eq!(app_activation_outcome(false, true, false), AppOutcome::Expand);
    assert_eq!(app_activation_outcome(false, true, true), AppOutcome::Retain);
    assert_eq!(app_activation_outcome(false, false, false), AppOutcome::Retain);
}

#[test]
fn animated_hitboxes_follow_rendered_content_during_entrance_and_reposition() {
    use super::anim::ShapeFrame;
    use super::input::{ACTIONABLE_ALPHA, hit_test_card, pointer_in_frame};
    use super::place::content_rect_for_frame;

    let inp = anchor_side(PresentMode::Floating, BarEdge::Bottom, NotifySide::Right, 1.0, true);
    let slot = stack_rects(&inp, &[112], 0).cards[0];
    let card = app_card(9, "Discord!App", "hi");
    let acts = actions_for(&card);
    let bx0 = btn_origin_x(false, 1.0);
    let bw = est_btn_widths(&card, &acts, 1.0);

    // 1. Invisible/faint content during entrance suppresses all clicks (never activates OpenCard/OpenApp).
    let cx = (slot.seed.x + slot.seed.w * 0.5) as i32;
    let cy = (slot.seed.y + slot.seed.h * 0.5) as i32;
    let early = ShapeFrame { shape: slot.seed, opacity: 0.5, content_alpha: 0.0 };
    assert_eq!(hit_test_card(early, false, slot.anchor, slot.target, cx, cy, bx0, &bw, 1.0), None);
    let faint = ShapeFrame { shape: slot.target_shape, opacity: 0.9, content_alpha: ACTIONABLE_ALPHA - 0.05 };
    assert_eq!(hit_test_card(faint, false, slot.anchor, slot.target, slot.target[0] + 20, slot.target[1] + 20, bx0, &bw, 1.0), None);

    // 2. Visible, non-leaving card accepts both body clicks and button clicks.
    let visible = ShapeFrame { shape: slot.target_shape, opacity: 1.0, content_alpha: ACTIONABLE_ALPHA };
    assert_eq!(hit_test_card(visible, false, slot.anchor, slot.target, slot.target[0] + 20, slot.target[1] + 20, bx0, &bw, 1.0), Some(None));
    let full_open = card_button_rects(slot.target, bx0, &bw, 1.0).into_iter().find(|(_, a)| *a == CardAction::OpenApp).unwrap().0;
    assert_eq!(full_open[0], slot.target[0] + bx0, "action pill shares unified left margin across all providers");
    assert_eq!(hit_test_card(visible, false, slot.anchor, slot.target, (full_open[0] + full_open[2]) / 2, (full_open[1] + full_open[3]) / 2, bx0, &bw, 1.0), Some(Some(CardAction::OpenApp)));

    // 3. Card retracting during dismissal blocks action dispatch while remaining hover-catchable.
    let retracting = ShapeFrame { shape: slot.target_shape, opacity: 0.85, content_alpha: 0.85 };
    assert!(pointer_in_frame(retracting, slot.target[0] + 20, slot.target[1] + 20));
    assert_eq!(hit_test_card(retracting, true, slot.anchor, slot.target, slot.target[0] + 20, slot.target[1] + 20, bx0, &bw, 1.0), None);
    assert_eq!(hit_test_card(retracting, true, slot.anchor, slot.target, (full_open[0] + full_open[2]) / 2, (full_open[1] + full_open[3]) / 2, bx0, &bw, 1.0), None);

    // 4. Rapid clicks during stack repositioning track live rendered button positions and ignore stale targets.
    let shifted_shape = super::anim::CardShape { y: slot.target_shape.y - 60.0, ..slot.target_shape };
    let shifted = ShapeFrame { shape: shifted_shape, opacity: 1.0, content_alpha: 1.0 };
    let rendered_content = content_rect_for_frame(shifted_shape, slot.anchor, slot.target);
    let open_btn = card_button_rects(rendered_content, bx0, &bw, 1.0).into_iter().find(|(_, a)| *a == CardAction::OpenApp).unwrap().0;
    let (bx, by) = ((open_btn[0] + open_btn[2]) / 2, (open_btn[1] + open_btn[3]) / 2);
    assert_eq!(hit_test_card(shifted, false, slot.anchor, slot.target, bx, by, bx0, &bw, 1.0), Some(Some(CardAction::OpenApp)));
    assert_eq!(hit_test_card(shifted, false, slot.anchor, slot.target, bx, by + 60, bx0, &bw, 1.0), None);
    assert_eq!(hit_test_card(shifted, true, slot.anchor, slot.target, bx, by, bx0, &bw, 1.0), None);
}

#[test]
fn dynamic_heights_eliminate_dead_space_and_never_overlap_across_layouts() {
    let w = 364;
    let short_no_btn = ToastCard::new(ToastSource::Reminder, "Reminder".into(), "Ping".into(), "".into(), "12:00".into(), DEFAULT_TIMEOUT_MS);
    let short_btn = app_card(1, "Discord!App", "Ready.");
    let mut long_exp = app_card(2, "Mail!App", "Line one of a detailed update\nLine two with additional context\nLine three for expansion testing\nLine four verifies growth");
    long_exp.expanded = true;
    let shot = shot_auto(5, false, true);

    let h_no_btn = estimate_card_height(&short_no_btn, w, 1.0);
    let h_btn = estimate_card_height(&short_btn, w, 1.0);
    let h_exp = estimate_card_height(&long_exp, w, 1.0);
    let h_shot = estimate_card_height(&shot, w, 1.0);
    assert!(h_no_btn < h_btn, "compact no-button card ({h_no_btn}) < button card ({h_btn})");
    assert!(h_btn < h_exp, "button card ({h_btn}) < expanded multiline card ({h_exp})");
    assert!(h_shot >= compute_card_height(CardMetrics { meta_h: 16, title_h: 22, body_h: 18, thumb_h: 66, btn_rows: 1, is_screenshot: true }, 1.0));

    // Mixed dynamic heights + integrated overflow strip must never overlap across edges or sides.
    let heights = [h_shot, h_no_btn, h_exp, h_btn];
    for edge in [BarEdge::Bottom, BarEdge::Top, BarEdge::Left, BarEdge::Right] {
        for side in [NotifySide::Right, NotifySide::Left] {
            let inp = anchor_side(PresentMode::Floating, edge, side, 1.0, true);
            let lay = stack_rects(&inp, &heights, 3);
            for pair in lay.cards.windows(2) {
                let (a, b) = (pair[0].target, pair[1].target);
                let disjoint = a[3] <= b[1] || b[3] <= a[1];
                assert!(disjoint, "overlap edge={edge:?} side={side:?} a={a:?} b={b:?}");
            }
            if let Some(chip) = lay.chip {
                let outer = lay.cards.last().unwrap().target;
                let gap = if edge == BarEdge::Top { chip[1] - outer[3] } else { outer[1] - chip[3] };
                assert_eq!(gap, s(CHIP_GAP, 1.0), "chip tightly integrated edge={edge:?} side={side:?}");
                assert_eq!(chip[0], outer[0]);
                assert_eq!(chip[2], outer[2]);
            }
        }
    }
}

#[test]
fn button_heights_and_long_translations_stay_within_card_width() {
    for scale in [1.0f32, 1.25, 1.5] {
        let w = card_width(1920, scale);
        let card = ToastCard::new(ToastSource::ScreenshotSaved { path: PathBuf::from("a.png"), size: "1 MB".into(), video: false }, "Shot".into(), "Saved".into(), "1920 x 1080".into(), "12:00".into(), SHOT_TIMEOUT_MS);
        let acts = actions_for(&card);
        let btns = card_buttons_for_card([0, 0, w, 160], &card, &acts, scale);
        for (r, act) in btns {
            assert!(r[0] >= 0 && r[2] <= w, "scale {scale} act={act:?} r={r:?} w={w}");
            if act != CardAction::Dismiss {
                let bh = r[3] - r[1];
                assert_eq!(bh, s(BTN_H, scale), "pill height matches 29 logical px at {scale}");
            }
        }
        // Long German/Russian/Traditional Chinese action labels never overflow pill width or drop buttons.
        let long_bw = [(CardAction::RetryCopy, est_text_w("Erneut kopieren", 12, scale)), (CardAction::EditShot, est_text_w("Bearbeiten", 12, scale))];
        let long_btns = card_button_rects([0, 0, w, 200], btn_origin_x(true, scale), &long_bw, scale);
        assert_eq!(long_btns.len(), 3);
        assert!(long_btns.iter().all(|(r, _)| r[2] <= w));
    }
}

#[test]
fn short_time_and_strict_app_icon_identity_matching() {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond) = (2026, 12, 26, 9, 8, 45);
    assert_eq!(unsafe { crate::clock::short_time_for(&t, 0x0409, true) }, "09:08");
    let loc = unsafe { crate::clock::short_time_for(&t, 0x0409, false) };
    assert!(!loc.contains(":45") && loc.contains("08"), "localized short time omits seconds: {loc}");

    // Strict exact stem equality rejects ambiguous substrings.
    assert!(exact_stem_matches(r"C:\Users\me\AppData\Discord\Discord.exe", "Discord"));
    assert!(exact_stem_matches("Telegram.lnk", "telegram"));
    assert!(!exact_stem_matches("decode.exe", "code"));
    assert!(!exact_stem_matches("barcode.exe", "code"));
    assert!(!exact_stem_matches("gmail-notifier.exe", "mail"));
    assert!(!exact_stem_matches("wechat.exe", "chat"));
    assert!(!exact_stem_matches("knowledge.exe", "edge"));
    assert!(!exact_stem_matches("1password.exe", "word"));
    assert!(!exact_stem_matches("ab.exe", "ab"));

    // Exact AUMID wins; empty-AUMID fallback requires exact stem & uniqueness; never steals another AUMID's icon.
    let entries = [
        ("chatgpt.app", r"C:\Apps\ChatGPT.exe", 11),
        ("skydive.app", r"C:\Apps\ChatGPT.exe", 22),
        ("", r"C:\Apps\Discord.exe", 33),
        ("", r"C:\Other\Discord.exe", 44), // ambiguous duplicate stem with different icon handle
        ("", r"C:\Apps\Telegram.exe", 55),
    ];
    assert_eq!(resolve_identity(&entries, "Skydive.App", "ChatGPT"), Some(22));
    assert_eq!(resolve_identity(&entries, "unknown.app", "ChatGPT"), None);
    assert_eq!(resolve_identity(&entries, "", "Discord"), None);
    assert_eq!(resolve_identity(&entries, "", "Telegram"), Some(55));
}

#[test]
fn cumulative_mixed_heights_fit_720p_150dpi_and_rebalance_into_pending() {
    // 1280x720 work area (648 px tall after 48 px bar) at 150% DPI with mixed-height cards.
    let work_720 = [0, 0, 1280, 648];
    let mixed = [140, 260, 190, 160]; // sum + gaps = 780 > 648 -> must NOT fit all 4!
    let cap = fit_visible_count(work_720, &mixed, 1.5, false);
    assert!((1..4).contains(&cap), "cap={cap} must shrink for cumulative height at 720p/150%");

    // Verify exact cumulative height of kept cards + gaps + overflow strip stays inside work height.
    let margin = s(14, 1.5);
    let gap = s(10, 1.5);
    let chip_res = s(26, 1.5) + s(CHIP_GAP, 1.5);
    let used: i32 = mixed[..cap].iter().sum::<i32>() + (cap.saturating_sub(1) as i32) * gap + chip_res;
    assert!(used <= (work_720[3] - work_720[1]) - margin * 2, "used={used} overflows avail");

    // Exact boundary test: 3 cards that fit WITHOUT overflow chip stay visible when no pending cards exist.
    assert_eq!(fit_visible_count([0, 0, 1920, 348], &[100, 100, 100], 1.0, false), 3);
    assert_eq!(fit_visible_count([0, 0, 1920, 347], &[100, 100, 100], 1.0, false), 2);

    // Queue rebalance moves excess active cards to pending without losing them.
    let mut q = NotifyQueue::new();
    for i in 1..=4 {
        q.push(app_card(i, "", "msg"), MAX_VISIBLE);
    }
    let evicted = q.rebalance_visible(cap);
    assert!(evicted.is_empty());
    assert_eq!(q.visible.len(), cap);
    assert_eq!(q.pending.len(), 4 - cap);
    assert_eq!(q.visible.len() + q.pending.len(), 4);
}

#[test]
fn long_localized_actions_wrap_without_dropping_any_button() {
    let bw = [
        (CardAction::RetryCopy, est_text_w("Не удалось скопировать", 12, 1.0)),
        (CardAction::EditShot, est_text_w("Bearbeiten", 12, 1.0)),
        (CardAction::OpenFolder, 0),
    ];
    let narrow_w = 240;
    let content_w = narrow_w - s(28, 1.0);
    let (placed, rows) = layout_button_rows(content_w, &bw, 1.0);
    assert_eq!(placed.len(), 3, "no action button may be dropped when horizontal space runs out");
    assert!(rows >= 2, "buttons should wrap onto multiple rows (rows={rows})");

    let h1 = compute_card_height(CardMetrics { meta_h: 16, title_h: 22, body_h: 18, thumb_h: 66, btn_rows: 1, is_screenshot: true }, 1.0);
    let h2 = compute_card_height(CardMetrics { meta_h: 16, title_h: 22, body_h: 18, thumb_h: 66, btn_rows: rows, is_screenshot: true }, 1.0);
    assert_eq!(h2 - h1, (rows - 1) * (s(BTN_H, 1.0) + s(BTN_ROW_GAP, 1.0)));

    let btn_x = s(PAD_X, 1.0);
    let rects = card_button_rects([0, 0, narrow_w, h2], btn_x, &bw, 1.0);
    assert_eq!(rects.len(), 4, "close + all 3 actions must remain present and clickable");
    let pills: Vec<_> = rects.iter().filter(|(_, a)| *a != CardAction::Dismiss).collect();
    for (r, _) in &pills {
        assert!(r[0] >= 0 && r[2] <= narrow_w && r[3] < h2);
    }
    for i in 0..pills.len() {
        for j in (i + 1)..pills.len() {
            let (a, b) = (pills[i].0, pills[j].0);
            let disjoint = a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1];
            assert!(disjoint, "wrapped button overlap: {a:?} vs {b:?}");
        }
    }
}

#[test]
fn idle_expiry_timer_and_sdf_shadow_behave_smoothly() {
    let mut q = NotifyQueue::new();
    assert_eq!(q.next_expiry_ms(), None, "no timer when empty");
    q.push(app_card(1, "a", "x"), MAX_VISIBLE);
    assert_eq!(q.next_expiry_ms(), Some(6000));
    let u = q.visible[0].uid;
    q.set_hover(Some(u));
    assert_eq!(q.next_expiry_ms(), None, "no timer when hovered (0 idle wakeups)");
    q.set_hover(None);
    assert_eq!(q.next_expiry_ms(), Some(6000));

    // Dual-falloff SDF shadow decays monotonically outside the card and vanishes past reach.
    let a_edge = sdf_shadow_alpha(100.5, 50.0, 50.0, 50.0, 50.0, 40.0, 14.0, 18.0, 0.5);
    let a_mid = sdf_shadow_alpha(108.0, 50.0, 50.0, 50.0, 50.0, 40.0, 14.0, 18.0, 0.5);
    let a_far = sdf_shadow_alpha(125.0, 50.0, 50.0, 50.0, 50.0, 40.0, 14.0, 18.0, 0.5);
    assert!(a_edge > a_mid && a_mid > a_far && a_far == 0);
}

#[test]
fn elapsed_lifetime_persists_across_redraws_new_cards_and_hover_pause() {
    let mut q = NotifyQueue::new();
    q.push(app_card(1, "a!b", "first"), MAX_VISIBLE);
    let u1 = q.visible[0].uid;

    // Repeated redraws (500 ms each) consume exact elapsed time without resetting lifetime.
    for _ in 0..8 {
        assert!(!q.tick(500.0));
    }
    assert!((q.visible[0].remaining_ms - 2000.0).abs() < 1e-2);

    // New card arriving leaves card 1 with 2000 ms remaining while card 2 starts at full 6000 ms.
    q.push(app_card(2, "c!d", "second"), MAX_VISIBLE);
    let u2 = q.visible[0].uid;
    assert_eq!(q.next_expiry_ms(), Some(2000));

    // Hovering card 1 pauses only card 1; card 2 keeps ticking down.
    q.set_hover(Some(u1));
    assert!(!q.tick(1500.0));
    assert!((q.find(u1).unwrap().remaining_ms - 2000.0).abs() < 1e-2);
    assert!((q.find(u2).unwrap().remaining_ms - 4500.0).abs() < 1e-2);
    assert_eq!(q.next_expiry_ms(), Some(4500));

    // Unhovering resumes card 1; after 2000 ms card 1 expires on schedule while card 2 stays active.
    q.set_hover(None);
    assert!(q.tick(2000.0));
    assert!(q.find(u1).unwrap().leaving);
    assert!(!q.find(u2).unwrap().leaving);
    assert!((q.find(u2).unwrap().remaining_ms - 2500.0).abs() < 1e-2);
}

#[test]
fn press_release_requires_matching_target_for_body_buttons_and_clear_all() {
    use super::input::{PressTarget, match_press_release};

    let b1 = Some(PressTarget::CardBody(1));
    let b2 = Some(PressTarget::CardBody(2));
    let edit1 = Some(PressTarget::CardBtn(1, CardAction::EditShot));
    let dismiss1 = Some(PressTarget::CardBtn(1, CardAction::Dismiss));
    let clear = Some(PressTarget::ClearAll);

    assert_eq!(match_press_release(b1, b1), b1);
    assert_eq!(match_press_release(edit1, edit1), edit1);
    assert_eq!(match_press_release(clear, clear), clear);

    // Mismatched targets, cancelled drags, and releases without prior mouse-down perform no action.
    assert_eq!(match_press_release(b1, b2), None);
    assert_eq!(match_press_release(edit1, dismiss1), None);
    assert_eq!(match_press_release(edit1, b1), None);
    assert_eq!(match_press_release(clear, b1), None);
    assert_eq!(match_press_release(b1, clear), None);
    assert_eq!(match_press_release(None, b1), None);
    assert_eq!(match_press_release(b1, None), None);
}

#[test]
fn deferred_queue_bounds_flyout_floods_and_reports_overflow() {
    let mut dq = DeferredQueue::new();
    let mut evicted = Vec::new();
    for i in 0..(MAX_PENDING + 7) {
        if let Some(old) = dq.push(app_card(i as u32, "m!a", "flood")) {
            evicted.push(old);
        }
    }
    assert_eq!(dq.len(), MAX_PENDING);
    assert_eq!(dq.dropped, 7);
    assert_eq!(evicted.len(), 7);
    let (drained, dropped) = dq.drain();
    assert_eq!(drained.len(), MAX_PENDING);
    assert_eq!(dropped, 7);
    assert_eq!(dq.len(), 0);
    assert_eq!(dq.dropped, 0);
}

#[test]
fn leaving_cards_reserve_stack_height_to_prevent_overlap_during_promotion() {
    // 720p-like tight work height (410 px usable -> 382 px after margins):
    // leaving card (160 px) + active card (140 px) + pending card (150 px) cannot all fit at once!
    let work = [0, 0, 1280, 410];
    let with_leaving = [(160, true), (140, false), (150, false)];
    assert_eq!(fit_active_with_leaving(work, &with_leaving, 1.0, false), 1, "pending card must wait while leaving card occupies stack");

    // Once the leaving card finishes exiting, active (140 px) + pending (150 px) + gap (10 px) = 300 px <= 382 px fit cleanly.
    let after_exit = [(140, false), (150, false)];
    assert_eq!(fit_active_with_leaving(work, &after_exit, 1.0, false), 2);
    let inp = AnchorInput { mon: [0, 0, 1280, 450], work, bar: [340, 410, 940, 446], bar_visible: true, edge: BarEdge::Bottom, mode: PresentMode::Floating, side: NotifySide::Right, scale: 1.0, square: false, dock_r: 18.0 };
    let lay = stack_rects(&inp, &[140, 150], 0);
    assert!(lay.cards[1].target[3] <= lay.cards[0].target[1], "zero overlap after promotion");
}

#[cfg(feature = "notify-preview")]
#[test]
fn preview_tracks_pending_uids_promotes_by_measured_height_prunes_stale_and_handles_body_clicks() {
    use super::measure::fallback_measure;
    use super::preview_export::{body_click_dismisses, promote_fitting_in, prune_stale};
    use std::collections::HashMap;

    let work = [0, 0, 1280, 460]; // tight height forcing pending queue for mixed heights
    let mut q = NotifyQueue::new();
    let mut measures = HashMap::new();
    let mut anims = HashMap::new();
    let t0 = Instant::now();

    // Push 6 simultaneous mixed-height cards (more than MAX_VISIBLE = 4).
    let heights = [120, 160, 110, 180, 140, 90];
    let mut uids = Vec::new();
    for (i, &h) in heights.iter().enumerate() {
        let src = if i == 1 {
            ToastSource::ScreenshotAuto { capture_id: 99, copied: true, w: 1920, h: 1080, has_bmp: true }
        } else {
            ToastSource::App { notif_id: i as u32, aumid: "Discord!App".into() }
        };
        let c = ToastCard::new(src, "Discord".into(), format!("Note {i}"), "body".into(), "12:00".into(), DEFAULT_TIMEOUT_MS);
        let mut m = fallback_measure(&c, 364, 1.0);
        m.height = h;
        let evicted = q.push(c, MAX_VISIBLE);
        let uid = q.last_uid();
        uids.push(uid);
        measures.insert(uid, m);
        prune_stale(&mut measures, &mut anims, &evicted);
    }
    // Cards 5 and 6 entered pending, yet their measurements must map to their OWN uids (never visible.first()).
    assert_eq!(q.visible.len(), 4);
    assert_eq!(q.pending.len(), 2);
    assert_eq!(measures[&uids[4]].height, 140);
    assert_eq!(measures[&uids[5]].height, 90);
    assert_eq!(measures[&uids[0]].height, 120);

    // Populate anims for visible cards and simulate body clicks (without launching apps).
    for c in &q.visible {
        let shp = super::anim::CardShape { x: 0.0, y: 0.0, w: 364.0, h: 120.0, r: 14.0 };
        anims.insert(c.uid, CardAnim::spawn(t0, shp, shp, (0.0, 1.0), true, true));
    }
    assert!(body_click_dismisses(&ToastSource::App { notif_id: 1, aumid: "Discord!App".into() }));
    assert!(body_click_dismisses(&ToastSource::ScreenshotAuto { capture_id: 1, copied: true, w: 100, h: 100, has_bmp: true }));
    assert!(!body_click_dismisses(&ToastSource::ScreenshotAuto { capture_id: 2, copied: false, w: 100, h: 100, has_bmp: false }));
    assert!(body_click_dismisses(&ToastSource::ScreenshotSaved { path: PathBuf::from("a.png"), size: "1 MB".into(), video: false }));
    assert!(!body_click_dismisses(&ToastSource::Reminder));

    // Rebalance for tight work height and verify excess cards move to pending without losing measurements.
    let items_h: Vec<(i32, bool)> = q.visible.iter().map(|c| (measures[&c.uid].height, c.leaving)).collect();
    let demoted = q.rebalance_visible(fit_active_with_leaving(work, &items_h, 1.0, q.overflow_count() > 0));
    prune_stale(&mut measures, &mut anims, &demoted);
    assert!(q.visible.len() < 4 && !q.pending.is_empty());

    // Dismiss visible cards, wait for exit completion, verify stale entries pruned & pending cards promoted.
    let first_vis = q.visible[0].uid;
    assert!(q.begin_dismiss(first_vis));
    let removed = q.remove_finished(|_, _| true, 0);
    assert_eq!(removed.len(), 1);
    prune_stale(&mut measures, &mut anims, &removed);
    assert!(!measures.contains_key(&first_vis));
    assert!(!anims.contains_key(&first_vis));
    promote_fitting_in(&mut q, &measures, work, 1.0);
    assert!(!q.visible.is_empty());
    let still_active: Vec<i32> = q.visible.iter().map(|c| measures[&c.uid].height).collect();
    let total_h: i32 = still_active.iter().sum::<i32>() + (still_active.len().saturating_sub(1) as i32) * 10;
    assert!(total_h <= (work[3] - work[1]) - 28, "promoted stack ({total_h}) must fit work height");

    // Repeated preview Clear All leaves zero stale measurements or animations after exit.
    let dropped = q.dismiss_all();
    prune_stale(&mut measures, &mut anims, &dropped);
    let gone = q.remove_finished(|_, _| true, 0);
    prune_stale(&mut measures, &mut anims, &gone);
    assert!(q.visible.is_empty() && q.pending.is_empty());
    assert!(measures.is_empty() && anims.is_empty());
}

#[test]
fn liquid_sdf_mirrors_masks_dock_border_and_handles_recoil_stacking_and_reduced() {
    use super::anim::CardShape;
    use super::liquid::{AnchorSample, CapPose, DockCapState, LiquidGeom, smin_poly};
    use super::place::DockBridge;

    assert!((smin_poly(2.0, 5.0, 14.0) - smin_poly(5.0, 2.0, 14.0)).abs() < 1e-6);
    assert_eq!(smin_poly(2.0, 5.0, 0.0), 2.0);
    assert!(smin_poly(4.0, 4.0, 16.0) < 1e-4);
    let br = |right_side: bool| DockBridge { edge_x: if right_side { 1320.0 } else { 600.0 }, cy: 1042.0, dock_h: 52.0, dock_r: 26.0, right_side };
    let cap = CapPose { pull_dx: 7.0, neck_k: 18.0, stretch_t: 0.78 };
    let rg = LiquidGeom::new(CardShape { x: 1325.0, y: 970.0, w: 180.0, h: 98.0, r: 14.0 }, 14.0, br(true), cap, 1.0, false);
    let lg = LiquidGeom::new(CardShape { x: 415.0, y: 970.0, w: 180.0, h: 98.0, r: 14.0 }, 14.0, br(false), cap, 1.0, false);
    for dx in [-10.0, -1.0, 0.0, 2.5, 5.0, 12.0] {
        for dy in [-30.0, -15.0, 0.0, 20.0] {
            let (rs, ls) = (rg.sample(1320.0 + dx, 1042.0 + dy), lg.sample(600.0 - dx, 1042.0 + dy));
            assert!((rs.d_union - ls.d_union).abs() < 1e-3 && (rs.dock_allow - ls.dock_allow).abs() < 1e-3);
        }
    }
    assert_eq!(rg.sample(1310.0, 1042.0).dock_allow, 0.0);
    assert!(rg.sample(1319.5, 1042.0).dock_allow > 0.5);
    assert!(rg.sample(1319.5, 1042.0).border_hide > 0.9);
    assert!(rg.sample(1320.5, 1042.0).bridge_op > 0.9);
    assert_eq!(rg.sample(1265.0, 1016.0).dock_allow, 0.0);
    assert_eq!(rg.sample(1265.0, 1016.0).border_hide, 0.0);
    assert_eq!(rg.sample(1265.0, 1016.0).shadow_allow, 0.0);
    assert!(rg.sample(1326.0, 1042.0).shadow_allow > 0.8);
    let sq = LiquidGeom::new(CardShape { x: 1325.0, y: 970.0, w: 180.0, h: 98.0, r: 0.0 }, 0.0, DockBridge { dock_r: 0.0, ..br(true) }, cap, 1.0, true);
    assert_eq!(sq.neck_k, 0.0);

    let (t0, mut st, b) = (Instant::now(), DockCapState::new(), br(true));
    st.update(t0, Some(AnchorSample { uid: 1, shape: CardShape { x: 1320.0, y: 1016.0, w: 30.0, h: 52.0, r: 26.0 }, target_w: 364.0, target_gap: 10.0, bridge: b, exiting: false }), 1.0, false, false);
    assert!(st.pose(t0 + Duration::from_millis(80), 1.0).pull_dx > 3.0);
    st.update(t0 + Duration::from_millis(220), Some(AnchorSample { uid: 1, shape: CardShape { x: 1329.5, y: 970.0, w: 350.0, h: 98.0, r: 14.0 }, target_w: 364.0, target_gap: 10.0, bridge: b, exiting: false }), 1.0, false, false);
    assert_eq!(st.pose(t0 + Duration::from_millis(900), 1.0).pull_dx, 0.0);
    assert!(!st.is_moving(t0 + Duration::from_millis(900)));
    // Settled card stays idle during stacking above it.
    st.update(t0 + Duration::from_millis(950), Some(AnchorSample { uid: 1, shape: CardShape { x: 1330.0, y: 970.0, w: 364.0, h: 98.0, r: 14.0 }, target_w: 364.0, target_gap: 10.0, bridge: b, exiting: false }), 1.0, false, false);
    assert!(!st.is_moving(t0 + Duration::from_millis(960)));
    // Dismissal re-catches cleanly; interrupted reversal preserves continuity; reduced motion snaps to zero.
    st.update(t0 + Duration::from_millis(1000), Some(AnchorSample { uid: 1, shape: CardShape { x: 1324.0, y: 1000.0, w: 180.0, h: 68.0, r: 18.0 }, target_w: 364.0, target_gap: 10.0, bridge: b, exiting: true }), 1.0, false, false);
    let mid_d = st.pose(t0 + Duration::from_millis(1080), 1.0);
    assert!(mid_d.neck_k > 6.0);
    st.update(t0 + Duration::from_millis(1080), Some(AnchorSample { uid: 1, shape: CardShape { x: 1324.0, y: 1000.0, w: 180.0, h: 68.0, r: 18.0 }, target_w: 364.0, target_gap: 10.0, bridge: b, exiting: false }), 1.0, false, false);
    let after_int = st.pose(t0 + Duration::from_millis(1080), 1.0);
    assert!((after_int.pull_dx - mid_d.pull_dx).abs() < 0.05 && (after_int.neck_k - mid_d.neck_k).abs() < 0.05);
    st.update(t0 + Duration::from_millis(1100), Some(AnchorSample { uid: 2, shape: CardShape { x: 1320.0, y: 1016.0, w: 30.0, h: 52.0, r: 26.0 }, target_w: 364.0, target_gap: 10.0, bridge: b, exiting: false }), 1.0, false, true);
    assert!(!st.pose(t0 + Duration::from_millis(1100), 1.0).is_active());
}

#[test]
fn dock_cap_recoil_survives_last_card_removal_and_stops_cleanly_at_idle() {
    use super::anim::CardShape;
    use super::liquid::{AnchorSample, DockCapState, LiquidGeom};
    use super::place::DockBridge;

    let br = DockBridge { edge_x: 1320.0, cy: 1042.0, dock_h: 52.0, dock_r: 26.0, right_side: true };
    let (t0, mut st) = (Instant::now(), DockCapState::new());
    st.update(t0, Some(AnchorSample { uid: 1, shape: CardShape { x: 1320.0, y: 1016.0, w: 30.0, h: 52.0, r: 26.0 }, target_w: 364.0, target_gap: 10.0, bridge: br, exiting: false }), 1.0, false, false);
    let t_rm = t0 + Duration::from_millis(110);
    let before = st.pose(t_rm, 1.0);
    assert!(before.pull_dx > 4.0);

    // Last card removed while stretched: position and velocity persist, cap-only bridge stays active.
    st.update(t_rm, None, 1.0, false, false);
    let after = st.pose(t_rm, 1.0);
    assert!((after.pull_dx - before.pull_dx).abs() < 0.05);
    assert!(st.cap_only_moving(t_rm));
    let (ab, ap) = st.active_bridge(t_rm, 1.0).expect("cap recoil bridge stays alive");
    assert_eq!(ab, br);
    assert!((ap.pull_dx - before.pull_dx).abs() < 0.05);
    let cb = LiquidGeom::cap_only_bounds(ab, ap, 1.0, [0, 0, 1920, 1080]);
    assert!(cb[2] > cb[0] && cb[3] > cb[1]);

    // Interrupted recoil by a new card preserves exact current displacement.
    let t_int = t_rm + Duration::from_millis(50);
    let mid = st.pose(t_int, 1.0);
    assert!(mid.pull_dx > 0.5);
    st.update(t_int, Some(AnchorSample { uid: 2, shape: CardShape { x: 1320.0, y: 1016.0, w: 30.0, h: 52.0, r: 26.0 }, target_w: 364.0, target_gap: 10.0, bridge: br, exiting: false }), 1.0, false, false);
    assert!((st.pose(t_int, 1.0).pull_dx - mid.pull_dx).abs() < 0.05);

    // After final removal and settle, bridge clears and no further frames are requested.
    st.update(t_int, None, 1.0, false, false);
    let t_done = t_int + Duration::from_millis(600);
    st.update(t_done, None, 1.0, false, false);
    assert!(!st.cap_only_moving(t_done));
    assert!(!st.is_moving(t_done));
    assert!(st.active_bridge(t_done, 1.0).is_none());

    // Reduced motion drops active recoil bridge immediately.
    st.update(t_done, Some(AnchorSample { uid: 3, shape: CardShape { x: 1320.0, y: 1016.0, w: 30.0, h: 52.0, r: 26.0 }, target_w: 364.0, target_gap: 10.0, bridge: br, exiting: false }), 1.0, false, false);
    st.update(t_done + Duration::from_millis(80), None, 1.0, false, true);
    assert!(st.active_bridge(t_done + Duration::from_millis(80), 1.0).is_none());
    assert!(!st.is_moving(t_done + Duration::from_millis(80)));
}

#[test]
fn unified_action_margin_button_metrics_and_timestamp_spacing_across_providers() {
    use super::measure::{BTN_PAD_X, CLOSE_BTN, TIME_CLOSE_GAP, btn_origin_x, card_button_rects};
    assert!((10..=12).contains(&TIME_CLOSE_GAP));
    let shot = shot_auto(1, true, true);
    let discord = app_card(2, "Discord!App", "Continuous liquid dock emergence.");
    let rem = ToastCard::new(ToastSource::Reminder, "Reminder".into(), "Stand up & stretch".into(), "".into(), "22:18".into(), DEFAULT_TIMEOUT_MS);
    let bat = ToastCard::new(ToastSource::LowBattery { pct: 12 }, "Battery".into(), "Low battery".into(), "12% left".into(), "22:18".into(), DEFAULT_TIMEOUT_MS);
    for scale in [1.0f32, 1.25, 1.5, 2.0] {
        let w = card_width((1920.0 * scale.max(1.0)).round() as i32, scale);
        let expect_x = s(PAD_X, scale);
        assert_eq!(btn_origin_x(true, scale), expect_x);
        assert_eq!(btn_origin_x(false, scale), expect_x);
        for c in [&shot, &discord, &rem, &bat] {
            let acts = actions_for(c);
            let bw = est_btn_widths(c, &acts, scale);
            let rects = card_button_rects([0, 0, w, 160], btn_origin_x(c.source.is_screenshot(), scale), &bw, scale);
            let close = rects.iter().find(|(_, a)| *a == CardAction::Dismiss).unwrap().0;
            assert_eq!(close[2] - close[0], s(CLOSE_BTN, scale));
            assert_eq!(close[3] - close[1], s(CLOSE_BTN, scale));
            if let Some((first, _)) = rects.iter().find(|(_, a)| *a != CardAction::Dismiss) {
                assert_eq!(first[0], expect_x, "provider {} aligned at shared PAD_X margin", c.app);
                assert_eq!(first[3] - first[1], s(BTN_H, scale));
                let _ = BTN_PAD_X;
            }
        }
    }
}

#[test]
fn lagoon_40_theme_has_no_opacity_clamp_and_applies_glow_tint() {
    use super::draw::CardTheme;
    use super::liquid_draw::{ThemeColors, eval_glow_rgb, rgb_of};
    use winrust_common::style::rgb;

    let mut th = CardTheme {
        bg: rgb(6, 30, 34), line: rgb(24, 74, 80), hover: rgb(12, 48, 54),
        accent: rgb(45, 212, 191), on_accent: rgb(6, 30, 34), text: rgb(226, 250, 247),
        dim: rgb(128, 176, 178), good: winrust_common::style::GOOD,
        warn: winrust_common::style::WARN, bad: winrust_common::style::BAD,
        square: false, glass: false, light: false, opacity: 40,
        glows: winrust_common::style::Style::Lagoon.glows(),
    };
    let tc = ThemeColors::from_theme(&th, 1.0);
    assert_eq!(tc.surf_a.round() as u8, 102); // exact parity with bar_alpha_of(40) == 102 (no .max(78) clamp)
    assert!((160.0..180.0).contains(&tc.card_a), "card_a={} stays translucent below V5.3 .max(78)", tc.card_a);
    assert_eq!(tc.mask_boost, 0.0, "no alpha=255 border_hide arc seam on translucent dock");
    let base = rgb_of(th.bg);
    let corner_glow = eval_glow_rgb(base, tc.glows.unwrap(), 0.05, 0.0, 364.0, 100.0);
    assert_ne!(corner_glow, base, "Lagoon glow tint should brighten corner surface");
    assert!(((corner_glow >> 8) & 255) > ((base >> 8) & 255)); // turquoise green shift
    th.opacity = 15;
    assert_eq!(ThemeColors::from_theme(&th, 1.0).surf_a.round() as u8, 38); // no .clamp(40, 100)
    th.opacity = 97;
    assert_eq!(ThemeColors::from_theme(&th, 1.0).mask_boost, 1.0); // opaque themes keep full masking
    th.opacity = 0;
    assert_eq!(ThemeColors::from_theme(&th, 1.0).surf_a.round() as u8, 1); // stays clickable at 0%
    let c = app_card(1, "Discord!App", "Hello");
    let lbl = super::icons::action_label(CardAction::OpenApp, &c);
    assert_eq!(lbl, "Открыть приложение"); // unit tests run in Russian locale; English is "Open app"
    assert!(!lbl.to_lowercase().contains("conversation") && !lbl.to_lowercase().contains("переписк"));
}
