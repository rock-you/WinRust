//! Pure UI-side data structures for `thumbicons`: scaled pixel LRU cache, bounded image-list slot recycler,
//! deduplicated publish queue, and visible waiter map.

use std::collections::{HashMap, HashSet, VecDeque};

/// Bounded FIFO/byte-budget cache of scaled premultiplied `px x px` icon pixels.
pub(super) struct PixelCache {
    px: i32,
    map: HashMap<i32, Box<[u32]>>,
    order: VecDeque<i32>,
    bytes: usize,
}

impl PixelCache {
    pub(super) fn new() -> Self {
        Self { px: 0, map: HashMap::new(), order: VecDeque::new(), bytes: 0 }
    }

    pub(super) fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.bytes = 0;
    }

    pub(super) fn sync_px(&mut self, px: i32) {
        if self.px != px {
            self.clear();
            self.px = px;
        }
    }

    pub(super) fn contains(&self, sys: i32, px: i32) -> bool {
        self.px == px && self.map.contains_key(&sys)
    }

    pub(super) fn get(&self, sys: i32, px: i32) -> Option<&[u32]> {
        (self.px == px).then(|| self.map.get(&sys).map(Box::as_ref)).flatten()
    }

    pub(super) fn insert(&mut self, sys: i32, px: i32, buf: Box<[u32]>, cap: usize) {
        self.sync_px(px);
        let add = buf.len().saturating_mul(4);
        if add == 0 || add > cap { return; }
        if let Some(old) = self.map.remove(&sys) {
            self.bytes = self.bytes.saturating_sub(old.len().saturating_mul(4));
            if let Some(pos) = self.order.iter().position(|&k| k == sys) { self.order.remove(pos); }
        }
        while self.bytes + add > cap {
            let Some(evict) = self.order.pop_front() else { break };
            if let Some(old) = self.map.remove(&evict) {
                self.bytes = self.bytes.saturating_sub(old.len().saturating_mul(4));
            }
        }
        self.bytes += add;
        self.map.insert(sys, buf);
        self.order.push_back(sys);
    }
}

/// Tracks placeholder slots allocated in a single `HIMAGELIST` (`himl` or `ghiml`) within a bounded slot cap.
/// When `map.len() >= max_slots`, the oldest placeholder slot is evicted and recycled so placeholders never starve
/// real row thumbnails (#3040).
#[derive(Default)]
pub(super) struct ImageListSlots {
    pub map: HashMap<i32, i32>,
    pub order: VecDeque<i32>,
    pub free: Vec<i32>,
}

impl ImageListSlots {
    pub(super) fn get_lru(&mut self, sys: i32) -> Option<i32> {
        let slot = *self.map.get(&sys)?;
        if self.order.back() != Some(&sys)
            && let Some(pos) = self.order.iter().position(|&k| k == sys)
        {
            self.order.remove(pos);
            self.order.push_back(sys);
        }
        Some(slot)
    }
    #[cfg(test)]
    pub(super) fn get(&self, sys: i32) -> Option<i32> { self.map.get(&sys).copied() }
    pub(super) fn contains(&self, sys: i32) -> bool { self.map.contains_key(&sys) }

    pub(super) fn insert(&mut self, sys: i32, slot: i32) {
        if self.map.insert(sys, slot).is_some()
            && let Some(pos) = self.order.iter().position(|&k| k == sys)
        {
            self.order.remove(pos);
        }
        self.order.push_back(sys);
    }

    pub(super) fn recycle_all(&mut self) {
        self.free.extend(self.map.drain().map(|(_, slot)| slot));
        self.order.clear();
    }

    pub(super) fn push_free(&mut self, slot: i32) {
        if slot >= 0 { self.free.push(slot); }
    }

    /// Evicts the least-recently-used placeholder slot (if any) when the shared image list is at total capacity.
    pub(super) fn evict_oldest(&mut self, count: i32) -> Option<i32> {
        while let Some(old_sys) = self.order.pop_front() {
            if let Some(slot) = self.map.remove(&old_sys) && slot >= 0 && slot < count {
                return Some(slot);
            }
        }
        None
    }

    /// Returns a reusable slot (existing, free, or LRU-evicted oldest when at `max_slots`) and whether cap was hit.
    pub(super) fn take_reusable(&mut self, sys: i32, count: i32, max_slots: usize) -> (Option<i32>, bool) {
        if let Some(&existing) = self.map.get(&sys) && existing >= 0 && existing < count {
            return (Some(existing), false);
        }
        while let Some(slot) = self.free.pop() {
            if slot >= 0 && slot < count { return (Some(slot), false); }
        }
        if self.map.len() >= max_slots {
            return (self.evict_oldest(count), true);
        }
        (None, false)
    }

    pub(super) fn clear_all(&mut self) {
        self.map.clear();
        self.order.clear();
        self.free.clear();
    }
}

/// Deduplicated FIFO queue of `(grouped, sys)` pixel-cache hits waiting for paced UI-thread `ImageList_Add`.
#[derive(Default)]
pub(super) struct PublishQueue {
    queue: VecDeque<(bool, i32)>,
    set: HashSet<(bool, i32)>,
}

impl PublishQueue {
    pub(super) fn push(&mut self, grouped: bool, sys: i32) -> bool {
        if self.set.insert((grouped, sys)) { self.queue.push_back((grouped, sys)); true } else { false }
    }

    pub(super) fn pop(&mut self) -> Option<(bool, i32)> {
        let item = self.queue.pop_front()?;
        self.set.remove(&item);
        Some(item)
    }

    pub(super) fn is_empty(&self) -> bool { self.queue.is_empty() }

    pub(super) fn clear(&mut self) {
        self.queue.clear();
        self.set.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_cache_evicts_oldest_within_byte_budget_and_resets_on_size_change() {
        let mut c = PixelCache::new();
        let make = |v: u32| vec![v; 16].into_boxed_slice(); // 64 bytes each
        c.insert(1, 4, make(1), 128);
        c.insert(2, 4, make(2), 128);
        assert_eq!(c.get(1, 4).unwrap()[0], 1);
        assert_eq!(c.get(2, 4).unwrap()[0], 2);
        c.insert(3, 4, make(3), 128);
        assert!(c.get(1, 4).is_none(), "oldest entry should be evicted");
        assert_eq!(c.get(2, 4).unwrap()[0], 2);
        assert_eq!(c.get(3, 4).unwrap()[0], 3);
        c.insert(4, 8, make(4), 128);
        assert!(c.get(2, 4).is_none() && c.get(3, 4).is_none(), "size change drops old size");
        assert_eq!(c.get(4, 8).unwrap()[0], 4);
    }

    #[test]
    fn placeholder_slots_cap_evicts_lru_instead_of_growing_unbounded() {
        let mut slots = ImageListSlots::default();
        slots.insert(10, 0);
        slots.insert(20, 1);
        // Touching sys=10 promotes it above sys=20 so LRU eviction reclaims slot 1 (sys=20).
        assert_eq!(slots.get_lru(10), Some(0));
        let (reused, capped) = slots.take_reusable(30, 2, 2);
        assert_eq!((reused, capped), (Some(1), true));
        assert!(slots.get(20).is_none());
        slots.insert(30, 1);
        assert_eq!(slots.get(30), Some(1));
        assert_eq!(slots.get(10), Some(0));
    }
}
