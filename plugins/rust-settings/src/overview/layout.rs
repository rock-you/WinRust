//! Where the cards of the overview and their parts are.

use super::*;

pub(super) struct Layout {
    pub(super) cards: Vec<RECT>,
    pub(super) parts: Vec<(Part, RECT)>,
    pub(super) height: i32,
    pub(super) display_card: usize,
    pub(super) new_card: Option<RECT>,
}

/// Places everything for a column `w` wide (logical px, from its top left corner): two columns of cards, one when narrow.
pub(super) fn layout(w: i32, rates: usize, bright: bool, new_items: usize) -> Layout {
    let two = w >= 600;
    let half = if two { (w - GAP) / 2 } else { w };
    let at = |x: i32, y: i32, w: i32, h: i32| RECT { left: x, top: y, right: x + w, bottom: y + h };
    let (mut cards, mut parts) = (vec![], vec![]);
    // New in this update (shown only after an update until dismissed)
    let (mut y0, mut new_card) = (0, None);
    if new_items > 0 {
        let cols = if two { 2 } else { 1 };
        let lines = new_items.div_ceil(cols as usize) as i32;
        let h = 44 + lines * 46;
        let nc = at(0, 0, w, h);
        cards.push(nc);
        new_card = Some(nc);
        let niw = w - 2 * PAD;
        let dw = 120.min(niw / 3).max(48);
        parts.push((Part::DismissNew, at(w - PAD - dw, 8, dw, 28)));
        let tw = (niw - 10 * (cols - 1)) / cols;
        for k in 0..new_items as i32 {
            parts.push((Part::NewItem(k as usize), at(PAD + (k % cols) * (tw + 10), 44 + (k / cols) * 46, tw, 38)));
        }
        y0 = h + GAP;
    }
    // Display
    let display_card = cards.len();
    let iw = half - 2 * PAD;
    cards.push(at(0, y0, half, 250));
    parts.push((Part::Title(0), at(PAD, y0 + 8, iw, 28)));
    parts.push(if bright { (Part::Bright, at(PAD, y0 + 60, iw, 28)) } else { (Part::Scale, at(PAD + iw / 2, y0 + 50, iw - iw / 2, 30)) });
    for k in 0..rates {
        let n = rates as i32;
        let (l, r) = (iw * k as i32 / n, iw * (k as i32 + 1) / n);
        parts.push((Part::Hz(k), at(PAD + l, y0 + 116, r - l, 30)));
    }
    parts.push((Part::Night, at(PAD, y0 + 154, iw, 34)));
    parts.push((Part::Res, at(PAD, y0 + 204, iw, 34)));
    // Sound, Power & storage
    let (x, y) = if two { (w - half, y0) } else { (0, y0 + 250 + GAP) };
    cards.push(at(x, y, half, 156));
    parts.push((Part::Title(1), at(x + PAD, y + 8, iw, 28)));
    parts.push((Part::Vol, at(x + PAD, y + 60, iw, 28)));
    parts.push((Part::Out, at(x + PAD, y + 112, iw, 30)));
    let y = y + 156 + GAP;
    cards.push(at(x, y, half, 80));
    parts.push((Part::Title(2), at(x + PAD, y + 8, iw, 28)));
    parts.push((Part::Disk, at(x + PAD, y + 40, (iw - 10) / 2, 28)));
    parts.push((Part::Power, at(x + PAD + (iw + 10) / 2, y + 40, (iw - 10) / 2, 28)));
    // Network & devices
    let (y, iw) = (y + 80 + GAP, w - 2 * PAD);
    cards.push(at(0, y, w, 86));
    parts.push((Part::Title(NET_PAGE), at(PAD, y + 8, iw, 28)));
    parts.push((Part::Net, at(PAD, y + 42, (iw - 10) / 2, 32)));
    parts.push((Part::Bt, at(PAD + (iw + 10) / 2, y + 42, (iw - 10) / 2, 32)));
    // Windows Update
    let y = y + 86 + GAP;
    cards.push(at(0, y, w, 86));
    parts.push((Part::Title(WU_PAGE), at(PAD, y + 8, iw, 28)));
    parts.push((Part::Update, at(PAD, y + 42, (iw - 10) * 2 / 3, 32)));
    parts.push((Part::Check, at(w - PAD - (iw - 10) / 3, y + 42, (iw - 10) / 3, 32)));
    // Security & settings
    let y = y + 86 + GAP;
    let cols = if w >= 600 { 4 } else { 2 };
    let lines = TILES.len() as i32 / cols;
    cards.push(at(0, y, w, 44 + lines * 58));
    let tw = (iw - 10 * (cols - 1)) / cols;
    for k in 0..TILES.len() as i32 {
        parts.push((Part::Tile(k as usize), at(PAD + (k % cols) * (tw + 10), y + 42 + (k / cols) * 58, tw, 48)));
    }
    Layout { cards, parts, height: y + 44 + lines * 58, display_card, new_card }
}

