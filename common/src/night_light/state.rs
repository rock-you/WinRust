//! The shared CloudStore envelope and the Windows Night Light on/off state.

// The outer CloudStore record contains a second compact binary record. Check both
// before editing: the length alone also matches unrelated or extended layouts.
pub(super) fn envelope(d: &[u8]) -> Option<&[u8]> {
    if !(27..=149).contains(&d.len())
        || d[..10] != [0x43, 0x42, 1, 0, 0x0a, 2, 1, 0, 0x2a, 6]
        || d[10..14].iter().any(|&b| b < 0x80) || !(1..0x80).contains(&d[14])
        || d[15..18] != [0x2a, 0x2b, 0x0e] || d[18] as usize != d.len() - 22
        || d[19..23] != [0x43, 0x42, 1, 0] || !d.ends_with(&[0; 4])
    {
        return None;
    }
    Some(&d[23..d.len() - 4])
}

// Windows stores Unix seconds as a base-128 varint. A drag can make
// several writes within one second, each two seconds ahead of the last.
pub(super) fn modified(d: &[u8]) -> u64 {
    d[10..15].iter().rev().fold(0u64, |n, b| (n << 7) | u64::from(b & 127))
}

pub(super) fn stamp(d: &mut [u8], now: u64, preview: bool) -> Option<()> {
    let mut next = now.max(modified(d) + 2);
    // Preview must also have room for its cleanup write.
    if next >= (1 << 35) - if preview { 2 } else { 0 } { return None; }
    for b in &mut d[10..14] {
        *b = next as u8 | 0x80;
        next >>= 7;
    }
    d[14] = next as u8;
    Some(())
}

pub(super) fn decode(d: &[u8]) -> Option<bool> {
    if !matches!(d.len(), 38 | 40 | 41 | 43) { return None; }
    envelope(d)?;
    let time = &d[d.len() - 15..d.len() - 4];
    if time[..2] != [0xc6, 0x14] || time[2..10].iter().any(|&b| b < 0x80) || !(1..0x80).contains(&time[10]) {
        return None;
    }
    // Scheduled transitions omit the manual marker.
    match &d[23..d.len() - 15] {
        [] | [0xd0, 0x0a, 2] => Some(false),
        [0x10, 0] | [0x10, 0, 0xd0, 0x0a, 2] => Some(true),
        _ => None,
    }
}

pub(super) fn switch(d: &mut Vec<u8>, on: bool, now: u64, minimum: u64) -> Option<()> {
    if decode(d)? == on {
        return Some(());
    }
    // Field 20 is the actual transition FILETIME, independent of the logical stamp.
    let mut ticks = now.checked_add(11_644_473_600)?.checked_mul(10_000_000)?;
    stamp(d, now.max(minimum), false)?;
    let end = d.len() - 4;
    for byte in &mut d[end - 9..end - 1] {
        *byte = ticks as u8 | 128;
        ticks >>= 7;
    }
    d[end - 1] = ticks as u8;
    let manual: &[u8] = if on { &[0x10, 0, 0xd0, 0x0a, 2] } else { &[0xd0, 0x0a, 2] };
    d.splice(23..d.len() - 15, manual.iter().copied());
    d[18] = (d.len() - 22) as u8;
    Some(())
}

#[cfg(test)]
pub(super) const OFF: [u8; 41] = [
    0x43, 0x42, 1, 0, 0x0a, 2, 1, 0, 0x2a, 6, 0x90, 0xa0, 0xb0, 0xc0, 6, 0x2a, 0x2b, 0x0e, 0x13,
    0x43, 0x42, 1, 0, 0xd0, 0x0a, 2, 0xc6, 0x14, 0x80, 0xa1, 0xba, 0xcf, 0xd2, 0xa0, 0xa4, 0xda, 1, 0, 0, 0, 0,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_toggle_preserves_the_record_and_is_idempotent() {
        let mut d = OFF.to_vec();
        assert_eq!(decode(&d), Some(false));
        switch(&mut d, true, 0, 0).unwrap();
        assert_eq!(decode(&d), Some(true));
        assert_eq!(&d[23..25], &[0x10, 0]);
        switch(&mut d, true, 0, 0).unwrap();
        switch(&mut d, false, 0, 0).unwrap();
        let mut expected = OFF;
        expected[10] += 4;
        assert_eq!(&d[..28], &expected[..28]);
        let time = d[28..37].iter().rev().fold(0u64, |n, b| (n << 7) | u64::from(b & 127));
        assert_eq!(time, 116_444_736_000_000_000);
    }

    #[test]
    fn scheduled_states_are_readable_and_clicks_are_manual() {
        for on in [true, false] {
            let mut d = OFF.to_vec();
            d.drain(23..26);
            if on { d.splice(23..23, [0x10, 0]); }
            d[18] = (d.len() - 22) as u8;
            assert_eq!(decode(&d), Some(on));
            switch(&mut d, !on, 0, 0).unwrap();
            assert_eq!(decode(&d), Some(!on));
            assert_eq!(d.len(), if on { 41 } else { 43 });
        }
    }

    #[test]
    fn unknown_records_are_untouched() {
        for n in 0..OFF.len() {
            assert_eq!(decode(&OFF[..n]), None);
        }
        let mut on = OFF.to_vec();
        switch(&mut on, true, 0, 0).unwrap();
        for i in [0, 9, 17, 18, 19, 23, 24, 25, 27, 28, 42] {
            let mut d = on.clone();
            d[i] ^= 1;
            let before = d.clone();
            assert!(switch(&mut d, false, 0, 0).is_none());
            assert_eq!(d, before);
        }
    }
}
