//! Hit testing, pointer tracking, keyboard focus, and action dispatch for `notify_ui`.

use super::*;
use super::anim::ShapeFrame;
use super::measure::{btn_origin_x, card_button_rects, est_btn_widths};
use super::model::{CardAction, ToastSource, actions_for};
use super::place::content_rect_for_frame;
use super::wnd::{COUNT_TIMER, FRAME_TIMER, HOST, tick_and_render};
use std::time::Instant;

/// Minimum content alpha before pointer clicks may activate a card or its buttons.
pub(super) const ACTIONABLE_ALPHA: f32 = 0.35;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppOutcome {
    Dismiss,
    Expand,
    Retain,
}

/// Identifies the exact interactive target pressed or released so mismatched drags perform no action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PressTarget {
    CardBody(u64),
    CardBtn(u64, CardAction),
    ClearAll,
}

/// Pure press-release guard: dispatches only when mouse-down and mouse-up hit the exact same target.
pub(super) fn match_press_release(down: Option<PressTarget>, up: Option<PressTarget>) -> Option<PressTarget> {
    match (down, up) {
        (Some(a), Some(b)) if a == b => Some(a),
        _ => None,
    }
}

/// Pure policy for app notification clicks: dismiss only on confirmed activation, otherwise retain (and expand if clipped).
pub(super) fn app_activation_outcome(activated: bool, can_expand: bool, expanded: bool) -> AppOutcome {
    if activated {
        AppOutcome::Dismiss
    } else if can_expand && !expanded {
        AppOutcome::Expand
    } else {
        AppOutcome::Retain
    }
}

/// True when the pointer lies inside a visible animated card shape (allows hover-pause and reversible dismissal catch).
pub(super) fn pointer_in_frame(frame: ShapeFrame, sx: i32, sy: i32) -> bool {
    let sr = frame.shape;
    frame.opacity > 0.02
        && (sx as f32) >= sr.x
        && (sx as f32) < sr.x + sr.w
        && (sy as f32) >= sr.y
        && (sy as f32) < sr.y + sr.h
}

/// Pure action hit-test against a card's live animated bounds and unstretched rendered content rectangle.
/// Suppresses hits while a card is leaving or its content is not yet sufficiently visible.
pub(super) fn hit_test_card(
    frame: ShapeFrame,
    leaving: bool,
    anchor: (f32, f32),
    target: [i32; 4],
    sx: i32,
    sy: i32,
    btn_x: i32,
    btn_widths: &[(CardAction, i32)],
    scale: f32,
) -> Option<Option<CardAction>> {
    if leaving || frame.content_alpha < ACTIONABLE_ALPHA || !pointer_in_frame(frame, sx, sy) {
        return None;
    }
    let content_rect = content_rect_for_frame(frame.shape, anchor, target);
    let btn = card_button_rects(content_rect, btn_x, btn_widths, scale)
        .into_iter()
        .find(|(r, _)| sx >= r[0] && sx < r[2] && sy >= r[1] && sy < r[3])
        .map(|(_, a)| a);
    Some(btn)
}

unsafe fn hit_test(sx: i32, sy: i32) -> (Option<u64>, Option<(u64, CardAction)>, bool) {
    let now = Instant::now();
    let scale = SCALE.get().max(0.5);
    HOST.with_borrow(|h| {
        let Some(layout) = h.last_layout.as_ref() else { return (None, None, false) };
        if layout.chip_clear.is_some_and(|r| sx >= r[0] && sx < r[2] && sy >= r[1] && sy < r[3]) {
            return (None, None, true);
        }
        let mut hover_uid = None;
        for (c, slot) in h.queue.visible.iter().zip(layout.cards.iter()) {
            let frame = h.anims.get(&c.uid).map_or(
                ShapeFrame { shape: slot.target_shape, opacity: 1.0, content_alpha: 1.0 },
                |a| a.sample(now),
            );
            if hover_uid.is_none() && pointer_in_frame(frame, sx, sy) {
                hover_uid = Some(c.uid);
            }
            let fallback;
            let (bx, bw): (i32, &[(CardAction, i32)]) = match h.measures.get(&c.uid) {
                Some((_, m)) => (m.btn_x, &m.btn_widths),
                None => { fallback = est_btn_widths(c, &actions_for(c), scale); (btn_origin_x(c.source.is_screenshot(), scale), &fallback) }
            };
            if let Some(btn) = hit_test_card(frame, c.leaving, slot.anchor, slot.target, sx, sy, bx, bw, scale) {
                return (Some(c.uid), btn.map(|a| (c.uid, a)), false);
            }
        }
        (hover_uid, None, false)
    })
}

