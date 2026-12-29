//! Pure layout geometry, scroll clamping, and hit-test rects for the Volume Mixer flyout.

use super::super::*;
use super::devices::{self, Page, Change, PAGE};
use winrust_common::audio::EndpointState;

pub(in crate::fly) const MIXER_W: i32 = 360;
pub(in crate::fly) const MASTER_TOP: i32 = 58;
pub(in crate::fly) const MASTER_OUT_H: i32 = 36;
pub(in crate::fly) const MASTER_VOL_H: i32 = 42;
pub(in crate::fly) const MASTER_CARD_H: i32 = MASTER_OUT_H + MASTER_VOL_H + 8;
pub(in crate::fly) const APPS_LABEL_TOP: i32 = MASTER_TOP + MASTER_CARD_H + 10;
pub(in crate::fly) const APPS_CARD_TOP: i32 = APPS_LABEL_TOP + 40;
pub(in crate::fly) const APPS_PAD: i32 = 4;
pub(in crate::fly) const APP_ROW_H: i32 = 62;
pub(in crate::fly) const EMPTY_APPS_H: i32 = 64;
pub(in crate::fly) const MAX_VISIBLE_APPS: usize = 5;
pub(in crate::fly) const FOOT_GAP: i32 = 8;
pub(in crate::fly) const FOOT_H: i32 = 44;

/// Logical vertical layout of the Volume Mixer panel for `app_count` apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::fly) struct MixerMetrics {
    pub apps_h: i32,
    pub content_h: i32,
    pub max_scroll: i32,
    pub panel_h: i32,
}

/// Computes the panel height and scroll bounds in logical pixels, fitting within `max_h` when positive.
pub(in crate::fly) fn mixer_metrics(app_count: usize, max_h: i32) -> MixerMetrics {
    let content_h = if app_count == 0 { EMPTY_APPS_H } else { APP_ROW_H * app_count as i32 + APPS_PAD * 2 };
    let cap_by_rows = APP_ROW_H * MAX_VISIBLE_APPS as i32 + APPS_PAD * 2;
    let fixed_h = APPS_CARD_TOP + FOOT_GAP + FOOT_H;
    let max_vp = if max_h > 0 {
        cap_by_rows.min((max_h - fixed_h).max(0))
    } else {
        cap_by_rows.max(EMPTY_APPS_H)
    };
    let apps_h = content_h.min(max_vp);
    let max_scroll = (content_h - apps_h).max(0);
    let panel_h = if max_h > 0 { (fixed_h + apps_h).min(max_h) } else { fixed_h + apps_h };
    MixerMetrics { apps_h, content_h, max_scroll, panel_h }
}

/// Available logical height for the mixer on the active monitor (0 when unknown).
pub(in crate::fly) fn available_logical_h() -> i32 {
    let room = BAR_ROOM.get();
    if room <= 0 {
        return 0;
    }
    let scale = SCALE.get().max(0.5);
    (room as f32 / scale).floor() as i32
}

/// Current metrics for the live mixer app list.
pub(in crate::fly) fn current_metrics() -> MixerMetrics {
    let n = if PAGE.get() == Page::Apps { super::MIXER_APPS.with_borrow(Vec::len) } else { devices::LIST.with_borrow(|s| s.rows.len()) };
    mixer_metrics(n, available_logical_h())
}

pub(in crate::fly) fn mixer_size() -> (i32, i32) {
    (MIXER_W, current_metrics().panel_h)
}

/// Clamps scroll offset into `[0, max_scroll]`.
pub(in crate::fly) fn clamp_scroll(scroll: i32, max_scroll: i32) -> i32 {
    scroll.clamp(0, max_scroll.max(0))
}

/// Scrollbar thumb `(top, bottom)` in logical px inside `[track_top, track_top + track_h]`, or `None` when not scrollable.
pub(in crate::fly) fn scrollbar_thumb(scroll: i32, content_h: i32, vp_h: i32, track_top: i32, track_h: i32) -> Option<(i32, i32)> {
    let max_scroll = content_h - vp_h;
    if max_scroll <= 0 || track_h <= 0 || content_h <= 0 {
        return None;
    }
    let thumb_h = ((track_h as f32 * vp_h as f32 / content_h as f32).round() as i32).clamp(24.min(track_h), track_h);
    let travel = (track_h - thumb_h).max(0);
    let top = track_top + ((scroll.clamp(0, max_scroll) as f32 / max_scroll as f32) * travel as f32).round() as i32;
    Some((top, top + thumb_h))
}

