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
    let states: Vec<bool> = wins.iter().copied().filter(|&w| IsWindow(w) != 0).map(|w| IsIconic(w) != 0).collect();
    actions_for_states(&states)
}

/// Minimizes every live, non-minimized window in `wins` without disturbing already-minimized ones.
pub(super) unsafe fn minimize_all(wins: &[HWND]) {
    let mut bumped = false;
    for &w in wins {
        if IsWindow(w) != 0 && IsIconic(w) == 0 {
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
    let targets: Vec<HWND> = wins.iter().copied().filter(|&w| IsWindow(w) != 0 && IsIconic(w) != 0).collect();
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
    use super::actions_for_states;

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
}
