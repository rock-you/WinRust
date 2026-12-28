//! Font-metric card sizing, aligned button wrapping, and zero-drift hit-test geometry.

use super::card::CardFonts;
use super::icons::{action_label, clear_all_label};
use super::model::{CardAction, ToastCard, ToastSource, actions_for};
use super::place::s;
use super::*;

pub(crate) const PAD_X: i32 = 14;
pub(crate) const PAD_TOP: i32 = 12;
pub(crate) const PAD_BOT: i32 = 12;
pub(crate) const BADGE_SIZE: i32 = 32;
pub(crate) const ICON_GAP: i32 = 12;
pub(crate) const BTN_H: i32 = 28;
pub(crate) const BTN_GAP: i32 = 6;
pub(crate) const BTN_ROW_GAP: i32 = 6;
pub(crate) const BTN_PAD_X: i32 = 14;
pub(crate) const BTN_MIN_W: i32 = 58;
pub(crate) const FOLDER_BTN_W: i32 = 34;
pub(crate) const CLOSE_BTN: i32 = 24;
pub(crate) const TIME_CLOSE_GAP: i32 = 10;
pub(crate) const TITLE_TIME_GAP: i32 = 8;
pub(crate) const GAP_META_TITLE: i32 = 2;
pub(crate) const GAP_TITLE_BODY: i32 = 3;
pub(crate) const GAP_CONTENT_BTN: i32 = 10;
pub(crate) const THUMB_W: i32 = 112;
pub(crate) const THUMB_H: i32 = 66;
pub(crate) const CHIP_H: i32 = 26;
pub(crate) const CHIP_GAP: i32 = 4;

/// Pure vertical inputs produced by DirectWrite measurement (or deterministic test estimates).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CardMetrics {
    pub(crate) meta_h: i32,
    pub(crate) title_h: i32,
    pub(crate) body_h: i32,
    pub(crate) thumb_h: i32,
    pub(crate) btn_rows: i32,
    pub(crate) is_screenshot: bool,
}

/// Cached layout measurement shared across `stack_rects`, `draw_card_content`, and pointer hit-testing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CardMeasure {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) meta_h: i32,
    pub(crate) title_h: i32,
    pub(crate) body_h: i32,
    pub(crate) time_w: i32,
    pub(crate) btn_x: i32,
    pub(crate) btn_rows: i32,
    pub(crate) btn_widths: Vec<(CardAction, i32)>,
}

/// Shared horizontal action-row margin aligned flush with `PAD_X` across all notification providers.
pub(crate) fn btn_origin_x(_is_screenshot: bool, scale: f32) -> i32 {
    s(PAD_X, scale)
}

/// Computes exact compact card height from measured text heights and wrapped action rows (no countdown reservation).
pub(crate) fn compute_card_height(m: CardMetrics, scale: f32) -> i32 {
    let pad_top = s(PAD_TOP, scale);
    let content_h = if m.is_screenshot {
        let head = pad_top + m.title_h.max(s(22, scale));
        let mid = m.thumb_h.max(m.body_h);
        head + s(8, scale) + mid
    } else {
        let mut right = pad_top + m.meta_h + s(GAP_META_TITLE, scale) + m.title_h;
        if m.body_h > 0 {
            right += s(GAP_TITLE_BODY, scale) + m.body_h;
        }
        right.max(pad_top + s(BADGE_SIZE, scale))
    };
    let tail = if m.btn_rows > 0 {
        s(GAP_CONTENT_BTN, scale)
            + m.btn_rows * s(BTN_H, scale)
            + (m.btn_rows - 1) * s(BTN_ROW_GAP, scale)
            + s(PAD_BOT, scale)
    } else {
        s(PAD_BOT, scale)
    };
    (content_h + tail).max(s(56, scale))
}

