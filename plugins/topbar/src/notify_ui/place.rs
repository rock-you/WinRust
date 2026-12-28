//! Pure adaptive layout geometry for notification cards across Standard and Floating/Compact modes,
//! Left/Right floating dock endpoints, insufficient-space fallbacks, multi-monitor clamping, and DPI scales.

use super::anim::CardShape;
use super::measure::{CHIP_GAP, CHIP_H, clear_chip_width};
use super::model::MAX_VISIBLE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarEdge { Bottom, Top, Left, Right }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PresentMode { Standard, Floating }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotifySide { Right, Left }

pub(crate) fn notify_side_from_opt(v: u32) -> NotifySide {
    if v == 1 { NotifySide::Left } else { NotifySide::Right }
}

pub(crate) fn mode_for(mac_dock: bool, dock: bool, fit_content: bool, float_dock: bool) -> PresentMode {
    if mac_dock || dock || fit_content || float_dock { PresentMode::Floating } else { PresentMode::Standard }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct AnchorInput {
    pub(crate) mon: [i32; 4],
    pub(crate) work: [i32; 4],
    pub(crate) bar: [i32; 4],
    pub(crate) bar_visible: bool,
    pub(crate) edge: BarEdge,
    pub(crate) mode: PresentMode,
    pub(crate) side: NotifySide,
    pub(crate) scale: f32,
    pub(crate) square: bool,
    pub(crate) dock_r: f32,
}

/// Continuous rounded transition anchor between a horizontal dock endpoint and an emerging card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DockBridge {
    pub(crate) edge_x: f32,
    pub(crate) cy: f32,
    pub(crate) dock_h: f32,
    pub(crate) dock_r: f32,
    pub(crate) right_side: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CardSlot {
    pub(crate) target: [i32; 4],
    pub(crate) target_shape: CardShape,
    pub(crate) seed: CardShape,
    pub(crate) anchor: (f32, f32),
    pub(crate) bridge: Option<DockBridge>,
    pub(crate) fallback_stacked: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StackLayout {
    pub(crate) bounds: [i32; 4],
    pub(crate) cards: Vec<CardSlot>,
    pub(crate) chip: Option<[i32; 4]>,
    pub(crate) chip_clear: Option<[i32; 4]>,
}

pub(crate) fn s(v: i32, scale: f32) -> i32 {
    (v as f32 * scale.max(0.5)).round() as i32
}

pub(crate) fn card_width(work_w: i32, scale: f32) -> i32 {
    let margin = s(14, scale);
    let max_avail = (work_w - margin * 2).max(s(220, scale));
    s(364, scale).min(max_avail)
}

/// Computes how many active (non-leaving) cards fit while keeping every `leaving` card's
/// height reserved so simultaneous dismissal and promotion never overlap inside `stack_rects`.
pub(crate) fn fit_active_with_leaving(work: [i32; 4], items: &[(i32, bool)], scale: f32, has_overflow: bool) -> usize {
    if items.is_empty() {
        return 0;
    }
    let margin = s(14, scale);
    let gap = s(10, scale);
    let chip_reserve = s(CHIP_H, scale) + s(CHIP_GAP, scale);
    let avail = (work[3] - work[1] - margin * 2).max(0);
    let mut leaving_count = 0usize;
    let mut used = 0i32;
    let mut active_heights = Vec::new();
    for &(raw_h, leaving) in items {
        let h = raw_h.max(s(56, scale));
        if leaving {
            used += if leaving_count == 0 { h } else { gap + h };
            leaving_count += 1;
        } else {
            active_heights.push(h);
        }
    }
    let mut fit = 0usize;
    let min_one = usize::from(leaving_count == 0 && work[3] - work[1] > s(80, scale));
    let total_cards = items.len();
    for (i, &h) in active_heights.iter().enumerate() {
        if leaving_count + fit >= MAX_VISIBLE {
            break;
        }
        let next_used = if used == 0 { h } else { used + gap + h };
        let need_chip = has_overflow || (i + 1 < active_heights.len()) || (total_cards > MAX_VISIBLE);
        let total = next_used + if need_chip { chip_reserve } else { 0 };
        if total > avail {
            return if fit == 0 { min_one } else { fit };
        }
        used = next_used;
        fit += 1;
    }
    fit.max(min_one)
}

/// Computes how many leading cards fit in `work` using cumulative measured heights (no leaving cards).
#[cfg(any(test, feature = "notify-preview"))]
pub(crate) fn fit_visible_count(work: [i32; 4], heights: &[i32], scale: f32, has_overflow: bool) -> usize {
    let items: Vec<(i32, bool)> = heights.iter().map(|&h| (h, false)).collect();
    fit_active_with_leaving(work, &items, scale, has_overflow)
}

fn clamp_x(x: i32, w: i32, area: [i32; 4], margin: i32) -> i32 {
    let lo = area[0] + margin;
    let hi = (area[2] - margin - w).max(lo);
    x.clamp(lo, hi)
}

fn clamp_y(y: i32, h: i32, area: [i32; 4], margin: i32) -> i32 {
    let lo = area[1] + margin;
    let hi = (area[3] - margin - h).max(lo);
    y.clamp(lo, hi)
}

fn dock_ref(input: &AnchorInput) -> [i32; 4] {
    if input.bar_visible && input.bar[2] > input.bar[0] && input.bar[3] > input.bar[1] {
        input.bar
    } else {
        match input.edge {
            BarEdge::Bottom => [input.mon[0], input.mon[3], input.mon[2], input.mon[3]],
            BarEdge::Top => [input.mon[0], input.mon[1], input.mon[2], input.mon[1]],
            BarEdge::Left => [input.mon[0], input.mon[1], input.mon[0], input.mon[3]],
            BarEdge::Right => [input.mon[2], input.mon[1], input.mon[2], input.mon[3]],
        }
    }
}

struct Plan {
    target_x: i32,
    upward: bool,
    anchor_y: i32,
    anchor: (f32, f32),
    clamp_area: [i32; 4],
    fallback_stacked: bool,
    horiz_from_dock: bool,
    dock_edge_x: f32,
    dock_h: f32,
}

fn plan_layout(input: &AnchorInput, w: i32, margin: i32, gap: i32) -> Plan {
    let work = input.work;
    let ref_r = dock_ref(input);
    let dock_h = (ref_r[3] - ref_r[1]).max(0) as f32;
    if input.mode == PresentMode::Standard {
        let right_side = input.side == NotifySide::Right;
        let upward = input.edge != BarEdge::Top;
        let anchor_y = if upward { work[3] - margin } else { work[1] + margin };
        let target_x = clamp_x(if right_side { work[2] - margin - w } else { work[0] + margin }, w, work, margin);
        return Plan { target_x, upward, anchor_y, anchor: (f32::from(right_side), 0.5), clamp_area: work, fallback_stacked: false, horiz_from_dock: false, dock_edge_x: 0.0, dock_h };
    }
    match input.edge {
        BarEdge::Bottom | BarEdge::Top => {
            let (is_bottom, right_side) = (input.edge == BarEdge::Bottom, input.side == NotifySide::Right);
            let has_room = input.bar_visible && if right_side { ref_r[2] + gap + w <= work[2] - margin } else { ref_r[0] - gap - w >= work[0] + margin };
            if has_room {
                let target_x = if right_side { ref_r[2] + gap } else { ref_r[0] - gap - w };
                let anchor_y = if is_bottom { ref_r[3].clamp(input.mon[1] + margin, input.mon[3]) } else { ref_r[1].clamp(input.mon[1], input.mon[3] - margin) };
                let dock_edge_x = if right_side { ref_r[2] as f32 } else { ref_r[0] as f32 };
                Plan { target_x, upward: is_bottom, anchor_y, anchor: (f32::from(!right_side), f32::from(is_bottom)), clamp_area: input.mon, fallback_stacked: false, horiz_from_dock: true, dock_edge_x, dock_h }
            } else {
                let raw_x = if !input.bar_visible { if right_side { work[2] - margin - w } else { work[0] + margin } } else if right_side { ref_r[2] - w } else { ref_r[0] };
                let anchor_y = if is_bottom { (ref_r[1] - gap).min(work[3] - margin) } else { (ref_r[3] + gap).max(work[1] + margin) };
                Plan { target_x: clamp_x(raw_x, w, work, margin), upward: is_bottom, anchor_y, anchor: (f32::from(right_side), f32::from(is_bottom)), clamp_area: work, fallback_stacked: input.bar_visible, horiz_from_dock: false, dock_edge_x: if right_side { ref_r[2] as f32 } else { ref_r[0] as f32 }, dock_h }
            }
        }
        BarEdge::Left => Plan { target_x: clamp_x((ref_r[2] + gap).max(work[0] + margin), w, work, margin), upward: true, anchor_y: work[3] - margin, anchor: (0.0, 0.5), clamp_area: work, fallback_stacked: false, horiz_from_dock: false, dock_edge_x: ref_r[2] as f32, dock_h },
        BarEdge::Right => Plan { target_x: clamp_x((ref_r[0] - gap - w).min(work[2] - margin - w), w, work, margin), upward: true, anchor_y: work[3] - margin, anchor: (1.0, 0.5), clamp_area: work, fallback_stacked: false, horiz_from_dock: false, dock_edge_x: ref_r[0] as f32, dock_h },
    }
}

/// Computes target rectangles, anchor points, emergence seeds, and continuous dock bridges (`heights[0]` is newest).
pub(crate) fn stack_rects(input: &AnchorInput, heights: &[i32], overflow: usize) -> StackLayout {
    let scale = input.scale.max(0.5);
    let margin = s(14, scale);
    let gap = s(10, scale);
    let work = input.work;
    let w = card_width(work[2] - work[0], scale);
    let chip_h = if overflow > 0 { s(CHIP_H, scale) } else { 0 };
    let chip_gap = s(CHIP_GAP, scale);
    let target_r = if input.square { 0.0 } else { 14.0 * scale };
    let plan = plan_layout(input, w, margin, gap);

    let mut cards = Vec::with_capacity(heights.len());
    let mut cur_y = plan.anchor_y;
    for (idx, &raw_h) in heights.iter().enumerate() {
        let h = raw_h.max(s(56, scale));
        let top = if plan.upward {
            let t = clamp_y(cur_y - h, h, plan.clamp_area, if plan.horiz_from_dock && idx == 0 { 0 } else { margin });
            cur_y = t - gap;
            t
        } else {
            let t = clamp_y(cur_y, h, plan.clamp_area, if plan.horiz_from_dock && idx == 0 { 0 } else { margin });
            cur_y = t + h + gap;
            t
        };
        let target = [plan.target_x, top, plan.target_x + w, top + h];
        let target_shape = CardShape { x: plan.target_x as f32, y: top as f32, w: w as f32, h: h as f32, r: target_r };
        let (seed, bridge) = if input.mode == PresentMode::Standard {
            let sx = if input.side == NotifySide::Right { (work[2] + margin) as f32 } else { (work[0] - w - margin) as f32 };
            (CardShape { x: sx, y: top as f32, w: w as f32, h: h as f32, r: target_r }, None)
        } else if plan.horiz_from_dock {
            let right_side = input.side == NotifySide::Right;
            let sw = (24.0 * scale).max(14.0);
            let sh = plan.dock_h.max(24.0 * scale).min(h as f32);
            let sr = if input.square { 0.0 } else { sh * 0.5 };
            let sy = if plan.upward { (top + h) as f32 - sh } else { top as f32 };
            let sx = if right_side { plan.dock_edge_x } else { plan.dock_edge_x - sw };
            let bridge = (idx == 0).then_some(DockBridge { edge_x: plan.dock_edge_x, cy: sy + sh * 0.5, dock_h: sh, dock_r: if input.square { 0.0 } else { input.dock_r.min(sh * 0.5) }, right_side });
            (CardShape { x: sx, y: sy, w: sw, h: sh, r: sr }, bridge)
        } else {
            let sw = (108.0 * scale).min((w as f32).max(56.0 * scale));
            let sh = (16.0 * scale).max(10.0);
            let sr = if input.square { 0.0 } else { sh * 0.5 };
            let sx = match input.edge {
                BarEdge::Bottom | BarEdge::Top if input.side == NotifySide::Right => (plan.target_x + w) as f32 - sw,
                BarEdge::Bottom | BarEdge::Top => plan.target_x as f32,
                BarEdge::Left => plan.dock_edge_x - sh * 0.5,
                BarEdge::Right => plan.dock_edge_x - sh * 0.5,
            };
            let sy = match input.edge {
                BarEdge::Bottom => plan.anchor_y as f32 + gap as f32 * 0.5 - sh * 0.5,
                BarEdge::Top => plan.anchor_y as f32 - gap as f32 * 0.5 - sh * 0.5,
                _ => (top + h / 2) as f32 - sh * 0.5,
            };
            (CardShape { x: sx, y: sy, w: sw, h: sh, r: sr }, None)
        };
        cards.push(CardSlot { target, target_shape, seed, anchor: plan.anchor, bridge, fallback_stacked: plan.fallback_stacked });
    }

    let (chip, chip_clear) = if overflow > 0 {
        let base_y = if plan.upward { cur_y + gap - chip_gap } else { cur_y - gap + chip_gap };
        let ct = if plan.upward { clamp_y(base_y - chip_h, chip_h, plan.clamp_area, margin) } else { clamp_y(base_y, chip_h, plan.clamp_area, margin) };
        let full = [plan.target_x, ct, plan.target_x + w, ct + chip_h];
        let cw = clear_chip_width(scale).min(w / 2);
        (Some(full), Some([full[2] - cw, ct, full[2], ct + chip_h]))
    } else {
        (None, None)
    };

    let shadow = s(18, scale);
    let mut b = cards.first().map(|c| c.target).or(chip).unwrap_or([plan.target_x, plan.anchor_y, plan.target_x + w, plan.anchor_y]);
    for slot in &cards {
        b[0] = b[0].min(slot.target[0]).min(slot.seed.x.floor() as i32);
        b[1] = b[1].min(slot.target[1]).min(slot.seed.y.floor() as i32);
        b[2] = b[2].max(slot.target[2]).max((slot.seed.x + slot.seed.w).ceil() as i32);
        b[3] = b[3].max(slot.target[3]).max((slot.seed.y + slot.seed.h).ceil() as i32);
        if let Some(br) = slot.bridge {
            let reach = (br.dock_r + 12.0 * scale).ceil() as i32;
            b[0] = b[0].min(br.edge_x.floor() as i32 - if br.right_side { reach } else { 0 });
            b[2] = b[2].max(br.edge_x.ceil() as i32 + if br.right_side { 0 } else { reach });
        }
    }
    if let Some(c) = chip {
        b[0] = b[0].min(c[0]);
        b[1] = b[1].min(c[1]);
        b[2] = b[2].max(c[2]);
        b[3] = b[3].max(c[3]);
    }
    let pad_side = if input.mode == PresentMode::Standard { s(48, scale) } else { s(16, scale) } + shadow;
    let clip_x0 = if input.mode == PresentMode::Standard { input.work[0] } else { input.mon[0] };
    let clip_x1 = if input.mode == PresentMode::Standard { input.work[2] } else { input.mon[2] };
    let bounds = [
        (b[0] - pad_side).max(clip_x0),
        (b[1] - shadow - s(14, scale)).max(input.mon[1]),
        (b[2] + pad_side).min(clip_x1),
        (b[3] + shadow + s(8, scale)).min(input.mon[3]),
    ];
    StackLayout { bounds, cards, chip, chip_clear }
}

/// Exact screen-space content origin rectangle shared by both the renderer and pointer hit-testing.
pub(crate) fn content_rect_for_frame(shape: CardShape, anchor: (f32, f32), target: [i32; 4]) -> [i32; 4] {
    let tw = (target[2] - target[0]).max(1);
    let th = (target[3] - target[1]).max(1);
    let ox = (shape.x + shape.w * anchor.0 - tw as f32 * anchor.0).round() as i32;
    let oy = (shape.y + shape.h * anchor.1 - th as f32 * anchor.1).round() as i32;
    [ox, oy, ox + tw, oy + th]
}
