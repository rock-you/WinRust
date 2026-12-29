use super::*;
use std::{cell::RefCell, mem::size_of};
use crate::ui;
use windows_sys::Win32::UI::HiDpi::SystemParametersInfoForDpi;

// ---------- Native Icon Font & Per-Item Cached Shadowed Labels ----------

thread_local! {
    /// Last (custom UI face, primary-monitor DPI, label size) used for the desktop label font.
    /// A change to any of these invalidates the cached label bitmaps; the per-item monitor DPI is
    /// already part of `LabelKey` and must not clear the whole cache on every monitor switch.
    static FONT_KEY: RefCell<(String, u32, u32)> = const { RefCell::new((String::new(), 0, 0)) };
}

/// The cache key above: the face, the primary-monitor DPI the base font was normalised at
/// (`query_dpi`, the same value `SYS_FONT` is keyed on) and the user's label size. Deliberately not
/// the global DPI generation (#3837): a new window on a differently scaled monitor bumps that
/// generation without the desktop font changing, which used to clear every label bitmap.
fn font_key(face: &str, query_dpi: u32, label: u32) -> (String, u32, u32) {
    (face.to_string(), query_dpi, label)
}

/// Writes `face` into `lf.lfFaceName`, truncated to LOGFONT's 32-unit limit.
fn set_logfont_face(lf: &mut LOGFONTW, face: &str) {
    lf.lfFaceName = [0; 32];
    let u: Vec<u16> = face.encode_utf16().take(lf.lfFaceName.len() - 1).collect();
    lf.lfFaceName[..u.len()].copy_from_slice(&u);
}

/// The shell's icon title LOGFONT (`SPI_GETICONTITLELOGFONT`), normalised once to 96 DPI and then
/// scaled by the monitor's effective DPI and the user's label size. Keeping the system face, weight
/// and quality makes GDI hint the glyphs like Explorer's desktop labels; the DPI-derived height
/// keeps labels proportional to the icons on 100% / 200% / 250% screens (and across monitors with
/// different scaling) and preserves the display-scaled bounds in `desk_metrics::label_font_px`.
pub(crate) unsafe fn desktop_logfont_for_dpi(dpi: u32) -> LOGFONTW {
    label_logfont(dpi, ui::dpi_default())
}

unsafe fn label_logfont(dpi: u32, query_dpi: u32) -> LOGFONTW {
    let (mut lf, base_face) = SYS_FONT.with_borrow_mut(|slot| {
        if let Some((cached_dpi, face, lf)) = &*slot {
            if *cached_dpi == query_dpi { return (*lf, face.clone()); }
        }
        let mut lf: LOGFONTW = std::mem::zeroed();
        // After switching displays, the implicit system DPI can still be the old one. Request
        // the same DPI we divide by below, so the monitor scale is applied exactly once.
        let got = SystemParametersInfoForDpi(SPI_GETICONTITLELOGFONT, size_of::<LOGFONTW>() as u32, &mut lf as *mut _ as _, 0, query_dpi) != 0
            && lf.lfFaceName[0] != 0;
        let face = if got {
            let end = lf.lfFaceName.iter().position(|&c| c == 0).unwrap_or(lf.lfFaceName.len());
            let face = String::from_utf16_lossy(&lf.lfFaceName[..end]);
            if face.eq_ignore_ascii_case("Segoe UI") {
                winrust_common::style::system_font_substitute().map_or(face, str::to_string)
            } else {
                face
            }
        } else {
            String::new()
        };
        let face = if face.is_empty() { ui::ui_face().to_string() } else { face };
        let q = query_dpi as i32;
        let base_h = if got { (lf.lfHeight.abs() * 96 + q / 2) / q } else { 12 };
        lf.lfHeight = -base_h.clamp(9, 36); // 96-DPI character height, negative = the shell's sign
        if lf.lfWeight == 0 { lf.lfWeight = 400; }
        set_logfont_face(&mut lf, &face);
        *slot = Some((query_dpi, face.clone(), lf));
        (lf, face)
    });
    let face = match winrust_common::style::custom_ui_font() {
        Some(custom) if custom != base_face => {
            set_logfont_face(&mut lf, &custom);
            custom
        }
        _ => base_face,
    };
    let label = crate::desktop_label_size();
    let scale = dpi.max(96) as f32 / 96.0;
    let physical = (lf.lfHeight.abs() as f32 * scale).round() as i32;
    let h = crate::desk_metrics::label_font_px(physical, scale).round() as i32;
    lf.lfHeight = -crate::desk_metrics::scaled_label_px(h, label).clamp(9, 96);
    let key = font_key(&face, query_dpi, label);
    let changed = FONT_KEY.with_borrow_mut(|prev| { if *prev == key { false } else { *prev = key; true } });
    if changed { LABELS.with_borrow_mut(|m| m.clear()); }
    lf
}

