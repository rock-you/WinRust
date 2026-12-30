use super::*;

// ---------- layout ----------

/// The place of item `i` of the sheet shown at `w` wide, icons view: (x, y, cell_w, cell_h) of its cell.
/// The place of item `i` of the sheet shown at `w` wide, icons view: (x, y, cell_w, cell_h) of its cell. The cell
/// is the desktop's own for the sheet's preset (icon + the room its label needs), so a fence spaces its icons
/// exactly like the desktop does.
pub(crate) fn icon_slot(i: usize, w: i32, scale: u32) -> (i32, i32, i32, i32) {
    let (_, cw, ch) = crate::desk_metrics::desktop_metrics(scale);
    let (cw, ch) = (sc(cw).max(1), sc(ch).max(1));
    let cols = ((w - PAD * 2) / cw).max(1);
    ((i as i32 % cols) * cw + PAD, (i as i32 / cols) * ch + PAD + title_h(), cw, ch)
}

/// The row of item `i` of the sheet, list view: its y and height.
pub(crate) fn list_slot(i: usize) -> (i32, i32) { (PAD + title_h() + i as i32 * sc(ROW), sc(ROW)) }

/// The width of a sheet tab in the title bar (the same rule for painting and for hit testing).
pub(crate) fn tab_width(_k: usize) -> i32 { sc(64).min(ui::sc(64) + 24) }

/// The left edge of the "+" button after `sheets` tabs, in client pixels.
pub(crate) fn plus_left(sheets: usize) -> i32 {
    sc(TITLE_INSET) + (0..sheets).map(|k| tab_width(k) + sc(TAB_GAP)).sum::<i32>()
}

/// The narrowest fence that shows every tab and the "+" button plus a blank drag handle after "+", one more "+"-width
/// of title bar. The right inset is at least one grip wide, so neither "+" nor the trailing move space falls into the
/// right-edge resize zone when the fence is at its minimum width.
pub(crate) fn min_fence_width(sheets: usize) -> i32 {
    plus_left(sheets) + sc(PLUS_W) + sc(PLUS_TRAILING_GAP) + sc(EDGE).max(6).max(sc(TITLE_INSET))
}

/// The non-client code for a borderless fence: each side resizes only along its own axis, only a corner is diagonal,
/// and everything else (the tabs' blank title-bar area included) stays client area for the fence's own handling.
/// `screen` is the cursor position from WM_NCHITTEST and `origin` the client area's screen origin.
pub(crate) fn fence_hit_test(screen: POINT, origin: POINT, w: i32, h: i32, edge: i32) -> u32 {
    let x = screen.x - origin.x;
    let y = screen.y - origin.y;
    let (left, right) = (x < edge, x >= w - edge);
    let (top, bottom) = (y < edge, y >= h - edge);
    match (left, right, top, bottom) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, _, _, _) => HTLEFT,
        (_, true, _, _) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (_, _, _, true) => HTBOTTOM,
        _ => HTCLIENT,
    }
}

/// Widens a fence whose tabs no longer fit (a new sheet, a merged sheet or a narrow saved width). The stored width
/// follows the window at once, so saving and the live layout agree.
pub(crate) fn fit_min_width(h: HWND, i: usize) {
    let grown = FENCES.lock().ok().and_then(|mut f| {
        let f = f.get_mut(i)?;
        let w = crate::ui::at_dpi_of(h, || min_fence_width(f.sheets.len()));
        if f.w >= w { return None; }
        f.w = w;
        Some((w, f.h))
    });
    let Some((w, ht)) = grown else { return };
    unsafe { SetWindowPos(h, ptr::null_mut(), 0, 0, w, ht, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) };
}

/// Keeps the stored size in step with the window on every WM_SIZE, not only at the end of a system resize: a
/// missed WM_EXITSIZEMOVE left f.w stale, the double click hit-tested another cell, and fit_min_width then snapped
/// the fence to its minimum width. WM_SIZE also fires inside CreateWindowExW before GWLP_USERDATA is set, so only
/// the window already registered for this fence may write its state.
pub(crate) fn note_size(h: HWND, i: usize, wp: WPARAM, lp: LPARAM) {
    let (w, ht) = (lp as u16 as i32, (lp >> 16) as u16 as i32);
    if wp != SIZE_RESTORED as usize || w <= 0 || ht <= 0 { return; }
    if let Ok(mut f) = FENCES.lock() {
        if let Some(f) = f.get_mut(i).filter(|f| f.hwnd.get() == h as isize) { f.w = w; f.h = ht; }
    }
}

