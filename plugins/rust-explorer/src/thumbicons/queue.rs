//! Epoch- and token-scoped in-flight tracker and LIFO worker queue for `thumbicons`.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex};

/// Identifies a thumbnail placeholder extraction request for a specific listing era, cache generation,
/// thumbnail pixel edge, and system image-list index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct FlightKey {
    pub era: u32,
    pub epoch: u32,
    pub px: i32,
    pub sys: i32,
}

struct FlightState {
    next_token: u64,
    active: BTreeMap<FlightKey, u64>,
}

/// Thread-safe tracker of in-flight icon extractions guarded by unique request tokens so stale workers
/// or dropped requests never clear a newer request and never permanently wedge an icon index.
pub(super) struct FlightTracker {
    inner: Mutex<FlightState>,
}

impl FlightTracker {
    pub(super) const fn new() -> Self {
        Self { inner: Mutex::new(FlightState { next_token: 1, active: BTreeMap::new() }) }
    }

    /// Prunes entries from older epochs/sizes, then claims `key` if not already in flight.
    pub(super) fn claim(&'static self, key: FlightKey) -> Option<FlightGuard> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.active.retain(|k, _| k.era == key.era && k.epoch == key.epoch && k.px == key.px);
        if g.active.contains_key(&key) { return None; }
        let token = g.next_token;
        g.next_token = g.next_token.wrapping_add(1).max(1);
        g.active.insert(key, token);
        Some(FlightGuard { tracker: self, key, token })
    }

    /// Releases `key` only if the currently active token matches `token`.
    pub(super) fn release(&self, key: FlightKey, token: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.active.get(&key) == Some(&token) { g.active.remove(&key); }
    }

    /// Drops every active entry whose `(era, epoch, px)` is no longer current.
    pub(super) fn retain_live(&self, era: u32, epoch: u32, px: i32) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.active.retain(|k, _| k.era == era && k.epoch == epoch && k.px == px);
    }

    /// Clears all active entries (cache invalidation or image-list reset).
    pub(super) fn clear(&self) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).active.clear();
    }

    #[cfg(test)]
    pub(super) fn is_active(&self, key: FlightKey) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).active.contains_key(&key)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).active.len()
    }
}

/// RAII token that automatically releases its `(FlightKey, token)` from `FlightTracker` on every exit path.
pub(super) struct FlightGuard {
    tracker: &'static FlightTracker,
    pub key: FlightKey,
    pub token: u64,
}

impl Drop for FlightGuard {
    fn drop(&mut self) { self.tracker.release(self.key, self.token); }
}

pub(super) struct Ask {
    pub hwnd: isize,
    pub flight: FlightGuard,
}

impl Ask {
    pub(super) fn era(&self) -> u32 { self.flight.key.era }
    pub(super) fn epoch(&self) -> u32 { self.flight.key.epoch }
    pub(super) fn px(&self) -> i32 { self.flight.key.px }
    pub(super) fn sys(&self) -> i32 { self.flight.key.sys }
}

pub(super) struct Queue {
    pub(super) asks: Mutex<Vec<Ask>>,
    more: Condvar,
}

impl Queue {
    pub(super) const fn new() -> Self {
        Self { asks: Mutex::new(Vec::new()), more: Condvar::new() }
    }

    pub(super) fn push(&self, a: Ask) {
        self.asks.lock().unwrap_or_else(|e| e.into_inner()).push(a);
        self.more.notify_one();
    }

    /// Returns the most recently queued live `Ask`, dropping any with stale `era`, `epoch`, or `px`.
    pub(super) fn next(&self, now: impl Fn() -> u32, cur_epoch: impl Fn() -> u32, cur_px: impl Fn() -> i32) -> Ask {
        let mut asks = self.asks.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let (era, epoch, px) = (now(), cur_epoch(), cur_px());
            let mut keep = Vec::with_capacity(asks.len());
            let mut dropped = Vec::new();
            for a in asks.drain(..) {
                if a.era() == era && a.epoch() == epoch && a.px() == px { keep.push(a); } else { dropped.push(a); }
            }
            *asks = keep;
            let picked = asks.pop();
            if !dropped.is_empty() {
                drop(asks);
                drop(dropped);
                if let Some(a) = picked { return a; }
                asks = self.asks.lock().unwrap_or_else(|e| e.into_inner());
                continue;
            }
            if let Some(a) = picked { return a; }
            asks = self.more.wait(asks).unwrap_or_else(|e| e.into_inner());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_queue_is_lifo_drops_stale_era_gen_or_size_and_releases_inflight() {
        static TRACKER: FlightTracker = FlightTracker::new();
        TRACKER.clear();
        let q = Queue::new();
        let mk = |era, epoch, px, sys| Ask { hwnd: 1, flight: TRACKER.claim(FlightKey { era, epoch, px, sys }).unwrap() };
        let stale_era = mk(1, 5, 96, 10);
        let stale_gen = mk(2, 4, 96, 15);
        let stale_px = mk(2, 5, 64, 20);
        let live_a = mk(2, 5, 96, 30);
        let live_b = mk(2, 5, 96, 40);
        for a in [stale_era, stale_gen, stale_px, live_a, live_b] { q.push(a); }

        let first = q.next(|| 2, || 5, || 96);
        assert_eq!(first.sys(), 40);
        assert!(!TRACKER.is_active(FlightKey { era: 1, epoch: 5, px: 96, sys: 10 }));
        assert!(!TRACKER.is_active(FlightKey { era: 2, epoch: 4, px: 96, sys: 15 }));
        assert!(!TRACKER.is_active(FlightKey { era: 2, epoch: 5, px: 64, sys: 20 }));
        let second = q.next(|| 2, || 5, || 96);
        assert_eq!(second.sys(), 30);
        assert!(q.asks.lock().unwrap().is_empty());
        drop(first);
        drop(second);
        assert_eq!(TRACKER.len(), 0);
    }

    #[test]
    fn stale_worker_token_cannot_clear_newer_inflight_request() {
        static TRACKER: FlightTracker = FlightTracker::new();
        TRACKER.clear();
        let key = FlightKey { era: 7, epoch: 3, px: 64, sys: 42 };
        let old_guard = TRACKER.claim(key).expect("first claim succeeds");
        assert!(TRACKER.claim(key).is_none());
        TRACKER.clear();
        let new_guard = TRACKER.claim(key).expect("new claim after clear succeeds");
        assert_ne!(old_guard.token, new_guard.token);
        drop(old_guard);
        assert!(TRACKER.is_active(key));
        assert!(TRACKER.claim(key).is_none());
        drop(new_guard);
        assert!(!TRACKER.is_active(key));
        assert!(TRACKER.claim(key).is_some());
    }

    #[test]
    fn renumber_prunes_old_era_and_allows_immediate_requeue() {
        static TRACKER: FlightTracker = FlightTracker::new();
        TRACKER.clear();
        let old_key = FlightKey { era: 1, epoch: 0, px: 64, sys: 9 };
        let new_key = FlightKey { era: 2, epoch: 0, px: 64, sys: 9 };
        let g1 = TRACKER.claim(old_key).expect("era 1 claimed");
        TRACKER.retain_live(2, 0, 64);
        assert!(!TRACKER.is_active(old_key));
        let g2 = TRACKER.claim(new_key).expect("era 2 can claim same sys immediately");
        drop(g1);
        assert!(TRACKER.is_active(new_key));
        drop(g2);
        assert_eq!(TRACKER.len(), 0);
    }
}
