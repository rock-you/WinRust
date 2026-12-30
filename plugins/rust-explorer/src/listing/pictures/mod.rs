//! rust-explorer: the pictures of the icon views, in the image list of the list on screen.
//! Finished bitmaps arrive through a byte-bounded coalesced inbox and are drained under a per-item UI-thread budget;
//! successful thumbnails stay cached across A->B->A navigation and non-thumbnail files are negatively cached (#3040).

mod cache;
mod imagelist;
mod inbox;
mod later;

use crate::*;
use cache::{NegKey, ThumbKey, WarmThumbCache, dib_to_pixels, norm_path_key, victim};
pub(crate) use imagelist::{at_capacity, create_imagelist, destroy_imagelist, resize_imagelist, slot_budgets};
use inbox::{ReadyKind, bump_cache_gen, carry, clear_wake_posted, delete_bmp, drain_clear_inbox, finish_slice, forget_negative_keys, negative, pending_later, pop_ready, purge_stale_inbox, remember_no_thumb_checked, take_drain_wanted, wake_ui};
pub(crate) use inbox::{cache_gen, enqueue, enqueue_no_thumb, enqueue_retry, has_pending, mark_pending_later, redraw_rows, wake_drain};
pub(crate) use later::{made_later, unask};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(crate) const MOST: usize = 128 << 20;
const WARM_CACHE_BYTES: usize = 48 << 20;
pub(crate) const DRAIN_TIMER: usize = 17;
pub(crate) const NO_THUMB: i32 = -3;
const MAX_PER_SLICE: usize = 24;
const SLICE_BUDGET: Duration = Duration::from_millis(6);

static WARM_PENDING: AtomicBool = AtomicBool::new(false);

/// Batch-invalidates both warm and negative caches for modified/renamed files under a single lock acquisition.
/// Queued thumbnail asks for those paths are dropped too (#4267): a row reset to unasked by a rename (or a
/// file changed in place) must not leave its old ask counting against the queue cap or decoding the old path.
pub(crate) fn forget_paths(paths: &[PathBuf]) {
    if paths.is_empty() { return; }
    let keys: Vec<String> = paths.iter().map(|p| norm_path_key(p)).collect();
    WARM.with_borrow_mut(|w| for k in &keys { w.remove_path(k); });
    forget_negative_keys(&keys);
    thumbq::THUMBS.prune_paths(&keys);
}

thread_local! {
    static FREE: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) }; // places in the image list whose row is gone
    static WARM: RefCell<WarmThumbCache> = RefCell::new(WarmThumbCache::new(WARM_CACHE_BYTES));
    static WARM_QUEUE: RefCell<VecDeque<(u32, usize, ThumbKey)>> = const { RefCell::new(VecDeque::new()) };
}

/// Refresh the eviction order from the folder history already in memory.
pub(crate) fn visited(dir: String, score: impl Fn(&str) -> f32) { WARM.with_borrow_mut(|w| w.visit(dir, score)); }

pub(crate) fn discard_stale() {
    purge_stale_inbox();
    let live = wm::LISTING.current();
    let any = WARM_QUEUE.with_borrow_mut(|q| { q.retain(|(era, _, _)| *era == live); !q.is_empty() });
    WARM_PENDING.store(any, Ordering::Release);
}

pub(crate) fn clear_inbox() { drain_clear_inbox(); WARM_QUEUE.with_borrow_mut(VecDeque::clear); WARM_PENDING.store(false, Ordering::Release); }

pub(crate) fn clear_caches() {
    bump_cache_gen();
    WARM.with_borrow_mut(WarmThumbCache::clear);
    WARM_QUEUE.with_borrow_mut(VecDeque::clear);
    WARM_PENDING.store(false, Ordering::Release);
    negative().lock().unwrap_or_else(|e| e.into_inner()).clear();
    pending_later().lock().unwrap_or_else(|e| e.into_inner()).paths.clear();
    reset_pending();
}