/// The system move/resize (WM_NCHITTEST's HT edges) ended: keep the new place and size, and persist them.
pub(crate) fn exit_size_move(h: HWND, i: usize) {
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetWindowRect(h, &mut rc); }
    if let Ok(mut f) = FENCES.lock() { if let Some(f) = f.get_mut(i) { f.x = rc.left; f.y = rc.top; f.w = rc.right - rc.left; f.h = rc.bottom - rc.top; } }
    save();
}

/// The insertion slot for a title-bar pointer position: before the first tab whose centre lies to its right.
pub(crate) fn tab_insert_slot(x: i32, sheets: usize) -> usize {
    let gap = sc(TAB_GAP);
    (0..sheets).take_while(|&k| x > sc(TITLE_INSET) + k as i32 * (tab_width(k) + gap) + tab_width(k) / 2).count()
}

/// The centre line of the gap before tab `slot` (0 = before the first, `sheets` = after the last, before "+").
pub(crate) fn tab_marker_x(slot: usize) -> i32 {
    sc(TITLE_INSET) + slot as i32 * (tab_width(0) + sc(TAB_GAP)) - sc(TAB_GAP) / 2
}

/// A tab click becomes a drag only after the system's drag threshold; smaller jitter stays a click.
pub(crate) fn drag_passed(dx: i32, dy: i32, threshold_x: i32, threshold_y: i32) -> bool {
    dx.abs() > threshold_x || dy.abs() > threshold_y
}

/// The final index of a reorder from `from` when the pointer showed insertion slot `slot` among the original tabs.
/// None means it would land where it already is (a click or a wiggle beside the same tab).
pub(crate) fn reorder_index(from: usize, slot: usize) -> Option<usize> {
    let to = if slot > from { slot - 1 } else { slot };
    (to != from).then_some(to)
}

/// Moves one sheet into `dst_f` at final index `at`, or reorders it when source and destination are the same fence.
/// Cross-fence moves follow the active tab to the dropped sheet; the source activates its neighbour at the gap, and
/// an emptied source fence is removed (its window handle is returned for the caller to destroy). None = no-op.
pub(crate) fn move_sheet(fences: &mut Vec<Fence>, src_f: usize, src_s: usize, dst_f: usize, at: usize) -> Option<SheetMove> {
    if src_f >= fences.len() || dst_f >= fences.len() || src_s >= fences[src_f].sheets.len() { return None; }
    if src_f == dst_f {
        let n = fences[src_f].sheets.len();
        if at >= n || at == src_s { return None; }
        let sheet = fences[src_f].sheets.remove(src_s);
        let f = &mut fences[src_f];
        f.sheets.insert(at, sheet);
        f.active = at;
        f.sel.borrow_mut().clear();
        return Some(SheetMove { target: src_f, at, removed_hwnd: 0 });
    }
    if fences[dst_f].sheets.len() >= MAX_SHEETS { return None; }
    let at = at.min(fences[dst_f].sheets.len());
    let sheet = fences[src_f].sheets.remove(src_s);
    if fences[src_f].sheets.is_empty() {
        let removed = fences.remove(src_f);
        let target = if dst_f > src_f { dst_f - 1 } else { dst_f };
        let f = &mut fences[target];
        f.sheets.insert(at, sheet);
        f.active = at;
        f.sel.borrow_mut().clear();
        Some(SheetMove { target, at, removed_hwnd: removed.hwnd.get() })
    } else {
        let src = &mut fences[src_f];
        src.active = src_s.min(src.sheets.len() - 1);
        src.sel.borrow_mut().clear();
        let dst = &mut fences[dst_f];
        dst.sheets.insert(at, sheet);
        dst.active = at;
        dst.sel.borrow_mut().clear();
        Some(SheetMove { target: dst_f, at, removed_hwnd: 0 })
    }
}

