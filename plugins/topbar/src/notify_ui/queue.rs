//! Bounded notification queue, overflow accounting, hover pause, and reversible dismissal state.

use super::model::{MAX_PENDING, MAX_VISIBLE, ToastCard, ToastSource};
use std::collections::VecDeque;

/// Returning evicted/expired cards lets the Win32 layer free owned `HBITMAP`s without touching the clipboard.
#[derive(Default)]
pub(crate) struct NotifyQueue {
    next_uid: u64,
    pub(crate) visible: Vec<ToastCard>,
    pub(crate) pending: VecDeque<ToastCard>,
    pub(crate) dropped_overflow: usize,
}

impl NotifyQueue {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn overflow_count(&self) -> usize {
        self.pending.len().saturating_add(self.dropped_overflow)
    }

    /// Returns the UID assigned to the most recently pushed card (whether it entered `visible` or `pending`).
    #[cfg(feature = "notify-preview")]
    pub(crate) fn last_uid(&self) -> u64 {
        self.next_uid
    }

    pub(crate) fn push(&mut self, mut card: ToastCard, max_visible: usize) -> Vec<ToastCard> {
        self.next_uid = self.next_uid.wrapping_add(1).max(1);
        card.uid = self.next_uid;
        let cap = max_visible.min(MAX_VISIBLE);
        let mut evicted = Vec::new();
        let active_vis = self.visible.iter().filter(|c| !c.leaving).count();
        if cap > 0 && active_vis < cap {
            self.visible.insert(0, card);
        } else {
            self.pending.push_back(card);
            while self.pending.len() > MAX_PENDING {
                if let Some(old) = self.pending.pop_front() {
                    self.dropped_overflow = self.dropped_overflow.saturating_add(1);
                    evicted.push(old);
                }
            }
        }
        evicted
    }

    pub(crate) fn promote(&mut self, max_visible: usize) {
        let cap = max_visible.min(MAX_VISIBLE);
        while self.visible.iter().filter(|c| !c.leaving).count() < cap {
            let Some(next) = self.pending.pop_front() else { break };
            self.visible.push(next);
        }
        if self.pending.is_empty() && self.visible.is_empty() {
            self.dropped_overflow = 0;
        }
    }

    /// Demotes excess active cards (oldest first) back to the front of `pending` when cumulative height
    /// exceeds the available work area. Returns any evicted overflow cards for bitmap cleanup.
    pub(crate) fn rebalance_visible(&mut self, max_visible: usize) -> Vec<ToastCard> {
        let cap = max_visible.min(MAX_VISIBLE);
        let mut evicted = Vec::new();
        while self.visible.iter().filter(|c| !c.leaving).count() > cap {
            let Some(idx) = self.visible.iter().rposition(|c| !c.leaving) else { break };
            let mut card = self.visible.remove(idx);
            card.hovered = false;
            self.pending.push_front(card);
            while self.pending.len() > MAX_PENDING {
                if let Some(old) = self.pending.pop_back() {
                    self.dropped_overflow = self.dropped_overflow.saturating_add(1);
                    evicted.push(old);
                }
            }
        }
        evicted
    }

    pub(crate) fn begin_dismiss(&mut self, uid: u64) -> bool {
        if let Some(c) = self.visible.iter_mut().find(|c| c.uid == uid) {
            c.leaving = true;
            c.hovered = false;
            return true;
        }
        false
    }

    pub(crate) fn dismiss_all(&mut self) -> Vec<ToastCard> {
        for c in &mut self.visible {
            c.leaving = true;
            c.hovered = false;
        }
        self.dropped_overflow = 0;
        self.pending.drain(..).collect()
    }

    pub(crate) fn clear_non_screenshots(&mut self) -> Vec<ToastCard> {
        let mut removed = Vec::new();
        let mut kept_vis = Vec::with_capacity(self.visible.len());
        for c in self.visible.drain(..) {
            if c.source.is_screenshot() { kept_vis.push(c); } else { removed.push(c); }
        }
        self.visible = kept_vis;
        let mut kept_pend = VecDeque::with_capacity(self.pending.len());
        for c in self.pending.drain(..) {
            if c.source.is_screenshot() { kept_pend.push_back(c); } else { removed.push(c); }
        }
        self.pending = kept_pend;
        if self.pending.is_empty() {
            self.dropped_overflow = 0;
        }
        removed
    }

