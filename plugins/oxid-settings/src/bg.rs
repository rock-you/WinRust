//! Debounced persistence and non-blocking background I/O for Oxid's settings window.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use rust_glass::Waker;
use winrust_common::style as st;

use crate::accent::wallpaper;

pub(crate) const SAVE_DEBOUNCE: Duration = Duration::from_millis(140);
pub(crate) const SEEN_INTERVAL: Duration = Duration::from_secs(2);

/// Coalesces rapid slider/setting edits before writing to disk or broadcasting.
pub(crate) struct SaveDebouncer {
    delay: Duration,
    dirty: bool,
    accent_dirty: bool,
    due_at: Option<Instant>,
}

impl Default for SaveDebouncer {
    fn default() -> Self {
        Self::new(SAVE_DEBOUNCE)
    }
}

impl SaveDebouncer {
    pub(crate) fn new(delay: Duration) -> Self {
        Self { delay, dirty: false, accent_dirty: false, due_at: None }
    }

    /// Marks settings as dirty and pushes the save deadline forward.
    pub(crate) fn mark(&mut self, accent_changed: bool, now: Instant) {
        self.dirty = true;
        self.accent_dirty |= accent_changed;
        self.due_at = Some(now + self.delay);
    }

    /// Returns `Some(accent_changed)` once the debounce window has elapsed.
    pub(crate) fn take_ready(&mut self, now: Instant) -> Option<bool> {
        if self.dirty && self.due_at.is_some_and(|at| now >= at) {
            return self.flush();
        }
        None
    }

    /// Immediately consumes any pending save. Idempotent when nothing is pending.
    pub(crate) fn flush(&mut self) -> Option<bool> {
        if !self.dirty {
            return None;
        }
        let accent = self.accent_dirty;
        self.dirty = false;
        self.accent_dirty = false;
        self.due_at = None;
        Some(accent)
    }

    /// Whether a debounced save is currently waiting to be flushed.
    pub(crate) fn is_pending(&self) -> bool {
        self.dirty
    }

    /// Time remaining until the pending save is due, if any.
    pub(crate) fn remaining(&self, now: Instant) -> Option<Duration> {
        if !self.dirty {
            return None;
        }
        Some(self.due_at.map_or(Duration::ZERO, |at| at.saturating_duration_since(now)))
    }
}

/// Pure cadence predicate for background `dock_seen()` refreshes.
pub(crate) fn should_refresh_seen(in_flight: bool, last: Option<Instant>, now: Instant) -> bool {
    !in_flight && last.is_none_or(|at| now.saturating_duration_since(at) >= SEEN_INTERVAL)
}

/// Non-blocking background tasks for wallpaper decoding and `dock_seen()` polling.
#[derive(Default)]
pub(crate) struct BgTasks {
    wall_rx: Option<Receiver<Option<(u32, u32, Vec<u8>)>>>,
    wall_started: bool,
    seen_rx: Option<Receiver<Vec<(String, String)>>>,
    last_seen_at: Option<Instant>,
}

impl BgTasks {
    /// Starts loading and resizing the desktop wallpaper once on a background thread.
    pub(crate) fn start_wallpaper(&mut self, waker: Option<Waker>) {
        if self.wall_started {
            return;
        }
        self.wall_started = true;
        let (tx, rx) = mpsc::channel();
        self.wall_rx = Some(rx);
        std::thread::spawn(move || {
            let wall = wallpaper();
            if tx.send(wall).is_ok()
                && let Some(w) = waker
            {
                w.wake();
            }
        });
    }

    /// Polls for a completed background wallpaper load without blocking.
    pub(crate) fn poll_wallpaper(&mut self) -> Option<Option<(u32, u32, Vec<u8>)>> {
        let rx = self.wall_rx.as_ref()?;
        match rx.try_recv() {
            Ok(wall) => {
                self.wall_rx = None;
                Some(wall)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.wall_rx = None;
                None
            }
        }
    }

    /// Refreshes `st::dock_seen()` off the UI thread at most once per `SEEN_INTERVAL`.
    /// Only wakes the UI if the list actually changed, keeping idle frames at zero.
    pub(crate) fn maybe_refresh_seen(&mut self, now: Instant, current: &[(String, String)], waker: Option<Waker>) {
        if !should_refresh_seen(self.seen_rx.is_some(), self.last_seen_at, now) {
            return;
        }
        self.last_seen_at = Some(now);
        let prev = current.to_vec();
        let (tx, rx) = mpsc::channel();
        self.seen_rx = Some(rx);
        std::thread::spawn(move || {
            let fresh = st::dock_seen();
            if fresh != prev
                && tx.send(fresh).is_ok()
                && let Some(w) = waker
            {
                w.wake();
            }
        });
    }

    /// Polls for an updated `dock_seen()` list without blocking.
    pub(crate) fn poll_seen(&mut self) -> Option<Vec<(String, String)>> {
        let rx = self.seen_rx.as_ref()?;
        match rx.try_recv() {
            Ok(seen) => {
                self.seen_rx = None;
                Some(seen)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.seen_rx = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debouncer_coalesces_rapid_changes_and_fires_once_after_delay() {
        let mut d = SaveDebouncer::new(Duration::from_millis(140));
        let t0 = Instant::now();
        d.mark(false, t0);
        assert_eq!(d.take_ready(t0 + Duration::from_millis(50)), None);
        // Another slider move resets the deadline.
        d.mark(false, t0 + Duration::from_millis(80));
        assert_eq!(d.take_ready(t0 + Duration::from_millis(150)), None);
        assert_eq!(d.take_ready(t0 + Duration::from_millis(220)), Some(false));
        assert_eq!(d.take_ready(t0 + Duration::from_millis(500)), None);
    }

    #[test]
    fn debouncer_preserves_accent_flag_across_subsequent_edits() {
        let mut d = SaveDebouncer::new(Duration::from_millis(140));
        let t0 = Instant::now();
        d.mark(true, t0);
        d.mark(false, t0 + Duration::from_millis(40));
        assert_eq!(d.take_ready(t0 + Duration::from_millis(180)), Some(true));
    }

    #[test]
    fn debouncer_flush_is_immediate_and_idempotent() {
        let mut d = SaveDebouncer::new(Duration::from_millis(140));
        let t0 = Instant::now();
        assert_eq!(d.flush(), None);
        d.mark(true, t0);
        assert!(d.remaining(t0).is_some());
        assert_eq!(d.flush(), Some(true));
        assert_eq!(d.flush(), None);
        assert_eq!(d.remaining(t0), None);
    }

    #[test]
    fn seen_cadence_respects_in_flight_and_interval() {
        let t0 = Instant::now();
        assert!(should_refresh_seen(false, None, t0));
        assert!(!should_refresh_seen(true, None, t0));
        assert!(!should_refresh_seen(false, Some(t0), t0 + Duration::from_millis(500)));
        assert!(should_refresh_seen(false, Some(t0), t0 + SEEN_INTERVAL));
        assert!(!should_refresh_seen(true, Some(t0), t0 + SEEN_INTERVAL));
    }
}
