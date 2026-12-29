//! Remember only the last Alt+Tab handoff. A minimized source can sink to the
//! bottom of the Z-order before the next Alt+Tab.
use super::*;

thread_local! {
    static LAST: Cell<Option<(HWND, HWND)>> = const { Cell::new(None) };
}

/// A modal popup can hold focus while only its owner has a card. Prefer an
/// exact card, then the nearest listed owner (the root may be a hidden proxy).
pub(super) fn card_for(mut w: HWND, cards: &[HWND]) -> Option<HWND> {
    for _ in 0..16 {
        if w.is_null() { break; }
        if cards.contains(&w) { return Some(w); }
        w = unsafe { GetWindow(w, GW_OWNER) };
    }
    None
}

pub(super) fn remember(from: HWND, to: HWND) {
    let from = SW.with_borrow(|(cards, _)| card_for(from, cards));
    LAST.set(from.filter(|&w| w != to).map(|w| (w, to)));
}

pub(super) fn order(wins: &[(HWND, bool)], front: HWND) -> Vec<HWND> {
    let mut cards = alt_order::switcher_order(wins, Some(front));
    alt_order::keep_previous(&mut cards, front, LAST.get());
    cards
}

pub(crate) fn foreground(w: HWND) {
    // our bar takes the foreground for a moment just to dismiss a foreign tray menu (#4209)
    if w == crate::BAR.load(Relaxed) as HWND || crate::second::is_bar(w) { return; }
    if w != SWWND.get() && LAST.get().is_some_and(|(_, to)| card_for(w, &[to]).is_none()) {
        LAST.set(None);
    }
}

pub(crate) fn forget(w: HWND) {
    if LAST.get().is_some_and(|(from, to)| from == w || to == w) {
        LAST.set(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hidden native windows model a disabled owner and its modal popup without taking focus.
    fn window(owner: HWND, style: u32) -> HWND {
        let w = unsafe { CreateWindowExA(0, c"STATIC".as_ptr().cast(), null(), WS_POPUP | style,
            0, 0, 100, 100, owner, null_mut(), null_mut(), null()) };
        assert!(!w.is_null());
        w
    }

    fn with_dialog(check: impl FnOnce(HWND, HWND, HWND, HWND)) {
        let owner = window(null_mut(), WS_DISABLED);
        let dialog = window(owner, 0);
        let other = window(null_mut(), 0);
        let third = window(null_mut(), 0);
        SW.set((vec![owner, other, third], 1));
        check(owner, dialog, other, third);
        LAST.set(None);
        SW.take();
        unsafe { DestroyWindow(owner); DestroyWindow(other); DestroyWindow(third); }
    }

    #[test]
    fn nested_dialog_prefers_the_nearest_card_and_respects_filtered_windows() {
        with_dialog(|owner, dialog, other, _| {
            let nested = window(dialog, 0);
            assert_eq!(card_for(nested, &[owner, dialog]), Some(dialog));
            assert_eq!(card_for(nested, &[owner]), Some(owner));
            assert_eq!(card_for(nested, &[other]), None);
            assert_eq!(card_for(dialog, &[owner, dialog]), Some(dialog));
        });
    }

    #[test]
    fn switch_from_owned_dialog_remembers_the_listed_owner() {
        with_dialog(|owner, dialog, other, third| {
            remember(dialog, other);
            foreground(other);
            assert_eq!(order(&[(other, false), (third, false), (owner, true)], other), [other, owner, third]);
        });
    }

    #[test]
    fn switch_to_owned_dialog_keeps_the_previous_app_until_focus_moves_elsewhere() {
        with_dialog(|owner, dialog, other, third| {
            remember(other, owner);
            foreground(dialog);
            let wins = [(owner, false), (third, false), (other, false)];
            let front = card_for(dialog, &[other, third, owner]).unwrap();
            assert_eq!(order(&wins, front), [owner, other, third]);
            foreground(third);
            assert_eq!(order(&wins, owner), [owner, third, other]);
        });
    }
}
