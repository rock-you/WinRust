//! Byte-bounded worker completion inbox, pending delayed-thumbnail registry, and batched redraw helpers for `pictures`.

use crate::*;
use super::cache::{NegKey, NegativeCache, merge_ranges, norm_path_key};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

pub(super) const MAX_INBOX_BYTES: usize = 32 << 20;
const NEG_CACHE_CAP: usize = 8_192;

pub(super) enum ReadyKind {
    Bitmap { px: i32, bmp: isize, bytes: usize },
    NoThumb { px: i32 },
    Retry,
    Overflow,
}

pub(super) struct ReadyThumb {
    pub era: u32,
    pub cgen: u32,
    pub row: usize,
    pub path: PathBuf,
    pub time: u64,
    pub size: u64,
    pub kind: ReadyKind,
}

impl ReadyThumb {
    pub(super) fn bmp(&self) -> isize {
        match self.kind { ReadyKind::Bitmap { bmp, .. } => bmp, _ => 0 }
    }
    pub(super) fn bytes(&self) -> usize {
        match self.kind { ReadyKind::Bitmap { bytes, .. } => bytes, _ => 0 }
    }
}

struct ThumbInbox {
    items: VecDeque<ReadyThumb>,
    bytes: usize,
    wake_posted: bool,
}

pub(super) struct PendingLater {
    pub(super) era: u32,
    pub(super) paths: HashSet<String>,
}

static CACHE_GEN: AtomicU32 = AtomicU32::new(1);
static INBOX: Mutex<ThumbInbox> = Mutex::new(ThumbInbox { items: VecDeque::new(), bytes: 0, wake_posted: false });
static NEGATIVE: OnceLock<Mutex<NegativeCache>> = OnceLock::new();
static PENDING_LATER: OnceLock<Mutex<PendingLater>> = OnceLock::new();

/// A worker path freed queue room without enqueueing a completion and wants a drain to retry refused
/// rows at no repaint (#4267). Explicit beside (not instead of) the coalesced `wake_posted` post: a
/// lost `PostMessageW` must not suppress later wakes, and a wake landing mid-slice must not be
/// coalesced away by the running drain's own `finish_slice`.
static DRAIN_WANTED: AtomicBool = AtomicBool::new(false);

pub(super) fn set_drain_wanted() { DRAIN_WANTED.store(true, Ordering::Release); }

pub(super) fn drain_wanted() -> bool { DRAIN_WANTED.load(Ordering::Acquire) }

/// Clears the wanted flag, reporting whether a drain wake was outstanding.
pub(super) fn take_drain_wanted() -> bool { DRAIN_WANTED.swap(false, Ordering::AcqRel) }

pub(crate) fn cache_gen() -> u32 { CACHE_GEN.load(Ordering::Acquire) }
pub(super) fn bump_cache_gen() -> u32 { CACHE_GEN.fetch_add(1, Ordering::AcqRel).wrapping_add(1) }

pub(super) fn negative() -> &'static Mutex<NegativeCache> {
    NEGATIVE.get_or_init(|| Mutex::new(NegativeCache::new(NEG_CACHE_CAP)))
}

pub(super) fn pending_later() -> &'static Mutex<PendingLater> {
    PENDING_LATER.get_or_init(|| Mutex::new(PendingLater { era: 0, paths: HashSet::new() }))
}

pub(super) fn delete_bmp(bmp: isize) {
    if bmp != 0 { unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp as _); } }
}

pub(super) fn clear_wake_posted() {
    INBOX.lock().unwrap_or_else(|e| e.into_inner()).wake_posted = false;
}

pub(crate) fn has_pending_inbox() -> bool {
    !INBOX.lock().unwrap_or_else(|e| e.into_inner()).items.is_empty()
}

fn on_wake_give_up(dead: bool) {
    if dead { drain_clear_inbox(); } else { clear_wake_posted(); }
}

pub(super) fn wake_ui(h: HWND) {
    if h.is_null() { return; }
    let should_post = {
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        if !g.wake_posted { g.wake_posted = true; true } else { false }
    };
    if should_post { wm::wake_or_retry(h as isize, WM_THUMB, has_pending, on_wake_give_up); }
}

/// Any thumbnail work waiting for a drain: queued completions, warm-cache installs, or a wanted
/// no-completion wake (#4267) — the wake retry worker keeps reposting while this holds.
pub(crate) fn has_pending() -> bool { has_pending_inbox() || super::WARM_PENDING.load(Ordering::Acquire) || drain_wanted() }

