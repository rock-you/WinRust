//! rust-explorer: which on-screen rows the thumbnail queue should work on (WM_LOOK), the per-row picture ask,
//! and the deterministic retry of rows the bounded queue refused (#4267).

use crate::*;

thread_local! {
    static LOOKING: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) }; // a WM_LOOK is on its way: the row drawn last
    /// The split viewport's visible rows, cached per measured-screen generation (#4267): enumerating
    /// tests every row against the list, so it runs once per generation (seeded by the look that
    /// measured the split), never per drain slice.
    static SCREEN: std::cell::RefCell<thumbq::ScreenRows> = const { std::cell::RefCell::new(thumbq::ScreenRows::new()) };
}

/// A row drawn without its picture: the rows on screen are looked up once this drawing is over.
pub(crate) fn look_soon(list: HWND, row: usize) {
    if LOOKING.replace(Some(row)).is_none() && unsafe { PostMessageW(GetParent(list), WM_LOOK, 0, 0) } == 0 { LOOKING.set(None); }
}

/// WM_LOOK: prioritizes on-screen thumbnails and their neighbours; checks group visibility in O(groups) (#3040).
pub(crate) unsafe fn look(h: HWND) {
    if let Some(row) = LOOKING.take() { look_at_row(h, row); }
}

pub(crate) unsafe fn look_at_row(h: HWND, row: usize) {
    if icons_only::on() { return; }
    let (list, n, grouped, group_count) = ST.with_borrow(|st| (st.list, st.rows.len(), st.grouped_icons, st.groups.len()));
    let on_screen = |i: usize| i < n && put(list, LVM_ISITEMVISIBLE, i, 0) != 0;
    if !on_screen(row) { return thumbq::THUMBS.look_anywhere(); }
    let first = (0..row).rev().take_while(|&i| on_screen(i)).last().unwrap_or(row);
    let last = (row + 1..n).take_while(|&i| on_screen(i)).last().unwrap_or(row);
    // A keyboard fold updates the native groups before sync_group_state copies them into State.
    let apart = grouped && listing::has_visible_group_outside(list, n, group_count, first, last);
    // A split screen (apart: visible rows outside this contiguous block, across collapsed groups) asks
    // every row the list calls visible, not just this block (#4267); the contiguous fast path is unchanged.
    // The queue look runs FIRST (below): it may bump the measured-screen generation, and the cache key
    // is read only after that bump, so a seed still present in the pre-bump enumeration is never
    // restamped under the new generation without measuring. The enumeration is reused only while this
    // look's seed row is still in it at the post-look key (same screen, repaints, same fold state); a
    // seed outside it, or a changed fold fingerprint, means the viewport moved and it is re-measured.
    let pruned = thumbq::THUMBS.look_at(first, last, apart); // the seed's block sizes the queue cap, split or not
    if !pruned.is_empty() { listing::pictures::unask(&pruned); } // dropped asks leave their rows unasked, not pending (#4267)
    let split = if apart {
        let generation = thumbq::THUMBS.view_gen();
        // A keyboard fold changes only the native groups until sync_group_state copies them into
        // State (#4267): refresh first (read-only LVM_GETGROUPINFO per group — no group-change
        // notification is sent, so nothing rebounds), so the fingerprint keys on the screen
        // actually on display. The drain's retry runs after its look(h) refresh, on the same
        // freshly synced state.
        listing::sync_group_state();
        let fold = fold_fingerprint();
        let hit = SCREEN.with_borrow(|c| c.cached(generation, n, fold).filter(|rows| rows.binary_search(&row).is_ok()).map(|rows| rows.to_vec()));
        let rows = hit.unwrap_or_else(|| thumbq::screen_rows(n, ((first, last), false), on_screen));
        SCREEN.with_borrow_mut(|c| c.fill(generation, n, fold, rows.clone()));
        rows
    } else { Vec::new() };
    ST.with_borrow_mut(|st| if st.thumbs && !viewmode::compact_icon() {
        let State { dir, rows, .. } = st;
        // the visible rows themselves too: a display-info ask the bounded queue refused stays -2, and this
        // look (posted by that very paint) is where it is admitted once a worker has taken one (#4267)
        for i in (first..=last).chain(split).chain(thumbq::neighbours(first, last, n)) { ask_picture(h, dir, &mut rows[i], i); }
    });
}

