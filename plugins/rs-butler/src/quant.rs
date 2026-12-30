//! The machine's own normal: for every hour of the week, the last few readings of a value and their 95th percentile. A value far
//! above what this hour usually sees is a finding even when it is far below any fixed threshold (a backup at three in the
//! morning, a miner behind a game launcher). Pure: tested on its own.

/// Monday 00:00 is bucket 0, Sunday 23:00 is 167.
pub const BUCKETS: usize = 7 * 24;
/// Readings kept per bucket: with one a minute, the last four Mondays of the nine o'clock hour.
pub const KEPT: usize = 24;
/// A bucket says nothing until it has seen this many readings (about as many weeks).
pub const MIN_SEEN: usize = 6;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Quant {
    buf: Vec<u16>,
    at: [u8; BUCKETS],
    n: [u8; BUCKETS],
}

impl Default for Quant {
    fn default() -> Self {
        Self::new()
    }
}

impl Quant {
    pub fn new() -> Self {
        Self { buf: vec![0; BUCKETS * KEPT], at: [0; BUCKETS], n: [0; BUCKETS] }
    }

    pub fn push(&mut self, bucket: usize, v: u16) {
        if bucket >= BUCKETS {
            return;
        }
        self.buf[bucket * KEPT + self.at[bucket] as usize] = v;
        self.at[bucket] = (self.at[bucket] + 1) % KEPT as u8;
        self.n[bucket] = self.n[bucket].saturating_add(1).min(KEPT as u8);
    }

    fn sorted(&self, bucket: usize) -> Vec<u16> {
        if bucket >= BUCKETS {
            return Vec::new();
        }
        let n = self.n[bucket] as usize;
        let mut v: Vec<u16> = self.buf[bucket * KEPT..bucket * KEPT + n].to_vec();
        v.sort_unstable();
        v
    }

    /// The 95th percentile of the bucket, once it has enough readings (the index is `ceil(0.95 n) - 1`).
    pub fn p95(&self, bucket: usize) -> Option<u16> {
        let v = self.sorted(bucket);
        (v.len() >= MIN_SEEN).then(|| v[(95 * v.len()).div_ceil(100) - 1])
    }

    /// Whether `v` is well above the bucket's 95th percentile: by `margin_abs`, or by `margin_rel` of the percentile, whichever is larger.
    pub fn above(&self, bucket: usize, v: u16, margin_abs: u16, margin_rel: f32) -> bool {
        let Some(p) = self.p95(bucket) else { return false };
        let limit = p as f32 + (margin_abs as f32).max(p as f32 * margin_rel);
        v as f32 > limit
    }
}

/// The bucket of a local minute count (minutes since 1970-01-01, by the machine's clock). That day was a Thursday.
pub fn bucket(local_minute: u64) -> usize {
    ((local_minute / 60 + 24 * 3) % BUCKETS as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buckets_go_round_the_week_from_monday() {
        assert_eq!(bucket(0), 3 * 24, "the epoch began on a Thursday, at 00:00");
        assert_eq!(bucket(60), 3 * 24 + 1);
        assert_eq!(bucket(4 * 1440), 0, "the next Monday");
        assert_eq!(bucket(7 * 1440 + 23 * 60), 3 * 24 + 23, "Thursday 23:00");
        assert_eq!(bucket(10 * 1440 + 23 * 60), 167, "Sunday 23:00");
        assert_eq!(bucket(8 * 1440), 4 * 24, "Friday");
    }

    #[test]
    fn a_percentile_needs_enough_readings() {
        let mut q = Quant::new();
        for i in 0..MIN_SEEN - 1 {
            q.push(5, 10);
            assert_eq!(q.p95(5), None, "{i}");
        }
        q.push(5, 10);
        assert_eq!(q.p95(5), Some(10));
        assert_eq!(q.p95(BUCKETS), None);
        assert!(!q.above(BUCKETS, 100, 0, 0.0));
    }

    #[test]
    fn the_ninety_fifth_percentile_ignores_the_odd_spike() {
        let mut q = Quant::new();
        for _ in 0..23 {
            q.push(1, 20);
        }
        q.push(1, 100);
        assert_eq!(q.p95(1), Some(20));
        for _ in 0..23 {
            q.push(2, 20);
        }
        q.push(2, 100);
        q.push(2, 100);
        assert_eq!(q.p95(2), Some(100), "two spikes out of 24 are more than 5%");
    }

    #[test]
    fn only_the_last_readings_count() {
        let mut q = Quant::new();
        for i in 0..KEPT * 2 {
            q.push(9, if i < KEPT { 90 } else { 10 });
        }
        assert_eq!(q.sorted(9).len(), KEPT);
        assert_eq!(q.p95(9), Some(10));
    }

    #[test]
    fn above_takes_the_larger_of_the_two_margins() {
        let mut q = Quant::new();
        for _ in 0..10 {
            q.push(3, 10);
        }
        assert!(!q.above(3, 20, 15, 0.5), "20 is within 15 of 10");
        assert!(q.above(3, 26, 15, 0.5), "26 is past 10 + 15");
        assert!(!q.above(3, 26, 15, 2.0), "26 is within 200% of 10");
        assert!(q.above(3, 31, 15, 2.0));
    }
}
