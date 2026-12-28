//! rust-explorer: asynchronous, cached placeholder icons for the thumbnail and grouped icon views.
//! Extracting high-DPI shell icons (`SHIL_JUMBO` + GDI+ bicubic scaling) can take 5-15 ms per unique icon
//! and contends with shell locks on background workers: never run it synchronously on the UI thread.

mod cache;
mod queue;

use crate::*;
use cache::{ImageListSlots, PixelCache, PublishQueue};
use queue::{Ask, FlightGuard, FlightKey, FlightTracker, Queue};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wm::{TakenWaiters, WaiterMap};

pub(crate) const DRAIN_TIMER: usize = 18;
const WORKERS: usize = 2;
const MAX_CACHE_BYTES: usize = 32 << 20;
const MAX_PER_SLICE: usize = 24;
const SLICE_BUDGET: Duration = Duration::from_millis(6);

struct Ready {
    era: u32,
    epoch: u32,
    sys: i32,
    px: i32,
    pixels: Box<[u32]>,
    _flight: FlightGuard,
}

struct Inbox {
    items: VecDeque<Ready>,
    wake_posted: bool,
}

/// Bumped on every `clear_cache()` so pre-invalidation worker results cannot repopulate `CACHE` or image lists.
static CACHE_GEN: AtomicU32 = AtomicU32::new(0);
static PUB_PENDING: AtomicBool = AtomicBool::new(false);
static IN_FLIGHT: FlightTracker = FlightTracker::new();
static WORK: Queue = Queue::new();
static INBOX: Mutex<Inbox> = Mutex::new(Inbox { items: VecDeque::new(), wake_posted: false });

fn cache_gen() -> u32 { CACHE_GEN.load(Ordering::Acquire) }

thread_local! {
    static SLOTS: RefCell<ImageListSlots> = RefCell::new(ImageListSlots::default());
    static SLOTS_GROUPED: RefCell<ImageListSlots> = RefCell::new(ImageListSlots::default());
    static CACHE: RefCell<PixelCache> = RefCell::new(PixelCache::new());
    static PUBLISH: RefCell<PublishQueue> = RefCell::new(PublishQueue::default());
    static SYS_WAITERS: RefCell<WaiterMap<i32>> = RefCell::new(WaiterMap::default());
}

fn with_slots<R>(grouped: bool, f: impl FnOnce(&ImageListSlots) -> R) -> R {
    if grouped { SLOTS_GROUPED.with_borrow(f) } else { SLOTS.with_borrow(f) }
}

fn with_slots_mut<R>(grouped: bool, f: impl FnOnce(&mut ImageListSlots) -> R) -> R {
    if grouped { SLOTS_GROUPED.with_borrow_mut(f) } else { SLOTS.with_borrow_mut(f) }
}

fn has_inbox_items() -> bool { !INBOX.lock().unwrap_or_else(|e| e.into_inner()).items.is_empty() }

pub(crate) fn has_pending() -> bool { has_inbox_items() || PUB_PENDING.load(Ordering::Acquire) }

fn on_wake_give_up(dead: bool) {
    let dropped: Vec<Ready> = {
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        g.wake_posted = false;
        if dead { g.items.drain(..).collect() } else { Vec::new() }
    };
    drop(dropped);
}

fn enqueue_ready(hwnd: isize, item: Ready) {
    if hwnd == 0 { return; }
    let should_post = {
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        if !wm::LISTING.is_live(item.era) || item.epoch != cache_gen() || item.px != thumb() {
            return;
        }
        g.items.push_back(item);
        if !g.wake_posted { g.wake_posted = true; true } else { false }
    };
    if should_post { wm::wake_or_retry(hwnd, WM_THUMB_ICON, has_inbox_items, on_wake_give_up); }
}

/// Worker completion handoff: enqueues pixels only when `(era, gen, px)` are still live; otherwise drops
/// `ask.flight` immediately so `IN_FLIGHT` is always released (including on failed extractions).
fn finish_extract(ask: Ask, pixels: Option<Box<[u32]>>) {
    let Some(pixels) = pixels else { return; };
    let (era, epoch, px, sys) = (ask.era(), ask.epoch(), ask.px(), ask.sys());
    if wm::LISTING.is_live(era) && epoch == cache_gen() && px == thumb() {
        enqueue_ready(ask.hwnd, Ready { era, epoch, sys, px, pixels, _flight: ask.flight });
    }
}

