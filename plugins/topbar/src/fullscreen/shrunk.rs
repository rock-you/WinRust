//! topbar: a fullscreen game that shrinks its window when the user leaves it stays on the bar and in Alt+Tab.
//!
//! League of Legends in exclusive fullscreen makes its window 1x1 on losing the focus, without minimizing it. The window
//! list drops such tiny windows as helpers, so the game could not be switched back to until Show desktop minimized it.

use super::*;

thread_local! {
    /// Windows seen covering their monitor, each with its process (a closed window's handle is used again).
    static COVERED: RefCell<Vec<(isize, u32)>> = const { RefCell::new(Vec::new()) };
}

/// Adds `win` once and forgets the windows that are gone or belong to another process now.
fn remember(seen: &mut Vec<(isize, u32)>, win: (isize, u32), pid_of: impl Fn(isize) -> u32) {
    if win.1 != 0 && !seen.contains(&win) {
        seen.retain(|&(w, pid)| pid_of(w) == pid);
        seen.push(win);
    }
}

/// `w` covers its whole monitor now.
pub(super) unsafe fn note_fullscreen(w: HWND) {
    COVERED.with_borrow_mut(|s| remember(s, (w as isize, tray::window_pid(w)), |h| tray::window_pid(h as HWND)));
}

/// Whether `w` was fullscreen before: tiny now, it is a game the user left, not a helper window.
pub(crate) unsafe fn was_fullscreen(w: HWND) -> bool {
    let key = (w as isize, tray::window_pid(w));
    key.1 != 0 && COVERED.with_borrow(|s| s.contains(&key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_a_window_once_and_forgets_closed_and_reused_ones() {
        let mut seen = vec![];
        remember(&mut seen, (1, 10), |_| 10);
        remember(&mut seen, (1, 10), |_| 10);
        assert_eq!(seen, [(1, 10)]);
        // window 1 closed, its handle now belongs to process 99
        remember(&mut seen, (2, 20), |w| if w == 1 { 99 } else { 20 });
        assert_eq!(seen, [(2, 20)]);
        remember(&mut seen, (3, 0), |_| 20); // no process: the window is gone already
        assert_eq!(seen, [(2, 20)]);
    }

    #[test]
    fn a_tiny_window_is_listed_only_after_it_was_fullscreen() {
        unsafe {
            let (class, title) = (wide("STATIC"), wide("League of Legends (TM) Client"));
            let h = CreateWindowExW(WS_EX_NOACTIVATE, class.as_ptr(), title.as_ptr(), WS_POPUP | WS_VISIBLE, -32000, -32000, 1, 1, null_mut(), null_mut(), null_mut(), null());
            assert!(!h.is_null());
            // the game's window has no extended style once it lost the focus; created without focus, then made the same
            SetWindowLongPtrW(h, GWL_EXSTYLE, 0);
            let listed = || {
                let mut v: Vec<HWND> = Vec::new();
                collect(h, &mut v as *mut _ as LPARAM);
                v == [h]
            };
            assert!(!listed(), "a 1x1 helper window");
            note_fullscreen(h);
            assert!(listed(), "a game that shrank itself");
            DestroyWindow(h);
        }
    }
}