/// Fingerprint of the group-fold state the split enumeration depends on (#4267): group order plus which
/// groups are collapsed. A fold/unfold changes the visible rows while the seed row, `(first, last)`,
/// `apart`, and `n` all stay identical, so `Queue::view_gen` alone cannot validate the cached screen —
/// this memory-only hash (never a list message, so a drain slice pays O(groups), not O(rows)) is part
/// of the cache key on both the look and the retry path, and any fold re-measures instead of reusing.
/// `State.collapsed` is only as fresh as the last `sync_group_state`: `look_at_row` syncs it from the
/// native groups immediately before fingerprinting, and the drain's retry runs after its `look(h)`
/// refresh has done the same — a native-only keyboard fold therefore still moves the key (#4267).
fn fold_fingerprint() -> u64 {
    ST.with_borrow(|st| {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for name in &st.groups {
            for &b in name.as_bytes() { h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3); }
            h = (h ^ u64::from(st.collapsed.contains(name))).wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    })
}

/// Retries the bounded queue's refusals on the current screen (#4267): a visible row the queue turned away
/// (still -2) asked nothing and posted nothing, so without this its only retry was one incidental repaint —
/// and a NoThumb, Retry, or offscreen completion drains without repainting anything. `pictures::drain`
/// calls this after every slice: completions freed queue/in-flight room (workers released their asks
/// before enqueueing these), so a refused visible row is admitted here deterministically. Rows the drain
/// itself bounced back to -2 in this slice (`skip`: Overflow/Retry/install failures) are left to the next
/// paint or completion instead, so backpressure cannot spin decode attempts against a full inbox.
pub(crate) fn retry_look(h: HWND, skip: &[usize]) {
    if icons_only::on() { return; }
    let view = thumbq::THUMBS.view_snapshot();
    let (list, n) = ST.with_borrow(|st| (st.list, st.rows.len()));
    // Split/unknown screen (near == false): the rows the list actually calls visible, not the contiguous
    // range a collapsed group can leave stale — but enumerated once per measured-screen generation and
    // cached (#4267): this runs every drain slice, and a full-list scan per slice on a huge folder would
    // itself starve the UI thread. The look after any viewport change re-measures and reseeds it.
    let rows_on_screen = if view.1 {
        thumbq::screen_rows(n, view, |_| false) // contiguous fast path: the predicate is never consulted
    } else {
        let generation = thumbq::THUMBS.view_gen();
        let fold = fold_fingerprint();
        SCREEN.with_borrow_mut(|c| c.get(generation, n, fold, |i| !list.is_null() && put(list, LVM_ISITEMVISIBLE, i, 0) != 0).to_vec())
    };
    ST.with_borrow_mut(|st| if st.thumbs && !viewmode::compact_icon() {
        let State { dir, rows, .. } = st;
        for i in rows_on_screen {
            if rows.get(i).is_some_and(|r| r.thumb == -2) && !skip.contains(&i) { ask_picture(h, dir, &mut rows[i], i); }
        }
    });
}

/// Has the picture of row `i` made, unless it was asked for already or answered by cross-navigation caches (#3040).
pub(crate) fn ask_picture(h: HWND, dir: &Path, r: &mut Row, i: usize) {
    if icons_only::on() || r.thumb != -2 || r.hdr { return; }
    let (era, cgen) = (wm::LISTING.current(), listing::pictures::cache_gen());
    let path = crate::exact::row_path(dir, &r.name);
    match listing::pictures::check_caches(h, era, i, &path, r.time, r.size) {
        listing::pictures::CacheOutcome::WarmQueued => { r.thumb = -1; }
        listing::pictures::CacheOutcome::NegativeHit => { r.thumb = listing::pictures::NO_THUMB; }
        listing::pictures::CacheOutcome::Miss => {
            // Bounded ahead-of-demand decodes (#4267): a full queue leaves the row at -2 (unasked); the
            // drain's retry (not a repaint) re-asks it once a worker frees a slot. Without this a folder
            // switch queued every visible row's decode plus a screenful of neighbours at once, and the
            // workers' Shell decodes starved the UI thread.
            let ask = thumbq::Ask { era, cgen, row: i, path, make: false, time: r.time, size: r.size };
            if thumbq::THUMBS.push_admitted(ask, || wm::LISTING.current()) { r.thumb = -1; }
        }
    }
}
