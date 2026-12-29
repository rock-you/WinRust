//! Input shared by the two owner-drawn store search boxes. Unicode WM_CHAR arrives in UTF-16 units.
pub(crate) fn edit(filter: &mut String, pending_high: &mut Option<u16>, unit: u32) -> bool {
    let ch = match unit {
        0xD800..=0xDBFF => {
            *pending_high = Some(unit as u16);
            return false;
        }
        0xDC00..=0xDFFF => pending_high.take().and_then(|high| {
            char::decode_utf16([high, unit as u16]).next().and_then(Result::ok)
        }),
        _ => {
            *pending_high = None;
            match unit {
                27 if filter.is_empty() => return true,
                27 => { filter.clear(); return false; }
                8 => { filter.pop(); return false; }
                c if c >= 32 => char::from_u32(c),
                _ => None,
            }
        }
    };
    if let Some(ch) = ch && filter.chars().count() < 40 {
        filter.push(ch);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(filter: &mut String, pending: &mut Option<u16>, text: &str) {
        for unit in text.encode_utf16() {
            assert!(!edit(filter, pending, unit as u32));
        }
    }

    #[test]
    fn supplementary_and_bmp_are_whole_characters() {
        let (mut filter, mut pending) = (String::new(), None);
        type_text(&mut filter, &mut pending, "普通𠀀😀");
        assert_eq!(filter, "普通𠀀😀");
        assert_eq!(pending, None);
        edit(&mut filter, &mut pending, 8);
        assert_eq!(filter, "普通𠀀");
        edit(&mut filter, &mut pending, 8);
        assert_eq!(filter, "普通");
    }

    #[test]
    fn limit_counts_scalars_not_utf16_units() {
        let (mut filter, mut pending) = ("a".repeat(39), None);
        type_text(&mut filter, &mut pending, "𠀀");
        assert_eq!(filter, format!("{}𠀀", "a".repeat(39)));
        type_text(&mut filter, &mut pending, "😀b");
        assert_eq!(filter.chars().count(), 40);
        assert_eq!(pending, None);
        edit(&mut filter, &mut pending, 8);
        type_text(&mut filter, &mut pending, "😀");
        assert!(filter.ends_with('😀'));
    }

    #[test]
    fn malformed_or_interrupted_pairs_do_not_leak() {
        let (mut filter, mut pending) = (String::new(), None);
        edit(&mut filter, &mut pending, 0xDC00);
        edit(&mut filter, &mut pending, 0xD840);
        type_text(&mut filter, &mut pending, "x");
        edit(&mut filter, &mut pending, 0xDC00);
        assert_eq!(filter, "x");
        edit(&mut filter, &mut pending, 0xD840);
        edit(&mut filter, &mut pending, 0xD83D);
        edit(&mut filter, &mut pending, 0xDE00);
        assert_eq!(filter, "x😀");
    }

    #[test]
    fn escape_and_backspace_clear_pending_input() {
        let (mut filter, mut pending) = ("a".to_string(), None);
        edit(&mut filter, &mut pending, 0xD840);
        assert!(!edit(&mut filter, &mut pending, 27));
        assert_eq!((filter.as_str(), pending), ("", None));
        edit(&mut filter, &mut pending, 0xDC00);
        assert!(edit(&mut filter, &mut pending, 27));
        type_text(&mut filter, &mut pending, "中");
        edit(&mut filter, &mut pending, 0xD840);
        edit(&mut filter, &mut pending, 8);
        edit(&mut filter, &mut pending, 0xDC00);
        assert_eq!((filter.as_str(), pending), ("", None));
    }

    #[test]
    fn pending_pair_is_local_to_each_search_box() {
        let (mut a, mut state_a) = (String::new(), None);
        let (mut b, mut state_b) = (String::new(), None);
        edit(&mut a, &mut state_a, 0xD840);
        edit(&mut b, &mut state_b, 0xDC00);
        assert!(b.is_empty());
        edit(&mut a, &mut state_a, 0xDC00);
        assert_eq!(a, "𠀀");
    }
}
