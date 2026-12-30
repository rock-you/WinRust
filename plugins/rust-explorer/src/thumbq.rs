//! rust-explorer: which picture of a folder is made next. The rows on screen come first (top to bottom, those Windows has in its
//! thumbnail cache before those that have to be made), then their neighbours: a list scrolled past hundreds of pictures used to
//! make all of them before the ones the user was looking at. What is further away waits until the list comes near it again:
//! a picture of a video costs a tenth of a second of processor time, and most of what is scrolled past is never looked at.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

/// One picture: its listing (`era`), cache generation (`cgen`), row, path, stamp `(time, size)`, and cache phase.
pub(crate) struct Ask {
    pub era: u32,
    pub cgen: u32,
    pub row: usize,
    pub path: PathBuf,
    pub make: bool,
    pub time: u64,
    pub size: u64,
}

/// `view`: the first and the last row on screen. `near`: only pictures no more than a screenful away from them are made.
/// `inflight`: asks a worker has taken and not finished yet; queued + inflight is what `queue_cap` bounds (#4267).
struct Waiting {
    asks: Vec<Ask>,
    view: (usize, usize),
    near: bool,
    last_era: u32,
    inflight: usize,
    /// Bumped whenever the measured screen or the listing changes (a look with a different view, a
    /// near→far flip, a new listing era): cached split-viewport enumerations key on it (#4267).
    view_gen: u64,
}

pub(crate) struct Queue { waiting: Mutex<Waiting>, more: Condvar }

pub(crate) static THUMBS: Queue = Queue::new();

/// How many rows it is from the screen `view` to `row` (pure, lock-free).
#[inline]
pub(crate) fn away_from(row: usize, (first, last): (usize, usize)) -> usize {
    first.saturating_sub(row).max(row.saturating_sub(last))
}

/// Rows on one screen; `neighbours` reach as far.
fn page((first, last): (usize, usize)) -> usize { last.saturating_sub(first) + 1 }

/// How many thumbnail asks may be outstanding ahead of demand (queued plus in flight): the page on screen
/// and one screenful of prefetch past it, and anything beyond waits until a repaint or a drain asks again
/// (#4267). Without a bound, a folder of 495 PNGs at 256 px queued every visible row's full Shell decode
/// plus both neighbours at once and the workers saturated every core until the window was ghosted as Not
/// Responding (the switch and first paint themselves measure ~30 ms). The floor keeps the visible page of
/// large icons admitted even though a screenful there is only a dozen rows.
pub(crate) fn queue_cap(page: usize) -> usize { page.saturating_mul(2).max(32) }

/// The cache-key normalization `listing::pictures` uses for its warm/negative caches, repeated here so the
/// queue can drop a renamed file's asks (by the keys `forget_paths` builds there) without depending on them.
fn path_key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// Drops queued asks of a listing that is no longer live (shared by every enqueue path).
fn retain_era(w: &mut Waiting, cur: u32) {
    if w.last_era != cur {
        w.asks.retain(|a| a.era == cur);
        w.last_era = cur;
        w.view_gen += 1; // a new listing generation invalidates cached split enumerations (#4267)
    }
}

/// Whether `row` may join the queue under the known screen: within a screenful of it, or anywhere while
/// the screen is unknown (`near == false`).
fn eligible(w: &Waiting, row: usize) -> bool {
    !w.near || away_from(row, w.view) <= page(w.view)
}

/// Whether one more outstanding ask fits under the cap (queued + in flight), checked under the lock.
fn has_room(w: &Waiting) -> bool {
    w.asks.len() + w.inflight < queue_cap(page(w.view))
}

impl Queue {
    const fn new() -> Self {
        Self { waiting: Mutex::new(Waiting { asks: Vec::new(), view: (0, 0), near: false, last_era: 0, inflight: 0, view_gen: 0 }), more: Condvar::new() }
    }

    /// Enqueues `ask` only if `ask.era` still matches the authoritative live listing `now()`.
    /// Stale workers can never prune or overwrite a newer folder's queued requests (#3040).
    /// Uncounted: production paths go through `push_admitted`/`transfer` so queued + in flight stays
    /// under `queue_cap`; this raw enqueue remains for the queue's own tests.
    #[cfg(test)]
    fn push(&self, ask: Ask, now: impl Fn() -> u32) {
        let mut w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        let cur = now();
        retain_era(&mut w, cur);
        if ask.era != cur { return; }
        w.asks.push(ask);
        self.more.notify_one();
    }