/// Appends every sheet of `src_f` to `dst_f` for a whole-fence merge. The capacity check happens before anything is
/// taken: if the combined fence would exceed `MAX_SHEETS`, both fences stay byte-for-byte unchanged and false is
/// returned. On success the source is left without sheets for the caller to destroy; the target activates the last
/// appended sheet.
pub(crate) fn merge_all_sheets(fences: &mut [Fence], src_f: usize, dst_f: usize) -> bool {
    if src_f == dst_f || src_f >= fences.len() || dst_f >= fences.len() { return false; }
    let (Some(total), false) = (fences[src_f].sheets.len().checked_add(fences[dst_f].sheets.len()), fences[src_f].sheets.is_empty()) else { return false; };
    if total > MAX_SHEETS { return false; }
    let moved = {
        let src = &mut fences[src_f];
        src.active = 0;
        src.sel.borrow_mut().clear();
        std::mem::take(&mut src.sheets)
    };
    let dst = &mut fences[dst_f];
    dst.sheets.extend(moved);
    dst.active = dst.sheets.len() - 1;
    dst.sel.borrow_mut().clear();
    true
}

/// Takes sheet `src_s` out of `src_f` into a new one-sheet fence at the given rectangle (the last entry of `fences`).
/// The source stays on the neighbour that took the gap; a single-sheet fence cannot be torn further. None = unchanged.
pub(crate) fn detach_sheet_at(fences: &mut Vec<Fence>, src_f: usize, src_s: usize, x: i32, y: i32, w: i32, h: i32) -> Option<usize> {
    let src = fences.get_mut(src_f)?;
    if src.sheets.len() <= 1 || src_s >= src.sheets.len() { return None; }
    let sheet = src.sheets.remove(src_s);
    src.active = src_s.min(src.sheets.len() - 1);
    src.sel.borrow_mut().clear();
    fences.push(Fence { sheets: vec![sheet], active: 0, x, y, w, h, hwnd: std::cell::Cell::new(0), sel: std::cell::RefCell::new(Selection::default()) });
    Some(fences.len() - 1)
}

/// Places a fence torn off at the pointer fully inside the desktop rectangle, keeping the grabbed tab under it.
pub(crate) fn detached_position(want_x: i32, want_y: i32, w: i32, h: i32, left: i32, top: i32, right: i32, bottom: i32) -> (i32, i32) {
    (want_x.clamp(left, (right - w).max(left)), want_y.clamp(top, (bottom - h).max(top)))
}

/// Estimates the rendered pixel width of a single-line item label for hit-testing without needing a DC.
fn approx_label_width(label: &str) -> i32 {
    let units: i32 = label.chars().map(|c| if c.is_ascii() { 7 } else { 13 }).sum();
    sc((units + 12).max(24))
}

/// The item under a client point, icons or list view, or None on the background. `n` items are laid out.
/// Hit-testing is tightened to the actual icon + label bounds so clicking or right-clicking blank space inside a cell
/// or past the end of a list label targets the fence background rather than an adjacent file.
pub(crate) fn item_at(pt: POINT, sh: &Sheet, w: i32, n: usize) -> Option<usize> {
    if pt.y < PAD + title_h() { return None; }
    let count = n.min(sh.items.len());
    for i in 0..count {
        let label = crate::shown_name(&sh.items[i], true);
        match sh.view {
            View::Icons => {
                let (x, y, cw, ch) = icon_slot(i, w, sh.scale);
                if pt.x < x || pt.x >= x + cw || pt.y < y || pt.y >= y + ch { continue; }
                let ipx = sc(sh.px());
                let pad = sc(4);
                let ix = x + (cw - ipx) / 2;
                let iy = y + sc(4);
                if pt.x >= ix - pad && pt.x < ix + ipx + pad && pt.y >= iy - pad && pt.y < iy + ipx + pad {
                    return Some(i);
                }
                let max_lw = desk_alpha::label_max_width(ipx, cw).max(ipx);
                let est_w = approx_label_width(&label);
                let lines = if est_w > max_lw { 2 } else { 1 };
                let lw = est_w.min(max_lw);
                let lx = x + (cw - lw) / 2;
                let ly_area = iy + ipx;
                let avail_h = (y + ch - ly_area).max(sc(16));
                let block_h = (lines * sc(17)).min(avail_h);
                let ly = if block_h < avail_h { ly_area + (avail_h - block_h) / 2 } else { ly_area };
                let vpad = sc(2);
                if pt.x >= lx && pt.x < lx + lw && pt.y >= ly - vpad && pt.y < ly + block_h + vpad {
                    return Some(i);
                }
            }
            View::List => {
                let (ly, ch) = list_slot(i);
                let (x, cw) = (PAD, w - PAD * 2);
                if pt.y < ly || pt.y >= ly + ch { continue; }
                let hit_w = (sc(24) + approx_label_width(&label)).min(cw);
                if pt.x >= x && pt.x < x + hit_w { return Some(i); }
            }
        }
    }
    None
}