fn spawn_workers() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| (0..WORKERS).filter(|_| std::thread::Builder::new().spawn(|| unsafe {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        loop {
            let ask = WORK.next(|| wm::LISTING.current(), cache_gen, thumb);
            let pixels = desk_icons::icon_pixels(ask.sys(), ask.px());
            finish_extract(ask, pixels);
        }
    }).is_ok()).count() > 0)
}

fn queue_extract(h: HWND, sys: i32, px: i32) {
    if h.is_null() || sys < 0 || px <= 0 { return; }
    let key = FlightKey { era: wm::LISTING.current(), epoch: cache_gen(), px, sys };
    let Some(flight) = IN_FLIGHT.claim(key) else { return; };
    if spawn_workers() {
        WORK.push(Ask { hwnd: h as isize, flight });
    }
    // else: `flight` drops and releases `key` immediately
}

fn add_to_imagelist(himl: isize, grouped: bool, sys: i32, px: i32, pixels: &[u32]) -> Option<i32> {
    if himl == 0 || sys < 0 || px <= 0 { return None; }
    let slot = unsafe {
        let bmp = desk_icons::pixels_to_hbitmap(pixels, px);
        if bmp.is_null() { return None; }
        let img = if grouped {
            let padded = sh::pad_group(bmp as _);
            windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp as _);
            if padded.is_null() { return None; }
            padded
        } else {
            bmp as _
        };
        let count = ImageList_GetImageCount(himl as _);
        let (_, ph_cap) = listing::pictures::slot_budgets(himl, px, grouped);
        let (mut reuse, mut capped) = with_slots_mut(grouped, |s| s.take_reusable(sys, count, ph_cap));
        if reuse.is_none() && listing::pictures::at_capacity(himl, count as usize, px, grouped) {
            capped = true;
            reuse = listing::pictures::reclaim_slot_for_placeholder(grouped, count)
                .or_else(|| with_slots_mut(grouped, |s| s.evict_oldest(count)));
        }
        let idx = match reuse {
            Some(slot) if ImageList_Replace(himl as _, slot, img as _, ptr::null_mut()) != 0 => slot,
            Some(slot) => { with_slots_mut(grouped, |s| s.push_free(slot)); -1 }
            None if capped => -1,
            None => ImageList_Add(himl as _, img as _, ptr::null_mut()),
        };
        windows_sys::Win32::Graphics::Gdi::DeleteObject(img as _);
        idx
    };
    (slot >= 0).then(|| { with_slots_mut(grouped, |s| s.insert(sys, slot)); slot })
}

fn queue_publish(h: HWND, grouped: bool, sys: i32) {
    if h.is_null() || sys < 0 || !PUBLISH.with_borrow_mut(|p| p.push(grouped, sys)) { return; }
    PUB_PENDING.store(true, Ordering::Release);
    let should_post = {
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        if !g.wake_posted { g.wake_posted = true; true } else { false }
    };
    if should_post { wm::wake_or_retry(h as isize, WM_THUMB_ICON, has_pending, on_wake_give_up); }
}

fn cached_slot(h: HWND, himl: isize, grouped: bool, sys: i32, px: i32) -> Option<i32> {
    if sys < 0 || himl == 0 { return None; }
    if let Some(slot) = with_slots_mut(grouped, |s| s.get_lru(sys)) { return Some(slot); }
    if !CACHE.with_borrow(|c| c.contains(sys, px)) { return None; }
    // Real UI windows defer DIB/ImageList mutations to WM_THUMB_ICON; headless null-HWND tests install directly (#3040).
    if !h.is_null() { queue_publish(h, grouped, sys); return None; }
    CACHE.with_borrow(|c| c.get(sys, px).and_then(|p| add_to_imagelist(himl, grouped, sys, px, p)))
}

