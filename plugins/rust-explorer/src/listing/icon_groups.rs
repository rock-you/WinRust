//! rust-explorer: filling the grouped icon list, and changing only the items that differ on a reload.

use crate::*;

/// The group list folds its groups itself: read the folded ones back into `State.collapsed` before it is cleared or left.
pub(crate) fn sync_group_state() {
    let (list, on) = ST.with_borrow(|st| (st.glist, st.grouped_icons));
    if !on || list.is_null() { return; }
    unsafe {
        for (b, title) in ST.with_borrow(|st| st.groups.clone()).into_iter().enumerate() {
            let mut g: LVGROUP = std::mem::zeroed();
            g.cbSize = size_of::<LVGROUP>() as u32;
            g.mask = LVGF_STATE;
            g.stateMask = LVGS_COLLAPSED;
            g.iGroupId = b as i32 + 1;
            if SendMessageW(list, LVM_GETGROUPINFO, b + 1, &mut g as *mut _ as isize) >= 0 {
                let folded = g.state & LVGS_COLLAPSED != 0;
                ST.with_borrow_mut(|st| if folded { st.collapsed.insert(title); } else { st.collapsed.remove(&title); });
            }
        }
    }
}

/// What the grouped icon list was filled with: the list handle, headings, and each item's label and group.
/// View geometry (native view mode, thumbnail size, DPI, compact spacing) is tracked separately so size-only
/// zooms reuse the existing native items without `LVM_DELETEALLITEMS` + full reconstruction (#3611).
type Filled = (isize, Vec<String>, Vec<(String, i32)>);
type LayoutSig = (isize, u32, i32, i32, bool); // (list, native_view, thumb_px, dpi_sc100, compact)
thread_local! {
    static FILLED: RefCell<Option<Filled>> = const { RefCell::new(None) };
    static LAYOUT_SIG: std::cell::Cell<Option<LayoutSig>> = const { std::cell::Cell::new(None) };
}

/// Item `i` of the grouped icon list shows `label` now.
pub(crate) fn icon_group_label(i: usize, label: String) {
    FILLED.with_borrow_mut(|f| if let Some(item) = f.as_mut().and_then(|f| f.2.get_mut(i)) { item.0 = label; });
}

/// Fills the grouped icon list, preserving its current vertical scroll origin when `keep` is true.
#[cfg(test)]
pub(crate) unsafe fn fill_icon_groups(list: HWND, keep: bool) {
    let keep_y = if keep {
        let mut was = POINT { x: 0, y: 0 };
        (put(list, LVM_GETORIGIN, 0, &mut was as *mut _ as isize) != 0).then_some(was.y)
    } else {
        None
    };
    unsafe { fill_icon_groups_at(list, keep_y); }
}

/// Fills the grouped icon list under a layout guard (suppressing intermediate custom-draw callbacks) and restores
/// `keep_y` (captured before `LVM_SETVIEW` can reset the native origin).
pub(crate) unsafe fn fill_icon_groups_at(list: HWND, keep_y: Option<i32>) {
    ui::smooth_scroll::cancel_all();
    let _g = ui::layout_guard(list);
    ui::reset_hover();
    let (specs, present, titles, collapsed) = ST.with_borrow(|st| {
        let mut present = vec![false; st.groups.len().max(1)];
        let full_paths = ui::searching() || is_home(&st.dir);
        let specs: Vec<(String, i32)> = st.rows.iter().filter(|r| !r.hdr).map(|r| {
            let b = (r.grp.max(0) as usize).min(present.len() - 1);
            present[b] = true;
            (display_label(&r.name, false, full_paths), b as i32 + 1)
        }).collect();
        (specs, present, st.groups.clone(), st.collapsed.clone())
    });
    let fill = Some((list as isize, titles, specs));
    let (.., titles, specs) = fill.as_ref().unwrap();
    let sig: LayoutSig = (list as isize, put(list, LVM_GETVIEW, 0, 0) as u32, thumb(), ui::sc(100), compact::on());
    // taken: a fill that is cut short must not pass for a finished one
    let old = FILLED.take();
    let mut rebuilt_or_changed = false;
    if old != fill {
        if !old.is_some_and(|o| o.0 == list as isize && o.1 == *titles && unsafe { change_items(list, &o.2, specs, titles, &present) }) {
            unsafe { insert_icon_groups(list, specs, titles, &present) };
        }
        rebuilt_or_changed = true;
    }
    if rebuilt_or_changed || LAYOUT_SIG.get() != Some(sig) {
        unsafe { ui::fit_group_metrics(list); }
        LAYOUT_SIG.set(Some(sig));
    }
    unsafe {
        let mut none: LVITEMW = std::mem::zeroed();
        none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &none as *const _ as isize);
        for (b, title) in titles.iter().enumerate() {
            if !present[b] { continue; }
            let mut g: LVGROUP = std::mem::zeroed();
            g.cbSize = size_of::<LVGROUP>() as u32;
            g.mask = LVGF_STATE;
            g.iGroupId = b as i32 + 1;
            g.stateMask = LVGS_COLLAPSED;
            g.state = if collapsed.contains(title) { LVGS_COLLAPSIBLE | LVGS_COLLAPSED } else { LVGS_COLLAPSIBLE };
            put(list, LVM_SETGROUPINFO, b + 1, &g as *const _ as isize);
        }
    }
    FILLED.set(fill);
    ui::invalidate_heading_cache();
    let target_y = keep_y.unwrap_or(0);
    let mut now = POINT { x: 0, y: 0 };
    if put(list, LVM_GETORIGIN, 0, &mut now as *mut _ as isize) != 0 {
        let dy = target_y.saturating_sub(now.y);
        if dy != 0 { put(list, LVM_SCROLL, 0, dy as isize); }
    }
}