/// Wraps action pills across rows inside `content_w` so long translated buttons never disappear.
pub(crate) fn layout_button_rows(content_w: i32, btn_widths: &[(CardAction, i32)], scale: f32) -> (Vec<(usize, i32, i32, CardAction)>, i32) {
    let avail = content_w.max(s(40, scale));
    let gap = s(BTN_GAP, scale);
    let mut rows = Vec::new();
    let (mut row, mut x) = (0usize, 0i32);
    for &(act, label_w) in btn_widths {
        if matches!(act, CardAction::Dismiss | CardAction::OpenCard) { continue; }
        let raw_w = if act == CardAction::OpenFolder {
            s(FOLDER_BTN_W, scale)
        } else {
            (label_w + s(BTN_PAD_X * 2, scale)).max(s(BTN_MIN_W, scale))
        };
        let bw = raw_w.min(avail);
        if x > 0 && x + bw > avail {
            row += 1;
            x = 0;
        }
        rows.push((row, x, bw, act));
        x += bw + gap;
    }
    let row_count = if rows.is_empty() { 0 } else { (row + 1) as i32 };
    (rows, row_count)
}

/// Pure character-count width estimate for unit tests and initial layout before a DC is available.
pub(crate) fn est_text_w(text: &str, px: i32, scale: f32) -> i32 {
    let units: f32 = text.chars().map(|c| {
        if c.is_ascii_whitespace() { 0.30 }
        else if c as u32 >= 0x2E80 { 1.0 }
        else if c.is_ascii_uppercase() { 0.66 }
        else if "ilIj1.,:;|!".contains(c) { 0.30 }
        else { 0.56 }
    }).sum();
    (units * px as f32 * scale.max(0.5)).ceil() as i32
}

fn est_wrap_lines(text: &str, avail_w: i32, px: i32, scale: f32, max_lines: i32) -> i32 {
    if text.is_empty() || avail_w <= 0 { return 0; }
    let mut lines = 0i32;
    for para in text.split('\n') {
        let pw = est_text_w(para, px, scale);
        lines += (pw.max(1) + avail_w - 1) / avail_w;
        if lines >= max_lines { return max_lines; }
    }
    lines.clamp(1, max_lines)
}

/// Deterministic content-based height estimate used in pure layout tests and fallback paths.
pub(crate) fn estimate_card_height(card: &ToastCard, width: i32, scale: f32) -> i32 {
    let pad_x = s(PAD_X, scale);
    let is_shot = card.source.is_screenshot();
    let max_body_lines = if card.expanded { 10 } else if is_shot { 4 } else { 3 };
    let text_w = if is_shot {
        (width - pad_x * 2 - s(THUMB_W, scale) - s(ICON_GAP, scale)).max(s(80, scale))
    } else {
        (width - pad_x * 2 - s(BADGE_SIZE, scale) - s(ICON_GAP, scale)).max(s(100, scale))
    };
    let title_w = if is_shot {
        (width - pad_x * 2 - s(22, scale) - s(CLOSE_BTN, scale) + s(4, scale) - s(TIME_CLOSE_GAP, scale) - s(52, scale)).max(s(80, scale))
    } else {
        text_w
    };
    let meta_h = s(16, scale);
    let title_lines = est_wrap_lines(&card.title, title_w, 14, scale, 2);
    let title_h = (title_lines * s(19, scale) + s(2, scale)).max(s(20, scale));
    let body_lines = est_wrap_lines(&card.body, text_w, 13, scale, max_body_lines);
    let body_h = if body_lines > 0 { body_lines * s(18, scale) + s(2, scale) } else { 0 };
    let acts = actions_for(card);
    let bw = est_btn_widths(card, &acts, scale);
    let btn_x = btn_origin_x(is_shot, scale);
    let btn_avail = (width - btn_x - pad_x).max(s(40, scale));
    let (_, btn_rows) = layout_button_rows(btn_avail, &bw, scale);
    compute_card_height(
        CardMetrics { meta_h, title_h, body_h, thumb_h: s(THUMB_H, scale), btn_rows, is_screenshot: is_shot },
        scale,
    )
}