/// Which of `rates` (lowest first) become buttons, as indices: all of up to four, else the current one, the lowest from
/// 60 Hz up and the highest ones. 59 beside 60 and the like count once.
pub(super) fn segments(rates: &[u32], cur: u32) -> Vec<usize> {
    let twin = |i: usize| rates.get(i + 1).is_some_and(|&n| n - rates[i] <= 1 && rates[i] != cur);
    let all: Vec<usize> = (0..rates.len()).filter(|&i| !twin(i) && (i == 0 || rates[i] - rates[i - 1] > 1 || rates[i - 1] != cur)).collect();
    if all.len() <= 4 {
        return all;
    }
    let low = all.iter().copied().find(|&i| rates[i] >= 60);
    let mut out: Vec<usize> = all.iter().copied().filter(|&i| rates[i] == cur).chain(low).chain(all.iter().rev().copied()).collect();
    let mut seen = vec![];
    out.retain(|i| !seen.contains(i) && { seen.push(*i); true });
    out.truncate(4);
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_stay_inside_one_card_and_never_overlap_at_any_width() {
        for w in (330..=900).step_by(10) {
            for new_items in [0, 1, 2, 4] {
                for (rates, bright) in [(0, false), (1, true), (4, true)] {
                    let l = layout(w, rates, bright, new_items);
                    assert_eq!(l.new_card.is_some(), new_items > 0);
                    assert_eq!(l.display_card, usize::from(new_items > 0));
                    for (i, (pt, r)) in l.parts.iter().enumerate() {
                    assert!(r.right > r.left && r.bottom > r.top, "{pt:?} is empty at {w}");
                    assert_eq!(l.cards.iter().filter(|c| r.left >= c.left && r.right <= c.right && r.top >= c.top && r.bottom <= c.bottom).count(), 1, "{pt:?} at {w}");
                    for (other, o) in &l.parts[i + 1..] {
                        assert!(o.left >= r.right || o.right <= r.left || o.top >= r.bottom || o.bottom <= r.top, "{pt:?} over {other:?} at {w}");
                    }
                }
                    assert!(l.cards.iter().all(|c| c.left >= 0 && c.right <= w && c.bottom <= l.height));
                }
            }
        }
    }

    #[test]
    fn rate_buttons_keep_the_current_rate_and_the_highest() {
        let picked = |r: &[u32], cur| segments(r, cur).into_iter().map(|i| r[i]).collect::<Vec<_>>();
        assert_eq!(picked(&[60, 165], 165), [60, 165]);
        assert_eq!(picked(&[59, 60, 119, 120, 144], 144), [60, 120, 144]);
        assert_eq!(picked(&[59, 60, 120], 59), [59, 120]); // the rate in use is never hidden by its twin
        assert_eq!(picked(&[24, 50, 60, 75, 100, 120, 144, 240], 75), [60, 75, 144, 240]);
        assert_eq!(picked(&[24, 50, 60, 75, 100, 120, 144, 240], 240), [60, 120, 144, 240]);
        assert!(picked(&[], 0).is_empty());
    }
}
