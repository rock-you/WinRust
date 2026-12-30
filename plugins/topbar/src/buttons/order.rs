//! Keep the user's window order across refreshes. Previews and separate buttons append in opposite directions.
use std::collections::HashSet;
use std::hash::Hash;

pub(super) fn refresh<'a, T: Copy + Eq + Hash + 'a>(order: &mut Vec<T>, live: &[T], append: impl Iterator<Item = &'a T>) {
    // Short contiguous scans are cheaper than building a hash table for typical desktops.
    if live.len() < 192 {
        order.retain(|w| live.contains(w));
        for &w in append {
            if !order.contains(&w) { order.push(w); }
        }
        return;
    }
    // Removing survivors leaves just the handles to append, in the caller's traversal order.
    let mut new: HashSet<_> = live.iter().copied().collect();
    order.retain(|w| new.remove(w));
    if !new.is_empty() {
        order.extend(append.copied().filter(|w| new.remove(w)));
    }
}

/// Indexes into `keys` (the live windows in seen order) so the windows of one program sit together, while every
/// group keeps the row place its first button already has in `row` (the previous button row, as group keys):
/// a window closing, or an app id read late, never shuffles the other buttons. Keyless windows (None) stay
/// singletons in place, and groups the row does not know yet append after it, in seen order.
pub(super) fn group_keep_row(keys: &[Option<String>], row: &[Option<String>]) -> Vec<usize> {
    let mut order: Vec<usize> = Vec::new();
    let mut done: Vec<&Option<String>> = Vec::new();
    for g in row.iter().filter(|g| g.is_some()) {
        if done.contains(&g) || !keys.contains(g) { continue; }
        done.push(g);
        for (i, k) in keys.iter().enumerate() {
            if k == g && !order.contains(&i) { order.push(i); }
        }
    }
    for (i, k) in keys.iter().enumerate() {
        if order.contains(&i) { continue; }
        if k.is_none() {
            order.push(i); // a keyless window is its own button, never merged with another
            continue;
        }
        if done.contains(&k) { continue; }
        done.push(k);
        for (j, k2) in keys.iter().enumerate() {
            if k2 == k && !order.contains(&j) { order.push(j); }
        }
    }
    order
}

/// `items` stably sorted by where their keys stand in `order`, each key looked up once; a missing or unknown key goes last.
pub(super) fn in_order<T, K: PartialEq>(items: Vec<T>, keys: &[Option<K>], order: &[K]) -> Vec<T> {
    let rank = |k: &Option<K>| k.as_ref().and_then(|k| order.iter().position(|x| x == k)).unwrap_or(usize::MAX);
    let mut ranked: Vec<(usize, T)> = keys.iter().map(rank).zip(items).collect();
    ranked.sort_by_key(|r| r.0);
    ranked.into_iter().map(|r| r.1).collect()
}

#[cfg(test)]
#[test]
fn refresh_preserves_drag_order_and_appends_new_handles_in_either_direction() {
    for n in [0, 8, 191, 192, 256] {
        let live: Vec<_> = (0..n).collect();
        let old: Vec<_> = (0..n + 5).rev().filter(|w| w % 2 == 0).collect();
        let mut buttons = old.clone();
        let mut previews = old;
        refresh(&mut buttons, &live, live.iter());
        refresh(&mut previews, &live, live.iter().rev());
        let kept = (0..n).rev().filter(|w| w % 2 == 0);
        let added = (0..n).filter(|w| w % 2 != 0);
        assert_eq!(buttons, kept.clone().chain(added.clone()).collect::<Vec<_>>());
        assert_eq!(previews, kept.chain(added.rev()).collect::<Vec<_>>());
        let unchanged = buttons.clone();
        refresh(&mut buttons, &live, live.iter().rev());
        assert_eq!(buttons, unchanged);
    }
}

#[cfg(test)]
fn s(v: &[&str]) -> Vec<Option<String>> { v.iter().map(|s| Some((*s).to_string())).collect() }
#[cfg(test)]
fn pick(keys: &[Option<String>], at: &[usize]) -> Vec<Option<String>> { at.iter().map(|&i| keys[i].clone()).collect() }

#[test]
fn groups_keep_their_row_place_when_a_window_closes() {
    // the row knows P, A, B, Q in that order; seen order interleaves the windows of A
    let row = s(&["p", "a", "b", "q"]);
    let keys = s(&["p", "a", "b", "q", "a"]);
    let out = pick(&keys, &group_keep_row(&keys, &row));
    assert_eq!(out, s(&["p", "a", "a", "b", "q"])); // A's second window joins its run, not the row's end
    // A's first window closes: the group stays where it was instead of jumping behind B
    let keys = s(&["p", "b", "q", "a"]);
    let out = pick(&keys, &group_keep_row(&keys, &row));
    assert_eq!(out, s(&["p", "a", "b", "q"]));
    // a group the row does not know yet appends after it
    let keys = s(&["p", "a", "b", "q", "n"]);
    let out = pick(&keys, &group_keep_row(&keys, &row));
    assert_eq!(out, s(&["p", "a", "b", "q", "n"]));
    // keyless windows are singletons in place, never merged
    let keys = vec![None, Some("a".to_string()), None];
    assert_eq!(group_keep_row(&keys, &row[..0]), vec![0, 1, 2]);
}

#[test]
fn button_order_looks_each_key_up_once_and_keeps_ties_in_place() {
    use std::cell::Cell;
    struct Key<'a>(u32, &'a Cell<usize>);
    impl PartialEq for Key<'_> {
        fn eq(&self, o: &Self) -> bool { self.1.set(self.1.get() + 1); self.0 == o.0 }
    }
    let eqs = Cell::new(0);
    let ids: Vec<u32> = (0..40).map(|i| i * 17 % 40).collect(); // a shuffled bar order
    let order: Vec<Key> = ids.iter().map(|&i| Key(i, &eqs)).collect();
    let mut keys: Vec<Option<Key>> = (0..40).map(|i| Some(Key(i, &eqs))).collect();
    keys[5] = None;
    keys[9] = Some(Key(99, &eqs)); // not in the order
    let out = in_order((0..40).collect::<Vec<u32>>(), &keys, &order);
    let mut want: Vec<u32> = ids.iter().copied().filter(|&i| i != 5 && i != 9).collect();
    want.extend([5, 9]); // the keyless ones last, in their old order
    assert_eq!(out, want);
    // exactly one scan per key (to its place, or the whole order for an unknown one), none per sort comparison
    let scans: usize = ids.iter().enumerate().filter(|&(_, &i)| i != 5 && i != 9).map(|(at, _)| at + 1).sum();
    assert_eq!(eqs.get(), scans + order.len());
}