    /// Enqueues `ask` only if it fits the outstanding bound (`queue_cap` over queued + in flight) under
    /// the current screen (#4267). Returns whether it was queued; a refused ask's row stays unasked and
    /// is retried by the next paint, look, or drain (see `handlers::retry_look`).
    pub fn push_admitted(&self, ask: Ask, now: impl Fn() -> u32) -> bool {
        let mut w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        let cur = now();
        retain_era(&mut w, cur);
        if ask.era != cur || !eligible(&w, ask.row) || !has_room(&w) { return false; }
        w.asks.push(ask);
        self.more.notify_one();
        true
    }

    /// Hands a worker's just-finished ask slot to its follow-up (the cache-probe miss re-asked as a real
    /// decode): the in-flight count drops and the new ask joins the queue in the same lock hold, so
    /// queued + in flight never exceeds the cap and the transfer itself cannot be refused for room the
    /// finishing ask still held (#4267). Returns false when the follow-up is stale or its row has left
    /// the screen's reach; the caller then answers the UI with a retry instead.
    pub fn transfer(&self, ask: Ask, now: impl Fn() -> u32) -> bool {
        let mut w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        let cur = now();
        retain_era(&mut w, cur);
        w.inflight = w.inflight.saturating_sub(1);
        if ask.era != cur || !eligible(&w, ask.row) || !has_room(&w) { return false; }
        w.asks.push(ask);
        self.more.notify_one();
        true
    }

    /// One in-flight ask finished without a follow-up: its slot is free for the next admission.
    pub fn release(&self) {
        let mut w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        w.inflight = w.inflight.saturating_sub(1);
    }

    /// True when one more ask for `row` may join the queue now (#4267): the row is within a screenful of
    /// the known screen and queued + in flight is under `queue_cap`. The paint path decides through
    /// `push_admitted` itself; this remains for the queue's tests.
    #[cfg(test)]
    pub fn admit(&self, row: usize) -> bool {
        let w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        eligible(&w, row) && has_room(&w)
    }

    /// Drops queued asks for `keys` (normalized paths, see `forget_paths`): a renamed file's pending
    /// picture was asked for under its old name and must not count against the cap or decode (#4267).
    /// In-flight asks for those paths finish on their own and are rejected by row identity at drain.
    pub fn prune_paths(&self, keys: &[String]) {
        if keys.is_empty() { return; }
        let mut w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        w.asks.retain(|a| !keys.iter().any(|k| k == &path_key(&a.path)));
    }

    /// Drops queued requests from prior eras when the listing generation advances.
    pub fn prune_era(&self, cur: u32) {
        let mut w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        retain_era(&mut w, cur);
    }

    /// The rows on screen now. `all`: there are others on screen besides them, so pictures far from these must not wait.
    /// When the screen is known, queued asks more than a screenful away are dropped and returned, so the
    /// caller can un-ask their rows instead of leaving them pending with nothing queued (#4267); a later
    /// paint near them asks again. In-flight asks are untouched: they finish (or requeue through
    /// `transfer`, which re-checks eligibility) on their own.
    pub fn look_at(&self, first: usize, last: usize, all: bool) -> Vec<Ask> {
        let mut w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        if (w.view, w.near) != ((first, last), !all) { w.view_gen += 1; } // same screen again: no invalidation
        (w.view, w.near) = ((first, last), !all);
        let mut pruned = Vec::new();
        if w.near {
            let view = w.view;
            let limit = page(view);
            let asks = std::mem::take(&mut w.asks);
            for a in asks {
                if away_from(a.row, view) <= limit { w.asks.push(a); } else { pruned.push(a); }
            }
        }
        self.more.notify_all(); // rows that were too far away may be near now
        pruned
    }

    /// Snapshots the current viewport `((first, last), near)` once so eviction loops avoid locking per candidate (#3040).
    pub fn view_snapshot(&self) -> ((usize, usize), bool) {
        let w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        (w.view, w.near)
    }