    pub(crate) fn set_hover(&mut self, hovered_uid: Option<u64>) {
        for c in &mut self.visible {
            let on = hovered_uid == Some(c.uid);
            c.hovered = on;
            if on && c.leaving {
                c.leaving = false;
                if c.remaining_ms < 1500.0 {
                    c.remaining_ms = 1500.0;
                }
            }
        }
    }

    pub(crate) fn toggle_expand(&mut self, uid: u64) -> bool {
        if let Some(c) = self.visible.iter_mut().find(|c| c.uid == uid && c.can_expand()) {
            c.expanded = !c.expanded;
            return true;
        }
        false
    }

    pub(crate) fn mark_shot_copied(&mut self, capture_id: u64) {
        for c in self.visible.iter_mut().chain(self.pending.iter_mut()) {
            if let ToastSource::ScreenshotAuto { capture_id: cid, copied, .. } = &mut c.source && *cid == capture_id {
                *copied = true;
                c.remaining_ms = c.timeout_ms as f32;
                c.leaving = false;
            }
        }
    }

    pub(crate) fn tick(&mut self, dt_ms: f32) -> bool {
        let mut started_leaving = false;
        for c in &mut self.visible {
            if c.leaving || c.hovered {
                continue;
            }
            c.remaining_ms = (c.remaining_ms - dt_ms).max(0.0);
            if c.remaining_ms <= 0.0 {
                c.leaving = true;
                started_leaving = true;
            }
        }
        started_leaving
    }

    /// Shortest remaining timeout (ms) across active unhovered cards for event-driven one-shot expiry.
    /// Returns `None` when the stack is empty or every active card is paused by hover.
    pub(crate) fn next_expiry_ms(&self) -> Option<u32> {
        self.visible.iter()
            .filter(|c| !c.leaving && !c.hovered)
            .map(|c| c.remaining_ms.max(16.0).ceil() as u32)
            .min()
    }

    pub(crate) fn remove_finished(&mut self, mut is_done: impl FnMut(u64, bool) -> bool, max_visible: usize) -> Vec<ToastCard> {
        let mut removed = Vec::new();
        let mut kept = Vec::with_capacity(self.visible.len());
        for c in self.visible.drain(..) {
            if c.leaving && is_done(c.uid, true) { removed.push(c); } else { kept.push(c); }
        }
        self.visible = kept;
        self.promote(max_visible);
        removed
    }

    pub(crate) fn take_by_capture_id(&mut self, capture_id: u64) -> Option<ToastCard> {
        if let Some(i) = self.visible.iter().position(|c| c.source.capture_id() == Some(capture_id)) {
            return Some(self.visible.remove(i));
        }
        if let Some(i) = self.pending.iter().position(|c| c.source.capture_id() == Some(capture_id)) {
            return self.pending.remove(i);
        }
        None
    }

    pub(crate) fn find(&self, uid: u64) -> Option<&ToastCard> {
        self.visible.iter().find(|c| c.uid == uid)
    }
}

/// Bounded queue holding non-screenshot cards deferred while a flyout (e.g., Calendar) is open.
#[derive(Default)]
pub(crate) struct DeferredQueue {
    items: VecDeque<ToastCard>,
    pub(crate) dropped: usize,
}

impl DeferredQueue {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Enqueues `card`, evicting the oldest deferred card if capacity (`MAX_PENDING`) is exceeded.
    pub(crate) fn push(&mut self, card: ToastCard) -> Option<ToastCard> {
        self.items.push_back(card);
        if self.items.len() > MAX_PENDING {
            self.dropped = self.dropped.saturating_add(1);
            return self.items.pop_front();
        }
        None
    }

    pub(crate) fn drain(&mut self) -> (Vec<ToastCard>, usize) {
        let d = std::mem::take(&mut self.dropped);
        (self.items.drain(..).collect(), d)
    }

    pub(crate) fn clear(&mut self) -> Vec<ToastCard> {
        self.dropped = 0;
        self.items.drain(..).collect()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }
}
