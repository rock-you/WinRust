//! DirectWrite caret positioning and hit-testing on a single `IDWriteTextLayout`.

use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
use windows::core::BOOL;

use super::*;
use crate::dwrite::{FLAG_CENTER, FLAG_END_ELLIPSIS, FLAG_RIGHT, FLAG_SINGLELINE, FLAG_WORDBREAK};

fn single_line_flags(flags: u32) -> u32 {
    (flags & !(FLAG_CENTER | FLAG_RIGHT | FLAG_WORDBREAK | FLAG_END_ELLIPSIS)) | FLAG_SINGLELINE
}

fn char_byte_offset(text: &str, char_idx: usize) -> usize {
    text.char_indices().nth(char_idx).map_or(text.len(), |(b, _)| b)
}

fn char_to_utf16_offset(text: &str, char_idx: usize) -> usize {
    text[..char_byte_offset(text, char_idx)].encode_utf16().count()
}

fn utf16_to_char_offset(text: &str, utf16_idx: usize) -> usize {
    let mut acc = 0usize;
    for (ci, ch) in text.chars().enumerate() {
        let len = ch.len_utf16();
        if acc >= utf16_idx || acc + len > utf16_idx {
            return ci;
        }
        acc += len;
    }
    text.chars().count()
}

fn resolve_hit_test(text: &str, text_pos: u32, cluster_len: u32, is_trailing: bool) -> usize {
    let utf16 = if is_trailing {
        (text_pos as usize).saturating_add(cluster_len as usize)
    } else {
        text_pos as usize
    };
    utf16_to_char_offset(text, utf16)
}

/// Returns the horizontal pixel offset of the caret at `char_idx` (`0..=text.chars().count()`)
/// using the `HFONT` currently selected in `dc` via a single DirectWrite `IDWriteTextLayout`.
/// Falls back to GDI `DrawTextW(DT_CALCRECT)` if DirectWrite is unavailable.
///
/// # Safety
/// `dc` must be a valid Win32 device context for the duration of the call.
pub unsafe fn caret_x(dc: HDC, text: &str, char_idx: usize, flags: u32) -> i32 {
    if text.is_empty() || char_idx == 0 {
        return 0;
    }
    let norm_flags = single_line_flags(flags);
    let parsed = parse_flags(norm_flags);
    let utf16_pos = char_to_utf16_offset(text, char_idx);
    let measured = unsafe { active_font(dc) }.and_then(|spec| {
        let key = FormatKey::new(spec, parsed);
        let utf16: Vec<u16> = text.encode_utf16().collect();
        with_engine(|slot| {
            let eng = slot.as_mut()?;
            let fmt = unsafe { eng.format(key) }?.clone();
            let layout = unsafe { eng.dw.CreateTextLayout(&utf16, &fmt, 100_000.0, 100_000.0) }.ok()?;
            let pos = u32::try_from(utf16_pos).unwrap_or(u32::MAX);
            let mut px = 0.0f32;
            let mut py = 0.0f32;
            let mut htm = DWRITE_HIT_TEST_METRICS::default();
            unsafe { layout.HitTestTextPosition(pos, false, &mut px, &mut py, &mut htm) }.ok()?;
            Some(px.round().max(0.0) as i32)
        })
    });
    if let Some(x) = measured {
        return x;
    }

    // GDI fallback when DirectWrite is unavailable.
    let b = char_byte_offset(text, char_idx);
    let w: Vec<u16> = text[..b].encode_utf16().chain([0]).collect();
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { DrawTextW(dc, w.as_ptr(), -1, &mut r, norm_flags | DT_CALCRECT) };
    r.right
}