pub(super) unsafe fn desktop_logfont() -> LOGFONTW { desktop_logfont_for_dpi(ui::dpi_default()) }

pub(crate) unsafe fn clear_font_cache() {
    FONT_KEY.with_borrow_mut(|prev| *prev = (String::new(), 0, 0));
}

/// Physical label font height at the primary monitor's DPI (shared with the fences).
pub(crate) unsafe fn label_font_px() -> f32 { desktop_logfont().lfHeight.abs() as f32 }
/// Physical label font height for a monitor at `dpi` (used per desktop item).
pub(crate) unsafe fn label_font_px_for_dpi(dpi: u32) -> f32 { desktop_logfont_for_dpi(dpi).lfHeight.abs() as f32 }

/// Builds fallback family names for GDI+ when Windows' `ChooseFontW` returns a subfamily name
/// (e.g. `"Segoe UI Variable Text"` -> `["Segoe UI Variable Text", "Segoe UI Variable"]`).
#[cfg(test)]
pub(super) fn font_family_candidates(face: &str) -> Vec<String> {
    const SUFFIXES: [&str; 11] = [
        " ExtraLight", " ExtraBold", " SemiBold", " Semibold", " Variable",
        " Regular", " Display", " Medium", " Light", " Black", " Bold",
    ];
    let mut out = vec![face.trim().to_string()];
    for s in [" Text", " Thin"].into_iter().chain(SUFFIXES) {
        let current = out.clone();
        for item in current {
            if let Some(base) = item.strip_suffix(s).map(str::trim).filter(|b| !b.is_empty()) {
                if !out.iter().any(|x| x.eq_ignore_ascii_case(base)) {
                    out.push(base.to_string());
                }
            }
        }
    }
    out
}

/// Scripts that break between characters: CJK ideographs, kana, Hangul and full-width forms.
fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0x20000..=0x3FFFF)
}