unsafe fn insert_icon_groups(list: HWND, specs: &[(String, i32)], titles: &[String], present: &[bool]) {
    unsafe {
        // else the list measures every name again for each of the steps below: seconds in a big folder
        put(list, WM_SETREDRAW, 0, 0);
        put(list, LVM_DELETEALLITEMS, 0, 0);
        put(list, LVM_ENABLEGROUPVIEW, 1, 0);
        put(list, LVM_REMOVEALLGROUPS, 0, 0);
        for (b, title) in titles.iter().enumerate().filter(|(b, _)| present[*b]) { insert_group(list, usize::MAX, b, title); }
        for (i, spec) in specs.iter().enumerate() { insert_item(list, i, spec); }
        put(list, WM_SETREDRAW, 1, 0);
        ui::fit_group_metrics(list); // every heading row (folded or not) is one ROW_H tall
    }
}

/// Adds the group of heading number `b` at place `at` among those shown (`usize::MAX`: the end).
unsafe fn insert_group(list: HWND, at: usize, b: usize, title: &str) {
    unsafe {
        let mut hdr = w(title);
        let mut g: LVGROUP = std::mem::zeroed();
        g.cbSize = size_of::<LVGROUP>() as u32;
        g.mask = LVGF_HEADER | LVGF_GROUPID | LVGF_STATE;
        g.pszHeader = hdr.as_mut_ptr();
        g.cchHeader = title.encode_utf16().count() as i32;
        g.iGroupId = b as i32 + 1;
        g.stateMask = LVGS_COLLAPSIBLE | LVGS_COLLAPSED;
        g.state = LVGS_COLLAPSIBLE; // laid out unfolded first, so fit_group_metrics can measure the heading band
        put(list, LVM_INSERTGROUP, at, &g as *const _ as isize);
    }
}

unsafe fn insert_item(list: HWND, at: usize, (label, gid): &(String, i32)) {
    unsafe {
        let mut text = w(label);
        let mut it: LVITEMW = std::mem::zeroed();
        it.mask = LVIF_TEXT | LVIF_GROUPID | LVIF_IMAGE;
        it.iItem = at as i32;
        it.pszText = text.as_mut_ptr();
        it.iGroupId = *gid;
        it.iImage = -1; // I_IMAGECALLBACK
        put(list, LVM_INSERTITEMW, 0, &it as *const _ as isize);
    }
}

/// Checks whether any expanded group has a visible boundary item (`iFirstItem` or `iFirstItem + cItems - 1`) outside
/// `first..=last` (O(groups), catches split viewports across collapsed groups even when a group's head is offscreen).
pub(crate) unsafe fn has_visible_group_outside(list: HWND, n: usize, group_count: usize, first: usize, last: usize) -> bool {
    let on_screen = |i: usize| i < n && put(list, LVM_ISITEMVISIBLE, i, 0) != 0;
    (0..group_count).any(|b| {
        let mut g: LVGROUP = unsafe { std::mem::zeroed() };
        (g.cbSize, g.mask, g.stateMask, g.iGroupId) = (size_of::<LVGROUP>() as u32, LVGF_ITEMS | LVGF_STATE, LVGS_COLLAPSED, b as i32 + 1);
        if put(list, LVM_GETGROUPINFO, b + 1, &mut g as *mut _ as isize) < 0 || g.state & LVGS_COLLAPSED != 0 || g.cItems == 0 {
            return false;
        }
        let Ok(fi) = usize::try_from(g.iFirstItem) else { return false };
        let ei = fi.saturating_add(g.cItems as usize - 1);
        [fi, ei].into_iter().any(|idx| (idx < first || idx > last) && on_screen(idx))
    })
}

