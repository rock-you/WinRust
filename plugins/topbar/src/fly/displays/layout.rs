//! Pure geometry and hit-test rectangles for the display brightness flyout.

use super::super::*;

pub(in crate::fly) const W: i32 = 360;
pub(in crate::fly) const MASTER_TOP: i32 = 58;
pub(in crate::fly) const MASTER_H: i32 = 82;
pub(in crate::fly) const CARD_TOP: i32 = MASTER_TOP + MASTER_H + 10;
pub(in crate::fly) const ROW_H: i32 = 62;
pub(in crate::fly) const CARD_PAD: i32 = 4;
pub(in crate::fly) const EMPTY_H: i32 = 64;
pub(in crate::fly) const MAX_VISIBLE: usize = 5;
pub(in crate::fly) const FOOT_GAP: i32 = 8;
pub(in crate::fly) const FOOT_H: i32 = 44;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::fly) struct Metrics {
    pub rows_h: i32,
    pub content_h: i32,
    pub max_scroll: i32,
    pub panel_h: i32,
}

fn available_logical_h() -> i32 {
    let room = BAR_ROOM.get();
    if room <= 0 {
        return 0;
    }
    (room as f32 / SCALE.get().max(0.5)).floor() as i32
}

pub(in crate::fly) fn metrics(count: usize, max_h: i32) -> Metrics {
    let content_h = if count == 0 { EMPTY_H } else { ROW_H * count as i32 + CARD_PAD * 2 };
    let cap_by_rows = ROW_H * MAX_VISIBLE as i32 + CARD_PAD * 2;
    let fixed_h = CARD_TOP + FOOT_GAP + FOOT_H;
    let max_vp = if max_h > 0 {
        cap_by_rows.min((max_h - fixed_h).max(0))
    } else {
        cap_by_rows.max(EMPTY_H)
    };
    let rows_h = content_h.min(max_vp);
    let max_scroll = (content_h - rows_h).max(0);
    let panel_h = if max_h > 0 { (fixed_h + rows_h).min(max_h) } else { fixed_h + rows_h };
    Metrics { rows_h, content_h, max_scroll, panel_h }
}

pub(in crate::fly) fn current_metrics() -> Metrics {
    metrics(super::DISPLAYS.with_borrow(Vec::len), available_logical_h())
}

pub(in crate::fly) fn size() -> (i32, i32) {
    (W, current_metrics().panel_h)
}

pub(in crate::fly) fn clamp_scroll(scroll: i32, max_scroll: i32) -> i32 {
    scroll.clamp(0, max_scroll.max(0))
}

pub(in crate::fly) fn row_y(index: usize, scroll: i32) -> (i32, i32) {
    let top = CARD_TOP + CARD_PAD + index as i32 * ROW_H - scroll;
    (top, top + ROW_H)
}

fn clip_v(l: i32, t: i32, rr: i32, b: i32, vp_top: i32, vp_bot: i32) -> Option<RECT> {
    let ct = t.max(vp_top);
    let cb = b.min(vp_bot);
    (cb > ct).then(|| r(l, ct, rr, cb))
}

pub(in crate::fly) fn rects() -> Vec<(RECT, Act)> {
    let m = current_metrics();
    let h = m.panel_h;
    let mut v = Vec::new();
    if super::BACK.get() {
        v.push((r(W - 46, 13, W - 14, 45), Act::BrightBack));
    }
    if h > FOOT_H {
        v.push((r(12, h - FOOT_H, W - 12, h - 8), Act::Settings("ms-settings:display")));
    }
    if super::super::BRIGHT.get() >= 0 {
        v.push((r(22, MASTER_TOP + 34, W - 22, MASTER_TOP + 74), Act::BrightSlide));
    }
    let vp_top = CARD_TOP;
    let vp_bot = CARD_TOP + m.rows_h;
    let scroll = clamp_scroll(super::SCROLL.get(), m.max_scroll);
    let pad_r = if m.max_scroll > 0 { 26 } else { 22 };
    super::DISPLAYS.with_borrow(|ds| {
        for (i, d) in ds.iter().enumerate() {
            let (rt, rb) = row_y(i, scroll);
            if rb <= vp_top || rt >= vp_bot {
                continue;
            }
            if let Some(rc) = clip_v(22, rt + 28, W - pad_r, rt + 60, vp_top, vp_bot) {
                v.push((rc, Act::DisplaySlide(d.id)));
            }
        }
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fly::displays::Display;

    fn display(id: isize, name: &str, kind: Option<bool>, level: i32) -> Display {
        Display { id, name: name.into(), kind, level, sort_x: id as i32, sort_y: 0 }
    }

    #[test]
    fn metrics_grow_up_to_five_rows_then_scroll() {
        let m2 = metrics(2, 0);
        assert_eq!(m2.rows_h, 2 * ROW_H + CARD_PAD * 2);
        assert_eq!(m2.max_scroll, 0);
        let m8 = metrics(8, 0);
        assert_eq!(m8.rows_h, MAX_VISIBLE as i32 * ROW_H + CARD_PAD * 2);
        assert_eq!(m8.max_scroll, 3 * ROW_H);
        let short = metrics(4, 180);
        assert_eq!(short.panel_h, 180);
        assert!(short.max_scroll > 0);
    }

    #[test]
    fn rects_place_one_slider_per_display() {
        let prev = super::super::DISPLAYS.with_borrow(|ds| ds.clone());
        let prev_b = super::super::BRIGHT.replace(50);
        super::super::DISPLAYS.with_borrow_mut(|ds| {
            *ds = vec![display(11, "Built-in", Some(true), 50), display(22, "Q27G4", Some(false), 80)];
        });
        super::super::SCROLL.set(0);
        let rs = rects();
        let master = rs.iter().find(|(_, a)| *a == Act::BrightSlide).unwrap().0;
        let a = rs.iter().find(|(_, a)| *a == Act::DisplaySlide(11)).unwrap().0;
        let b = rs.iter().find(|(_, a)| *a == Act::DisplaySlide(22)).unwrap().0;
        assert!(master.top < a.top);
        assert!(b.top >= a.bottom);
        assert_eq!(a.left, 22);
        assert_eq!(a.right, W - 22);
        super::super::DISPLAYS.with_borrow_mut(|ds| *ds = prev);
        super::super::BRIGHT.set(prev_b);
    }
}
