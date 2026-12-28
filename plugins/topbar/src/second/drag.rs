//! Capture app presses until release. Use this monitor's slots, not the primary bar's indices.
use super::*;

thread_local! {
    static HELD: RefCell<Option<(HWND, ButtonDrag)>> = const { RefCell::new(None) };
}

pub(super) unsafe fn begin(hwnd: HWND, hit: i32, x: i32, y: i32, wp: WPARAM) -> bool {
    let Some(button) = button_key(hit) else { return false };
    if fly::any_open() { fly::close(); }
    SetCapture(hwnd);
    if GetCapture() != hwnd { return false; }
    HELD.set(Some((hwnd, ButtonDrag {
        button, start_x: x, start_y: y, cur_x: x, grab: 0, moved: false,
        new_instance: shift_click(WM_LBUTTONDOWN, wp),
    })));
    true
}

fn track(drag: &mut ButtonDrag, x: i32, y: i32, target: Option<DragButton>) -> Option<DragButton> {
    drag.track(x, y, || target.clone())?;
    target.filter(|key| *key != drag.button)
}

pub(super) unsafe fn input(hwnd: HWND, msg: u32, x: i32, y: i32, over: impl FnOnce() -> i32) -> bool {
    if !matches!(msg, WM_MOUSEMOVE | WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE | WM_DESTROY | WM_DISPLAYCHANGE | WM_DPICHANGED)
        || !HELD.with_borrow(|held| held.as_ref().is_some_and(|(owner, _)| *owner == hwnd)) {
        return false;
    }
    let Some((_, mut drag)) = HELD.take() else { return false };
    let active = matches!(msg, WM_MOUSEMOVE | WM_LBUTTONUP) && GetCapture() == hwnd;
    // Captured mouse events can be outside the bar even when the along-axis slot matches.
    let mut r = RECT::default();
    let inside = active && GetClientRect(hwnd, &mut r) != 0 && dropopen::inside(r.right, r.bottom, x, y);
    let hit = if inside { over() } else { NONE };
    let target = button_key(hit);
    let on_pressed = target.as_ref() == Some(&drag.button);
    if active && let Some(to) = at_monitor(hwnd, || track(&mut drag, x, y, target)) && !arrange::locked() {
        reorder_buttons(drag.button.clone(), to);
        monitors::invalidate();
        let main = BAR.load(Relaxed) as HWND;
        if !main.is_null() { InvalidateRect(main, null(), 0); }
    }
    if active && msg == WM_MOUSEMOVE && GetCapture() == hwnd {
        HELD.set(Some((hwnd, drag)));
        return true;
    }
    drop_target::bar_press(false);
    if msg != WM_CAPTURECHANGED && GetCapture() == hwnd { ReleaseCapture(); }
    if drag.moved {
        if !arrange::locked() { save_button_order(); }
    } else if msg == WM_LBUTTONUP && on_pressed {
        if drag.new_instance { launch_instance(drag.button); }
        else { wnd::press_button(hwnd, hit, WM_LBUTTONDOWN, 0); }
    }
    InvalidateRect(hwnd, null(), 0);
    matches!(msg, WM_MOUSEMOVE | WM_LBUTTONUP)
}

#[test]
fn secondary_drag_skips_gaps_and_never_turns_back_into_a_click() {
    use DragButton::Window;
    let mut d = ButtonDrag { button: Window(7), start_x: 0, start_y: 0, cur_x: 0, grab: 0, moved: false, new_instance: false };
    assert!(track(&mut d, 0, sc(6), Some(Window(7))).is_none());
    assert!(!d.moved);
    assert!(track(&mut d, 0, sc(20), None).is_none());
    assert!(d.moved);
    assert!(track(&mut d, 0, sc(35), Some(Window(11))) == Some(Window(11)));
    assert!(track(&mut d, 0, sc(35), Some(Window(7))).is_none());
    assert!(d.moved);
}