/// Non-blocking placeholder icon for system icon `sys` in `himl` (unpadded) or `ghiml` (`grouped == true`).
pub(crate) fn thumb_icon(h: HWND, himl: isize, grouped: bool, sys: i32, is_dir: bool, row: Option<usize>) -> Option<i32> {
    if sys < 0 || himl == 0 { return None; }
    let px = thumb();
    if let Some(slot) = cached_slot(h, himl, grouped, sys, px) { return Some(slot); }
    if let Some(r) = row { SYS_WAITERS.with_borrow_mut(|w| w.note(sys, r)); }
    if !CACHE.with_borrow(|c| c.contains(sys, px)) { queue_extract(h, sys, px); }
    if let Some(base) = rowicons::cached_base_icon(is_dir).filter(|&b| b >= 0 && b != sys) {
        if let Some(slot) = cached_slot(h, himl, grouped, base, px) { return Some(slot); }
        if let Some(r) = row { SYS_WAITERS.with_borrow_mut(|w| w.note(base, r)); }
        if !CACHE.with_borrow(|c| c.contains(base, px)) { queue_extract(h, base, px); }
    }
    None
}

fn purge_stale_inbox(era: u32, epoch: u32, px: i32) {
    let dropped: Vec<Ready> = {
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        let (mut keep, mut out) = (VecDeque::with_capacity(g.items.len()), Vec::new());
        while let Some(r) = g.items.pop_front() {
            if r.era == era && r.epoch == epoch && r.px == px { keep.push_back(r); } else { out.push(r); }
        }
        g.items = keep;
        out
    };
    drop(dropped);
}

pub(crate) fn on_renumber() {
    let (era, epoch, px) = (wm::LISTING.current(), cache_gen(), thumb());
    IN_FLIGHT.retain_live(era, epoch, px);
    SYS_WAITERS.with_borrow_mut(WaiterMap::clear);
    purge_stale_inbox(era, epoch, px);
}

pub(crate) fn forget_slots() {
    SLOTS.with_borrow_mut(ImageListSlots::clear_all);
    SLOTS_GROUPED.with_borrow_mut(ImageListSlots::clear_all);
    PUBLISH.with_borrow_mut(PublishQueue::clear);
    PUB_PENDING.store(false, Ordering::Release);
    SYS_WAITERS.with_borrow_mut(WaiterMap::clear);
    IN_FLIGHT.clear();
    let (era, epoch, px) = (wm::LISTING.current(), cache_gen(), thumb());
    CACHE.with_borrow_mut(|c| c.sync_px(px));
    purge_stale_inbox(era, epoch, px);
}

pub(crate) fn clear_cache() {
    CACHE_GEN.fetch_add(1, Ordering::AcqRel);
    SLOTS.with_borrow_mut(ImageListSlots::recycle_all);
    SLOTS_GROUPED.with_borrow_mut(ImageListSlots::recycle_all);
    PUBLISH.with_borrow_mut(PublishQueue::clear);
    PUB_PENDING.store(false, Ordering::Release);
    SYS_WAITERS.with_borrow_mut(WaiterMap::clear);
    IN_FLIGHT.clear();
    CACHE.with_borrow_mut(PixelCache::clear);
    let dropped: Vec<Ready> = { let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner()); g.wake_posted = false; g.items.drain(..).collect() };
    drop(dropped);
}

