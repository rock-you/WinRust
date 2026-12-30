//! When a clock rule is due: every so often, and once a day at a local time (one missed while the machine was off runs at the
//! next start, like Task Scheduler's "run as soon as possible"). Pure, except for reading the machine's clock offset.
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::{
        SystemInformation::{GetLocalTime, GetSystemTime},
        Time::SystemTimeToFileTime,
    },
};

pub struct Every {
    period: u64,
    next: u64,
}

impl Every {
    /// The first run is one period from `now`.
    pub fn new(period: u64, now: u64) -> Self {
        Self { period, next: now.saturating_add(period) }
    }

    pub fn due(&mut self, now: u64) -> bool {
        if now >= self.next {
            self.next = now.saturating_add(self.period);
            true
        } else {
            false
        }
    }
}

pub struct At {
    minute: u16,
    last_day: u32,
}

impl At {
    /// Never run yet: a time already past today runs at the next look.
    pub fn new(hour: u8, minute: u8) -> Self {
        Self { minute: hour as u16 * 60 + minute as u16, last_day: u32::MAX }
    }

    /// `day` and `minute` as [`local`] gives them.
    pub fn due(&mut self, day: u32, minute: u16) -> bool {
        if minute >= self.minute && self.last_day != day {
            self.last_day = day;
            true
        } else {
            false
        }
    }
}

/// The local day number (days since 1970-01-01, local time) and the minute of that day, for a unix time `offset` seconds ahead of UTC.
pub fn local(secs: u64, offset: i32) -> (u32, u16) {
    let m = local_minutes(secs, offset);
    ((m / 1440) as u32, (m % 1440) as u16)
}

/// Minutes since 1970-01-01 by the local clock: what a baseline bucket is counted in.
pub fn local_minutes(secs: u64, offset: i32) -> u64 {
    ((secs as i64 + offset as i64).max(0) as u64) / 60
}

/// A clock rule's memory of when it ran.
pub enum Timer {
    Every(Every),
    At(At),
}

impl Timer {
    /// None for an `on` rule: it has no clock.
    pub fn new(trigger: crate::rules::Trigger, now: u64) -> Option<Timer> {
        match trigger {
            crate::rules::Trigger::Every(secs) => Some(Timer::Every(Every::new(secs, now))),
            crate::rules::Trigger::At(h, m) => Some(Timer::At(At::new(h, m))),
            crate::rules::Trigger::On(_) => None,
        }
    }

    pub fn due(&mut self, now: u64, day: u32, local_minute: u16) -> bool {
        match self {
            Timer::Every(e) => e.due(now),
            Timer::At(a) => a.due(day, local_minute),
        }
    }

    /// The day an `at` rule last ran, for the state file: a restart the same day must not run it again.
    pub fn day(&self) -> Option<u32> {
        match self {
            Timer::Every(_) => None,
            Timer::At(a) => Some(a.last_day),
        }
    }

    pub fn set_day(&mut self, day: u32) {
        if let Timer::At(a) = self {
            a.last_day = day;
        }
    }
}

/// Local time minus UTC now, in seconds, by the machine's own clock (what `GetLocalTime` says over `GetSystemTime`).
pub fn offset_secs() -> i32 {
    fn stamp(t: SYSTEMTIME) -> i64 {
        let mut f: FILETIME = unsafe { std::mem::zeroed() };
        unsafe { SystemTimeToFileTime(&t, &mut f) };
        ((f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64) / 10_000_000
    }
    let (mut utc, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        GetSystemTime(&mut utc);
        GetLocalTime(&mut here);
    }
    (stamp(here) - stamp(utc)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_runs_once_per_period_whatever_the_clock_does() {
        let mut e = Every::new(600, 1000);
        assert!(!e.due(1599));
        assert!(e.due(1600));
        assert!(!e.due(1601));
        assert!(!e.due(2199));
        assert!(e.due(5000), "a sleep over a period is one run, not several");
        assert!(!e.due(5599));
    }

    #[test]
    fn at_runs_once_a_day_and_catches_up() {
        let mut a = At::new(9, 30);
        assert!(!a.due(100, 9 * 60 + 29));
        assert!(a.due(100, 9 * 60 + 30));
        assert!(!a.due(100, 23 * 60), "not twice a day");
        assert!(!a.due(101, 9 * 60));
        assert!(a.due(101, 9 * 60 + 30));
        let mut late = At::new(3, 0);
        assert!(late.due(200, 11 * 60), "started after the time: runs now");
    }

    #[test]
    fn local_days_come_from_the_offset() {
        assert_eq!(local(0, 0), (0, 0));
        assert_eq!(local(86_399, 0), (0, 1439));
        assert_eq!(local(86_400, 0), (1, 0));
        assert_eq!(local(0, 8 * 3600), (0, 480), "Shanghai");
        assert_eq!(local(86_400, -5 * 3600), (0, 1140), "New York: still yesterday");
        assert_eq!(local(0, -5 * 3600), (0, 0), "before the epoch: clamped");
        assert_eq!(local(1_798_621_811, 3600), (20817, 610), "2026-12-30 10:10 in UTC+1");
    }

    #[test]
    fn a_day_once_ran_stays_done_across_a_restart() {
        let mut t = Timer::new(crate::rules::Trigger::At(3, 30), 0).unwrap();
        assert_eq!(t.day(), Some(u32::MAX));
        t.set_day(100);
        assert_eq!((t.day(), t.due(0, 100, 23 * 60)), (Some(100), false), "restored from the state: done for today");
        assert!(t.due(0, 101, 11 * 60));
        assert_eq!(Timer::new(crate::rules::Trigger::Every(60), 0).unwrap().day(), None);
    }

    #[test]
    fn the_machines_offset_is_a_sane_one() {
        let o = offset_secs();
        assert!((-12 * 3600..=14 * 3600 + 3600).contains(&o), "{o}");
    }
}
