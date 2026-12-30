//! Where a line is going: a least-squares fit of a drive's free space over the last day, and how long until the drive is full.
//! The slowly filling disk is the one nobody notices until it is too late. Pure: tested on its own.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// Change per hour: negative when the value falls.
    pub slope_per_h: f64,
    /// 0..1: how much of the data the line explains. Near 0 the data is noise.
    pub r2: f64,
    pub mean: f64,
    /// From the first to the last sample.
    pub span_h: f64,
}

/// The line through `(minute, value)` pairs, in any order. None with fewer than three, or when they span no time.
pub fn fit(series: &[(u32, f64)]) -> Option<Fit> {
    if series.len() < 3 {
        return None;
    }
    let t0 = series.iter().map(|s| s.0).min()? as f64;
    let (mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0);
    let mut last = t0;
    for &(m, y) in series {
        let x = (m as f64 - t0) / 60.0;
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
        last = last.max(m as f64);
    }
    let (n, span_h) = (series.len() as f64, (last - t0) / 60.0);
    if span_h <= 0.0 {
        return None;
    }
    let mean = sy / n;
    let (s_xx, s_xy) = (sxx - sx * sx / n, sxy - sx * sy / n);
    if s_xx.abs() < 1e-9 {
        return None;
    }
    let slope = s_xy / s_xx;
    // r² for a straight line is the square of the correlation; with no variation in y the line is flat and explains everything
    let ss_tot = series.iter().map(|&(_, y)| (y - mean) * (y - mean)).sum::<f64>();
    let r2 = if ss_tot < 1e-9 { 1.0 } else { (s_xy * s_xy) / (s_xx * ss_tot) };
    Some(Fit { slope_per_h: slope, r2: r2.clamp(0.0, 1.0), mean, span_h })
}

/// Hours until the fitted line takes `now` down to `target`. None when the line does not fall, or the target is behind it.
pub fn hours_to(f: &Fit, now: f64, target: f64) -> Option<f64> {
    if f.slope_per_h >= 0.0 || now <= target {
        return None;
    }
    Some((now - target) / -f.slope_per_h)
}

/// For every drive with at least twelve hours of readings: hours until its free space reaches `crit_mb` (or the share
/// `crit_pct` of its size, whichever is larger), when the fitted line of its last day is falling that way. Drives that are
/// not filling, or whose data is noise, are left out.
pub fn to_full(series: &crate::history::Series<crate::history::VolPoint>, drives: &std::collections::BTreeMap<char, crate::sample::Volume>, crit_pct: u8) -> std::collections::BTreeMap<char, f64> {
    let mut out = std::collections::BTreeMap::new();
    for (letter, v) in drives {
        // the last day of this drive's readings, oldest first
        let mut points: Vec<(u32, f64)> = series.items.iter().filter(|p| p.letter == *letter).rev().take(1440).map(|p| (p.minute, p.free_mb as f64)).collect();
        points.reverse();
        let (Some(first), Some(last)) = (points.first(), points.last()) else { continue };
        if last.0.saturating_sub(first.0) < 720 {
            continue; // less than twelve hours of readings: no trend yet
        }
        let Some(f) = fit(&points) else { continue };
        if f.r2 < 0.5 {
            continue; // noise
        }
        let line = ((v.total >> 20) as f64 * crit_pct as f64 / 100.0).max(crate::detect::CRIT_MB as f64); // in MB, like the readings
        if let Some(h) = hours_to(&f, last.1, line) {
            out.insert(*letter, h);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_line_falling_one_a_hour_is_found_exactly() {
        let s: Vec<(u32, f64)> = (0..25).map(|h| (h * 60, 1000.0 - h as f64)).collect();
        let f = fit(&s).unwrap();
        assert!((f.slope_per_h + 1.0).abs() < 1e-9 && (f.r2 - 1.0).abs() < 1e-9 && (f.span_h - 24.0).abs() < 1e-9);
        assert!((hours_to(&f, 1000.0, 100.0).unwrap() - 900.0).abs() < 1e-6);
        assert_eq!(hours_to(&f, 50.0, 100.0), None, "already past the target");
    }

    #[test]
    fn a_rising_or_flat_line_never_reaches_a_lower_target() {
        let up: Vec<(u32, f64)> = (0..10).map(|h| (h * 60, h as f64)).collect();
        assert_eq!(hours_to(&fit(&up).unwrap(), 10.0, 5.0), None);
        let flat: Vec<(u32, f64)> = (0..10).map(|h| (h * 60, 7.0)).collect();
        let f = fit(&flat).unwrap();
        assert!(f.slope_per_h.abs() < 1e-9 && (f.r2 - 1.0).abs() < 1e-9);
        assert_eq!(hours_to(&f, 7.0, 1.0), None);
    }

    #[test]
    fn noise_does_not_explain_itself() {
        let s = [(0, 5.0), (60, 9.0), (120, 4.0), (180, 10.0), (240, 5.5), (300, 8.5)];
        let f = fit(&s).unwrap();
        assert!(f.r2 < 0.5, "{f:?}");
        let shuffled = [(300, 8.5), (0, 5.0), (240, 5.5), (120, 4.0), (180, 10.0), (60, 9.0)];
        assert!((fit(&shuffled).unwrap().slope_per_h - f.slope_per_h).abs() < 1e-9, "the order of the samples does not matter");
    }

    #[test]
    fn too_little_data_has_no_line() {
        assert!(fit(&[]).is_none());
        assert!(fit(&[(0, 1.0), (60, 2.0)]).is_none());
        assert_eq!(fit(&[(5, 1.0), (5, 2.0), (5, 3.0)]), None, "no time span");
    }

    #[test]
    fn a_disk_filling_over_days() {
        // 20 GB free, losing 1.5 GB a day over the last 36 hours
        let s: Vec<(u32, f64)> = (0..=36).map(|h| (h * 60, 20_000.0 - 62.5 * h as f64)).collect();
        let f = fit(&s).unwrap();
        let hours = hours_to(&f, 20_000.0 - 62.5 * 36.0, 3_000.0).unwrap();
        assert!((hours - 236.0).abs() < 0.01, "{hours} hours");
    }

    #[test]
    fn drives_get_a_time_to_full_only_with_a_real_falling_day() {
        use crate::history::{Series, VolPoint};
        use crate::sample::Volume;
        use std::collections::BTreeMap;
        let mut s: Series<VolPoint> = Series::open(Path::new(""), 5000, b"BTLV", VolPoint::encode, VolPoint::decode, VolPoint::minute, VolPoint::lane).unwrap();
        for h in 0..=24 {
            s.push(VolPoint { minute: h * 60, letter: 'C', free_mb: 20_000 - h * 100 });
            s.push(VolPoint { minute: h * 60, letter: 'D', free_mb: 50_000 });
            if h >= 20 {
                s.push(VolPoint { minute: h * 60, letter: 'E', free_mb: 9000 - h * 10 });
            }
        }
        let drives = BTreeMap::from([('C', Volume { free: 17_600 << 20, total: 100_000 << 20 }), ('D', Volume { free: 50_000 << 20, total: 100_000 << 20 }), ('E', Volume { free: 8_000 << 20, total: 100_000 << 20 })]);
        let t = to_full(&s, &drives, 5);
        assert_eq!(t.keys().copied().collect::<Vec<_>>(), ['C'], "D is flat, E has too short a history");
        assert!((t[&'C'] - 126.0).abs() < 0.5, "{:?}", t[&'C']);
    }
}
