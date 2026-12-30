use super::*;

/// Pure visibility rule for grouped-window context menu actions: `(show_minimize_all, show_restore_all)`.
/// Each entry in `minimized` is whether a live window in the group is currently iconic.
pub(crate) fn actions_for_states(minimized: &[bool]) -> (bool, bool) {
    if minimized.len() <= 1 {
        return (false, false);
    }
    (minimized.iter().any(|&m| !m), minimized.iter().any(|&m| m))
}

/// Which group actions to offer for `wins` right now, skipping handles that have already closed.
pub(super) unsafe fn window_actions(wins: &[HWND]) -> (bool, bool) {
    let states: Vec<bool> = wins.iter().copied().filter(|&w| IsWindow(w) != 0).map(|w| crate::activate::needs_restore(w)).collect();
    actions_for_states(&states)
}

/// Minimizes every live, non-minimized window in `wins` without disturbing already-minimized ones.
pub(super) unsafe fn minimize_all(wins: &[HWND]) {
    let mut bumped = false;
    for &w in wins {
        if IsWindow(w) != 0 && !crate::activate::needs_restore(w) {
            if !bumped {
                new_switch();
                clear_toggle();
                bumped = true;
            }
            minimize(w);
        }
    }
}

/// Restores every live, minimized window in `wins` and brings the first restored window to the front.
pub(super) unsafe fn restore_all(wins: &[HWND]) {
    let targets: Vec<HWND> = wins.iter().copied().filter(|&w| IsWindow(w) != 0 && crate::activate::needs_restore(w)).collect();
    let Some((&first, rest)) = targets.split_first() else {
        return;
    };
    clear_toggle();
    for &w in rest.iter().rev() {
        restore_card(w);
        InvalidateRect(w, null(), 0);
    }
    bring(first);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_actions_hidden_for_zero_or_one_window() {
        assert_eq!(actions_for_states(&[]), (false, false));
        assert_eq!(actions_for_states(&[false]), (false, false));
        assert_eq!(actions_for_states(&[true]), (false, false));
    }

    #[test]
    fn group_actions_follow_visible_and_minimized_windows() {
        assert_eq!(actions_for_states(&[false, false]), (true, false));
        assert_eq!(actions_for_states(&[true, true]), (false, true));
        assert_eq!(actions_for_states(&[false, true]), (true, true));
        assert_eq!(actions_for_states(&[true, false, true]), (true, true));
    }

    #[test]
    fn restore_all_keeps_every_minimized_and_parked_window() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
        unsafe {
            let make = || CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, wide("STATIC").as_ptr(), null(), WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            let ws = [make(), make(), make()];
            assert!(ws.iter().all(|&w| !w.is_null()));
            ShowWindow(ws[0], SW_MINIMIZE);
            ShowWindow(ws[1], SW_MINIMIZE);
            // WPF-style parked window: not iconic, sitting off all monitors (#4134)
            SetWindowPos(ws[2], null_mut(), -32000, -32000, 237, 39, SWP_NOZORDER | SWP_NOACTIVATE);
            assert!(IsIconic(ws[0]) != 0 && IsIconic(ws[1]) != 0 && crate::activate::parked(ws[2]));
            super::restore_all(&ws);
            let restored = || ws.iter().all(|&w| IsIconic(w) == 0 && !crate::activate::parked(w));
            for _ in 0..100 {
                let mut msg: MSG = zeroed();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                if restored() { break; }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let ok = restored();
            for &w in &ws { DestroyWindow(w); }
            assert!(ok);
        }
    }
}