/// Pure pill-button placement aligned at `btn_x` (shared verbatim by painting and hit-testing).
pub(crate) fn card_button_rects(card_rect: [i32; 4], btn_x: i32, btn_widths: &[(CardAction, i32)], scale: f32) -> Vec<([i32; 4], CardAction)> {
    let pad_x = s(PAD_X, scale);
    let close_sz = s(CLOSE_BTN, scale);
    let close_x = card_rect[2] - pad_x + s(4, scale) - close_sz;
    let close_y = card_rect[1] + s(PAD_TOP - 3, scale);
    let mut out = vec![([close_x, close_y, close_x + close_sz, close_y + close_sz], CardAction::Dismiss)];
    let content_w = (card_rect[2] - card_rect[0] - btn_x - pad_x).max(s(40, scale));
    let (placed, row_count) = layout_button_rows(content_w, btn_widths, scale);
    if row_count == 0 {
        return out;
    }
    let btn_h = s(BTN_H, scale);
    let row_gap = s(BTN_ROW_GAP, scale);
    let total_h = row_count * btn_h + (row_count - 1) * row_gap;
    let top0 = card_rect[3] - s(PAD_BOT, scale) - total_h;
    for (row, x_off, bw, act) in placed {
        let x = card_rect[0] + btn_x + x_off;
        let y = top0 + row as i32 * (btn_h + row_gap);
        out.push(([x, y, x + bw, y + btn_h], act));
    }
    out
}

pub(crate) fn est_btn_widths(card: &ToastCard, actions: &[CardAction], scale: f32) -> Vec<(CardAction, i32)> {
    actions.iter().map(|&act| {
        let w = if act == CardAction::OpenFolder { 0 } else { est_text_w(&action_label(act, card), 12, scale) };
        (act, w)
    }).collect()
}

#[cfg(test)]
pub(crate) fn card_buttons_for_card(card_rect: [i32; 4], card: &ToastCard, actions: &[CardAction], scale: f32) -> Vec<([i32; 4], CardAction)> {
    card_button_rects(card_rect, btn_origin_x(card.source.is_screenshot(), scale), &est_btn_widths(card, actions, scale), scale)
}

pub(crate) fn shot_thumb_rect_measured(card_rect: [i32; 4], title_h: i32, scale: f32) -> [i32; 4] {
    let pad_x = s(PAD_X, scale);
    let top = card_rect[1] + s(PAD_TOP, scale) + title_h.max(s(22, scale)) + s(8, scale);
    [card_rect[0] + pad_x, top, card_rect[0] + pad_x + s(THUMB_W, scale), top + s(THUMB_H, scale)]
}

pub(crate) fn clear_chip_width(scale: f32) -> i32 {
    (est_text_w(&clear_all_label(), 12, scale) + s(28, scale)).max(s(76, scale))
}