unsafe fn activate_app(hwnd: HWND, uid: u64, notif_id: u32, aumid: &str, app: &str) {
    crate::notif_activate::activate_async(uid, notif_id, aumid.to_string(), app.to_string());
    let _ = hwnd;
}

unsafe fn fail_feedback(hwnd: HWND, uid: u64, msg: String) {
    super::api::set_card_feedback(hwnd, uid, msg);
}

unsafe fn dispatch_action(hwnd: HWND, uid: u64, action: CardAction) {
    let bar = BAR.load(Relaxed) as HWND;
    let Some(card) = HOST.with_borrow(|h| h.queue.find(uid).filter(|c| !c.leaving).cloned()) else { return };
    match (action, &card.source) {
        (CardAction::Dismiss, _) => { HOST.with_borrow_mut(|h| { h.queue.begin_dismiss(uid); h.dirty = true; }); tick_and_render(hwnd); }
        (CardAction::ToggleExpand, _) => { HOST.with_borrow_mut(|h| { h.queue.toggle_expand(uid); h.dirty = true; }); tick_and_render(hwnd); }
        (CardAction::OpenApp | CardAction::OpenCard, ToastSource::App { notif_id, aumid }) => {
            activate_app(hwnd, uid, *notif_id, aumid, &card.app);
        }
        (CardAction::EditShot | CardAction::OpenCard, ToastSource::ScreenshotAuto { capture_id, has_bmp: true, .. }) => {
            if !shot::auto_copy::edit_id(bar, *capture_id) { fail_feedback(hwnd, uid, super::api::err_edit_shot()); }
        }
        (CardAction::RetryCopy, ToastSource::ScreenshotAuto { capture_id, copied: false, has_bmp: true, .. }) => {
            if !shot::auto_copy::retry_copy_id(bar, *capture_id) { fail_feedback(hwnd, uid, super::api::err_copy_shot()); }
        }
        (CardAction::EditShot | CardAction::OpenCard, ToastSource::ScreenshotSaved { path, .. }) => {
            if !path.exists() {
                fail_feedback(hwnd, uid, super::api::err_missing_file());
            } else if shot::open_editor(path) {
                HOST.with_borrow_mut(|h| { h.queue.begin_dismiss(uid); });
                tick_and_render(hwnd);
            } else {
                fail_feedback(hwnd, uid, super::api::err_edit_shot());
            }
        }
        (CardAction::CopySaved, ToastSource::ScreenshotSaved { path, video: false, .. }) => {
            if shot::copy_saved_file(path) {
                HOST.with_borrow_mut(|h| { h.queue.begin_dismiss(uid); });
                tick_and_render(hwnd);
            } else {
                fail_feedback(hwnd, uid, super::api::err_copy_shot());
            }
        }
        (CardAction::OpenFolder, ToastSource::ScreenshotSaved { path, .. }) => {
            if !path.exists() {
                fail_feedback(hwnd, uid, super::api::err_missing_file());
            } else {
                let res = ShellExecuteW(null_mut(), wide("open").as_ptr(), wide("explorer.exe").as_ptr(), wide(&format!("/select,\"{}\"", path.to_string_lossy())).as_ptr(), null(), SW_SHOWNORMAL);
                if (res as isize) <= 32 { fail_feedback(hwnd, uid, super::api::err_open_folder()); }
                else { HOST.with_borrow_mut(|h| { h.queue.begin_dismiss(uid); }); tick_and_render(hwnd); }
            }
        }
        (CardAction::OpenCard, ToastSource::LowBattery { .. } | ToastSource::Reminder | ToastSource::TrayBalloon) if card.can_expand() => {
            HOST.with_borrow_mut(|h| { h.queue.toggle_expand(uid); h.dirty = true; });
            tick_and_render(hwnd);
        }
        _ => {}
    }
}

unsafe fn actionable_card_at(sx: i32, sy: i32) -> Option<(u64, Option<CardAction>)> {
    let now = Instant::now();
    let scale = SCALE.get().max(0.5);
    HOST.with_borrow(|h| {
        let layout = h.last_layout.as_ref()?;
        for (c, slot) in h.queue.visible.iter().zip(layout.cards.iter()) {
            let frame = h.anims.get(&c.uid).map_or(ShapeFrame { shape: slot.target_shape, opacity: 1.0, content_alpha: 1.0 }, |a| a.sample(now));
            let fallback;
            let (bx, bw): (i32, &[(CardAction, i32)]) = match h.measures.get(&c.uid) {
                Some((_, m)) => (m.btn_x, &m.btn_widths),
                None => { fallback = est_btn_widths(c, &actions_for(c), scale); (btn_origin_x(c.source.is_screenshot(), scale), &fallback) }
            };
            if let Some(btn) = hit_test_card(frame, c.leaving, slot.anchor, slot.target, sx, sy, bx, bw, scale) {
                return Some((c.uid, btn));
            }
        }
        None
    })
}