/// Horizontal slider track bounds (physical px) for app rows given `max_scroll`.
pub(in crate::fly) fn app_slide_rect(max_scroll: i32) -> RECT {
    let pad_r = if max_scroll > 0 { 26 } else { 22 };
    r(58, 0, MIXER_W - pad_r, 0)
}

/// Logical `(top, bottom)` of app row `index` at `scroll`.
pub(in crate::fly) fn app_row_y(index: usize, scroll: i32) -> (i32, i32) {
    let top = APPS_CARD_TOP + APPS_PAD + index as i32 * APP_ROW_H - scroll;
    (top, top + APP_ROW_H)
}

/// Clips a logical rectangle `(l, t, rr, b)` vertically to `[vp_top, vp_bot]`, returning `None` if hidden.
fn clip_v(l: i32, t: i32, rr: i32, b: i32, vp_top: i32, vp_bot: i32) -> Option<RECT> {
    let ct = t.max(vp_top);
    let cb = b.min(vp_bot);
    (cb > ct).then(|| r(l, ct, rr, cb))
}

/// Hit-test rectangles for `Kind::Mixer`.
pub(in crate::fly) fn mixer_rects() -> Vec<(RECT, Act)> {
    let w = MIXER_W;
    let m = current_metrics();
    let h = m.panel_h;
    let mut v = Vec::new();
    let page = PAGE.get();
    if super::MIXER_BACK.get() || page != Page::Apps {
        v.push((r(w - 46, 13, w - 14, 45), Act::MixerBack));
    }
    let out_top = MASTER_TOP + 4;
    v.push((r(22, out_top, w - 22, out_top + MASTER_OUT_H), Act::MixerOutputs));
    let mv_top = out_top + MASTER_OUT_H + 2;
    v.push((r(22, mv_top + 1, 58, mv_top + 39), Act::Mute));
    v.push((r(60, mv_top, w - 22, mv_top + 40), Act::VolSlide));

    let vp_top = APPS_CARD_TOP;
    let vp_bot = APPS_CARD_TOP + m.apps_h;
    let scroll = clamp_scroll(super::MIXER_SCROLL.get(), m.max_scroll);
    let pad_r = if m.max_scroll > 0 { 26 } else { 22 };
    if m.apps_h > 0 {
        for (i, tab) in [Page::Apps, Page::Output, Page::Input].into_iter().enumerate() {
            let x = 16 + i as i32 * 110;
            v.push((r(x, APPS_LABEL_TOP, x + 108, APPS_LABEL_TOP + 32), Act::MixerPage(tab)));
        }
    }
    if h > FOOT_H {
        v.push((r(12, h - FOOT_H, w - 12, h - 8), Act::Settings("ms-settings:sound")));
    }
    if page != Page::Apps {
        devices::LIST.with_borrow(|list| {
            for (i, d) in list.rows.iter().enumerate() {
                let (top, bottom) = app_row_y(i, scroll);
                if bottom <= vp_top || top >= vp_bot { continue; }
                let right = w - pad_r;
                let id = devices::key(d);
                if d.state == EndpointState::Active {
                    let end = if page.route() { right } else { right - 96 };
                    if let Some(rc) = clip_v(22, top + 3, end, bottom - 3, vp_top, vp_bot) {
                        v.push((rc, Act::Endpoint(id, Change::Choose)));
                    }
                }
                if page.route() { continue; }
                if let Some(change) = devices::toggle(d) {
                    if let Some(rc) = clip_v(right - 92, top + 14, right, bottom - 14, vp_top, vp_bot) {
                        v.push((rc, Act::Endpoint(id, change)));
                    }
                }
            }
        });
        return v;
    }
    super::MIXER_APPS.with_borrow(|apps| {
        for (i, app) in apps.iter().enumerate() {
            let (rt, rb) = app_row_y(i, scroll);
            if rb <= vp_top || rt >= vp_bot {
                continue;
            }
            if devices::routable(app) {
                if let Some(rc) = clip_v(22, rt + 1, w - pad_r, rt + 26, vp_top, vp_bot) {
                    v.push((rc, Act::MixerPage(Page::Route(app.id))));
                }
            }
            let sy = rt + 26;
            if let Some(rc) = clip_v(22, sy + 2, 56, sy + 34, vp_top, vp_bot) {
                v.push((rc, Act::AppMute(app.id)));
            }
            if let Some(rc) = clip_v(58, sy, w - pad_r, sy + 36, vp_top, vp_bot) {
                v.push((rc, Act::AppSlide(app.id)));
            }
        }
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_grow_up_to_five_rows_then_scroll() {
        let m0 = mixer_metrics(0, 0);
        assert_eq!(m0.apps_h, EMPTY_APPS_H);
        assert_eq!(m0.max_scroll, 0);

        let m3 = mixer_metrics(3, 0);
        assert_eq!(m3.apps_h, 3 * APP_ROW_H + APPS_PAD * 2);
        assert_eq!(m3.max_scroll, 0);

        let m5 = mixer_metrics(5, 0);
        assert_eq!(m5.apps_h, 5 * APP_ROW_H + APPS_PAD * 2);
        assert_eq!(m5.max_scroll, 0);

        let m8 = mixer_metrics(8, 0);
        assert_eq!(m8.apps_h, 5 * APP_ROW_H + APPS_PAD * 2);
        assert_eq!(m8.max_scroll, 3 * APP_ROW_H);
        assert_eq!(m8.panel_h, m5.panel_h);
    }

    #[test]
    fn metrics_clamp_to_short_monitor_room() {
        let m = mixer_metrics(6, 360);
        assert!(m.panel_h <= 360);
        assert!(m.max_scroll > 0);

        let tight = mixer_metrics(6, 260);
        assert_eq!(tight.panel_h, 260);
        assert_eq!(tight.apps_h, 260 - (APPS_CARD_TOP + FOOT_GAP + FOOT_H));
        assert!(tight.max_scroll > 0);

        let tiny = mixer_metrics(6, 200);
        assert_eq!(tiny.panel_h, 200);
        assert_eq!(tiny.apps_h, 0);
        assert_eq!(tiny.max_scroll, tiny.content_h);

        let tiny_empty = mixer_metrics(0, 200);
        assert_eq!(tiny_empty.panel_h, 200);
        assert_eq!(tiny_empty.apps_h, 0);
    }

    #[test]
    fn scrollbar_thumb_tracks_scroll_bounds() {
        assert_eq!(scrollbar_thumb(0, 180, 180, 10, 160), None);
        let top = scrollbar_thumb(0, 480, 300, 10, 280).unwrap();
        let bot = scrollbar_thumb(180, 480, 300, 10, 280).unwrap();
        assert_eq!(top.0, 10);
        assert_eq!(bot.1, 290);
        assert_eq!(top.1 - top.0, bot.1 - bot.0);
        assert_eq!(scrollbar_thumb(0, 200, 100, 10, 12), Some((10, 22)));
    }

    #[test]
    fn rects_expose_master_back_and_app_controls_and_align_right() {
        use crate::fly::mixer::{MIXER_APPS, MIXER_BACK, MIXER_SCROLL, MixerApp};
        MIXER_BACK.set(true);
        MIXER_SCROLL.set(0);
        MIXER_APPS.set(vec![
            MixerApp { id: 0, pids: vec![0], name: "System sounds".into(), exe: String::new(), vol: 50, muted: false },
            MixerApp { id: 42, pids: vec![42], name: "Browser".into(), exe: "browser.exe".into(), vol: 80, muted: false },
        ]);
        let rs = mixer_rects();
        let back = rs.iter().find(|(_, a)| *a == Act::MixerBack).map(|(r, _)| *r).unwrap();
        assert!(back.left > sc(MIXER_W / 2), "back button sits on the right");
        assert!(rs.iter().any(|(_, a)| *a == Act::MixerOutputs));
        assert!(rs.iter().any(|(_, a)| *a == Act::Mute));
        assert!(rs.iter().any(|(_, a)| *a == Act::VolSlide));
        assert!(rs.iter().any(|(_, a)| *a == Act::AppMute(0)));
        assert!(rs.iter().any(|(_, a)| *a == Act::AppSlide(0)));
        assert!(rs.iter().any(|(_, a)| *a == Act::AppMute(42)));
        assert!(rs.iter().any(|(_, a)| *a == Act::MixerPage(Page::Route(42))));
        assert!(!rs.iter().any(|(_, a)| *a == Act::MixerPage(Page::Route(0))));
        let s42 = rs.iter().find(|(_, a)| *a == Act::AppSlide(42)).unwrap().0;
        let track = app_slide_rect(0);
        assert_eq!((s42.left, s42.right), (track.left, track.right));
        assert!(rs.iter().any(|(_, a)| *a == Act::Settings("ms-settings:sound")));
        assert_eq!(flyout_x(Kind::Mixer, 360, 1920, 0, 1920, false, 0, 8), 1552);

        MIXER_BACK.set(false);
        assert!(!mixer_rects().iter().any(|(_, a)| *a == Act::MixerBack));
        MIXER_APPS.set(Vec::new());
    }
}
