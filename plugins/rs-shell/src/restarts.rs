//! How often a program that keeps dying is started again.
use std::time::{Duration, Instant};

/// So many starts are allowed within `WINDOW`; rare crashes do not add up.
const MAX: u32 = 3;
const WINDOW: Duration = Duration::from_secs(120);
/// How long the desktop is left alone after that.
pub(crate) const PAUSE: Duration = Duration::from_secs(300);

/// How long a bar may run without its window: it loads slowly on a busy disk.
const SLOW_START: Duration = Duration::from_secs(60);

/// Whether a bar whose window is missing since `since` is only starting: starting it again does nothing while it runs.
pub(crate) fn still_starting(since: Instant, now: Instant, running: impl FnOnce() -> bool) -> bool {
    now.duration_since(since) < SLOW_START && running()
}

pub(crate) struct Restarts { starts: u32, since: Instant }

impl Restarts {
    pub(crate) fn new(now: Instant) -> Self { Self { starts: 0, since: now } }

    /// Counts one more start, failed ones too; false = it keeps dying, do not start it.
    pub(crate) fn allow(&mut self, now: Instant) -> bool {
        if now.duration_since(self.since) > WINDOW { *self = Self::new(now); }
        self.starts += 1;
        self.starts <= MAX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_starts_in_two_minutes_and_then_no_more() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut r = Restarts::new(t);
        assert!([6, 12, 18].into_iter().all(|s| r.allow(at(s))));
        assert!(!r.allow(at(24)));
        assert!(r.allow(at(121)), "a new window: counted from the start");
    }

    #[test]
    fn a_slow_bar_is_not_a_dead_one() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        assert!([0, 8, 30, 59].into_iter().all(|s| still_starting(t, at(s), || true)));
        assert!(!still_starting(t, at(2), || false), "it ended: start it again");
        assert!(!still_starting(t, at(61), || true), "it hangs");
    }

    #[test]
    fn rare_crashes_never_stop_it() {
        let t = Instant::now();
        let mut r = Restarts::new(t);
        assert!((1..20).all(|i| r.allow(t + Duration::from_secs(i * 60 * 10))));
    }
}
