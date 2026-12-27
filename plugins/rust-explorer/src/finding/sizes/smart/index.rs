//! Invalidate a changed path up to the nearest uncached ancestor. Keep unrelated branches.
use super::Index;

impl Index {
    // All cached subtrees are complete. Remove the affected chain, keeping
    // siblings ready for reuse. Removing first also terminates malformed cycles.
    pub(super) fn invalidate(&mut self, mut id: u64) {
        while let Some(node) = self.nodes.remove(&id) {
            self.single_count -= node.singles.len();
            id = node.parent;
        }
    }

    pub(super) fn used(&self) -> usize {
        self.nodes.len() + self.link_count + self.single_count.div_ceil(7)
    }

    pub(super) fn invalidate_new_links(&mut self, changed: &mut Vec<u32>) {
        if changed.is_empty() {
            return;
        }
        changed.sort_unstable();
        changed.dedup();
        let stale: Vec<_> =
            self.nodes.iter().filter_map(|(&id, n)| n.singles.iter().any(|tag| changed.binary_search(tag).is_ok()).then_some(id)).collect();
        for id in stale {
            self.invalidate(id);
        }
    }

    pub(super) fn invalidate_file(&mut self, id: u64) {
        if let Some(parents) = self.links.remove(&id) {
            self.link_count -= parents.len();
            for parent in parents {
                self.invalidate(parent);
            }
        }
        self.invalidate(id);
    }

    pub(super) fn compact_links(&mut self) {
        self.link_count = 0;
        self.links.retain(|_, parents| {
            parents.retain(|p| self.nodes.contains_key(p));
            parents.sort_unstable();
            parents.dedup();
            self.link_count += parents.len();
            !parents.is_empty()
        });
    }

    // Evict only BETWEEN walks. Every removed child takes its ancestor totals
    // with it. An in-progress walk must never cache a parent missing a child.
    pub(super) fn reserve_walk(&mut self, cap: usize) {
        let threshold = cap - cap / 32;
        if self.used() < threshold {
            return;
        }
        self.compact_links();
        if self.used() < threshold {
            return;
        }
        let count = self.used() - threshold + (cap / 8).max(1);
        let victims: Vec<_> = self.nodes.keys().take(count).copied().collect();
        for id in victims {
            self.invalidate(id);
        }
        self.compact_links();
    }

    pub(super) fn lookup(&self, id: u64, parent: u64) -> Option<u64> {
        self.nodes.get(&id).filter(|n| n.parent == parent).map(|n| n.bytes)
    }
}
