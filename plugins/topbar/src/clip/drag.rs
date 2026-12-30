//! Mouse drags on the snipping overlay.
use super::*;

/// Active mouse drag state on the overlay.
pub(super) enum DragKind {
    PendingNew(i32, i32),
    New(i32, i32, Option<Previous>),
    Move { start: (i32, i32), orig: Rect },
    Resize { handle: Handle, orig: Rect },
}

/// A replacement can shrink below the minimum again before button-up.
pub(super) struct Previous {
    pub sel: Option<Rect>,
    pub tool: Option<Tool>,
    pub strokes: Vec<ink::Mark>,
    pub undone: Vec<ink::Mark>,
}

pub(super) fn valid(r: Rect) -> bool { r.w() >= 12 && r.h() >= 12 }

pub(super) fn replaces(r: Rect, scale: f32) -> bool {
    valid(r) && r.w().max(r.h()) >= (6.0 * scale).round() as i32
}

#[test]
fn replacing_a_snip_needs_a_usable_rectangle_and_a_deliberate_drag() {
    let drag = |to, scale| replaces(Rect::from_corners((0, 0), to), scale);
    assert!(!drag((20, 1), 1.0));
    assert!(!drag((-11, -20), 1.0));
    assert!(drag((12, 12), 1.0));
    assert!(!drag((12, 12), 3.0));
    assert!(drag((-18, 12), 3.0));
}