/// Coalesced drain wakeup for worker paths that freed queue room without enqueueing a completion (a
/// Pending thumbnail, a stale-generation ask): the drain that follows retries refused visible rows at
/// no repaint (#4267). The wanted flag is set before posting, so a lost post cannot strand the retry
/// (the wake retry sees it as pending work and keeps reposting; a running drain consumes it in its
/// tail loop) and a wake landing mid-slice survives that slice's `finish_slice`. Postings still
/// coalesce through the inbox wake flag, so a burst of releases costs one drain, not a message storm.
pub(crate) fn wake_drain(main: isize) {
    set_drain_wanted();
    wake_ui(main as HWND);
}

pub(super) fn pop_ready() -> Option<ReadyThumb> {
    let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    let item = g.items.pop_front();
    if let Some(ref it) = item { g.bytes = g.bytes.saturating_sub(it.bytes()); }
    item
}

pub(super) fn finish_slice(warm_more: bool) -> bool {
    let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    if !g.items.is_empty() || warm_more { return true; }
    if drain_wanted() {
        // A no-completion release landed after the drain's tail loop took the flag: its post was
        // coalesced into this drain's `wake_posted`, so closing here would strand the wanted retry
        // with neither a queued message nor the timer. Stay open (the caller re-arms the 15 ms
        // timer) and leave the flag standing for the next drain's tail loop to consume; a release
        // landing after this check instead finds `wake_posted` cleared below and posts for itself.
        g.wake_posted = true;
        true
    } else { g.wake_posted = false; false }
}

/// Immediately deletes every bitmap in the inbox whose era is no longer live.
pub(super) fn purge_stale_inbox() {
    let mut dropped = Vec::new();
    {
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        let mut keep = VecDeque::new();
        let mut kept_bytes = 0usize;
        while let Some(item) = g.items.pop_front() {
            if wm::LISTING.is_live(item.era) {
                kept_bytes += item.bytes();
                keep.push_back(item);
            } else {
                dropped.push(item.bmp());
            }
        }
        g.items = keep;
        g.bytes = kept_bytes;
    }
    for bmp in dropped { delete_bmp(bmp); }
}

/// Deletes every queued bitmap and resets wakeup state (window closing).
pub(super) fn drain_clear_inbox() {
    DRAIN_WANTED.store(false, Ordering::Release); // the window is gone: no drain may be wanted for it
    let dropped: Vec<isize> = {
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        g.wake_posted = false;
        g.bytes = 0;
        g.items.drain(..).map(|it| it.bmp()).collect()
    };
    for bmp in dropped { delete_bmp(bmp); }
}

fn post_or_recover(main: isize) {
    wm::wake_or_retry(main, WM_THUMB, has_pending_inbox, on_wake_give_up);
}

/// Worker -> UI handoff: queues a finished padded thumbnail bitmap within `MAX_INBOX_BYTES`.
/// A FIFO overflow marker reaches the UI only after the bitmaps that blocked this one have drained.
/// A single bitmap too large to ever fit must not trigger another immediate attempt.
#[allow(clippy::too_many_arguments)]
pub(crate) fn enqueue(main: isize, era: u32, cgen: u32, row: usize, path: PathBuf, time: u64, size: u64, px: i32, bmp: isize) {
    if main == 0 || icons_only::on() || !wm::LISTING.is_live(era) {
        delete_bmp(bmp);
        return;
    }
    let add = (px.max(1) as usize).saturating_mul(px.max(1) as usize).saturating_mul(4);
    let mut overflow_bmp = 0isize;
    let should_post = {
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        if icons_only::on() || !wm::LISTING.is_live(era) {
            drop(g);
            delete_bmp(bmp);
            return;
        }
        if g.bytes.saturating_add(add) > MAX_INBOX_BYTES {
            overflow_bmp = bmp;
            let kind = if add <= MAX_INBOX_BYTES { ReadyKind::Overflow } else { ReadyKind::Retry };
            g.items.push_back(ReadyThumb { era, cgen, row, path, time, size, kind });
        } else {
            g.bytes += add;
            g.items.push_back(ReadyThumb { era, cgen, row, path, time, size, kind: ReadyKind::Bitmap { px, bmp, bytes: add } });
        }
        if !g.wake_posted { g.wake_posted = true; true } else { false }
    };
    delete_bmp(overflow_bmp);
    if should_post { post_or_recover(main); }
}

fn enqueue_control(main: isize, era: u32, cgen: u32, row: usize, path: PathBuf, time: u64, size: u64, kind: ReadyKind) {
    if main == 0 || !wm::LISTING.is_live(era) { return; }
    let should_post = {
        let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
        if !wm::LISTING.is_live(era) { return; }
        g.items.push_back(ReadyThumb { era, cgen, row, path, time, size, kind });
        if !g.wake_posted { g.wake_posted = true; true } else { false }
    };
    if should_post { post_or_recover(main); }
}

/// Queues a definitive no-thumbnail result at size `px` so the UI marks the matching row `NO_THUMB` and updates `NEGATIVE`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn enqueue_no_thumb(main: isize, era: u32, cgen: u32, row: usize, path: PathBuf, time: u64, size: u64, px: i32) {
    enqueue_control(main, era, cgen, row, path, time, size, ReadyKind::NoThumb { px });
}

