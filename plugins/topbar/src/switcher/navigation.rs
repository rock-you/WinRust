//! Selection changes in the open Alt+Tab grid.
use super::*;

pub(super) unsafe fn step(sw: HWND, back: bool, by_row: bool) {
    let (old, new) = SW.with_borrow_mut(|(wins, i)| {
        let old = *i;
        let n = wins.len();
        *i = if by_row {
            SW_CARDS.with_borrow(|(cards, _)| adjacent(cards, old, back))
        } else if back { (old + n - 1) % n } else { (old + 1) % n };
        (old, *i)
    });
    switcher_hover::cancel(sw);
    if old != new { invalidate_sw_cards(sw, &[Some(old), Some(new)]); }
}

fn adjacent(cards: &[RECT], current: usize, up: bool) -> usize {
    let Some(here) = cards.get(current) else { return current };
    // Cards have equal width. On a half-column tie prefer right going down, left going up.
    cards.iter().enumerate()
        .filter(|(_, r)| if up { r.top < here.top } else { r.top > here.top })
        .min_by_key(|(_, r)| (r.top.abs_diff(here.top), r.left.abs_diff(here.left), (r.left < here.left) != up))
        .map_or(current, |(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_arrows_follow_centered_rows() {
        let (cards, _, _) = thumbs::grid(7, 430, 300, 100, 80, 10);
        assert_eq!([0, 1, 2, 3].map(|i| adjacent(&cards, i, false)), [4, 5, 6, 6]);
        assert_eq!([4, 5, 6].map(|i| adjacent(&cards, i, true)), [0, 1, 2]);
    }

    #[test]
    fn vertical_arrows_move_one_row_and_stop_at_edges() {
        let (cards, _, _) = thumbs::grid(9, 320, 300, 100, 80, 10);
        assert_eq!(adjacent(&cards, 1, false), 4);
        assert_eq!(adjacent(&cards, 7, true), 4);
        assert_eq!(adjacent(&cards, 1, true), 1);
        assert_eq!(adjacent(&cards, 7, false), 7);
        assert_eq!(adjacent(&cards[..3], 1, false), 1);
        assert_eq!(adjacent(&[], 0, true), 0);
    }
}
