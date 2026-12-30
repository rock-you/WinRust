//! The numbers of a day, for the model's review: what the vitals did, what the drives lost, who used the machine, what went
//! wrong. Pure: built from the minute points and the drive series, and from what the butler counted during the day.
use crate::history::{Point, VolPoint};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stat {
    pub n: u32,
    pub sum: u64,
    pub max: u8,
    samples: Vec<u8>,
}

impl Stat {
    pub fn push(&mut self, v: u8) {
        self.n += 1;
        self.sum += v as u64;
        self.max = self.max.max(v);
        self.samples.push(v);
    }

    fn pct(&self, p: usize) -> u8 {
        if self.samples.is_empty() {
            return 0;
        }
        let mut s = self.samples.clone();
        s.sort_unstable();
        s[(p * s.len() / 100).min(s.len() - 1)]
    }

    pub fn mean(&self) -> u8 {
        if self.n == 0 {
            return 0;
        }
        (self.sum / self.n as u64) as u8
    }

    pub fn p95(&self) -> u8 {
        self.pct(95)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Day {
    pub minutes: u32,
    pub cpu: Stat,
    pub mem: Stat,
    pub commit: Stat,
    pub net_in_mb: u64,
    pub net_out_mb: u64,
    /// Letter, megabytes lost over the day (negative when it grew), free now.
    pub drives: Vec<(char, i64, u32)>,
    /// Program name, processor-minutes over the day (its share summed over its processes).
    pub cpu_hogs: Vec<(String, f32)>,
    /// Program name, the largest private memory one of its processes reached.
    pub memory_hogs: Vec<(String, u32)>,
    /// `provider:id` of the errors and critical events of the day, and how many.
    pub events: BTreeMap<String, u32>,
    pub raised: u32,
    pub recovered: u32,
}

impl Day {
    /// From the last `points` (a day's worth) and the drive series.
    pub fn from(points: &[Point], drives: &BTreeMap<char, Vec<VolPoint>>) -> Day {
        let mut d = Day::default();
        let (mut in_kb, mut out_kb) = (0u64, 0u64);
        for p in points {
            d.minutes += 1;
            d.cpu.push(p.cpu);
            d.mem.push(p.mem);
            d.commit.push(p.commit);
            in_kb += p.net_in_kb as u64;
            out_kb += p.net_out_kb as u64;
        }
        d.net_in_mb = in_kb / 1024;
        d.net_out_mb = out_kb / 1024;
        for (letter, series) in drives {
            if let (Some(first), Some(last)) = (series.first(), series.last()) {
                d.drives.push((*letter, last.free_mb as i64 - first.free_mb as i64, last.free_mb));
            }
        }
        d
    }

    /// The day in a few lines, for the model.
    pub fn text(&self) -> String {
        let mut out = format!(
            "[day] {} min: cpu mean {}% p95 {}% max {}%; ram mean {}% p95 {}% max {}%; commit max {}%; net down {} MB up {} MB\n",
            self.minutes,
            self.cpu.mean(),
            self.cpu.p95(),
            self.cpu.max,
            self.mem.mean(),
            self.mem.p95(),
            self.mem.max,
            self.commit.max,
            self.net_in_mb,
            self.net_out_mb
        );
        if !self.drives.is_empty() {
            out.push_str("[drives] ");
            out.push_str(&self.drives.iter().map(|(l, delta, free)| format!("{l}: {} MB in 24 h, {free} MB free", if *delta >= 0 { format!("+{delta}") } else { delta.to_string() })).collect::<Vec<_>>().join("; "));
            out.push('\n');
        }
        if !self.cpu_hogs.is_empty() {
            out.push_str(&format!("[cpu today] {}\n", self.cpu_hogs.iter().map(|(n, m)| format!("{n} {m:.0} min")).collect::<Vec<_>>().join(", ")));
        }
        if !self.memory_hogs.is_empty() {
            out.push_str(&format!("[peak memory] {}\n", self.memory_hogs.iter().map(|(n, m)| format!("{n} {m} MB")).collect::<Vec<_>>().join(", ")));
        }
        if !self.events.is_empty() {
            out.push_str(&format!("[errors logged] {}\n", self.events.iter().map(|(k, n)| format!("{k} x{n}")).collect::<Vec<_>>().join(", ")));
        }
        out.push_str(&format!("[butler] {} alerts, {} recoveries\n", self.raised, self.recovered));
        out
    }
}

/// The day number (days since 1970-01-01) as a civil date. Howard Hinnant's algorithm.
pub fn civil(day: u64) -> (i64, u32, u32) {
    let z = day as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

/// 1 = Monday .. 7 = Sunday.
pub fn weekday(day: u64) -> u8 {
    ((day + 3) % 7 + 1) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(minute: u32, cpu: u8, mem: u8) -> Point {
        Point { minute, cpu, mem, commit: 50, net_in_kb: 1024, net_out_kb: 512 }
    }

    #[test]
    fn a_days_points_become_a_few_numbers() {
        let pts: Vec<Point> = (0..10).map(|i| p(i, (i * 10) as u8, 40 + i as u8)).collect();
        let drives = BTreeMap::from([('C', vec![VolPoint { minute: 0, letter: 'C', free_mb: 50_000 }, VolPoint { minute: 9, letter: 'C', free_mb: 49_000 }])]);
        let d = Day::from(&pts, &drives);
        assert_eq!(d.minutes, 10);
        assert_eq!((d.cpu.mean(), d.cpu.max, d.cpu.p95()), (45, 90, 90));
        assert_eq!((d.net_in_mb, d.net_out_mb), (10, 5));
        assert_eq!(d.drives, vec![('C', -1000, 49_000)]);
        let text = d.text();
        assert!(text.contains("cpu mean 45% p95 90% max 90%") && text.contains("C: -1000 MB in 24 h, 49000 MB free"), "{text}");
        assert!(text.ends_with("[butler] 0 alerts, 0 recoveries\n"));
        let empty = Day::default();
        assert_eq!((empty.cpu.mean(), empty.cpu.p95()), (0, 0));
    }

    #[test]
    fn a_growing_drive_shows_a_plus() {
        let drives = BTreeMap::from([('D', vec![VolPoint { minute: 0, letter: 'D', free_mb: 100 }, VolPoint { minute: 1, letter: 'D', free_mb: 150 }])]);
        assert!(Day::from(&[], &drives).text().contains("D: +50 MB in 24 h, 150 MB free"));
    }

    #[test]
    fn dates_come_out_of_day_numbers() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(19_723), (2024, 1, 1), "2024-02-29 was day 19782; New Year is 59 days earlier");
        assert_eq!(civil(20_817), (2026, 12, 30));
        assert_eq!(civil(19_782), (2024, 2, 29), "a leap day");
        assert_eq!((weekday(0), weekday(1), weekday(3), weekday(4), weekday(20_817)), (4, 5, 7, 1, 3), "1970-01-01 was a Thursday, 2026-12-30 a Wednesday");
    }
}