/// Measures actual card text heights and button label widths using DirectWrite (`IDWriteTextLayout`).
pub(crate) unsafe fn measure_card(dc: HDC, fonts: &CardFonts, card: &ToastCard, width: i32, scale: f32) -> CardMeasure {
    let pad_x = s(PAD_X, scale);
    let is_shot = matches!(card.source, ToastSource::ScreenshotAuto { .. } | ToastSource::ScreenshotSaved { .. });
    SelectObject(dc, fonts.meta);
    let (tw_raw, meta_raw_h) = winrust_common::dwrite::measure_text(dc, &card.time, 0, DT_SINGLELINE | DT_NOPREFIX);
    let time_w = tw_raw.max(if card.time.is_empty() { 0 } else { s(34, scale) });
    let meta_h = meta_raw_h.max(s(16, scale));

    let close_reserve = s(CLOSE_BTN, scale) - s(4, scale) + s(TIME_CLOSE_GAP, scale);
    let text_w = if is_shot {
        (width - pad_x * 2 - s(THUMB_W, scale) - s(ICON_GAP, scale)).max(s(80, scale))
    } else {
        (width - pad_x * 2 - s(BADGE_SIZE, scale) - s(ICON_GAP, scale)).max(s(100, scale))
    };
    let time_max = (width - pad_x * 2 - s(22, scale) - close_reserve - s(80, scale)).max(0);
    let time_w = time_w.min(time_max);
    let title_w = if is_shot {
        (width - pad_x * 2 - s(22, scale) - close_reserve - time_w - s(TITLE_TIME_GAP, scale)).max(s(80, scale))
    } else {
        text_w
    };

    SelectObject(dc, fonts.title);
    let (_, title_line_h) = winrust_common::dwrite::measure_text(dc, "Ag", 0, DT_SINGLELINE | DT_NOPREFIX);
    let (_, title_raw_h) = winrust_common::dwrite::measure_text(dc, &card.title, title_w, DT_WORDBREAK | DT_NOPREFIX);
    let title_h = title_raw_h.min(title_line_h.max(s(18, scale)) * 2).max(title_line_h.max(s(18, scale))) + s(2, scale);

    let body_h = if card.body.is_empty() {
        0
    } else {
        SelectObject(dc, fonts.body);
        let (_, body_line_h) = winrust_common::dwrite::measure_text(dc, "Ag", 0, DT_SINGLELINE | DT_NOPREFIX);
        let max_lines = if card.expanded { 10 } else if is_shot { 4 } else { 3 };
        let (_, body_raw_h) = winrust_common::dwrite::measure_text(dc, &card.body, text_w, DT_WORDBREAK | DT_NOPREFIX);
        let line_h = body_line_h.max(s(17, scale));
        body_raw_h.min(line_h * max_lines).max(line_h) + s(2, scale)
    };

    SelectObject(dc, fonts.btn);
    let acts = actions_for(card);
    let btn_widths: Vec<(CardAction, i32)> = acts.iter().map(|&act| {
        if act == CardAction::OpenFolder {
            (act, 0)
        } else {
            let lbl = action_label(act, card);
            let (bw, _) = winrust_common::dwrite::measure_text(dc, &lbl, 0, DT_SINGLELINE | DT_NOPREFIX);
            (act, bw)
        }
    }).collect();

    let btn_x = btn_origin_x(is_shot, scale);
    let (_, btn_rows) = layout_button_rows((width - btn_x - pad_x).max(s(40, scale)), &btn_widths, scale);
    let height = compute_card_height(
        CardMetrics { meta_h, title_h, body_h, thumb_h: s(THUMB_H, scale), btn_rows, is_screenshot: is_shot },
        scale,
    );
    CardMeasure { width, height, meta_h, title_h, body_h, time_w, btn_x, btn_rows, btn_widths }
}

pub(crate) fn fallback_measure(card: &ToastCard, width: i32, scale: f32) -> CardMeasure {
    let acts = actions_for(card);
    let btn_widths = est_btn_widths(card, &acts, scale);
    let height = estimate_card_height(card, width, scale);
    let is_shot = card.source.is_screenshot();
    let pad_x = s(PAD_X, scale);
    let btn_x = btn_origin_x(is_shot, scale);
    let (_, btn_rows) = layout_button_rows((width - btn_x - pad_x).max(s(40, scale)), &btn_widths, scale);
    let text_w = if is_shot { width - pad_x * 2 - s(THUMB_W, scale) - s(ICON_GAP, scale) } else { width - pad_x * 2 - s(BADGE_SIZE, scale) - s(ICON_GAP, scale) };
    let title_h = (est_wrap_lines(&card.title, text_w.max(s(80, scale)), 14, scale, 2) * s(19, scale) + s(2, scale)).max(s(20, scale));
    let body_h = if card.body.is_empty() { 0 } else { est_wrap_lines(&card.body, text_w.max(s(80, scale)), 13, scale, if card.expanded { 10 } else { 3 }) * s(18, scale) + s(2, scale) };
    CardMeasure { width, height, meta_h: s(16, scale), title_h, body_h, time_w: est_text_w(&card.time, 12, scale), btn_x, btn_rows, btn_widths }
}

pub(crate) fn measure_key(card: &ToastCard, width: i32, scale: f32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    card.uid.hash(&mut h);
    card.expanded.hash(&mut h);
    card.app.hash(&mut h);
    card.title.hash(&mut h);
    card.body.hash(&mut h);
    card.time.hash(&mut h);
    card.source.hash(&mut h);
    width.hash(&mut h);
    scale.to_bits().hash(&mut h);
    h.finish()
}
