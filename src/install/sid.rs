//! The text of a Win32 SID ("S-1-5-21-…") from the bytes Windows stores it in. Pure: also a test target (std only).

/// Decodes a SID as Windows lays one out in memory: 1 byte revision, 1 byte sub-authority count,
/// 6 bytes identifier authority big-endian, then `count` sub-authorities as little-endian u32.
/// The caller guarantees the buffer covers all of it; a `SECURITY_MAX_SID_SIZE` buffer always does.
pub(crate) fn sid_text(sid: &[u8]) -> String {
    let (revision, count) = (sid[0], sid[1] as usize);
    let mut authority = 0u64;
    for &b in &sid[2..8] {
        authority = authority << 8 | b as u64;
    }
    let mut s = format!("S-{revision}-{authority}");
    for chunk in sid[8..].chunks_exact(4).take(count) {
        let v = u32::from_le_bytes(chunk.try_into().unwrap());
        s.push('-');
        s.push_str(&v.to_string());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SID buffer the way Windows writes one: revision, count, authority big-endian, sub-authorities little-endian.
    fn sid(revision: u8, authority: u64, subs: &[u32]) -> Vec<u8> {
        let mut v = vec![revision, subs.len() as u8];
        v.extend_from_slice(&authority.to_be_bytes()[2..]);
        for s in subs {
            v.extend_from_slice(&s.to_le_bytes());
        }
        v
    }

    /// The exact bytes GetTokenInformation and LookupAccountNameW hand back for two well-known SIDs.
    #[test]
    fn golden_bytes() {
        assert_eq!(sid_text(&[0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x12, 0x00, 0x00, 0x00]), "S-1-5-18");
        assert_eq!(
            sid_text(&[0x01, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x20, 0x00, 0x00, 0x00, 0x20, 0x02, 0x00, 0x00]),
            "S-1-5-32-544"
        );
    }

    #[test]
    fn service_and_group_sids() {
        assert_eq!(sid_text(&sid(1, 5, &[18])), "S-1-5-18"); // SYSTEM
        assert_eq!(sid_text(&sid(1, 5, &[19])), "S-1-5-19"); // LOCAL SERVICE
        assert_eq!(sid_text(&sid(1, 5, &[20])), "S-1-5-20"); // NETWORK SERVICE
        assert_eq!(sid_text(&sid(1, 5, &[32, 544])), "S-1-5-32-544"); // Administrators
        assert_eq!(sid_text(&sid(1, 5, &[32, 545])), "S-1-5-32-545"); // Users
    }

    #[test]
    fn user_sid() {
        assert_eq!(
            sid_text(&sid(1, 5, &[21, 2424999217, 72997243, 2763689804, 1006])),
            "S-1-5-21-2424999217-72997243-2763689804-1006"
        );
    }

    #[test]
    fn authority_is_big_endian() {
        assert_eq!(sid_text(&sid(1, 0x010203040506, &[])), "S-1-1108152157446");
    }

    #[test]
    fn subauthorities_are_little_endian() {
        assert_eq!(sid_text(&sid(1, 5, &[0x12345678])), "S-1-5-305419896");
        assert_eq!(sid_text(&sid(1, 5, &[u32::MAX])), "S-1-5-4294967295");
    }

    #[test]
    fn short_and_empty_sids() {
        assert_eq!(sid_text(&sid(1, 5, &[])), "S-1-5");
        assert_eq!(sid_text(&sid(1, 0, &[])), "S-1-0");
    }

    #[test]
    fn padded_buffer_reads_only_the_real_sid() {
        // name_sid hands over a SECURITY_MAX_SID_SIZE buffer: zeros past the real SID must not leak into the text.
        let mut v = vec![0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x12, 0x00, 0x00, 0x00];
        v.resize(68, 0);
        assert_eq!(sid_text(&v), "S-1-5-18");
    }
}