    /// How far row `row` is from those on screen.
    #[cfg(test)]
    pub fn away(&self, row: usize) -> usize { away_from(row, self.view_snapshot().0) }

    /// It is not known which rows are on screen now: every picture asked for is made.
    pub fn look_anywhere(&self) {
        let mut w = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        if w.near { w.near = false; w.view_gen += 1; } // already anywhere: nothing changes, cached rows stand
        self.more.notify_all();
    }

    /// The measured-screen generation: bumped only when the view, the near/far state, or the listing
    /// era actually changes (#4267), so a cached split enumeration stays valid across drain slices
    /// and repeated paints of the same screen but never across a scroll, resize, or relist.
    pub fn view_gen(&self) -> u64 {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner()).view_gen
    }

    /// The next picture of the listing `now()` that need not wait for the screen to come near; waits for one.
    /// Prunes stale eras only when the era advances.
    pub fn next(&self, now: impl Fn() -> u32) -> Ask {
        let mut waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let era = now();
            if waiting.last_era != era {
                waiting.asks.retain(|a| a.era == era);
                waiting.last_era = era;
                waiting.view_gen += 1; // a new listing generation invalidates cached split enumerations (#4267)
            }
            let Waiting { asks, view, near, inflight, .. } = &mut *waiting;
            let limit = page(*view);
            let mut best: Option<(usize, (usize, bool, usize))> = None;
            for (i, a) in asks.iter().enumerate() {
                if a.era != era { continue; }
                let dist = away_from(a.row, *view);
                if *near && dist > limit { continue; }
                let key = (dist, a.make, a.row);
                if best.is_none_or(|(_, bk)| key < bk) {
                    best = Some((i, key));
                    if dist == 0 && !a.make && a.row == view.0 { break; }
                }
            }
            if let Some((i, _)) = best {
                *inflight += 1; // counted until the worker releases it or transfers it to a follow-up (#4267)
                return asks.swap_remove(i);
            }
            waiting = self.more.wait(waiting).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// The rows on screen to ask or retry (#4267): the contiguous block the last look measured when the screen
/// is known (`near` — the fast path, which never consults the list), or every row `on_screen` calls visible
/// when it is not — a viewport split across collapsed groups (`apart`) or reset by `look_anywhere` has
/// visible rows no single range covers, and asking only `first..=last` would strand them.
pub(crate) fn screen_rows(n: usize, view: ((usize, usize), bool), on_screen: impl Fn(usize) -> bool) -> Vec<usize> {
    if n == 0 { return Vec::new(); }
    let ((first, last), near) = view;
    if near {
        let last = last.min(n - 1);
        if first > last { return Vec::new(); }
        (first..=last).collect()
    } else {
        (0..n).filter(|&i| on_screen(i)).collect()
    }
}

/// A split viewport's visible rows, enumerated once per measured-screen generation (#4267). Enumerating
/// asks the list about every row (`LVM_ISITEMVISIBLE` per row), which on a 10k–100k folder is a
/// synchronous scan the UI thread cannot afford on every drain slice; the enumeration is cached under
/// `Queue::view_gen` plus `n` plus a group-fold fingerprint and reused until a scroll, resize, relist,
/// or fold/unfold changes the key — a fold changes the visible set while seed, view, and `n` stay
/// identical, so the generation alone cannot validate it. The look that follows any viewport change
/// re-measures and reseeds it (see `handlers::look_at_row`).
pub(crate) struct ScreenRows {
    generation: u64,
    fold: u64,
    n: usize,
    rows: Vec<usize>,
}

impl ScreenRows {
    pub(crate) const fn new() -> Self { Self { generation: u64::MAX, fold: 0, n: 0, rows: Vec::new() } } // MAX matches no live generation

    /// The cached rows, still valid at `generation` / `fold` for a listing of `n` rows.
    pub(crate) fn cached(&self, generation: u64, n: usize, fold: u64) -> Option<&[usize]> {
        (self.generation == generation && self.n == n && self.fold == fold).then_some(&self.rows)
    }

    /// Stores an enumeration a caller already paid for (a look that measured the split screen).
    pub(crate) fn fill(&mut self, generation: u64, n: usize, fold: u64, rows: Vec<usize>) {
        self.generation = generation;
        self.fold = fold;
        self.n = n;
        self.rows = rows;
    }

    /// The visible rows at `generation` / `fold`: the cached enumeration, or a fresh scan only when stale.
    pub(crate) fn get(&mut self, generation: u64, n: usize, fold: u64, on_screen: impl Fn(usize) -> bool) -> &[usize] {
        if self.generation != generation || self.n != n || self.fold != fold {
            self.rows = (0..n).filter(|&i| on_screen(i)).collect();
            self.generation = generation;
            self.fold = fold;
            self.n = n;
        }
        &self.rows
    }
}

/// The rows to have ready beside those on screen: a screenful after them, then one before them.
pub(crate) fn neighbours(first: usize, last: usize, rows: usize) -> impl Iterator<Item = usize> {
    let page = page((first, last));
    (last + 1..(last + 1 + page).min(rows)).chain(first.saturating_sub(page)..first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(q: &Queue, n: usize) -> Vec<(usize, bool)> { (0..n).map(|_| { let a = q.next(|| 1); (a.row, a.make) }).collect() }
    fn ask(row: usize, make: bool) -> Ask { Ask { era: 1, cgen: 1, row, path: PathBuf::new(), make, time: 0, size: 0 } }

    #[test]
    fn rows_on_screen_come_before_the_ones_scrolled_past() {
        let q = Queue::new();
        (0..8).for_each(|row| q.push(ask(row, false), || 1));
        q.look_at(4, 6, false);
        assert_eq!(order(&q, 7).into_iter().map(|a| a.0).collect::<Vec<_>>(), [4, 5, 6, 3, 7, 2, 1]);
    }

    #[test]
    fn rows_far_from_the_screen_are_dropped_at_the_look_and_reasked_when_near() {
        let q = Queue::new();
        (0..100).for_each(|row| q.push(ask(row, true), || 1));
        let pruned = q.look_at(50, 51, false);
        assert_eq!(pruned.len(), 94, "asks more than a screenful away are dropped, not accumulated (#4267)");
        assert_eq!(order(&q, 6).into_iter().map(|a| a.0).collect::<Vec<_>>(), [50, 51, 49, 52, 48, 53]);
        assert!(q.waiting.lock().unwrap().asks.is_empty());
        // coming near them again asks afresh (the paint), and the worker waits until then
        q.push(ask(10, true), || 1);
        q.push(ask(11, true), || 1);
        std::thread::scope(|s| {
            let far = s.spawn(|| q.next(|| 1).row); // nothing near the old screen is left: waits
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(!far.is_finished());
            q.look_at(10, 11, false);
            assert_eq!(far.join().unwrap(), 10);
        });
        q.look_at(10, 11, true);
        assert_eq!(order(&q, 1)[0].0, 11, "still the one on screen first");
        assert_eq!(q.away(20), 9);
    }

    #[test]
    fn cached_pictures_do_not_wait_for_the_ones_to_make() {
        let q = Queue::new();
        q.look_at(0, 3, false);
        [ask(0, true), ask(1, false), ask(7, false), ask(2, true), ask(3, false)].into_iter().for_each(|a| q.push(a, || 1));
        assert_eq!(order(&q, 5), [(1, false), (3, false), (0, true), (2, true), (7, false)]);
    }

    #[test]
    fn pictures_of_an_older_listing_are_dropped_and_stale_push_never_wipes_current_era() {
        let q = Queue::new();
        q.push(Ask { era: 0, ..ask(0, false) }, || 0);
        q.push(ask(7, false), || 1);
        q.push(ask(8, false), || 1);
        // Stale worker from era 0 finishing cache-miss must NOT erase live era 1 asks.
        q.push(Ask { era: 0, ..ask(0, true) }, || 1);
        assert_eq!(order(&q, 2), [(7, false), (8, false)]);
        assert!(q.waiting.lock().unwrap().asks.is_empty());
    }

    #[test]
    fn queue_cap_covers_the_screen_and_one_prefetch_page_with_a_floor_for_large_icons() {
        assert_eq!(queue_cap(0), 32);
        assert_eq!(queue_cap(1), 32);
        assert_eq!(queue_cap(12), 32, "a 256 px page is a dozen rows: the floor still admits the page");
        assert_eq!(queue_cap(16), 32);
        assert_eq!(queue_cap(17), 34);
        assert_eq!(queue_cap(100), 200);
    }

    #[test]
    fn admit_bounds_queued_decodes_and_refuses_rows_far_from_the_screen() {
        let q = Queue::new();
        q.look_at(50, 51, false); // a screen of two, so the cap is the 32 floor
        for _ in 0..queue_cap(2) { q.push(ask(50, false), || 1); }
        assert!(!q.admit(50), "a full queue of eligible asks admits no more decodes ahead of demand");
        assert!(!q.admit(0), "a row more than a page away is not queued either");
        let pruned = q.look_at(500, 501, false); // scrolled elsewhere: far asks are dropped at the look
        assert_eq!(pruned.len(), queue_cap(2), "the old screen's asks are pruned, not left counting");
        assert!(q.admit(500), "the new screen's rows are admitted again");
        assert!(!q.admit(50), "the old screen is far now");

        let wide = Queue::new();
        wide.look_at(0, 11, false);
        assert!(wide.admit(0) && wide.admit(23), "visible rows and the screenful after them are admitted");
        assert!(!wide.admit(24), "past one screenful after the page waits");
    }

    #[test]
    fn queued_inflight_and_requeues_never_exceed_the_cap() {
        let q = Queue::new();
        q.look_at(0, 3, false); // page 4
        let cap = queue_cap(4);
        let total = |q: &Queue| { let w = q.waiting.lock().unwrap(); w.asks.len() + w.inflight };
        for _ in 0..cap { assert!(q.push_admitted(ask(0, false), || 1), "an on-screen ask admitted under the cap"); }
        assert_eq!(total(&q), cap);
        assert!(!q.push_admitted(ask(0, false), || 1), "queued alone reaches the bound");
        assert!(!q.push_admitted(ask(1000, false), || 1), "far rows are refused regardless of room");

        let first = q.next(|| 1); // a worker takes row 0: queued cap-1, in flight 1
        assert_eq!(total(&q), cap, "popping to a worker does not change the outstanding total");
        assert!(!q.push_admitted(ask(1, false), || 1), "in-flight work counts against the cap");

        // the cache-probe miss requeues as a real decode by transferring the finishing ask's slot
        assert!(q.transfer(ask(first.row, true), || 1), "the follow-up inherits the slot");
        assert_eq!(total(&q), cap, "a requeue cannot push the total past the bound");
        assert!(!q.push_admitted(ask(2, false), || 1));

        let _follow_up = q.next(|| 1); // a worker takes the transferred ask...
        q.release(); // ...and finishes it with no further follow-up, freeing its slot...
        assert!(q.push_admitted(ask(2, false), || 1), "...for the next admission");
        assert_eq!(total(&q), cap);
    }

    #[test]
    fn prune_paths_drops_queued_asks_for_renamed_files_and_frees_admission() {
        let q = Queue::new();
        q.look_at(0, 3, false); // page 4
        let named = |row: usize| Ask { path: PathBuf::from(r"C:\Shots\old.png"), ..ask(row, false) };
        for _ in 0..queue_cap(4) { assert!(q.push_admitted(named(0), || 1)); }
        assert!(!q.admit(0), "the queue is full of the old name's asks");
        q.prune_paths(&[path_key(Path::new(r"c:\SHOTS\OLD.PNG"))]); // keys are case/slash-normalized
        assert!(q.waiting.lock().unwrap().asks.is_empty(), "the renamed file's asks are gone");
        assert!(q.admit(0), "admission is free again for the new name's rows");
    }

    #[test]
    fn admit_counts_everything_until_the_screen_is_known() {
        let q = Queue::new(); // no look yet: view (0, 0), near = false
        for _ in 0..queue_cap(1) { q.push(ask(9999, false), || 1); }
        assert!(!q.admit(0), "with no known screen every queued ask counts against the cap");
    }

    #[test]
    fn screen_rows_enumerates_disjoint_visible_rows_only_when_the_screen_is_split() {
        let split = |i: usize| [2, 3, 7, 8].contains(&i);
        assert_eq!(screen_rows(10, ((2, 3), false), split), [2, 3, 7, 8], "a split viewport asks every visible row");
        assert_eq!(screen_rows(10, ((2, 3), true), |_| false), [2, 3], "the contiguous fast path never tests the list");
        assert_eq!(screen_rows(0, ((0, 0), false), |_| true), Vec::<usize>::new());
        assert_eq!(screen_rows(0, ((0, 0), true), |_| true), Vec::<usize>::new());
        assert_eq!(screen_rows(4, ((2, 99), true), |_| false), [2, 3], "clamped to the listing");
        assert_eq!(screen_rows(4, ((9, 12), true), |_| false), Vec::<usize>::new(), "a stale view past the rows asks nothing");
    }

    #[test]
    fn split_enumeration_is_scanned_once_per_viewport_generation() {
        let q = Queue::new();
        let mut cache = ScreenRows::new();
        let calls = std::cell::Cell::new(0);
        let pred = |i: usize| { calls.set(calls.get() + 1); [2, 7].contains(&i) };

        let fold = 7;
        let g0 = q.view_gen();
        assert_eq!(cache.get(g0, 10, fold, pred), [2, 7]);
        assert_eq!(calls.get(), 10, "the first drain slice scans the listing");
        assert_eq!(cache.get(g0, 10, fold, pred), [2, 7]);
        assert_eq!(calls.get(), 10, "later slices at the same generation never rescan (#4267)");

        q.look_at(0, 1, false); // a different measured screen
        let g1 = q.view_gen();
        assert!(g1 > g0);
        cache.get(g1, 10, fold, pred);
        assert_eq!(calls.get(), 20, "a view change invalidates the cache");

        q.look_at(0, 1, false); // the same screen measured again (every paint does this)
        assert_eq!(q.view_gen(), g1, "re-measuring the same screen does not bump the generation");
        cache.get(g1, 10, fold, pred);
        assert_eq!(calls.get(), 20, "...so paints between drain slices cannot force rescans either");

        q.look_anywhere();
        q.look_anywhere();
        let g2 = q.view_gen();
        assert!(g2 > g1, "the near→far flip bumps once");
        cache.get(g2, 10, fold, pred);
        assert_eq!(calls.get(), 30);
        cache.get(g2, 10, fold, pred);
        assert_eq!(calls.get(), 30, "look_anywhere does not permanently disable the cache either");

        q.prune_era(7); // a new listing generation
        let g3 = q.view_gen();
        assert!(g3 > g2);
        cache.get(g3, 10, fold, pred);
        assert_eq!(calls.get(), 40, "a listing generation change invalidates the cache");

        cache.get(g3, 11, fold, pred);
        assert_eq!(calls.get(), 51, "a different row count rescans");
        assert!(cache.cached(g3, 11, fold).is_some());
        assert!(cache.cached(g3, 10, fold).is_none());
        // A fold/unfold changes the visible set while generation, view, and n all stay identical:
        // only the fingerprint moves, and it alone must invalidate (#4267).
        cache.get(g3, 11, fold + 1, pred);
        assert_eq!(calls.get(), 62, "a fold fingerprint change rescans even at the same generation");
        assert!(cache.cached(g3, 11, fold + 1).is_some());
        assert!(cache.cached(g3, 11, fold).is_none());
        let mut seeded = ScreenRows::new();
        seeded.fill(g3, 11, fold + 1, vec![2, 7]);
        assert_eq!(seeded.cached(g3, 11, fold + 1), Some([2, 7].as_slice()));
        assert_eq!(seeded.cached(g3, 11, fold), None, "a seeded enumeration is not valid under another fold state");
        assert_eq!(seeded.get(g3, 11, fold + 1, pred), [2, 7]);
        assert_eq!(calls.get(), 62, "a look-seeded enumeration is reused, not rescanned");
    }

    #[test]
    fn neighbours_stay_inside_the_folder() {
        assert_eq!(neighbours(4, 5, 100).collect::<Vec<_>>(), [6, 7, 2, 3]);
        assert_eq!(neighbours(0, 2, 4).collect::<Vec<_>>(), [3]);
        assert_eq!(neighbours(0, 0, 0).count(), 0);
    }
}