unsafe fn press_target_at(sx: i32, sy: i32) -> Option<PressTarget> {
    let chip_hit = HOST.with_borrow(|h| h.last_layout.as_ref().and_then(|l| l.chip_clear).is_some_and(|r| sx >= r[0] && sx < r[2] && sy >= r[1] && sy < r[3]));
    if chip_hit {
        return Some(PressTarget::ClearAll);
    }
    actionable_card_at(sx, sy).map(|(uid, btn)| match btn {
        Some(act) => PressTarget::CardBtn(uid, act),
        None => PressTarget::CardBody(uid),
    })
}

pub(super) unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_MOUSEMOVE => {
            let mut pt = POINT { x: (lp as usize & 0xFFFF) as u16 as i16 as i32, y: ((lp as usize >> 16) & 0xFFFF) as u16 as i16 as i32 };
            ClientToScreen(hwnd, &mut pt);
            let (hover, hot, chip_hot) = hit_test(pt.x, pt.y);
            let now = Instant::now();
            let changed = HOST.with_borrow_mut(|h| {
                if !h.tracking {
                    let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    TrackMouseEvent(&mut tme);
                    h.tracking = true;
                }
                let prev = (h.hover_uid, h.hot, h.chip_hot);
                if h.hover_uid != hover {
                    h.flush_elapsed(now);
                    h.queue.set_hover(hover);
                }
                (h.hover_uid, h.hot, h.chip_hot) = (hover, hot, chip_hot);
                prev != (hover, hot, chip_hot)
            });
            if changed { tick_and_render(hwnd); }
            0
        }
        WM_MOUSELEAVE | WM_CANCELMODE | WM_CAPTURECHANGED => {
            let now = Instant::now();
            HOST.with_borrow_mut(|h| {
                h.flush_elapsed(now);
                (h.tracking, h.hover_uid, h.hot, h.pressed, h.chip_hot) = (false, None, None, None, false);
                h.queue.set_hover(None);
            });
            tick_and_render(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let mut pt = POINT { x: (lp as usize & 0xFFFF) as u16 as i16 as i32, y: ((lp as usize >> 16) & 0xFFFF) as u16 as i16 as i32 };
            ClientToScreen(hwnd, &mut pt);
            let target = press_target_at(pt.x, pt.y);
            let changed = HOST.with_borrow_mut(|h| { let prev = h.pressed; h.pressed = target; prev != h.pressed });
            if changed { tick_and_render(hwnd); }
            0
        }
        WM_LBUTTONUP => {
            let mut pt = POINT { x: (lp as usize & 0xFFFF) as u16 as i16 as i32, y: ((lp as usize >> 16) & 0xFFFF) as u16 as i16 as i32 };
            ClientToScreen(hwnd, &mut pt);
            let down = HOST.with_borrow_mut(|h| h.pressed.take());
            let up = press_target_at(pt.x, pt.y);
            match match_press_release(down, up) {
                Some(PressTarget::ClearAll) => super::api::clear_all(),
                Some(PressTarget::CardBtn(uid, act)) => dispatch_action(hwnd, uid, act),
                Some(PressTarget::CardBody(uid)) => dispatch_action(hwnd, uid, CardAction::OpenCard),
                None if down.is_some() => tick_and_render(hwnd),
                None => {}
            }
            0
        }
        WM_KEYDOWN => {
            match wp as u32 {
                x if x == VK_ESCAPE as u32 => if let Some(u) = HOST.with_borrow(|h| h.focus_idx.and_then(|i| h.queue.visible.get(i)).or_else(|| h.queue.visible.first()).filter(|c| !c.leaving).map(|c| c.uid)) { dispatch_action(hwnd, u, CardAction::Dismiss); },
                x if x == VK_TAB as u32 => { HOST.with_borrow_mut(|h| { let n = h.queue.visible.len(); h.focus_idx = (n > 0).then(|| h.focus_idx.map_or(0, |i| (i + 1) % n)); }); tick_and_render(hwnd); }
                x if x == VK_RETURN as u32 || x == VK_SPACE as u32 => if let Some(u) = HOST.with_borrow(|h| h.focus_idx.and_then(|i| h.queue.visible.get(i)).filter(|c| !c.leaving).map(|c| c.uid)) { dispatch_action(hwnd, u, CardAction::OpenCard); },
                _ => {}
            }
            0
        }
        WM_TIMER if wp == FRAME_TIMER => { tick_and_render(hwnd); 0 }
        WM_TIMER if wp == COUNT_TIMER => {
            tick_and_render(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
