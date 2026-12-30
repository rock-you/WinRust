//! Windows Night Light settings, separate from the on/off record. Only change
//! fields 40 (Kelvin) and 70 (preview) and the envelope, never the schedule.
use super::state::{envelope, stamp};

pub(super) fn kelvin(percent: u32) -> u32 {
    6500 - 53 * percent.min(100)
}

pub fn fraction(k: u32) -> f32 {
    (6500 - k.clamp(1200, 6500)) as f32 / 5300.0
}

// Bond CompactBinary omits zero hours and minutes, including at midnight.
fn time(bytes: &[u8], id: u8) -> Option<&[u8]> {
    let mut rest = bytes.strip_prefix(&[0xca, id])?;
    if let [0x0e, 0..=23, tail @ ..] = rest { rest = tail; }
    if let [0x2e, 0..=59, tail @ ..] = rest { rest = tail; }
    rest.strip_prefix(&[0])
}

struct Fields {
    offset: usize,
    temperature: Option<u32>,
    preview: Option<bool>,
}

fn fields(d: &[u8]) -> Option<Fields> {
    let mut rest = envelope(d)?;
    if let [2, 0..=1, tail @ ..] = rest { rest = tail; }
    if let [0xc2, 10, 0..=1, tail @ ..] = rest { rest = tail; }
    rest = time(time(rest, 20)?, 30)?;
    let offset = d.len() - 4 - rest.len();
    let k = if let [0xcf, 40, lo @ 128..=255, hi @ 1..=127, tail @ ..] = rest {
        let raw = u32::from(lo & 127) | (u32::from(*hi) << 7);
        if raw & 1 != 0 || !(2400..=13000).contains(&raw) { return None; }
        rest = tail;
        Some(raw / 2)
    } else {
        None // 6500 K is the default
    };
    let tail = time(time(rest, 50)?, 60)?;
    let preview = match tail {
        [] => None,
        [0xc2, 70, flag @ 0..=1] => Some(*flag == 1),
        _ => return None,
    };
    Some(Fields { offset, temperature: k, preview })
}

pub(super) fn scheduled(d: &[u8]) -> Option<bool> {
    fields(d)?;
    Some(d[23..].starts_with(&[2, 1]))
}

pub(super) fn read(d: &[u8]) -> Option<u32> {
    Some(fields(d)?.temperature.unwrap_or(6500))
}

pub(super) fn previewing(d: &[u8]) -> Option<bool> {
    Some(fields(d)?.preview == Some(true))
}

pub(super) fn edit(d: &mut Vec<u8>, k: u32, preview: bool, now: u64) -> Option<bool> {
    let fields = fields(d)?;
    if !(1200..=6500).contains(&k) { return None; }
    let change = fields.temperature.unwrap_or(6500) != k;
    if !change && fields.preview.unwrap_or(false) == preview { return Some(false); }
    stamp(d, now, preview)?;
    let end = d.len() - 4;
    if preview && fields.preview.is_none() {
        d.splice(end..end, [0xc2, 70, 1]);
    } else if !preview && fields.preview == Some(true) {
        d.drain(end - 3..end);
    } else if fields.preview.is_some() {
        d[end - 1] = u8::from(preview);
    }
    if change {
        let end = fields.offset + if fields.temperature.is_some() { 4 } else { 0 };
        d.splice(fields.offset..end, [0xcf, 40, (k * 2) as u8 | 0x80, (k >> 6) as u8]);
    }
    d[18] = (d.len() - 22) as u8;
    Some(true)
}

#[cfg(test)]
pub(super) const MAX: &[u8] = &[
    0x43, 0x42, 1, 0, 10, 2, 1, 0, 42, 6, 0x94, 0xdf, 0xc3, 0xd9, 6, 42, 43, 14, 25, 0x43, 0x42, 1, 0,
    0xca, 20, 14, 21, 0, 0xca, 30, 14, 7, 0, 0xcf, 40, 0xe0, 0x12, 0xca, 50, 0, 0xca, 60, 0, 0, 0, 0, 0,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_levels_round_trip_and_preserve_schedule() {
        let mut d = MAX.to_vec();
        assert_eq!(read(&d), Some(1200));
        assert_eq!(scheduled(&d), Some(false));
        assert_eq!(edit(&mut d, 1200, false, 0), Some(false));
        assert_eq!(d, MAX);
        d.splice(23..23, [2, 1, 0xc2, 10, 0]);
        d.splice(32..32, [0x2e, 30]);
        d[18] += 7;
        assert_eq!(scheduled(&d), Some(true));
        let before = d.clone();
        for level in 0..=100 {
            assert_eq!(edit(&mut d, kelvin(level), false, 0), Some(true));
            assert_eq!(read(&d), Some(kelvin(level)));
        }
        assert_eq!(&d[15..], &before[15..]);
        assert_eq!((kelvin(0), kelvin(50), kelvin(100)), (6500, 3850, 1200));
    }

    #[test]
    fn omitted_temperature_and_timestamp_carry() {
        let mut d = MAX.to_vec();
        d.drain(33..37);
        d[18] -= 4;
        d[10] = 0xff;
        assert_eq!(read(&d), Some(6500));
        assert_eq!(edit(&mut d, 1200, false, 0), Some(true));
        assert_eq!(&d[10..12], &[0x81, 0xe0]);
        assert_eq!(&d[15..], &MAX[15..]);
    }

    #[test]
    fn rapid_preview_including_same_temperature_and_non_step_kelvin() {
        let mut d = MAX.to_vec();
        for (v, k) in [(100, 1200), (0, 6500), (25, 5175), (50, 3850), (75, 2525), (100, 1200)] {
            assert_eq!(edit(&mut d, kelvin(v), true, 0), Some(true));
            assert_eq!(read(&d), Some(k));
            assert_eq!(previewing(&d), Some(true));
            assert_eq!(&d[d.len() - 7..], &[0xc2, 70, 1, 0, 0, 0, 0]);
            assert_eq!(edit(&mut d, k, true, 0), Some(false));
        }
        assert_eq!(edit(&mut d, 1200, false, 0), Some(true));
        assert_eq!(&d[15..], &MAX[15..]);
        assert_eq!(d[10], MAX[10] + 14);
        edit(&mut d, 2500, false, 0).unwrap();
        assert_eq!(read(&d), Some(2500));
        assert_eq!(previewing(&d), Some(false));
        d.splice(43..43, [0xc2, 70, 2]);
        d[18] += 3;
        assert_eq!(edit(&mut d, 3000, true, 0), None);
    }

    #[test]
    fn malformed_data_is_left_alone() {
        let mut full = MAX.to_vec();
        full[10..15].copy_from_slice(&[0xfd, 0xff, 0xff, 0xff, 127]);
        let before = full.clone();
        assert_eq!(edit(&mut full, 2500, true, 0), None);
        assert_eq!(full, before);
        for n in 0..MAX.len() { assert_eq!(read(&MAX[..n]), None); }
        for (i, b) in [(0, 1), (18, 32), (26, 24), (33, 0), (35, 1), (35, 0xe1), (36, 127), (38, 60), (45, 1)] {
            let mut d = MAX.to_vec();
            d[i] = b;
            let before = d.clone();
            assert_eq!(edit(&mut d, 2500, true, 0), None);
            assert_eq!(d, before);
        }
    }
}