/// One item changed in place costs about a millisecond, more than this many of them more than filling the list again.
const MOST_EDITS: usize = 400;

/// Turns the items of `old` into those of `new`, one by one. False = too much changed, the list was not touched.
unsafe fn change_items(list: HWND, old: &[(String, i32)], new: &[(String, i32)], titles: &[String], present: &[bool]) -> bool {
    let Some(edits) = edits(old, new, MOST_EDITS) else { return false };
    unsafe {
        // no WM_SETREDRAW here: switching it back on has the list measure every name again
        let has = |b: usize| put(list, LVM_HASGROUP, b + 1, 0) != 0;
        for (at, (b, title)) in titles.iter().enumerate().filter(|(b, _)| present[*b]).enumerate() {
            if !has(b) { insert_group(list, at, b, title); }
        }
        for e in &edits {
            match *e { Edit::Drop(i) => { put(list, LVM_DELETEITEM, i, 0); } Edit::Add(i) => insert_item(list, i, &new[i]) }
        }
        for b in (0..titles.len()).filter(|&b| !present[b] && has(b)) { put(list, LVM_REMOVEGROUP, b + 1, 0); }
        // a new item stands last in its group, wherever it was inserted: put each group in the items' order
        unsafe extern "system" fn by_index(a: LPARAM, b: LPARAM, _: LPARAM) -> i32 { a.cmp(&b) as i32 }
        put(list, LVM_SORTITEMSEX, 0, by_index as *const () as isize);
        ui::fit_group_metrics(list);
    }
    true
}

/// A step of `edits`: the item now at this index goes, or the item of the new list with this index comes in there.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Edit { Drop(usize), Add(usize) }

/// The steps, in order, that make `new` out of `old`; None when there are more than `most`.
fn edits<T: Eq + std::hash::Hash>(old: &[T], new: &[T], most: usize) -> Option<Vec<Edit>> {
    use std::collections::HashMap;
    let (in_old, in_new): (HashMap<&T, usize>, HashMap<&T, usize>) = (old.iter().zip(0..).collect(), new.iter().zip(0..).collect());
    let (mut out, mut i, mut j) = (Vec::new(), 0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] { (i, j) = (i + 1, j + 1); continue; }
        // how far ahead the other list has it; None = nowhere ahead
        let drop = old.get(i).map(|x| in_new.get(x).and_then(|&n| n.checked_sub(j)));
        let add = new.get(j).map(|x| in_old.get(x).and_then(|&n| n.checked_sub(i)));
        // of two items that changed places the one that moved further is taken out and put back
        let drops = match (drop, add) { (None, _) => false, (_, None) | (Some(None), _) => true, (_, Some(None)) => false, (Some(d), Some(a)) => d >= a };
        if drops { out.push(Edit::Drop(j)); i += 1; } else { out.push(Edit::Add(j)); j += 1; }
        if out.len() > most { return None; }
    }
    Some(out)
}

#[cfg(test)]
#[test]
fn edits_turn_the_old_items_into_the_new_ones_in_few_steps() {
    let run = |old: &str, new: &str| {
        let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
        let steps = edits(&old, &new, 100).unwrap();
        let mut v = old;
        for s in &steps { match *s { Edit::Drop(i) => { v.remove(i); } Edit::Add(i) => v.insert(i, new[i]) } }
        assert_eq!(v, new);
        steps.len()
    };
    assert_eq!(run("abcdef", "abcdef"), 0);
    assert_eq!(run("abcdef", "abXcdef"), 1);
    assert_eq!(run("abcdef", "acdef"), 1);
    assert_eq!(run("abcdef", "fabcde"), 2, "the last one was changed and comes first by date");
    assert_eq!(run("abcdef", "bcdefa"), 2);
    assert_eq!(run("aab", "abb"), 2, "two items can share a label");
    for (old, new) in [("", "abc"), ("abc", ""), ("abcabc", "cbacba"), ("abcdefgh", "hgfedcba"), ("aabbcc", "abcabcx")] { run(old, new); }
    assert!(edits(&[1, 2, 3], &[4, 5, 6], 5).is_none());
}