/// Maps a horizontal pixel offset `x` (relative to the text origin) to the nearest character
/// caret index (`0..=text.chars().count()`) via DirectWrite `IDWriteTextLayout::HitTestPoint`.
/// Falls back to GDI `DrawTextW(DT_CALCRECT)` midpoint scanning if DirectWrite is unavailable.
///
/// # Safety
/// `dc` must be a valid Win32 device context for the duration of the call.
pub unsafe fn hit_test_x(dc: HDC, text: &str, x: i32, flags: u32) -> usize {
    if text.is_empty() || x <= 0 {
        return 0;
    }
    let norm_flags = single_line_flags(flags);
    let parsed = parse_flags(norm_flags);
    let hit = unsafe { active_font(dc) }.and_then(|spec| {
        let key = FormatKey::new(spec, parsed);
        let utf16: Vec<u16> = text.encode_utf16().collect();
        with_engine(|slot| {
            let eng = slot.as_mut()?;
            let fmt = unsafe { eng.format(key) }?.clone();
            let layout = unsafe { eng.dw.CreateTextLayout(&utf16, &fmt, 100_000.0, 100_000.0) }.ok()?;
            let mut is_trailing = BOOL(0);
            let mut is_inside = BOOL(0);
            let mut htm = DWRITE_HIT_TEST_METRICS::default();
            unsafe { layout.HitTestPoint(x as f32, 0.0, &mut is_trailing, &mut is_inside, &mut htm) }.ok()?;
            Some(resolve_hit_test(text, htm.textPosition, htm.length, is_trailing.as_bool()))
        })
    });
    if let Some(ci) = hit {
        return ci;
    }

    // GDI fallback when DirectWrite is unavailable.
    let count = text.chars().count();
    let mut prev_w = 0;
    for i in 1..=count {
        let b = char_byte_offset(text, i);
        let w: Vec<u16> = text[..b].encode_utf16().chain([0]).collect();
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { DrawTextW(dc, w.as_ptr(), -1, &mut r, norm_flags | DT_CALCRECT) };
        if x < (prev_w + r.right) / 2 {
            return i - 1;
        }
        prev_w = r.right;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_and_utf16_offsets_handle_ascii_cyrillic_and_surrogate_pairs() {
        let s = "a Я 🚀 b";
        // Chars: 'a'(0, u16=1), ' '(1, u16=1), 'Я'(2, u16=1), ' '(3, u16=1), '🚀'(4, u16=2), ' '(5, u16=1), 'b'(6, u16=1)
        assert_eq!(char_to_utf16_offset(s, 0), 0);
        assert_eq!(char_to_utf16_offset(s, 4), 4);
        assert_eq!(char_to_utf16_offset(s, 5), 6);
        assert_eq!(char_to_utf16_offset(s, 7), 8);
        assert_eq!(char_to_utf16_offset(s, 99), 8);

        assert_eq!(utf16_to_char_offset(s, 0), 0);
        assert_eq!(utf16_to_char_offset(s, 4), 4);
        assert_eq!(utf16_to_char_offset(s, 5), 4); // mid-surrogate clamps to cluster start
        assert_eq!(utf16_to_char_offset(s, 6), 5);
        assert_eq!(utf16_to_char_offset(s, 8), 7);
        assert_eq!(utf16_to_char_offset(s, 99), 7);
    }

    #[test]
    fn resolve_hit_test_handles_leading_trailing_and_surrogate_clusters() {
        let s = "Hi 🚀!";
        // 'H'(0,len 1), 'i'(1,len 1), ' '(2,len 1), '🚀'(3,len 2), '!'(5,len 1)
        assert_eq!(resolve_hit_test(s, 0, 1, false), 0);
        assert_eq!(resolve_hit_test(s, 0, 1, true), 1);
        assert_eq!(resolve_hit_test(s, 2, 1, true), 3); // after space
        assert_eq!(resolve_hit_test(s, 3, 2, false), 3); // leading half of emoji
        assert_eq!(resolve_hit_test(s, 3, 2, true), 4); // trailing half of emoji
        assert_eq!(resolve_hit_test(s, 5, 1, true), 5); // past end
    }

    #[test]
    fn single_line_flags_strips_alignment_wrap_and_ellipsis() {
        let raw = FLAG_CENTER | FLAG_RIGHT | FLAG_WORDBREAK | FLAG_END_ELLIPSIS | 0x0800;
        let out = single_line_flags(raw);
        assert_eq!(out & (FLAG_CENTER | FLAG_RIGHT | FLAG_WORDBREAK | FLAG_END_ELLIPSIS), 0);
        assert_ne!(out & FLAG_SINGLELINE, 0);
        assert_ne!(out & 0x0800, 0);
    }
}
