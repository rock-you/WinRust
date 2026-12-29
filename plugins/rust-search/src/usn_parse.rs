//! Bounds-checked walk over USN_RECORD_V2 buffers (the replies of FSCTL_ENUM_USN_DATA and
//! FSCTL_READ_USN_JOURNAL). The record length, name offset and name length arrive from the kernel or
//! a possibly corrupt on-disk journal, so every access is checked: a malformed record is skipped or
//! ends the walk, never a panic — the parse runs on the resident server's threads, where one would
//! poison the shared-index lock and take every later query down with it.

/// Calls f(frn, parent frn, reason, name) for each USN_RECORD_V2 in an ioctl reply (first 8 bytes = next cursor).
pub fn records(b: &[u8], mut f: impl FnMut(u64, u64, u32, String)) {
    let mut off = 8;
    while off + 60 <= b.len() {
        let r = &b[off..];
        let len = u32::from_le_bytes(r[0..4].try_into().unwrap()) as usize;
        if len < 60 || u16::from_le_bytes(r[4..6].try_into().unwrap()) != 2 {
            break; // a length that cannot hold the fixed header means the tail is garbage; only V2 (NTFS)
        }
        if off + len > b.len() {
            break; // a record straddling the end of this read: nothing sound follows it
        }
        let frn = u64::from_le_bytes(r[8..16].try_into().unwrap());
        let parent = u64::from_le_bytes(r[16..24].try_into().unwrap());
        let reason = u32::from_le_bytes(r[40..44].try_into().unwrap());
        let nlen = u16::from_le_bytes(r[56..58].try_into().unwrap()) as usize;
        let noff = u16::from_le_bytes(r[58..60].try_into().unwrap()) as usize;
        if noff < 60 || noff + nlen > len || nlen % 2 != 0 {
            off += len; // the name must land inside its own record; skip the record, keep walking
            continue;
        }
        let name: Vec<u16> = r[noff..noff + nlen].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        f(frn, parent, reason, String::from_utf16_lossy(&name));
        off += len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One well-formed V2 record holding `name`.
    fn rec(frn: u64, parent: u64, reason: u32, name: &str) -> Vec<u8> {
        let units: Vec<u16> = name.encode_utf16().collect();
        let len = 60 + units.len() * 2;
        let mut r = vec![0u8; len];
        r[0..4].copy_from_slice(&(len as u32).to_le_bytes());
        r[4..6].copy_from_slice(&2u16.to_le_bytes());
        r[8..16].copy_from_slice(&frn.to_le_bytes());
        r[16..24].copy_from_slice(&parent.to_le_bytes());
        r[40..44].copy_from_slice(&reason.to_le_bytes());
        r[56..58].copy_from_slice(&(units.len() as u16 * 2).to_le_bytes());
        r[58..60].copy_from_slice(&60u16.to_le_bytes());
        for (i, u) in units.iter().enumerate() {
            r[60 + i * 2..60 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        r
    }

    /// An ioctl reply as the parser sees it: the 8-byte cursor, then the records.
    fn buf(recs: &[&[u8]]) -> Vec<u8> {
        let mut b = vec![0u8; 8];
        for r in recs {
            b.extend_from_slice(r);
        }
        b
    }

    fn names(b: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        records(b, |_, _, _, n| out.push(n));
        out
    }

    #[test]
    fn parses_records_after_the_8_byte_cursor() {
        let (a, c) = (rec(1, 2, 3, "a.txt"), rec(4, 5, 6, "д long.name"));
        assert_eq!(names(&buf(&[&a, &c])), ["a.txt", "д long.name"]);
    }

    #[test]
    fn empty_and_short_buffers_give_nothing() {
        assert!(names(&[]).is_empty());
        assert!(names(&[0u8; 7]).is_empty());
        assert!(names(&buf(&[&[0u8; 59]])).is_empty()); // a record one byte short of its own header
    }

    #[test]
    fn zero_or_tiny_length_ends_the_walk() {
        let good = rec(1, 2, 0, "ok");
        let mut bad = rec(1, 2, 0, "lost");
        bad[0..4].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(names(&buf(&[&good, &bad])), ["ok"]);
        let mut bad = rec(1, 2, 0, "lost");
        bad[0..4].copy_from_slice(&8u32.to_le_bytes()); // len below the 60-byte fixed header
        assert_eq!(names(&buf(&[&good, &bad])), ["ok"]);
    }

    #[test]
    fn non_v2_version_ends_the_walk() {
        let good = rec(1, 2, 0, "ok");
        let mut bad = rec(1, 2, 0, "lost");
        bad[4..6].copy_from_slice(&3u16.to_le_bytes()); // not a V2 record
        assert_eq!(names(&buf(&[&good, &bad])), ["ok"]);
    }

    #[test]
    fn record_straddling_the_buffer_is_dropped() {
        let r = rec(1, 2, 0, "somewhat long name here");
        let cut = &r[..r.len() - 4]; // the tail is cut off by the end of the read
        assert_eq!(names(&buf(&[&r, cut])), ["somewhat long name here"]);
    }

    #[test]
    fn name_pointing_outside_its_record_is_skipped_but_the_walk_goes_on() {
        let kept = rec(3, 4, 0, "kept");
        let mut bad = rec(1, 2, 0, "hidden");
        bad[56..58].copy_from_slice(&(400u16).to_le_bytes()); // name length past the record end
        assert_eq!(names(&buf(&[&bad, &kept])), ["kept"]);
        let mut bad = rec(1, 2, 0, "x");
        bad[58..60].copy_from_slice(&30u16.to_le_bytes()); // name offset inside the fixed header
        assert_eq!(names(&buf(&[&bad, &kept])), ["kept"]);
        let mut bad = rec(1, 2, 0, "x");
        bad[56..58].copy_from_slice(&3u16.to_le_bytes()); // odd byte length of a UTF-16 name
        assert_eq!(names(&buf(&[&bad, &kept])), ["kept"]);
    }
}
