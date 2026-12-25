//! topbar: a click outside the open Alt+Tab grid closes it.

use super::*;

thread_local! {
    static SW_MOUSE: Cell<HHOOK> = const { Cell::new(null_mut()) }; // the mouse hook, only while the grid is open
    static SW_EATEN: Cell<u8> = const { Cell::new(0) }; // buttons whose press it took: their release must not get through alone
}

/// Only while the grid is open: a click outside it closes it exactly as Esc does. The click is taken away, so it neither
/// presses anything nor moves the focus.
unsafe extern "system" fn outside_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 {
        let (bit, down) = match w as u32 {
            WM_LBUTTONDOWN => (1, true),
            WM_LBUTTONUP => (1, false),
            WM_RBUTTONDOWN => (2, true),
            WM_RBUTTONUP => (2, false),
            WM_MBUTTONDOWN => (4, true),
            WM_MBUTTONUP => (4, false),
            _ => (0, false),
        };
        let sw = SWWND.get();
        if down && IsWindowVisible(sw) != 0 {
            let (p, mut r) = ((*(l as *const MSLLHOOKSTRUCT)).pt, zeroed::<RECT>());
            GetWindowRect(sw, &mut r);
            let outside = p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom;
            // the Task View button closes it itself: closing here too would let its release open the grid again
            if outside && HOT.get() != TASKVIEW {
                SW_EATEN.set(SW_EATEN.get() | bit);
                SWITCHING.store(false, Relaxed);
                PostMessageW(BAR.load(Relaxed) as HWND, ALT_UP, 1, 0);
                return 1;
            }
        } else if !down && SW_EATEN.get() & bit != 0 {
            SW_EATEN.set(SW_EATEN.get() & !bit);
            if IsWindowVisible(sw) == 0 {
                unwatch();
            }
            return 1;
        }
    }
    CallNextHookEx(null_mut(), n, w, l)
}

/// Removes the hook, unless the release of a button it took is still to come (the hook then removes itself).
pub(super) unsafe fn unwatch() {
    if SW_EATEN.get() == 0 {
        let h = SW_MOUSE.replace(null_mut());
        if !h.is_null() {
            UnhookWindowsHookEx(h);
        }
    }
}

pub(super) unsafe fn watch() {
    if SW_MOUSE.get().is_null() {
        SW_MOUSE.set(SetWindowsHookExW(WH_MOUSE_LL, Some(outside_hook), GetModuleHandleW(null()), 0));
    }
}
