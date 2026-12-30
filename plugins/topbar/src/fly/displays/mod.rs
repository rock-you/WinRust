//! Display brightness flyout: every controllable monitor with its own slider.

use super::*;
use super::reads::ReadSlot;

mod io;
mod layout;
use io::{PendingWrite, queue_writes, read_displays};
pub(in crate::fly) use layout::{
    CARD_TOP, MASTER_H, MASTER_TOP, W, clamp_scroll, current_metrics, rects as display_rects, row_y, size as panel_size,
};

#[derive(Clone, Debug)]
pub(in crate::fly) struct Display {
    pub id: isize,
    pub name: String,
    pub kind: Option<bool>, // true = internal laptop panel, false = external monitor, None = unknown
    pub level: i32,
    sort_x: i32,
    sort_y: i32,
}

thread_local! {
    static READ: RefCell<ReadSlot<Vec<Display>>> = const { RefCell::new(ReadSlot::new()) };
    pub(in crate::fly) static DISPLAYS: RefCell<Vec<Display>> = const { RefCell::new(Vec::new()) };
    pub(in crate::fly) static BACK: Cell<bool> = const { Cell::new(false) };
    static BACK_NEXT: Cell<bool> = const { Cell::new(false) };
    pub(in crate::fly) static SCROLL: Cell<i32> = const { Cell::new(0) };
    static WHEEL_REM: Cell<i32> = const { Cell::new(0) };
    static DRAG_ID: Cell<Option<isize>> = const { Cell::new(None) };
}

/// Updates every controllable display together (the general Quick Settings and flyout slider).
pub(in crate::fly) fn set_all(level: i32) {
    let level = level.clamp(1, 100);
    BRIGHT.set(level);
    let items = DISPLAYS.with_borrow_mut(|ds| ds.iter_mut().map(|d| {
        d.level = level;
        PendingWrite { id: d.id, kind: d.kind, level }
    }).collect());
    queue_writes(items);
}

fn slide(id: isize, x: i32, rect: RECT) -> bool {
    let cur = DISPLAYS.with_borrow(|ds| ds.iter().find(|d| d.id == id).map(|d| (d.level, d.kind)));
    let Some((cur, kind)) = cur else { return false; };
    let (v, write) = crate::slider::brightness_at(cur, x, slider_span(Kind::Brightness, false, rect));
    if v == cur {
        return false;
    }
    DISPLAYS.with_borrow_mut(|ds| {
        if let Some(d) = ds.iter_mut().find(|d| d.id == id) {
            d.level = v;
        }
    });
    if let Some(level) = write {
        queue_writes(vec![PendingWrite { id, kind, level }]);
        return true;
    }
    false
}

/// Changes one display's brightness by `delta` (keyboard Left/Right in `panel_keys`).
pub(in crate::fly) fn step(id: isize, delta: i32) -> bool {
    let mut changed = false;
    let mut write = None;
    DISPLAYS.with_borrow_mut(|ds| {
        if let Some(d) = ds.iter_mut().find(|d| d.id == id) {
            let v = (d.level + delta).clamp(1, 100);
            if v != d.level {
                d.level = v;
                write = Some(PendingWrite { id, kind: d.kind, level: v });
                changed = true;
            }
        }
    });
    if changed {
        queue_writes(write.into_iter().collect());
    }
    changed
}

pub(in crate::fly) fn list() -> Vec<Display> {
    DISPLAYS.with_borrow(|ds| ds.clone())
}

pub(in crate::fly) fn set_requested(want: bool) {
    READ.with_borrow_mut(|slot| slot.set_requested(want));
}

pub(in crate::fly) fn request_read() {
    READ.with_borrow_mut(ReadSlot::request);
}

pub(in crate::fly) fn refresh_read() {
    READ.with_borrow_mut(ReadSlot::refresh);
}

pub(in crate::fly) fn invalidate_read() {
    READ.with_borrow_mut(ReadSlot::invalidate);
}

pub(in crate::fly) fn start_read(generation: u64, wake: impl FnOnce() + Send + 'static) {
    READ.with_borrow_mut(|slot| slot.start(generation, read_displays, wake));
}