/// Items whose laid-out cell intersects the rectangle dragged from `start` to `end` in fence-client pixels. The
/// rectangle is normalized, so dragging in any direction works; an empty or one-dimensional drag selects nothing.
pub(crate) fn marquee_hits(sheet: &Sheet, client_width: i32, start: POINT, end: POINT) -> Vec<usize> {
    let (l, r) = (start.x.min(end.x), start.x.max(end.x));
    let (t, b) = (start.y.min(end.y), start.y.max(end.y));
    if l == r || t == b { return vec![]; }
    let mut hits = vec![];
    for k in 0..sheet.items.len() {
        let (x, y, cw, ch) = match sheet.view {
            View::Icons => icon_slot(k, client_width, sheet.scale),
            View::List => (PAD, list_slot(k).0, client_width - PAD * 2, list_slot(k).1),
        };
        if x < r && x + cw > l && y < b && y + ch > t { hits.push(k); }
    }
    hits
}

/// The final cell index a dragged icon targets at client point `pt` in the active sheet. Icons view maps the floor
/// grid cell (including empty trailing cells, clamped to the last occupied index); list view maps the row. The title
/// strip is not a drop target. None when the sheet is empty or the pointer is above the items.
pub(crate) fn item_drop_index(sheet: &Sheet, client_width: i32, pt: POINT, n: usize) -> Option<usize> {
    if n == 0 || pt.y < PAD + title_h() { return None; }
    let raw = match sheet.view {
        View::Icons => {
            let (_, cw, ch) = crate::desk_metrics::desktop_metrics(sheet.scale);
            let (cw, ch) = (sc(cw).max(1), sc(ch).max(1));
            let cols = ((client_width - PAD * 2) / cw).max(1);
            let col = ((pt.x - PAD).max(0) / cw).min(cols - 1);
            let row = ((pt.y - (PAD + title_h())) / ch).max(0);
            row * cols + col
        }
        View::List => ((pt.y - (PAD + title_h())).max(0) / sc(ROW).max(1)).max(0),
    };
    Some((raw.max(0) as usize).min(n - 1))
}

/// Moves the selected items (kept in their display order) so the first lands at final index `target`. Removing the
/// selection first shortens the list, so `target` is clamped to the remaining list length. `target` must be an
/// unselected item: dropping onto the dragged selection itself is a no-op. Returns the selection's new indices.
pub(crate) fn reorder_selected_items(items: &mut Vec<String>, selected: &[usize], target: usize) -> Option<Vec<usize>> {
    let mut wanted: Vec<usize> = selected.iter().copied().filter(|&k| k < items.len()).collect();
    wanted.sort_unstable();
    wanted.dedup();
    if wanted.is_empty() || target >= items.len() || wanted.contains(&target) { return None; }
    let moved: Vec<String> = wanted.iter().map(|&k| items[k].clone()).collect();
    for &k in wanted.iter().rev() { items.remove(k); }
    let at = target.min(items.len());
    let count = moved.len();
    let tail = items.split_off(at);
    items.extend(moved);
    items.extend(tail);
    Some((at..at + count).collect())
}