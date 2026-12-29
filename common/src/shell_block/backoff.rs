//! Pure per-process exponential backoff and retry-cap state machine for `shell_block::guard_loop`.
//!
//! When a packaged UWP shell process respawns repeatedly in a short window, this escalates the wait interval
//! (`2s -> 5s -> 15s -> 60s`) and pauses termination after `MAX_RETRIES_IN_WINDOW` attempts so older PCs
//! never spin at 100% CPU in a kill/respawn loop.
use std::time::{Duration, Instant};

/// Fixed slot count: 4 shell exes (`SHELL_EXES`) + 1 build-mapped search host exe (`SEARCH_BIT`).
pub const SLOT_COUNT: usize = 5;

/// Cooldown applied after attempt 1, 2, 3, and 4+ within the current window.
pub const BACKOFF_STEPS: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(60),
];

/// Maximum kill attempts allowed for a single process slot inside `RETRY_WINDOW`.
pub const MAX_RETRIES_IN_WINDOW: u32 = 5;

/// Window length before a capped or backed-off slot resets back to its initial state.
pub const RETRY_WINDOW: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, Default)]
struct Slot {
    window_start: Option<Instant>,
    next_allowed: Option<Instant>,
    attempts: u32,
}

impl Slot {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn expired(&self, now: Instant) -> bool {
        self.window_start.is_some_and(|start| now.saturating_duration_since(start) >= RETRY_WINDOW)
    }
}

#[derive(Clone, Debug, Default)]
pub struct BackoffTracker {
    slots: [Slot; SLOT_COUNT],
}

impl BackoffTracker {
    pub const fn new() -> Self {
        Self { slots: [Slot { window_start: None, next_allowed: None, attempts: 0 }; SLOT_COUNT] }
    }

    /// Returns `true` if `slot` may be terminated at `now`, recording the attempt and advancing its cooldown.
    /// Returns `false` while the slot is cooling down or has hit `MAX_RETRIES_IN_WINDOW` inside `RETRY_WINDOW`.
    pub fn allow_kill(&mut self, slot: usize, now: Instant) -> bool {
        let Some(s) = self.slots.get_mut(slot) else { return false };
        if s.expired(now) {
            s.reset();
        }
        if s.attempts >= MAX_RETRIES_IN_WINDOW {
            return false;
        }
        if s.next_allowed.is_some_and(|next| now < next) {
            return false;
        }
        if s.window_start.is_none() {
            s.window_start = Some(now);
        }
        let step_idx = (s.attempts as usize).min(BACKOFF_STEPS.len() - 1);
        s.attempts += 1;
        s.next_allowed = Some(now + BACKOFF_STEPS[step_idx]);
        true
    }

    /// Whether `slot` has exhausted its retry cap in the active window at `now`.
    pub fn is_capped(&self, slot: usize, now: Instant) -> bool {
        let Some(s) = self.slots.get(slot) else { return false };
        !s.expired(now) && s.attempts >= MAX_RETRIES_IN_WINDOW
    }

    pub fn reset_slot(&mut self, slot: usize) {
        if let Some(s) = self.slots.get_mut(slot) {
            s.reset();
        }
    }

    /// Resets any slot whose bit was cleared between `prev_mask` and `next_mask`.
    pub fn reset_cleared(&mut self, prev_mask: u8, next_mask: u8) {
        let cleared = prev_mask & !next_mask;
        for i in 0..SLOT_COUNT {
            if cleared & (1 << i) != 0 {
                self.slots[i].reset();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escalates_backoff_and_enforces_retry_cap() {
        let mut tracker = BackoffTracker::new();
        let t0 = Instant::now();

        // Attempt 1 at t=0 -> allowed; cooldown = 2s (until t=2s).
        assert!(tracker.allow_kill(0, t0));
        assert!(!tracker.allow_kill(0, t0 + Duration::from_millis(500)));
        assert!(!tracker.allow_kill(0, t0 + Duration::from_millis(1999)));

        // Attempt 2 at t=2s -> allowed; cooldown = 5s (until t=7s).
        assert!(tracker.allow_kill(0, t0 + Duration::from_secs(2)));
        assert!(!tracker.allow_kill(0, t0 + Duration::from_secs(6)));

        // Attempt 3 at t=7s -> allowed; cooldown = 15s (until t=22s).
        assert!(tracker.allow_kill(0, t0 + Duration::from_secs(7)));
        assert!(!tracker.allow_kill(0, t0 + Duration::from_secs(21)));

        // Attempt 4 at t=22s -> allowed; cooldown = 60s (until t=82s).
        assert!(tracker.allow_kill(0, t0 + Duration::from_secs(22)));
        assert!(!tracker.allow_kill(0, t0 + Duration::from_secs(81)));

        // Attempt 5 at t=82s -> allowed (hits MAX_RETRIES_IN_WINDOW = 5).
        assert!(tracker.allow_kill(0, t0 + Duration::from_secs(82)));
        assert!(tracker.is_capped(0, t0 + Duration::from_secs(82)));

        // Even after the 60s cooldown passes (t=150s, t=299s), retry cap stops kills until the 300s window expires.
        assert!(!tracker.allow_kill(0, t0 + Duration::from_secs(150)));
        assert!(!tracker.allow_kill(0, t0 + Duration::from_secs(299)));
        assert!(tracker.is_capped(0, t0 + Duration::from_secs(299)));

        // Window expires at t=300s -> resets cleanly back to initial 2s cooldown.
        assert!(!tracker.is_capped(0, t0 + RETRY_WINDOW));
        assert!(tracker.allow_kill(0, t0 + RETRY_WINDOW));
        assert!(!tracker.allow_kill(0, t0 + RETRY_WINDOW + Duration::from_secs(1)));
        assert!(tracker.allow_kill(0, t0 + RETRY_WINDOW + Duration::from_secs(2)));
    }

    #[test]
    fn slots_are_independent_and_reset_when_unblocked() {
        let mut tracker = BackoffTracker::new();
        let t0 = Instant::now();

        assert!(tracker.allow_kill(0, t0));
        assert!(!tracker.allow_kill(0, t0));
        // Slot 4 (Search) is unaffected by slot 0's cooldown.
        assert!(tracker.allow_kill(4, t0));
        assert!(!tracker.allow_kill(4, t0));

        // Clearing bit 0 resets slot 0 while preserving slot 4.
        tracker.reset_cleared(0b1_0001, 0b1_0000);
        assert!(tracker.allow_kill(0, t0));
        assert!(!tracker.allow_kill(4, t0));

        // Out-of-range slot is safely ignored.
        assert!(!tracker.allow_kill(SLOT_COUNT, t0));
    }
}