/// Splits a label into break units, like Explorer's icon view: each CJK character can be a line
/// on its own, runs of other characters stay together as one word, and whitespace only marks a
/// break between two units (it is not shown at the start of a line).
fn split_atoms(text: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut cur = String::new();
    let mut spaced = false;
    for c in text.chars() {
        if c.is_whitespace() {
            if !cur.is_empty() { out.push((std::mem::take(&mut cur), spaced)); }
            spaced = true;
        } else if is_cjk(c) {
            if !cur.is_empty() { out.push((std::mem::take(&mut cur), spaced)); spaced = false; }
            out.push((c.to_string(), spaced));
            spaced = false;
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() { out.push((cur, spaced)); }
    out
}

/// One line of a wrapped desktop label/rename text, with its UTF-16 range in the original string (the
/// whitespace dropped at a line break lies before `start` and belongs to no line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WrapLine { pub text: String, pub start: usize, pub end: usize }

struct Atom { s: String, spaced: bool, start: usize, end: usize }

fn split_atoms_utf16(text: &str) -> Vec<Atom> {
    let mut out: Vec<Atom> = Vec::new();
    let (mut cur, mut cur_start, mut spaced, mut pos) = (String::new(), 0usize, false, 0usize);
    for c in text.chars() {
        let l = c.len_utf16();
        if c.is_whitespace() {
            if !cur.is_empty() {
                let s = std::mem::take(&mut cur);
                out.push(Atom { s, spaced, start: cur_start, end: pos });
            }
            spaced = true;
        } else if is_cjk(c) {
            if !cur.is_empty() {
                let s = std::mem::take(&mut cur);
                out.push(Atom { s, spaced, start: cur_start, end: pos });
                spaced = false;
            }
            out.push(Atom { s: c.to_string(), spaced, start: pos, end: pos + l });
            spaced = false;
        } else {
            if cur.is_empty() { cur_start = pos; }
            cur.push(c);
        }
        pos += l;
    }
    if !cur.is_empty() { out.push(Atom { s: cur, spaced, start: cur_start, end: pos }); }
    out
}

/// Wraps `text` into as many lines as it needs (no ellipsis), keeping each line's UTF-16 range so a
/// rename box can put its caret and selection on the same characters the labels are drawn with.
pub(super) fn wrap_lines_ranges(text: &str, max_w: i32, measure: &dyn Fn(&str) -> i32) -> Vec<WrapLine> {
    let atoms = split_atoms_utf16(text);
    let mut lines: Vec<WrapLine> = Vec::new();
    let (mut i, mut consumed) = (0usize, 0usize);
    while i < atoms.len() {
        let a = &atoms[i];
        let start = a.start + a.s[..consumed].encode_utf16().count();
        let (mut line, mut line_end) = (String::new(), start);
        while i < atoms.len() {
            let atom = &atoms[i];
            let word = &atom.s[consumed..];
            let sep = if line.is_empty() { "" } else if atom.spaced && consumed == 0 { " " } else { "" };
            let cand = format!("{line}{sep}{word}");
            if measure(&cand) <= max_w {
                line = cand;
                line_end = atom.end;
                i += 1;
                consumed = 0;
                continue;
            }
            if line.is_empty() {
                let mut piece = String::new();
                let mut used_u16 = 0usize;
                for ch in word.chars() {
                    let mut cand = piece.clone();
                    cand.push(ch);
                    if measure(&cand) > max_w && !piece.is_empty() { break; }
                    piece = cand;
                    used_u16 += ch.len_utf16();
                }
                let base = atom.start + atom.s[..consumed].encode_utf16().count();
                consumed += piece.len();
                line = piece;
                line_end = base + used_u16;
                if consumed == atom.s.len() { i += 1; consumed = 0; }
            }
            break;
        }
        if line.is_empty() && i < atoms.len() { // a single glyph wider than the box: take it anyway
            let atom = &atoms[i];
            let ch = atom.s[consumed..].chars().next().unwrap();
            consumed += ch.len_utf8();
            line_end = atom.start + atom.s[..consumed].encode_utf16().count();
            line.push(ch);
            if consumed == atom.s.len() { i += 1; consumed = 0; }
        }
        lines.push(WrapLine { text: line, start, end: line_end });
    }
    if lines.is_empty() { lines.push(WrapLine { text: String::new(), start: 0, end: 0 }); }
    lines
}

/// Wraps a label into at most `max_lines` lines no wider than `max_w` (measured with `measure`).
/// A word wider than the line is cut at a character; whenever the label does not fit, the last
/// line is shortened and ends with `…`, the way the desktop shows long names.
pub(crate) fn wrap_label(text: &str, max_w: i32, max_lines: usize, measure: &dyn Fn(&str) -> i32) -> Vec<String> {
    let atoms = split_atoms(text);
    let max_lines = max_lines.max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut i = 0;
    let mut consumed = 0;
    while i < atoms.len() && lines.len() < max_lines {
        let mut line = String::new();
        while i < atoms.len() {
            let (ref atom, spaced) = atoms[i];
            let word = &atom[consumed..];
            let sep = if line.is_empty() { "" } else if spaced && consumed == 0 { " " } else { "" };
            let cand = format!("{line}{sep}{word}");
            let cw = measure(&cand);
            if cw <= max_w { line = cand; i += 1; consumed = 0; continue; }
            if line.is_empty() {
                let mut piece = String::new();
                for ch in word.chars() {
                    let mut cand = piece.clone();
                    cand.push(ch);
                    if measure(&cand) > max_w && !piece.is_empty() { break; }
                    piece = cand;
                }
                consumed += piece.len();
                line = piece;
                if consumed == atom.len() { i += 1; consumed = 0; }
            }
            break;
        }
        lines.push(line);
    }
    let clipped = i < atoms.len();
    if lines.is_empty() { lines.push(String::new()); }
    if clipped {
        if let Some(last) = lines.last_mut() {
            let ell = "\u{2026}";
            while !last.is_empty() && measure(&format!("{last}{ell}")) > max_w { last.pop(); }
            last.push_str(ell);
        }
    }
    lines
}

/// Usable label width inside the desktop's square-proportioned icon tile. Other icon surfaces (the fences on the
/// desktop) use this same rule so their wrapping breaks at the same words as the desktop labels.
pub(crate) fn label_max_width(icon_px: i32, cell_w: i32) -> i32 { label_width(icon_px, cell_w, ui::sc(10), ui::sc(4)) }

/// `label_max_width` with the rim of the cell and the side padding of the tile in px: they follow the monitor's scale.
pub(super) fn label_width(icon_px: i32, cell_w: i32, rim: i32, pad_x: i32) -> i32 {
    let max_w = (icon_px + (icon_px * 11) / 10).max(icon_px + 34);
    let min_w = icon_px + 26;
    let tile_w = (cell_w - rim).min(max_w).max(min_w).min(cell_w.max(min_w));
    (tile_w - pad_x * 2).max(24)
}

#[cfg(test)]
mod dpi_tests {
    use super::*;

    fn stored_font_key() -> (String, u32, u32) {
        FONT_KEY.with_borrow(|k| k.clone())
    }

    #[test]
    fn primary_dpi_switch_does_not_scale_a_label_twice() {
        unsafe {
            let normal = label_logfont(96, 96).lfHeight;
            let other_primary = label_logfont(96, 192).lfHeight;
            assert!((normal - other_primary).abs() <= 1);
            assert_eq!(label_logfont(96, 96).lfHeight, normal);
        }
    }

    #[test]
    fn label_font_scales_with_monitor_dpi_and_invalidates_cache() {
        unsafe {
            super::super::label::clear_label_cache();
            assert!(SYS_FONT.with_borrow(|s| s.is_none()), "clearing the cache must drop the system font");
            let h96 = desktop_logfont_for_dpi(96).lfHeight.abs();
            let key = stored_font_key();
            assert_eq!(key.1, crate::ui::dpi_default(), "the key holds the primary-monitor DPI the base font was normalised at");
            let h192 = desktop_logfont_for_dpi(192).lfHeight.abs();
            let h240 = desktop_logfont_for_dpi(240).lfHeight.abs();
            assert_eq!(stored_font_key(), key, "per-item monitor DPI must not thrash the global label cache");
            assert!((h192 - h96 * 2).abs() <= 1, "200% must double the 100% label height: {h96} -> {h192}");
            assert!((h240 - h96 * 5 / 2).abs() <= 1, "250% must be 2.5x the 100% label height: {h96} -> {h240}");
            clear_font_cache();
            assert_eq!(stored_font_key().0, "");
            assert!(SYS_FONT.with_borrow(|s| s.is_some()), "base font stays valid until clear_label_cache");
        }
    }

    #[test]
    fn font_key_depends_on_face_query_dpi_and_label_only() {
        let key = font_key("Segoe UI", 96, 2);
        assert_eq!(key, font_key("Segoe UI", 96, 2));
        assert_ne!(key, font_key("Consolas", 96, 2), "another face must invalidate");
        assert_ne!(key, font_key("Segoe UI", 192, 2), "a primary-monitor DPI change must invalidate");
        assert_ne!(key, font_key("Segoe UI", 96, 3), "another label size must invalidate");
    }

    #[test]
    fn set_dpi_bumps_generation_only_when_dpi_changes() {
        crate::ui::set_dpi(192);
        let before = crate::ui::dpi_gen();
        crate::ui::set_dpi(192);
        assert_eq!(crate::ui::dpi_gen(), before, "same DPI again (a new window on the same monitor) must not bump");
        crate::ui::set_dpi(96);
        assert_eq!(crate::ui::dpi_gen(), before + 1, "a real DPI change must bump");
        crate::ui::set_dpi(192); // back where this thread started, as far as the scale goes
    }
}
