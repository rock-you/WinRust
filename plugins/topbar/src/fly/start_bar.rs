//! topbar flyouts: the scrollbar of Start's list, for a pen or a mouse without a wheel (#3169). The macOS layout scrolls by
//! rows, the other two by logical px; an open pinned group covers the list, so there is no bar then.

use super::*;
use winrust_common::scrollbar::{Bar, Press};

const STRIP_W: i32 = 14; // what takes the press, logical px

#[derive(Clone, Copy)]
enum Grab {
    Thumb(i32), // px below the top of the thumb
    Letter { index: usize, top: i32, bottom: i32 },
}

thread_local!(static GRAB: Cell<Option<Grab>> = const { Cell::new(None) });

/// The bar and the logical x of its strip's right end. Takes the app list's lock: never call it with that held.
/// `content_h`: how high the list is, from a caller that has its layout already.
fn bar(content_h: Option<i32>) -> Option<(Bar, i32)> {
    if OPEN_PIN_GROUP.get().is_some() && QUERY.with_borrow(|q| q.is_empty()) {
        return None;
    }
    let (w, h) = size(Kind::Start);
    let (top, view, max, page, right) = if crate::start_win7() {
        let view = win7::rows_avail(h);
        (win7::TOP_MARGIN, view, win7_max_scroll(), view, win7::list_end())
    } else if crate::start_mac() {
        let st = start_step();
        let right = if links_on() { list_right(w) + 3 } else { w }; // up to the line before the links
        (list_y(), start_h() - foot() - list_y(), (scroll_max() / st) as i32, (start_rows() / st) as i32, right)
    } else {
        let view = start_vp_bottom() - list_y();
        (list_y(), view, max_scroll_y(content_h.unwrap_or_else(|| start_layout(w).content_h)), view, w)
    };
    let bar = Bar { top: sc(top + 2), len: sc(view - 4), page, max, min_thumb: sc(32) };
    bar.thumb(0).map(|_| (bar, right))
}

fn scroll() -> i32 {
    if crate::start_mac() { (SCROLL.get() / start_step()) as i32 } else { SCROLL_Y.get() }
}

unsafe fn go(hw: HWND, to: i32) {
    if scroll() == to {
        return;
    }
    if crate::start_mac() {
        SCROLL.set(to as usize * start_step());
    } else {
        SCROLL_Y.set(to);
        clear_tile_glide();
    }
    InvalidateRect(hw, null(), 0);
}

/// Where a press scrolls; None when everything fits.
pub(super) fn strip(content_h: Option<i32>) -> Option<RECT> {
    bar(content_h).map(|(b, right)| RECT { left: sc(right - STRIP_W), top: b.top, right: sc(right), bottom: b.top + b.len })
}

/// The thumb: thin at rest, wider while it is pointed at or held.
pub(super) unsafe fn paint(dc: HDC) {
    let Some((b, right)) = bar(None) else { return };
    let Some((top, bottom)) = b.thumb(scroll()) else { return };
    let (held, lit) = (matches!(GRAB.get(), Some(Grab::Thumb(_))), OVER.get() == Some(Act::StartScroll));
    let w = sc(if held || lit { 8 } else { 4 });
    let right = sc(right - 3);
    fill(dc, RECT { left: right - w, top, right, bottom }, mix(pal().bg, pal().text, if held { 0.55 } else if lit { 0.42 } else { 0.28 }), w);
}

pub(super) unsafe fn press(hw: HWND, y: i32) {
    let Some((b, _)) = bar(None) else { return };
    match b.press(scroll(), y) {
        Some(Press::Grab(at)) => {
            GRAB.set(Some(Grab::Thumb(at)));
            SetCapture(hw);
        }
        Some(Press::Page(to)) => go(hw, to),
        None => {}
    }
}

pub(super) fn held_letter() -> Option<usize> {
    match GRAB.get() {
        Some(Grab::Letter { index, .. }) => Some(index),
        _ => None,
    }
}

pub(super) unsafe fn press_letter(hw: HWND, index: usize, rc: RECT) {
    GRAB.set(Some(Grab::Letter { index, top: rc.top, bottom: rc.bottom }));
    OVER.set(Some(Act::StartLetter(index)));
    SetCapture(hw);
}

/// Follow the pointer vertically even if it strays sideways off the narrow rail.
/// Reuse the current hit bounds so moving inside a letter never rebuilds the app list.
pub(super) unsafe fn drag(hw: HWND, y: i32, down: bool) -> bool {
    match GRAB.get() {
        None => return false,
        Some(Grab::Thumb(at)) => {
            if let Some((b, _)) = bar(None) { go(hw, b.drag(at, y)); }
        }
        Some(Grab::Letter { index, top, bottom }) => {
            if !down { return release(hw); }
            if (top..bottom).contains(&y) { return true; }
            let layout = start_layout(size(Kind::Start).0);
            let Some((i, top, bottom)) = letter_at(&layout.rail, y, sc(list_y()), sc(start_vp_bottom()), sc) else {
                return release(hw);
            };
            if i != index {
                GRAB.set(Some(Grab::Letter { index: i, top, bottom }));
                OVER.set(Some(Act::StartLetter(i)));
                jump(hw, &layout, i);
            }
        }
    }
    true
}

pub(super) unsafe fn jump(hw: HWND, layout: &StartLayout, index: usize) {
    if let Some(target) = rail_jump_target(&layout.rail, index, max_scroll_y(layout.content_h)) {
        SCROLL_Y.set(target);
        clear_tile_glide();
        BUSY.set(true);
        InvalidateRect(hw, null(), 0);
    }
}

/// The pointer came onto the strip: it is at the panel's edge, so leaving the panel must be noticed too.
pub(super) unsafe fn entered(hw: HWND) {
    let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hw, dwHoverTime: 0 };
    TrackMouseEvent(&mut track);
}

/// The pointer left the panel: the thumb is thin again.
pub(super) unsafe fn left(hw: HWND) {
    if OVER.get() == Some(Act::StartScroll) {
        OVER.set(None);
        InvalidateRect(hw, null(), 0);
    }
}

/// The button came up: true when it held the thumb or a letter.
pub(super) unsafe fn release(hw: HWND) -> bool {
    let held = forget();
    if held {
        ReleaseCapture();
        InvalidateRect(hw, null(), 0);
    }
    held
}

/// The capture went elsewhere or Start closed: drop either grab.
pub(super) fn forget() -> bool {
    let grab = GRAB.take();
    if matches!(grab, Some(Grab::Letter { .. })) { OVER.set(None); }
    grab.is_some()
}