/// Queues a transient-failure retry so the UI restores the matching row from `-1` back to `-2` without poisoning `NEGATIVE`.
pub(crate) fn enqueue_retry(main: isize, era: u32, cgen: u32, row: usize, path: PathBuf, time: u64, size: u64) {
    enqueue_control(main, era, cgen, row, path, time, size, ReadyKind::Retry);
}

/// Records that `path` returned `WTS_E_EXTRACTIONPENDING` in `era` (ignores stale eras so live listeners stay intact).
pub(crate) fn mark_pending_later(era: u32, path: &Path) {
    let mut p = pending_later().lock().unwrap_or_else(|e| e.into_inner());
    if !wm::LISTING.is_live(era) { return; }
    if p.era != era {
        p.era = era;
        p.paths.clear();
    }
    p.paths.insert(norm_path_key(path));
}

/// Removes `keys` from the negative cache under one lock acquisition (O(1) per path).
pub(super) fn forget_negative_keys(keys: &[String]) {
    if keys.is_empty() { return; }
    let mut neg = negative().lock().unwrap_or_else(|e| e.into_inner());
    for k in keys { neg.remove_path(k); }
}

/// Records `path` in the negative cache for pixel size `px` only when `cgen` still matches the active cache generation.
pub(super) fn remember_no_thumb_checked(cgen: u32, path: &Path, time: u64, size: u64, px: i32) {
    if cgen != cache_gen() { return; }
    negative().lock().unwrap_or_else(|e| e.into_inner()).insert(NegKey { path: norm_path_key(path), time, size, px });
}

/// Carries matching unchanged thumbnail slots from `shown` into `fresh`, returning freed slot indices.
pub(super) fn carry(shown: &[Row], fresh: &mut [Row]) -> Vec<i32> {
    let mut had: HashMap<&str, &Row> = shown.iter().filter(|r| r.thumb >= 0).map(|r| (r.name.as_str(), r)).collect();
    if had.is_empty() { return Vec::new(); }
    for r in fresh {
        let same = |o: &&Row| (o.time, o.dir) == (r.time, r.dir) && (r.dir || o.size == r.size);
        if let Some(o) = had.get(r.name.as_str()).filter(|o| same(o)) {
            r.thumb = o.thumb;
            had.remove(r.name.as_str());
        }
    }
    had.into_values().map(|o| o.thumb).collect()
}

/// Invalidates `rows` on `list` in merged contiguous `LVM_REDRAWITEMS` calls (or one full repaint when heavily scattered).
pub(crate) unsafe fn redraw_rows(list: HWND, rows: &[usize]) {
    if list.is_null() || rows.is_empty() { return; }
    let ranges = merge_ranges(rows);
    if ranges.len() > 16 {
        unsafe { InvalidateRect(list, ptr::null(), 0); }
    } else {
        for (a, b) in ranges { put(list, LVM_REDRAWITEMS, a, b as isize); }
    }
}

#[cfg(test)]
pub(super) fn inbox_stats() -> (usize, usize) {
    let g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    (g.items.len(), g.bytes)
}

#[cfg(test)]
pub(super) fn push_test_ready(item: ReadyThumb) {
    let mut g = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    g.bytes += item.bytes();
    g.items.push_back(item);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_slice_stays_open_for_a_wake_that_landed_after_the_tail_loop() {
        // The exact ordering (#4267): the drain's tail loop already took the wanted flag (false
        // now) and this drain's own post still stands in `wake_posted`. A worker release lands
        // HERE: it sets the flag, but its post is coalesced into the standing one. finish_slice
        // must keep the slice open (caller re-arms the timer) instead of clearing wake_posted
        // and stranding the flag with no queued message and no timer until the slow fallback.
        let _lock = crate::wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        drain_clear_inbox();
        take_drain_wanted();
        INBOX.lock().unwrap_or_else(|e| e.into_inner()).wake_posted = true; // this drain's post
        set_drain_wanted(); // the worker release: flag up, post coalesced into the standing one
        assert!(finish_slice(false), "the slice must stay open for the coalesced wake");
        assert!(drain_wanted(), "the flag survives for the next drain's tail loop to consume");
        assert!(INBOX.lock().unwrap_or_else(|e| e.into_inner()).wake_posted, "the wake re-arms for the timer drain");
        // The next drain's tail loop consumes the flag; its finish then closes cleanly — no
        // self-repost, no spin.
        assert!(take_drain_wanted());
        assert!(!finish_slice(false), "a release-free pass closes the slice");
        assert!(!INBOX.lock().unwrap_or_else(|e| e.into_inner()).wake_posted);
        drain_clear_inbox();
    }
}
