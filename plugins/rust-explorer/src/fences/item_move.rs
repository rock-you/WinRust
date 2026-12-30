use super::*;

/// The tab under a title-bar x (client pixels), or None on the gaps, the "+" button and the blank bar.
pub(crate) fn tab_under(x: i32, sheets: usize) -> Option<usize> {
    (0..sheets).find(|&k| {
        let left = sc(TITLE_INSET) + k as i32 * (tab_width(k) + sc(TAB_GAP));
        x >= left && x < left + tab_width(k)
    })
}

/// Pure: moves the items at `indices` of the active sheet of fence `src` into sheet `to` of fence `dst`, before item
/// `at` (None = the end). A name the target already holds just leaves the source; a full target keeps the rest where
/// they are. Folder mirrors neither give nor take. Returns how many left the source.
pub(crate) fn move_items(fences: &mut [Fence], src: usize, indices: &[usize], dst: usize, to: usize, at: Option<usize>) -> usize {
    let Some((from, mut names)) = fences.get(src).and_then(|f| {
        let s = f.sheets.get(f.active).filter(|s| s.dir().is_none())?;
        let mut wanted = indices.to_vec();
        wanted.sort_unstable();
        wanted.dedup();
        Some((f.active, wanted.into_iter().filter_map(|k| s.items.get(k).cloned()).collect::<Vec<_>>()))
    }) else { return 0 };
    if src == dst && from == to { return 0; }
    let Some(target) = fences.get_mut(dst).and_then(|f| f.sheets.get_mut(to)).filter(|s| s.dir().is_none()) else { return 0 };
    let mut at = at.unwrap_or(target.items.len()).min(target.items.len());
    names.retain(|n| {
        if target.items.contains(n) { return true; }
        if target.items.len() >= MAX_ITEMS { return false; }
        target.items.insert(at, n.clone());
        at += 1;
        true
    });
    if let Some(s) = fences[src].sheets.get_mut(from) { s.items.retain(|n| !names.contains(n)); }
    names.len()
}

/// Drops the dragged selection of fence `i` on the fence under `drop`: onto a tab, into that sheet; onto the body,
/// into the shown sheet, before the icon under the pointer. False when nothing moved.
pub(crate) fn move_to_fence(i: usize, drop: POINT) -> bool {
    let Some(k) = fence_under(drop) else { return false };
    let hw = FENCES.lock().ok().and_then(|f| f.get(k).map(|f| f.hwnd.get())).unwrap_or(0) as HWND;
    // another application's window over the fence takes the drop, not the fence behind it
    if hw.is_null() || unsafe { GetAncestor(WindowFromPoint(drop), GA_ROOT) } != hw { return false; }
    let mut pt = drop;
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { ScreenToClient(hw, &mut pt); GetClientRect(hw, &mut rc); }
    // the target's own scale: its tabs and cells are laid out for the monitor it is on
    let Some((to, at)) = crate::ui::at_dpi_of(hw, || {
        let fences = FENCES.lock().ok()?;
        let f = fences.get(k)?;
        if pt.y < title_h() { return tab_under(pt.x, f.sheets.len()).map(|t| (t, None)); }
        let sh = f.sheets.get(f.active)?;
        Some((f.active, item_at(pt, sh, rc.right, sh.items.len())))
    }) else { return false };
    let selected = selection_indices(i);
    let moved = FENCES.lock().ok().map_or(0, |mut fences| {
        let moved = move_items(&mut fences, i, &selected, k, to, at);
        if moved > 0 {
            for n in [i, k] { if let Some(f) = fences.get(n) { f.sel.borrow_mut().clear(); } }
        }
        moved
    });
    if moved == 0 { return false; }
    save();
    invalidate_fence(i);
    invalidate_fence(k);
    trace(&format!("items fence{i} moved {moved} item(s) to fence{k} sheet {to}"));
    true
}