/// `WM_THUMB_ICON` / `DRAIN_TIMER`: installs finished placeholder icons within a 6 ms budget and repaints waiting rows.
pub(crate) unsafe fn drain(h: HWND) {
    let start = Instant::now();
    let (cur_gen, cur_px) = (cache_gen(), thumb());
    let (target_himl, grouped, active_thumbs) = ST.with_borrow(|st| (if st.grouped_icons { st.ghiml } else { st.himl }, st.grouped_icons, st.thumbs && !viewmode::compact_icon()));
    let mut ready_sys: HashSet<i32> = HashSet::new();
    let mut applied = 0usize;

    while applied < MAX_PER_SLICE && start.elapsed() < SLICE_BUDGET {
        let Some((want_grouped, sys)) = PUBLISH.with_borrow_mut(PublishQueue::pop) else { break };
        if want_grouped != grouped || target_himl == 0 || with_slots(grouped, |s| s.contains(sys)) { continue; }
        if CACHE.with_borrow(|c| c.get(sys, cur_px).and_then(|p| add_to_imagelist(target_himl, grouped, sys, cur_px, p))).is_some() {
            ready_sys.insert(sys);
            applied += 1;
        }
    }

    while applied < MAX_PER_SLICE && start.elapsed() < SLICE_BUDGET {
        let Some(Ready { era, epoch, sys, px, pixels, _flight }) = INBOX.lock().unwrap_or_else(|e| e.into_inner()).items.pop_front() else { break };
        if epoch != cur_gen || px != cur_px { continue; }
        CACHE.with_borrow_mut(|c| c.insert(sys, px, pixels, MAX_CACHE_BYTES));
        if wm::LISTING.is_live(era) && target_himl != 0 && !with_slots(grouped, |s| s.contains(sys))
            && CACHE.with_borrow(|c| c.get(sys, cur_px).and_then(|p| add_to_imagelist(target_himl, grouped, sys, cur_px, p))).is_some()
        {
            ready_sys.insert(sys);
            applied += 1;
        }
        drop(_flight);
    }

    let more_left = {
        let pub_more = PUBLISH.with_borrow(|p| !p.is_empty());
        PUB_PENDING.store(pub_more, Ordering::Release);
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        if g.items.is_empty() && !pub_more { g.wake_posted = false; false } else { true }
    };
    if more_left {
        if unsafe { SetTimer(h, DRAIN_TIMER, 15, None) } == 0 && (h.is_null() || unsafe { PostMessageW(h, WM_THUMB_ICON, 0, 0) } == 0) {
            INBOX.lock().unwrap_or_else(|e| e.into_inner()).wake_posted = false;
        }
    } else if !h.is_null() { unsafe { KillTimer(h, DRAIN_TIMER); } }

    if active_thumbs && !ready_sys.is_empty() {
        let no_thumbs = icons_only::on();
        match SYS_WAITERS.with_borrow_mut(|w| w.take_many(&ready_sys)) {
            TakenWaiters::All => {
                let list = ST.with_borrow(|st| st.list);
                if !list.is_null() { unsafe { InvalidateRect(list, ptr::null(), 0); } }
            }
            TakenWaiters::Rows(waiting) if !waiting.is_empty() => {
                let (list, dirty) = ST.with_borrow(|st| (
                    st.list,
                    waiting.into_iter().filter(|&i| st.rows.get(i).is_some_and(|r| !r.hdr && (no_thumbs || r.thumb < 0))).collect::<Vec<_>>(),
                ));
                unsafe { listing::pictures::redraw_rows(list, &dirty); }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock_state() -> std::sync::MutexGuard<'static, ()> {
        wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reset_all() {
        clear_cache();
        forget_slots();
    }

    #[test]
    fn desk_icons_icon_pixels_works_on_background_sta_thread() {
        sh::init();
        ui::gdiplus_start();
        let folder_sys = general_icon("x", true);
        assert!(folder_sys >= 0);
        let handle = std::thread::spawn(move || unsafe {
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            desk_icons::icon_pixels(folder_sys, 64)
        });
        let pixels = handle.join().unwrap().expect("STA worker should extract icon pixels");
        assert_eq!(pixels.len(), 64 * 64);
        assert!(pixels.iter().any(|&p| (p >> 24) > 0), "extracted folder icon should have opaque pixels");
    }

    #[test]
    fn pixel_cache_repopulates_himl_and_ghiml_across_folder_loads_without_reextracting() {
        let _lock = lock_state();
        reset_all();
        let old_px = THUMB_PX.swap(32, Relaxed);
        unsafe {
            let himl = ImageList_Create(32, 32, ILC_COLOR32, 4, 4) as isize;
            let ghiml = ImageList_Create(32, 32 + ui::sc(GROUP_HEAD_PAD), ILC_COLOR32, 4, 4) as isize;
            assert_ne!(himl, 0);
            assert_ne!(ghiml, 0);
            let buf = vec![0xFF11_2233u32; 32 * 32].into_boxed_slice();
            CACHE.with_borrow_mut(|c| c.insert(77, 32, buf, MAX_CACHE_BYTES));

            // Plain icon view installs into himl; grouped icon view reuses the same pixel cache for ghiml.
            assert_eq!(thumb_icon(ptr::null_mut(), himl, false, 77, false, None), Some(0));
            assert_eq!(thumb_icon(ptr::null_mut(), ghiml, true, 77, false, None), Some(0));

            // Simulates navigating to another folder: image lists emptied, slots cleared, pixel cache preserved.
            ImageList_Remove(himl as _, -1);
            ImageList_Remove(ghiml as _, -1);
            forget_slots();
            assert!(SLOTS.with_borrow(|s| s.map.is_empty() && s.free.is_empty()));
            assert!(SLOTS_GROUPED.with_borrow(|s| s.map.is_empty() && s.free.is_empty()));
            assert_eq!(thumb_icon(ptr::null_mut(), himl, false, 77, false, None), Some(0));
            assert_eq!(thumb_icon(ptr::null_mut(), ghiml, true, 77, false, None), Some(0));

            // Changing thumbnail size invalidates the old-size pixel cache.
            THUMB_PX.store(64, Relaxed);
            forget_slots();
            assert_eq!(thumb_icon(ptr::null_mut(), himl, false, 77, false, None), None);

            ImageList_Destroy(himl as _);
            ImageList_Destroy(ghiml as _);
        }
        reset_all();
        THUMB_PX.store(old_px, Relaxed);
    }

    #[test]
    fn repeated_clear_cache_and_reload_cycles_do_not_leak_imagelist_slots() {
        let _lock = lock_state();
        reset_all();
        let old_px = THUMB_PX.swap(32, Relaxed);
        unsafe {
            let himl = ImageList_Create(32, 32, ILC_COLOR32, 4, 4) as isize;
            let ghiml = ImageList_Create(32, 32 + ui::sc(GROUP_HEAD_PAD), ILC_COLOR32, 4, 4) as isize;
            assert_ne!(himl, 0);
            assert_ne!(ghiml, 0);

            // Simulate 10 consecutive F5 / theme-change refreshes on the same folder (himl/ghiml kept).
            for cycle in 0..10u32 {
                let _era = wm::LISTING.bump();
                on_renumber();
                for sys in [10, 20, 30, 40] {
                    let px = vec![0xFF00_0000 | (cycle << 8) | sys as u32; 32 * 32].into_boxed_slice();
                    CACHE.with_borrow_mut(|c| c.insert(sys, 32, px, MAX_CACHE_BYTES));
                    assert!(thumb_icon(ptr::null_mut(), himl, false, sys, false, None).is_some());
                    assert!(thumb_icon(ptr::null_mut(), ghiml, true, sys, false, None).is_some());
                }
                assert_eq!(ImageList_GetImageCount(himl as _), 4, "himl count must stay bounded at cycle {cycle}");
                assert_eq!(ImageList_GetImageCount(ghiml as _), 4, "ghiml count must stay bounded at cycle {cycle}");
                clear_cache();
            }

            ImageList_Destroy(himl as _);
            ImageList_Destroy(ghiml as _);
        }
        reset_all();
        THUMB_PX.store(old_px, Relaxed);
    }

    #[test]
    fn pre_clear_cache_worker_completion_is_discarded_and_cannot_repopulate_cache_or_slots() {
        let _lock = lock_state();
        reset_all();
        let old_px = THUMB_PX.swap(32, Relaxed);
        let era = wm::LISTING.bump();
        let old_gen = cache_gen();
        unsafe {
            let himl = ImageList_Create(32, 32, ILC_COLOR32, 4, 4) as isize;
            let prev = ST.with_borrow_mut(|st| (std::mem::replace(&mut st.himl, himl), std::mem::replace(&mut st.grouped_icons, false)));

            // Worker starts before clear_cache() with the same listing era (e.g. theme change in wndproc.rs).
            let key = FlightKey { era, epoch: old_gen, px: 32, sys: 55 };
            let ask_worker = Ask { hwnd: 1, flight: IN_FLIGHT.claim(key).unwrap() };
            let key_inbox = FlightKey { era, epoch: old_gen, px: 32, sys: 56 };
            let guard_inbox = IN_FLIGHT.claim(key_inbox).unwrap();

            // clear_cache() bumps CACHE_GEN without bumping wm::LISTING.
            clear_cache();
            assert_ne!(cache_gen(), old_gen);
            assert!(wm::LISTING.is_live(era), "listing era stays unchanged on theme/style change");

            // 1. Worker finishing after clear_cache() must drop its result without enqueueing.
            finish_extract(ask_worker, Some(vec![0xFFAA_BBCC; 32 * 32].into_boxed_slice()));
            assert!(INBOX.lock().unwrap().items.is_empty());

            // 2. Even a Ready item already in INBOX from old_gen must be discarded by drain().
            {
                let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
                g.items.push_back(Ready {
                    era,
                    epoch: old_gen,
                    sys: 56,
                    px: 32,
                    pixels: vec![0xFF11_2233; 32 * 32].into_boxed_slice(),
                    _flight: guard_inbox,
                });
                g.wake_posted = true;
            }
            drain(ptr::null_mut());
            assert!(CACHE.with_borrow(|c| c.get(55, 32).is_none()), "worker result from old gen must not warm CACHE");
            assert!(CACHE.with_borrow(|c| c.get(56, 32).is_none()), "drained result from old gen must not warm CACHE");
            assert!(SLOTS.with_borrow(|s| s.get(55).is_none() && s.get(56).is_none()), "old gen must not install into SLOTS");
            assert_eq!(ImageList_GetImageCount(himl as _), 0, "himl must remain untouched by stale gen");

            ST.with_borrow_mut(|st| { st.himl = prev.0; st.grouped_icons = prev.1; });
            ImageList_Destroy(himl as _);
        }
        reset_all();
        THUMB_PX.store(old_px, Relaxed);
    }

    #[test]
    fn failed_extraction_and_renumber_release_inflight_without_wedging() {
        let _lock = lock_state();
        reset_all();
        let old_px = THUMB_PX.swap(32, Relaxed);
        let era1 = wm::LISTING.bump();
        let epoch = cache_gen();

        // Failed icon_pixels (None) must release IN_FLIGHT immediately so the icon can be retried.
        let key1 = FlightKey { era: era1, epoch, px: 32, sys: 88 };
        let ask1 = Ask { hwnd: 1, flight: IN_FLIGHT.claim(key1).unwrap() };
        assert!(IN_FLIGHT.is_active(key1));
        finish_extract(ask1, None);
        assert!(!IN_FLIGHT.is_active(key1), "failed extraction must clear IN_FLIGHT");

        // Re-claim succeeds, then listing renumbers (pictures::renumber -> on_renumber): new era is unblocked.
        let ask_old_era = Ask { hwnd: 1, flight: IN_FLIGHT.claim(key1).unwrap() };
        let era2 = wm::LISTING.bump();
        on_renumber();
        let key2 = FlightKey { era: era2, epoch, px: 32, sys: 88 };
        let guard_new_era = IN_FLIGHT.claim(key2).expect("new era must not be blocked by old era");
        // Old-era worker finishing later must drop result and leave new era's in-flight token intact.
        finish_extract(ask_old_era, Some(vec![0xFFFF_FFFF; 32 * 32].into_boxed_slice()));
        assert!(IN_FLIGHT.is_active(key2));
        drop(guard_new_era);
        assert_eq!(IN_FLIGHT.len(), 0);

        reset_all();
        THUMB_PX.store(old_px, Relaxed);
    }

    #[test]
    fn drain_installs_live_ready_icons_and_ignores_stale_size_or_era() {
        let _lock = lock_state();
        reset_all();
        let old_px = THUMB_PX.swap(32, Relaxed);
        let era = wm::LISTING.bump();
        let epoch = cache_gen();
        unsafe {
            let himl = ImageList_Create(32, 32, ILC_COLOR32, 4, 4) as isize;
            let prev = ST.with_borrow_mut(|st| (std::mem::replace(&mut st.himl, himl), std::mem::replace(&mut st.grouped_icons, false)));
            let claim = |e, px, sys| IN_FLIGHT.claim(FlightKey { era: e, epoch, px, sys }).unwrap();
            let g_stale_era = claim(era.wrapping_sub(1), 32, 10);
            let g_wrong_px = claim(era, 64, 11);
            let g_live = claim(era, 32, 12);
            {
                let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
                g.items.push_back(Ready { era: era.wrapping_sub(1), epoch, sys: 10, px: 32, pixels: vec![0xFF00_FF00; 32 * 32].into_boxed_slice(), _flight: g_stale_era });
                g.items.push_back(Ready { era, epoch, sys: 11, px: 64, pixels: vec![0xFF00_00FF; 64 * 64].into_boxed_slice(), _flight: g_wrong_px });
                g.items.push_back(Ready { era, epoch, sys: 12, px: 32, pixels: vec![0xFFFF_0000; 32 * 32].into_boxed_slice(), _flight: g_live });
                g.wake_posted = true;
            }
            drain(ptr::null_mut());
            assert_eq!(SLOTS.with_borrow(|s| s.get(10)), None, "stale era not added to himl");
            assert!(CACHE.with_borrow(|c| c.get(10, 32).is_some()), "same-gen same-size pixels still warm cache");
            assert_eq!(SLOTS.with_borrow(|s| s.get(11)), None, "wrong size dropped");
            assert_eq!(SLOTS.with_borrow(|s| s.get(12)), Some(0), "live icon installed");
            assert!(!INBOX.lock().unwrap().wake_posted);
            assert_eq!(IN_FLIGHT.len(), 0);

            ST.with_borrow_mut(|st| { st.himl = prev.0; st.grouped_icons = prev.1; });
            ImageList_Destroy(himl as _);
        }
        reset_all();
        THUMB_PX.store(old_px, Relaxed);
    }

    #[test]
    fn drain_installs_padded_icons_into_ghiml_in_grouped_icon_view() {
        let _lock = lock_state();
        reset_all();
        let old_px = THUMB_PX.swap(32, Relaxed);
        let era = wm::LISTING.bump();
        let epoch = cache_gen();
        unsafe {
            let ghiml = ImageList_Create(32, 32 + ui::sc(GROUP_HEAD_PAD), ILC_COLOR32, 4, 4) as isize;
            let prev = ST.with_borrow_mut(|st| (std::mem::replace(&mut st.ghiml, ghiml), std::mem::replace(&mut st.grouped_icons, true)));
            let g_live = IN_FLIGHT.claim(FlightKey { era, epoch, px: 32, sys: 19 }).unwrap();
            {
                let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
                g.items.push_back(Ready { era, epoch, sys: 19, px: 32, pixels: vec![0xFF22_4466; 32 * 32].into_boxed_slice(), _flight: g_live });
                g.wake_posted = true;
            }
            drain(ptr::null_mut());
            assert_eq!(SLOTS_GROUPED.with_borrow(|s| s.get(19)), Some(0));
            assert_eq!(ImageList_GetImageCount(ghiml as _), 1);

            ST.with_borrow_mut(|st| { st.ghiml = prev.0; st.grouped_icons = prev.1; });
            ImageList_Destroy(ghiml as _);
        }
        reset_all();
        THUMB_PX.store(old_px, Relaxed);
    }

    #[test]
    fn warm_pixel_cache_with_real_hwnd_defers_imagelist_add_to_drain() {
        let _lock = lock_state();
        reset_all();
        let old_px = THUMB_PX.swap(32, Relaxed);
        let _era = wm::LISTING.bump();
        unsafe {
            let inst = GetModuleHandleW(ptr::null());
            let hwnd = CreateWindowExW(0, w("STATIC").as_ptr(), ptr::null(), WS_POPUP, 0, 0, 10, 10, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
            assert!(!hwnd.is_null());
            let himl = ImageList_Create(32, 32, ILC_COLOR32, 4, 4) as isize;
            let prev = ST.with_borrow_mut(|st| (std::mem::replace(&mut st.himl, himl), std::mem::replace(&mut st.grouped_icons, false), std::mem::replace(&mut st.thumbs, true)));
            let buf = vec![0xFF44_88CCu32; 32 * 32].into_boxed_slice();
            CACHE.with_borrow_mut(|c| c.insert(91, 32, buf, MAX_CACHE_BYTES));

            // With a real HWND, LVN_GETDISPINFOW must never allocate a DIB or call ImageList_Add synchronously.
            assert_eq!(thumb_icon(hwnd, himl, false, 91, false, Some(3)), None);
            assert_eq!(ImageList_GetImageCount(himl as _), 0, "no synchronous ImageList_Add in LVN_GETDISPINFOW");

            // Paced WM_THUMB_ICON drain installs the cached slot cleanly.
            drain(hwnd);
            assert_eq!(ImageList_GetImageCount(himl as _), 1);
            assert_eq!(thumb_icon(hwnd, himl, false, 91, false, Some(3)), Some(0));

            ST.with_borrow_mut(|st| { st.himl = prev.0; st.grouped_icons = prev.1; st.thumbs = prev.2; });
            ImageList_Destroy(himl as _);
            DestroyWindow(hwnd);
        }
        reset_all();
        THUMB_PX.store(old_px, Relaxed);
    }
}