pub(crate) fn reset_pending() {
    ST.with_borrow_mut(|st| for r in st.rows.iter_mut().chain(st.hidden.iter_mut().flatten()) { if r.thumb == -1 || r.thumb == NO_THUMB { r.thumb = -2; } });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CacheOutcome { WarmQueued, NegativeHit, Miss }

pub(crate) fn check_caches(h: HWND, era: u32, row: usize, path: &Path, time: u64, size: u64) -> CacheOutcome {
    let px = thumb();
    let pk = norm_path_key(path);
    let tkey = ThumbKey { path: pk.clone(), time, size, px };
    if WARM.with_borrow(|w| w.contains(&tkey)) {
        WARM_QUEUE.with_borrow_mut(|q| q.push_back((era, row, tkey)));
        WARM_PENDING.store(true, Ordering::Release);
        wake_ui(h);
        return CacheOutcome::WarmQueued;
    }
    if negative().lock().unwrap_or_else(|e| e.into_inner()).contains(&NegKey { path: pk, time, size, px }) {
        return CacheOutcome::NegativeHit;
    }
    CacheOutcome::Miss
}

/// The rows get other numbers: pictures and icons still being read for the old ones are not taken any more.
pub(crate) fn renumber() {
    let cur = wm::LISTING.bump();
    crate::shell_badges::forget_answers();
    thumbq::THUMBS.prune_era(cur);
    discard_stale();
    thumbicons::on_renumber();
    rowicons::clear_waiters();
    forget_asked();
    pending_later().lock().unwrap_or_else(|e| e.into_inner()).paths.clear();
}

/// The image lists were emptied or replaced: no row has a picture, and the waiting icons went with them.
pub(crate) fn forget() {
    FREE.take();
    discard_stale();
    thumbicons::forget_slots();
    ST.with_borrow_mut(|st| {
        let State { rows, hidden, .. } = st;
        rows.iter_mut().chain(hidden.iter_mut().flatten()).for_each(|r| r.thumb = -2);
    });
}

/// Before the rows on screen are replaced by `fresh`, read from the same folder and shown in the same icon list.
pub(crate) fn keep(fresh: &mut [Row]) {
    renumber();
    release(ST.with_borrow(|st| carry(&st.rows, fresh)));
}

/// These places in the image list are free again.
pub(crate) fn release(places: Vec<i32>) { FREE.with_borrow_mut(|f| f.extend(places)); }

/// Checks that `st.rows[row]` is still the exact pending (`thumb == -1`) file identified by `(path_key, time, size)`.
fn row_matches_pending(st: &State, row: usize, path_key: &str, time: u64, size: u64) -> bool {
    let Some(r) = st.rows.get(row) else { return false };
    !r.hdr && r.thumb == -1 && r.time == time && (r.dir || r.size == size)
        && norm_path_key(&crate::exact::row_path(&st.dir, &r.name)) == path_key
}

/// Updates a matching pending row's `thumb` state (used to restore `-2` on retry/cap-miss or mark `NO_THUMB`).
fn set_pending_state(era: u32, row: usize, path_key: &str, time: u64, size: u64, next: i32) -> bool {
    wm::LISTING.is_live(era) && ST.with_borrow_mut(|st| {
        if !row_matches_pending(st, row, path_key, time, size) { return false; }
        st.rows[row].thumb = next;
        true
    })
}

/// Reclaims a free slot or evicts the farthest offscreen real thumbnail slot so a placeholder can install without
/// growing a capped image list past its slot budget (#3040).
pub(crate) fn reclaim_slot_for_placeholder(grouped: bool, count: i32) -> Option<i32> {
    if let Some(slot) = FREE.with_borrow_mut(|f| {
        while let Some(s) = f.pop() { if s >= 0 && s < count { return Some(s); } }
        None
    }) { return Some(slot); }
    let (view, near) = thumbq::THUMBS.view_snapshot();
    ST.with_borrow_mut(|st| {
        if st.grouped_icons != grouped { return None; }
        let list = st.list;
        let far = (0..st.rows.len()).filter(|&i| st.rows[i].thumb >= 0 && st.rows[i].thumb < count).max_by_key(|&i| {
            if !near && !list.is_null() && put(list, LVM_ISITEMVISIBLE, i, 0) != 0 { 0 } else { thumbq::away_from(i, view) }
        })?;
        let dist = if !near && !list.is_null() && put(list, LVM_ISITEMVISIBLE, far, 0) != 0 { 0 } else { thumbq::away_from(far, view) };
        (dist > 0).then(|| std::mem::replace(&mut st.rows[far].thumb, -2))
    })
}

/// Installs one padded bitmap `bmp` of edge `px` on row `row` of listing `era` after validating `(path_key, time, size)`.
/// Accounts for grouped top padding and native ComCtl32 backing growth in `MOST`, refreshing stale viewports if needed.
unsafe fn install_bmp(h: HWND, era: u32, row: usize, path_key: &str, time: u64, size: u64, px: i32, bmp: isize, snap: &mut ((usize, usize), bool)) -> Option<usize> { unsafe {
    use windows_sys::Win32::Graphics::Gdi::DeleteObject;
    if icons_only::on() || !wm::LISTING.is_live(era) || px != thumb() { return None; }
    let (images, grouped, list, valid) = ST.with_borrow(|st| (
        if st.grouped_icons { st.ghiml } else { st.himl },
        st.grouped_icons,
        st.list,
        row_matches_pending(st, row, path_key, time, size),
    ));
    if images == 0 || !valid { return None; }
    let pic = if grouped { sh::pad_group(bmp as _) as isize } else { bmp };
    if pic == 0 { return None; }
    let count = ImageList_GetImageCount(images as _) as usize;
    let mut place = FREE.with_borrow_mut(Vec::pop);
    if place.is_none() && at_capacity(images, count, px, grouped) {
        if snap.1 && thumbq::away_from(row, snap.0) > 0 && !list.is_null() && put(list, LVM_ISITEMVISIBLE, row, 0) != 0 {
            crate::handlers::look_at_row(h, row);
            *snap = thumbq::THUMBS.view_snapshot();
        }
        let (view, near) = *snap;
        place = ST.with_borrow_mut(|st| {
            let away = |i: usize| if !near && !list.is_null() && put(list, LVM_ISITEMVISIBLE, i, 0) != 0 { 0 } else { thumbq::away_from(i, view) };
            let i = victim(&st.rows, row, away)?;
            Some(std::mem::replace(&mut st.rows[i].thumb, -2))
        });
        if place.is_none() {
            if grouped { DeleteObject(pic as _); }
            return None; // hard memory cap reached while every slot is closer than `row`
        }
    }
    let slot = match place {
        Some(i) if ImageList_Replace(images as _, i, pic as _, ptr::null_mut()) != 0 => i,
        Some(i) => { release(vec![i]); if grouped { DeleteObject(pic as _); } return None; }
        None => ImageList_Add(images as _, pic as _, ptr::null_mut()),
    };
    if grouped { DeleteObject(pic as _); }
    if slot < 0 { return None; }
    let stored = ST.with_borrow_mut(|st| {
        if !row_matches_pending(st, row, path_key, time, size) { return None; }
        Some(std::mem::replace(&mut st.rows[row].thumb, slot))
    });
    let Some(old) = stored else { release(vec![slot]); return None; };
    if old >= 0 { release(vec![old]); }
    Some(row)
}}

/// `WM_THUMB` / `DRAIN_TIMER`: publishes warm-cached and newly extracted thumbnails under a strict per-item 6 ms budget
/// and rejects stale cache generations before any cache insert or row mutation (#3040).
pub(crate) unsafe fn drain(h: HWND) {
    let start = Instant::now();
    // Flush any pending WM_LOOK before reading view_snapshot so warm hits queued before WM_LOOK use the live viewport.
    unsafe { crate::handlers::look(h); }
    let mut snap = thumbq::THUMBS.view_snapshot();
    let cur_cgen = cache_gen();
    let list = ST.with_borrow(|st| st.list);
    let mut dirty = Vec::new();
    let mut bounced = Vec::new(); // rows this slice reset to -2: the retry below leaves them to a paint (#4267)
    let mut applied = 0usize;

    while applied < MAX_PER_SLICE && start.elapsed() < SLICE_BUDGET {
        let Some((era, row, key)) = WARM_QUEUE.with_borrow_mut(VecDeque::pop_front) else { break };
        if !wm::LISTING.is_live(era) || key.px != thumb() { continue; }
        let bmp = WARM.with_borrow(|w| w.get(&key).map(|p| unsafe { desk_icons::pixels_to_hbitmap(p, key.px) as isize })).unwrap_or(0);
        if bmp != 0 && let Some(r) = unsafe { install_bmp(h, era, row, &key.path, key.time, key.size, key.px, bmp, &mut snap) } {
            dirty.push(r);
            applied += 1;
        } else if set_pending_state(era, row, &key.path, key.time, key.size, -2) {
            bounced.push(row); // only a reset that actually matched this row's identity counts (#4267)
        }
        delete_bmp(bmp);
    }

    while applied < MAX_PER_SLICE && start.elapsed() < SLICE_BUDGET {
        let Some(it) = pop_ready() else { break };
        if it.cgen != cur_cgen {
            delete_bmp(it.bmp());
            continue;
        }
        let pk = norm_path_key(&it.path);
        match it.kind {
            ReadyKind::Bitmap { px, bmp, .. } => {
                if let Some(r) = unsafe { install_bmp(h, it.era, it.row, &pk, it.time, it.size, px, bmp, &mut snap) } {
                    if let Some(pixels) = unsafe { dib_to_pixels(bmp, px) } {
                        WARM.with_borrow_mut(|w| w.insert(ThumbKey { path: pk, time: it.time, size: it.size, px }, pixels));
                    }
                    dirty.push(r);
                    applied += 1;
                } else if set_pending_state(it.era, it.row, &pk, it.time, it.size, -2) {
                    bounced.push(it.row); // only a reset that actually matched this row's identity counts (#4267)
                }
                delete_bmp(bmp);
            }
            ReadyKind::NoThumb { px } => {
                remember_no_thumb_checked(it.cgen, &it.path, it.time, it.size, px);
                let next = if px == thumb() { NO_THUMB } else { -2 };
                let reset = set_pending_state(it.era, it.row, &pk, it.time, it.size, next);
                if reset && next == -2 { bounced.push(it.row); } // stale identities never bounce (#4267)
                applied += 1;
            }
            ReadyKind::Retry | ReadyKind::Overflow => {
                let reset = set_pending_state(it.era, it.row, &pk, it.time, it.size, -2);
                if reset { bounced.push(it.row); }
                // Only backpressure gets an automatic repaint. Persistent Shell failures wait for a normal redraw.
                if reset && matches!(it.kind, ReadyKind::Overflow) && !list.is_null() && put(list, LVM_ISITEMVISIBLE, it.row, 0) != 0 {
                    dirty.push(it.row);
                }
                applied += 1;
            }
        }
    }

    // Rows the bounded queue refused stay retryable from here, not from a repaint (#4267): every completion
    // above (installed, NoThumb, Retry — repainted or not) means a worker released its ask, so a refused
    // visible row is admitted now if room freed while this slice ran. Rows this slice itself bounced back
    // to -2 are skipped until a later drain or paint, so Overflow backpressure cannot spin. A no-completion
    // release landing during this slice sets the wanted flag instead of posting (its post coalesces into
    // this drain's), so the flag is consumed here — retry again while one arrived during the last pass.
    // A release landing after the last pass is caught by `finish_slice` (it keeps the slice open while
    // the flag stands, scheduling the drain that consumes it); passes are bounded by releases in flight.
    loop {
        crate::handlers::retry_look(h, &bounced);
        if !take_drain_wanted() { break; }
    }

    let warm_more = WARM_QUEUE.with_borrow(|q| !q.is_empty());
    WARM_PENDING.store(warm_more, Ordering::Release);
    if finish_slice(warm_more) {
        if unsafe { SetTimer(h, DRAIN_TIMER, 15, None) } == 0 && (h.is_null() || unsafe { PostMessageW(h, WM_THUMB, 0, 0) } == 0) {
            clear_wake_posted();
        }
    } else if !h.is_null() { unsafe { KillTimer(h, DRAIN_TIMER); } }

    unsafe { redraw_rows(list, &dirty); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cache::merge_ranges;
    use inbox::{ReadyThumb, inbox_stats, push_test_ready};

    fn row(name: &str, time: u64, thumb: i32) -> Row { Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 1, time, icon: -1, thumb, hdr: false, grp: -1 } }

    #[test]
    fn unchanged_files_keep_their_pictures_and_the_other_places_are_free() {
        let shown = [row("a", 1, 10), row("b", 1, 11), row("gone", 1, 12), row("asked", 1, -1)];
        let mut fresh = [row("new", 1, -2), row("b", 2, -2), row("asked", 1, -2), row("a", 1, -2)];
        let mut free = carry(&shown, &mut fresh);
        free.sort();
        assert_eq!(fresh.each_ref().map(|r| r.thumb), [-2, -2, -2, 10]);
        assert_eq!(free, [11, 12]);
    }

    #[test]
    fn the_picture_furthest_from_the_screen_makes_way() {
        let rows = [row("a", 1, 5), row("b", 1, -2), row("c", 1, 6), row("d", 1, 7), row("e", 1, -1)];
        let away = |i: usize| i.abs_diff(3);
        assert_eq!(victim(&rows, 4, away), Some(0));
        assert_eq!(victim(&rows, 0, away), None);
    }

    #[test]
    fn dirty_rows_merge_into_contiguous_redraw_ranges() {
        assert_eq!(merge_ranges(&[]), []);
        assert_eq!(merge_ranges(&[5, 2, 3, 4, 2, 10, 9]), [(2, 5), (9, 10)]);
        assert_eq!(merge_ranges(&[7]), [(7, 7)]);
    }

    #[test]
    fn inbox_overflow_repaints_only_live_visible_requests_without_retrying_shell_errors() {
        use windows_sys::Win32::Graphics::Gdi::{GetUpdateRect, ValidateRect};
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _off = icons_only::force_for_test(false);
        clear_inbox();
        let era = wm::LISTING.bump();
        let cg = cache_gen();
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
            let inst = GetModuleHandleW(ptr::null());
            let host = CreateWindowExW(0, w("STATIC").as_ptr(), ptr::null(), WS_POPUP | WS_VISIBLE, -32000, -32000, 400, 250, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
            let list = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | LVS_ICON | LVS_OWNERDATA, 0, 0, 380, 240, host, ptr::null_mut(), inst, ptr::null());
            let dir = Path::new(r"C:\Overflow");
            let mut st = sample_state(dir.to_str().unwrap(), &["image.png"; 100]).into_inner();
            st.thumbs = true;
            st.list = list;
            st.main_list = list;
            st.rows[0] = row("first.png", 1, -1);
            st.rows[99] = row("last.png", 1, -1);
            let prev = ST.replace(st);
            put(list, LVM_SETITEMCOUNT, 100, 0);
            assert_ne!(put(list, LVM_ISITEMVISIBLE, 0, 0), 0);
            assert_eq!(put(list, LVM_ISITEMVISIBLE, 99, 0), 0);
            let invalid = || GetUpdateRect(list, ptr::null_mut(), 0) != 0;
            let saturate = || push_test_ready(ReadyThumb {
                era, cgen: cg, row: 101, path: dir.join("other.png"), time: 1, size: 1,
                kind: ReadyKind::Bitmap { px: 1, bmp: 0, bytes: inbox::MAX_INBOX_BYTES },
            });
            let send = |i, name: &str, time| enqueue(host as isize, era, cg, i, dir.join(name), time, 1, 1,
                desk_icons::pixels_to_hbitmap(&[0xFF11_2233], 1) as isize);
            ValidateRect(list, ptr::null());
            saturate();
            send(99, "last.png", 1);
            send(0, "first.png", 2);
            drain(host);
            assert!(!invalid(), "a hidden or changed row must not trigger redraw");
            ST.with_borrow(|st| assert_eq!((st.rows[0].thumb, st.rows[99].thumb), (-1, -2)));

            saturate();
            send(0, "first.png", 1);
            assert_eq!(inbox_stats(), (2, inbox::MAX_INBOX_BYTES));
            drain(host);
            assert_eq!(inbox_stats(), (0, 0));
            ST.with_borrow(|st| assert_eq!(st.rows[0].thumb, -2));
            assert!(invalid(), "the visible row must get a fresh LVN_GETDISPINFOW without scrolling");

            ValidateRect(list, ptr::null());
            ST.with_borrow_mut(|st| st.rows[0].thumb = -1);
            enqueue_retry(host as isize, era, cg, 0, dir.join("first.png"), 1, 1);
            drain(host);
            ST.with_borrow(|st| assert_eq!(st.rows[0].thumb, -2));
            assert!(!invalid(), "persistent transient errors must not form a repaint loop");
            ST.set(prev);
            DestroyWindow(host);
        }
    }

    #[test]
    fn enqueue_drops_stale_or_null_and_discard_stale_purges_old_eras() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _off = icons_only::force_for_test(false);
        clear_inbox();
        let era = wm::LISTING.bump();
        let cg = cache_gen();
        let make_dib = || unsafe { desk_icons::pixels_to_hbitmap(&[0xFFFF_FFFF], 1) as isize };
        enqueue(0, era, cg, 0, PathBuf::from("a.png"), 1, 1, 1, make_dib());
        assert_eq!(inbox_stats(), (0, 0));
        enqueue(1, era.wrapping_sub(1), cg, 0, PathBuf::from("b.png"), 1, 1, 1, make_dib());
        assert_eq!(inbox_stats(), (0, 0));

        push_test_ready(ReadyThumb { era, cgen: cg, row: 3, path: PathBuf::from("c.png"), time: 1, size: 1, kind: ReadyKind::Bitmap { px: 1, bmp: make_dib(), bytes: 4 } });
        let _next = wm::LISTING.bump();
        discard_stale();
        assert_eq!(inbox_stats(), (0, 0));
        clear_inbox();
    }

    #[test]
    fn check_caches_serves_warm_hits_caches_negatives_and_clears_on_refresh() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let old_px = THUMB_PX.swap(32, Relaxed);
        clear_caches();
        let era = wm::LISTING.bump();
        let cg = cache_gen();
        let photo = Path::new(r"C:\Shots\IMG_01.png");
        let note = Path::new(r"C:\Shots\notes.txt");

        assert_eq!(check_caches(ptr::null_mut(), era, 0, photo, 100, 2048), CacheOutcome::Miss);
        WARM.with_borrow_mut(|w| w.insert(
            ThumbKey { path: norm_path_key(photo), time: 100, size: 2048, px: 32 },
            vec![0xFF11_2233; 32 * 32].into_boxed_slice(),
        ));
        assert_eq!(check_caches(ptr::null_mut(), era, 0, photo, 100, 2048), CacheOutcome::WarmQueued);
        assert_eq!(check_caches(ptr::null_mut(), era, 0, photo, 101, 2048), CacheOutcome::Miss);

        remember_no_thumb_checked(cg, note, 50, 128, 32);
        assert_eq!(check_caches(ptr::null_mut(), era, 1, note, 50, 128), CacheOutcome::NegativeHit);
        assert_eq!(check_caches(ptr::null_mut(), era, 1, note, 51, 128), CacheOutcome::Miss);
        THUMB_PX.store(64, Relaxed);
        assert_eq!(check_caches(ptr::null_mut(), era, 1, note, 50, 128), CacheOutcome::Miss, "negative cache is size-aware");
        THUMB_PX.store(32, Relaxed);

        // Stale cache_gen after F5 clear_caches must not repopulate NEGATIVE.
        clear_caches();
        remember_no_thumb_checked(cg, note, 50, 128, 32);
        assert_eq!(check_caches(ptr::null_mut(), era, 0, photo, 100, 2048), CacheOutcome::Miss);
        assert_eq!(check_caches(ptr::null_mut(), era, 1, note, 50, 128), CacheOutcome::Miss);
        THUMB_PX.store(old_px, Relaxed);
    }

    #[test]
    fn out_of_order_completion_rejects_modified_file_and_retry_or_no_thumb_unstrands_rows() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _off = icons_only::force_for_test(false);
        let old_px = THUMB_PX.swap(4, Relaxed);
        clear_caches();
        clear_inbox();
        let era = wm::LISTING.bump();
        let cg = cache_gen();
        let dir = PathBuf::from(r"C:\OutOfOrder");
        let himl = unsafe { ImageList_Create(4, 4, ILC_COLOR32, 4, 4) as isize };
        let prev = ST.with_borrow_mut(|st| {
            let old = (st.dir.clone(), std::mem::take(&mut st.rows), st.himl, st.list, st.grouped_icons);
            st.dir = dir.clone();
            st.himl = himl;
            st.list = ptr::null_mut();
            st.grouped_icons = false;
            st.rows = vec![
                row("changed.png", 200, -1), // modified from time 100 -> 200 in-place
                row("retry.png", 10, -1),
                row("plain.txt", 10, -1),
            ];
            old
        });
        let make_dib = || unsafe { desk_icons::pixels_to_hbitmap(&[0xFFAA_BBCC; 16], 4) as isize };
        // Stale time=100 result must NOT install onto row 0 (now time=200) nor mutate himl.
        push_test_ready(ReadyThumb { era, cgen: cg, row: 0, path: dir.join("changed.png"), time: 100, size: 1, kind: ReadyKind::Bitmap { px: 4, bmp: make_dib(), bytes: 64 } });
        push_test_ready(ReadyThumb { era, cgen: cg, row: 1, path: dir.join("retry.png"), time: 10, size: 1, kind: ReadyKind::Retry });
        push_test_ready(ReadyThumb { era, cgen: cg, row: 2, path: dir.join("plain.txt"), time: 10, size: 1, kind: ReadyKind::NoThumb { px: 4 } });
        unsafe { drain(ptr::null_mut()); }

        ST.with_borrow(|st| {
            assert_eq!(st.rows[0].thumb, -1, "stale modified-file result rejected without corrupting live pending request");
            assert_eq!(st.rows[1].thumb, -2, "Retry restores -2 so row is never permanently stranded");
            assert_eq!(st.rows[2].thumb, NO_THUMB, "NoThumb marks row NO_THUMB to stop WM_LOOK spam");
        });
        assert_eq!(unsafe { ImageList_GetImageCount(himl as _) }, 0);
        assert_eq!(check_caches(ptr::null_mut(), era, 2, &dir.join("plain.txt"), 10, 1), CacheOutcome::NegativeHit);

        // Stale cache_gen after style refresh / F5 must NOT mutate live pending rows or repopulate caches.
        let stale_cg = cg.wrapping_sub(1);
        ST.with_borrow_mut(|st| st.rows[1].thumb = -1);
        push_test_ready(ReadyThumb { era, cgen: stale_cg, row: 1, path: dir.join("retry.png"), time: 10, size: 1, kind: ReadyKind::NoThumb { px: 4 } });
        unsafe { drain(ptr::null_mut()); }
        ST.with_borrow(|st| assert_eq!(st.rows[1].thumb, -1, "stale cgen NoThumb must not overwrite refreshed row"));

        ST.with_borrow_mut(|st| { st.dir = prev.0; st.rows = prev.1; st.himl = prev.2; st.list = prev.3; st.grouped_icons = prev.4; });
        unsafe { ImageList_Destroy(himl as _); }
        clear_caches();
        clear_inbox();
        THUMB_PX.store(old_px, Relaxed);
    }

    #[test]
    fn warm_hit_queued_before_wm_look_at_capacity_evicts_old_viewport_instead_of_discarding() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _off = icons_only::force_for_test(false);
        let old_px = THUMB_PX.swap(256, Relaxed);
        ui::set_dpi(384); // 1024px ungrouped -> small cap (~29 slots) for fast real-ComCtl32 fill
        let px = ui::sc(256);
        THUMB_PX.store(px, Relaxed);
        clear_caches();
        clear_inbox();
        let era = wm::LISTING.bump();
        let dir = PathBuf::from(r"C:\WarmViewport");
        let himl = unsafe { create_imagelist(px, px) };
        let (cap, _) = slot_budgets(himl, px, false);
        let n_rows = cap + 80;
        let distant = n_rows - 1;
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
            let inst = GetModuleHandleW(ptr::null());
            let host = CreateWindowExW(0, w("STATIC").as_ptr(), ptr::null(), WS_POPUP | WS_VISIBLE, -32000, -32000, 600, 400, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
            let lv = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | LVS_ICON | LVS_OWNERDATA | LVS_SHAREIMAGELISTS, 0, 0, 580, 380, host, ptr::null_mut(), inst, ptr::null());
            put(lv, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, himl);
            let bmp = windows_sys::Win32::Graphics::Gdi::CreateBitmap(px, px, 1, 32, ptr::null());
            for _ in 0..cap { assert!(ImageList_Add(himl as _, bmp as _, ptr::null_mut()) >= 0); }
            windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp as _);
            put(lv, LVM_SETITEMCOUNT, n_rows, 0);

            let prev = ST.with_borrow_mut(|st| {
                let old = (st.dir.clone(), std::mem::take(&mut st.rows), st.himl, st.list, st.main_list, st.grouped_icons, st.thumbs);
                st.dir = dir.clone();
                st.himl = himl;
                st.list = lv;
                st.main_list = lv;
                st.grouped_icons = false;
                st.thumbs = true;
                st.rows = (0..n_rows).map(|i| row(&format!("img_{i:04}.png"), 10, if i < cap { i as i32 } else { -2 })).collect();
                old
            });
            // Old viewport was at top (0..5); now scroll the real ListView to the distant bottom row.
            thumbq::THUMBS.look_at(0, 5, false);
            put(lv, LVM_ENSUREVISIBLE, distant, 0);
            assert_ne!(put(lv, LVM_ISITEMVISIBLE, distant, 0), 0, "distant row must be visible after scroll");

            // Warm cache holds the distant row; notify queues WM_THUMB (warm) BEFORE WM_LOOK runs.
            let target = dir.join(format!("img_{distant:04}.png"));
            WARM.with_borrow_mut(|w| w.insert(
                ThumbKey { path: norm_path_key(&target), time: 10, size: 1, px },
                vec![0xFF33_6699; (px as usize) * (px as usize)].into_boxed_slice(),
            ));
            ST.with_borrow_mut(|st| st.rows[distant].thumb = -1);
            assert_eq!(check_caches(host, era, distant, &target, 10, 1), CacheOutcome::WarmQueued);
            crate::handlers::look_soon(lv, distant);

            // WM_THUMB runs BEFORE WM_LOOK is delivered: drain() must flush the live viewport and install `distant`.
            drain(host);
            let got = ST.with_borrow(|st| st.rows[distant].thumb);
            assert!(got >= 0, "visible warm hit must evict an old offscreen slot rather than discarding to -2 (got {got})");
            assert_eq!(ImageList_GetImageCount(himl as _) as usize, cap, "image list must stay strictly within cap");
            assert!(imagelist::imagelist_backing_bytes(himl).unwrap() <= MOST, "backing DIB must remain <= MOST");

            ST.with_borrow_mut(|st| { st.dir = prev.0; st.rows = prev.1; st.himl = prev.2; st.list = prev.3; st.main_list = prev.4; st.grouped_icons = prev.5; st.thumbs = prev.6; });
            DestroyWindow(lv);
            DestroyWindow(host);
            destroy_imagelist(himl);
        }
        clear_caches();
        clear_inbox();
        ui::set_dpi(96);
        THUMB_PX.store(old_px, Relaxed);
    }

    #[test]
    fn refused_visible_rows_are_admitted_by_drain_after_unrelated_completions_with_no_repaint() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _off = icons_only::force_for_test(false);
        clear_caches();
        clear_inbox();
        let era = wm::LISTING.bump();
        let cg = cache_gen();
        let dir = PathBuf::from(r"C:\RefusedRetry");
        // a two-row screen, so the outstanding cap is the queue_cap(2) floor
        thumbq::THUMBS.look_at(0, 1, false);
        thumbq::THUMBS.prune_era(era);
        // fill every outstanding slot with asks for the first visible row (workers do not run in tests,
        // so the queue stays full until this test pops and releases one itself)
        let mut filled = 0;
        while thumbq::THUMBS.push_admitted(thumbq::Ask { era, cgen: cg, row: 0, path: dir.join("vis0.png"), make: false, time: 1, size: 1 }, || wm::LISTING.current()) { filled += 1; }
        assert!(filled > 0, "the queue filled to its cap");
        let row = |name: &str, thumb: i32| Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 1, time: 1, icon: -1, thumb, hdr: false, grp: -1 };
        let prev = ST.with_borrow_mut(|st| {
            let old = (st.dir.clone(), std::mem::take(&mut st.rows), st.thumbs, st.list);
            st.dir = dir.clone();
            st.thumbs = true;
            st.list = ptr::null_mut(); // no list, no repaint can rescue a refused row
            st.rows = vec![row("vis0.png", -2), row("vis1.png", -2), row("retry.txt", -1), row("nothumb.txt", -1)];
            old
        });
        let thumbs = || ST.with_borrow(|st| st.rows.iter().map(|r| r.thumb).collect::<Vec<_>>());
        let ready = |row: usize, name: &str, kind: ReadyKind| push_test_ready(ReadyThumb { era, cgen: cg, row, path: dir.join(name), time: 1, size: 1, kind });

        crate::handlers::retry_look(ptr::null_mut(), &[]);
        assert_eq!(thumbs()[0], -2, "still refused while the queue is full");

        // an unrelated Retry completion: drains (and retries visible rows) without any repaint
        ready(2, "retry.txt", ReadyKind::Retry);
        unsafe { drain(ptr::null_mut()); }
        assert_eq!(thumbs()[2], -2, "the Retry itself landed");
        assert_eq!(thumbs()[0], -2, "the full queue still refuses the visible row after that drain");

        // a worker finishes one ask (pop + release, as the worker loop does), freeing one slot
        let _done = thumbq::THUMBS.next(|| wm::LISTING.current());
        thumbq::THUMBS.release();

        // an unrelated NoThumb completion: its drain must admit vis0 with no repaint in between
        ready(3, "nothumb.txt", ReadyKind::NoThumb { px: crate::thumb() });
        unsafe { drain(ptr::null_mut()); }
        assert_eq!(thumbs()[3], NO_THUMB, "the NoThumb itself landed");
        assert_eq!(thumbs()[0], -1, "vis0 admitted by the drain's retry, no repaint happened");
        assert_eq!(thumbs()[1], -2, "vis1 waits for the next freed slot");

        // and the next freed slot admits vis1 the same way
        let _done = thumbq::THUMBS.next(|| wm::LISTING.current());
        thumbq::THUMBS.release();
        ready(2, "retry.txt", ReadyKind::Retry);
        unsafe { drain(ptr::null_mut()); }
        assert_eq!(thumbs()[1], -1, "vis1 admitted on the following drain");

        ST.with_borrow_mut(|st| { st.dir = prev.0; st.rows = prev.1; st.thumbs = prev.2; st.list = prev.3; });
        thumbq::THUMBS.prune_era(wm::LISTING.bump());
        clear_inbox();
    }

    #[test]
    fn forget_paths_drops_queued_asks_for_the_old_name() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_caches();
        clear_inbox();
        let era = wm::LISTING.bump();
        let cg = cache_gen();
        thumbq::THUMBS.look_at(0, 3, false); // page 4
        thumbq::THUMBS.prune_era(era);
        let old = PathBuf::from(r"C:\Renamed\old.png");
        let ask_old = thumbq::Ask { era, cgen: cg, row: 0, path: old.clone(), make: false, time: 1, size: 1 };
        assert!(thumbq::THUMBS.push_admitted(ask_old, || wm::LISTING.current()));
        forget_paths(&[old]); // the rename seam (single rename and batch rename both call this)
        let mut admitted = 0;
        while thumbq::THUMBS.push_admitted(thumbq::Ask { era, cgen: cg, row: 1, path: PathBuf::from(r"C:\Renamed\new.png"), make: false, time: 1, size: 1 }, || wm::LISTING.current()) { admitted += 1; }
        assert_eq!(admitted, thumbq::queue_cap(4), "the old name's ask no longer counts against the cap");
        thumbq::THUMBS.prune_era(wm::LISTING.bump());
    }

    #[test]
    fn stale_completion_does_not_bounce_a_refused_row_reusing_its_index() {
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _off = icons_only::force_for_test(false);
        clear_caches();
        clear_inbox();
        let era = wm::LISTING.bump();
        let cg = cache_gen();
        let dir = PathBuf::from(r"C:\StaleBounce");
        thumbq::THUMBS.look_at(0, 1, false); // page 2, cap = queue_cap(2)
        thumbq::THUMBS.prune_era(era);
        let mut filled = 0;
        while thumbq::THUMBS.push_admitted(thumbq::Ask { era, cgen: cg, row: 0, path: dir.join("vis0.png"), make: false, time: 1, size: 1 }, || wm::LISTING.current()) { filled += 1; }
        assert!(filled > 0, "the queue filled to its cap");
        let _done = thumbq::THUMBS.next(|| wm::LISTING.current());
        thumbq::THUMBS.release(); // one slot free: admission now depends only on the bounce skip
        let row = |name: &str, thumb: i32| Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 1, time: 1, icon: -1, thumb, hdr: false, grp: -1 };
        let prev = ST.with_borrow_mut(|st| {
            let old = (st.dir.clone(), std::mem::take(&mut st.rows), st.thumbs, st.list);
            st.dir = dir.clone();
            st.thumbs = true;
            st.list = ptr::null_mut();
            st.rows = vec![row("vis0.png", -2), row("other.png", -1)];
            old
        });
        // a Retry completion for row 0 under its OLD identity (time 99 ≠ the row now there, time 1):
        // the reset cannot match, so row 0 must not be marked bounced-and-skipped by this drain
        push_test_ready(ReadyThumb { era, cgen: cg, row: 0, path: dir.join("vis0.png"), time: 99, size: 1, kind: ReadyKind::Retry });
        unsafe { drain(ptr::null_mut()); }
        ST.with_borrow(|st| {
            assert_eq!(st.rows[0].thumb, -1, "the refused row on the reused index is admitted by this drain's retry");
            assert_eq!(st.rows[1].thumb, -1, "the untouched pending row is unchanged");
        });
        ST.with_borrow_mut(|st| { st.dir = prev.0; st.rows = prev.1; st.thumbs = prev.2; st.list = prev.3; });
        thumbq::THUMBS.prune_era(wm::LISTING.bump());
        clear_inbox();
    }

    #[test]
    fn release_without_enqueue_wakes_drain_which_admits_refused_rows() {
        // The worker paths that free a queue slot without enqueueing a completion (Pending in
        // sh::later, stale generation in sh::clip) call exactly: pop via next, release, wake_drain.
        // This drives that sequence through a real window's message queue: no completion is enqueued
        // and no repaint happens, yet the refused visible rows must be re-asked by the woken drain.
        unsafe extern "system" fn host_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if m == WM_THUMB { unsafe { drain(h); } return 0; }
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _off = icons_only::force_for_test(false);
        clear_caches();
        clear_inbox();
        let era = wm::LISTING.bump();
        let cg = cache_gen();
        let dir = PathBuf::from(r"C:\WakeRetry");
        thumbq::THUMBS.look_at(0, 1, false);
        thumbq::THUMBS.prune_era(era);
        let mut filled = 0;
        while thumbq::THUMBS.push_admitted(thumbq::Ask { era, cgen: cg, row: 0, path: dir.join("vis0.png"), make: false, time: 1, size: 1 }, || wm::LISTING.current()) { filled += 1; }
        assert!(filled > 0, "the queue filled to its cap");
        let row = |name: &str, thumb: i32| Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 1, time: 1, icon: -1, thumb, hdr: false, grp: -1 };
        let prev = ST.with_borrow_mut(|st| {
            let old = (st.dir.clone(), std::mem::take(&mut st.rows), st.thumbs, st.list);
            st.dir = dir.clone();
            st.thumbs = true;
            st.list = ptr::null_mut(); // no list: nothing can repaint a refused row
            st.rows = vec![row("vis0.png", -2), row("vis1.png", -2)];
            old
        });
        let host = unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
            let inst = GetModuleHandleW(ptr::null());
            let class = w("RxWakeProbe4267");
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(host_proc);
            wc.hInstance = inst;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            let host = CreateWindowExW(0, class.as_ptr(), ptr::null(), WS_POPUP | WS_VISIBLE, -32000, -32000, 100, 100, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
            assert!(!host.is_null(), "host window");
            host
        };
        let thumbs = || ST.with_borrow(|st| st.rows.iter().map(|r| r.thumb).collect::<Vec<_>>());
        let pump_until = |done: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !done() && std::time::Instant::now() < deadline {
                unsafe {
                    let mut msg: MSG = std::mem::zeroed();
                    if PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 { DispatchMessageW(&msg); }
                    else { std::thread::sleep(std::time::Duration::from_millis(2)); }
                }
            }
            done()
        };
        // Pending-style free (sh::later): pop, release, wake — enqueue nothing
        let _asked = thumbq::THUMBS.next(|| wm::LISTING.current());
        thumbq::THUMBS.release();
        wake_drain(host as isize);
        assert!(pump_until(&|| thumbs()[0] != -2), "vis0 re-asked via wake->drain->retry, with no enqueue and no repaint");
        assert_eq!(thumbs()[0], -1);
        // stale-generation-style free (sh::clip): same release+wake, next refused row admitted
        let _asked = thumbq::THUMBS.next(|| wm::LISTING.current());
        thumbq::THUMBS.release();
        wake_drain(host as isize);
        assert!(pump_until(&|| thumbs()[1] != -2), "vis1 re-asked via wake->drain->retry, with no enqueue and no repaint");
        assert_eq!(thumbs()[1], -1);
        ST.with_borrow_mut(|st| { st.dir = prev.0; st.rows = prev.1; st.thumbs = prev.2; st.list = prev.3; });
        thumbq::THUMBS.prune_era(wm::LISTING.bump());
        unsafe { DestroyWindow(host); }
        clear_inbox();
    }

    #[test]
    fn drain_wanted_survives_a_lost_post_and_is_consumed_by_the_drain() {
        // wake_drain with no post arriving (null window: the lost-PostMessageW case) — the wanted
        // flag alone must carry the retry: has_pending sees it (so the wake retry worker cannot
        // discard the job and strand wake_posted forever), and the next drain's tail loop retries
        // refused rows and consumes the flag (#4267). Driven here by direct drain calls in place of
        // the posts the null window never delivers.
        let _lock = wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _off = icons_only::force_for_test(false);
        clear_caches();
        clear_inbox();
        let era = wm::LISTING.bump();
        let cg = cache_gen();
        let dir = PathBuf::from(r"C:\WakeLost");
        thumbq::THUMBS.look_at(0, 1, false);
        thumbq::THUMBS.prune_era(era);
        while thumbq::THUMBS.push_admitted(thumbq::Ask { era, cgen: cg, row: 0, path: dir.join("vis0.png"), make: false, time: 1, size: 1 }, || wm::LISTING.current()) {}
        let row = |name: &str, thumb: i32| Row { avail: 0, display_date: None, name: name.into(), dir: false, size: 1, time: 1, icon: -1, thumb, hdr: false, grp: -1 };
        let prev = ST.with_borrow_mut(|st| {
            let old = (st.dir.clone(), std::mem::take(&mut st.rows), st.thumbs, st.list);
            st.dir = dir.clone();
            st.thumbs = true;
            st.list = ptr::null_mut(); // no list: nothing can repaint a refused row
            st.rows = vec![row("vis0.png", -2), row("vis1.png", -2)];
            old
        });
        assert!(!has_pending(), "nothing pending before the wake");
        for idx in 0..2 {
            // a no-completion release (Pending / stale generation), then the lost wake
            let _asked = thumbq::THUMBS.next(|| wm::LISTING.current());
            thumbq::THUMBS.release();
            wake_drain(0);
            assert!(has_pending(), "the wanted flag counts as pending: no wake retry may discard this wake");
            unsafe { drain(ptr::null_mut()); }
            assert_eq!(ST.with_borrow(|st| st.rows[idx].thumb), -1, "refused visible row {idx} admitted by the woken drain, no repaint");
            assert!(!has_pending(), "the drain consumed the wanted flag (cleared, not stuck) at row {idx}");
        }
        ST.with_borrow_mut(|st| { st.dir = prev.0; st.rows = prev.1; st.thumbs = prev.2; st.list = prev.3; });
        thumbq::THUMBS.prune_era(wm::LISTING.bump());
        clear_inbox();
    }
}