/// Applies the latest background display list, unless a slider is being dragged.
pub(in crate::fly) fn deliver(generation: u64) -> bool {
    let Some(list) = READ.with_borrow_mut(|slot| slot.take(generation)) else { return false; };
    if DRAG.get() == 2 || DRAG.get() == DRAG_DISPLAY {
        return false;
    }
    let first = list.first().map(|d| d.level);
    DISPLAYS.with_borrow_mut(|cur| *cur = list);
    // The general slider is independent of the per-monitor rows; only seed it when it has no value yet.
    if let Some(level) = first {
        if BRIGHT.get() < 0 {
            BRIGHT.set(level);
        }
    } else {
        BRIGHT.set(-1);
    }
    true
}

pub(in crate::fly) fn drag_move(x: i32) -> bool {
    let Some(id) = DRAG_ID.get() else { return false; };
    let Some(index) = DISPLAYS.with_borrow(|ds| ds.iter().position(|d| d.id == id)) else { return false; };
    let m = current_metrics();
    let scroll = clamp_scroll(SCROLL.get(), m.max_scroll);
    let pad_r = if m.max_scroll > 0 { 26 } else { 22 };
    let (rt, _) = row_y(index, scroll);
    slide(id, x, r(22, rt + 28, W - pad_r, rt + 60))
}

pub(in crate::fly) fn drag_end() {
    if let Some(id) = DRAG_ID.take()
        && let Some((kind, level)) = DISPLAYS.with_borrow(|ds| ds.iter().find(|d| d.id == id).map(|d| (d.kind, d.level)))
    {
        queue_writes(vec![PendingWrite { id, kind, level }]);
    }
}

pub(in crate::fly) fn cancel_drag() {
    DRAG_ID.set(None);
}

pub(in crate::fly) unsafe fn handle_act(a: Act, rect: RECT, x: i32) -> bool {
    match a {
        Act::BrightBack => {
            on_escape();
            true
        }
        Act::DisplaySlide(id) => {
            DRAG.set(DRAG_DISPLAY);
            DRAG_ID.set(Some(id));
            SetCapture(FH.get());
            slide(id, x, rect);
            true
        }
        _ => false,
    }
}

/// Opens the brightness flyout (`back`: show the back arrow returning to Quick Settings).
pub(in crate::fly) unsafe fn open(back: bool, bar: Option<HWND>) {
    BACK_NEXT.set(back);
    toggle_on(Kind::Brightness, bar);
}

pub(in crate::fly) unsafe fn on_open() {
    BACK.set(BACK_NEXT.replace(false));
    SCROLL.set(0);
    WHEEL_REM.set(0);
    DRAG_ID.set(None);
}

pub(in crate::fly) unsafe fn on_close() {
    DRAG_ID.set(None);
    BACK_NEXT.set(false);
}

/// Escape returns to Quick Settings when the panel was opened from there.
pub(in crate::fly) unsafe fn on_escape() -> bool {
    if BACK.get() {
        toggle_on(Kind::Quick, second_bar());
        true
    } else {
        false
    }
}

pub(in crate::fly) unsafe fn wheel(hw: HWND, delta: i16) {
    let mut rem = WHEEL_REM.get();
    let px = wheel_scroll_px(&mut rem, delta, 36);
    WHEEL_REM.set(rem);
    if px == 0 {
        return;
    }
    let m = current_metrics();
    if m.max_scroll <= 0 {
        return;
    }
    let cur = SCROLL.get();
    let next = clamp_scroll(cur.saturating_sub(px), m.max_scroll);
    if next != cur {
        SCROLL.set(next);
        InvalidateRect(hw, null(), 0);
    }
}

pub(in crate::fly) unsafe fn touch_pan(hw: HWND, lp: LPARAM) -> bool {
    let Some(dy) = winrust_common::touch::vertical_pan_logical(hw, lp, crate::sc(96).max(96) as u32) else {
        return false;
    };
    let m = current_metrics();
    if dy != 0 && m.max_scroll > 0 {
        let next = clamp_scroll(SCROLL.get().saturating_add(dy), m.max_scroll);
        SCROLL.set(next);
        InvalidateRect(hw, null(), 0);
    }
    true
}

pub(in crate::fly) fn page_key(vk: VIRTUAL_KEY) -> bool {
    if !matches!(vk, VK_PRIOR | VK_NEXT | VK_HOME | VK_END) {
        return false;
    }
    let m = current_metrics();
    let current = SCROLL.get();
    let step = (m.rows_h - 32).max(1);
    let next = match vk {
        VK_HOME => 0,
        VK_END => m.max_scroll,
        VK_PRIOR => current - step,
        _ => current + step,
    };
    SCROLL.set(clamp_scroll(next, m.max_scroll));
    OVER.set(None);
    true
}
