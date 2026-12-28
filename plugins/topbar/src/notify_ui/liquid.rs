//! Pure analytical 2D SDF liquid-bridge geometry and dock end-cap recoil state.
//! Morphs the floating dock endpoint and emerging bottom card into one continuous silhouette
//! with polynomial smooth-minimum concave fillets, additive-only dock masking, and zero idle work.

use super::anim::CardShape;
use super::place::DockBridge;
use super::spring::{Animated, Spring};
use std::time::Instant;

pub(crate) const CAP_PULL_SPRING: Spring = Spring::new(22.0, 0.86);   // organic stretch, minimal overshoot
pub(crate) const CAP_RECOIL_SPRING: Spring = Spring::new(24.0, 0.78); // subtle ~1.9% elastic recoil settle
pub(crate) const NECK_SPRING: Spring = Spring::new(20.0, 0.90);       // smooth meniscus thinning & pinch

#[inline]
pub(crate) fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
#[inline]
pub(crate) fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let r = r.max(0.0).min(hw).min(hh);
    let qx = (px - cx).abs() - hw + r;
    let qy = (py - cy).abs() - hh + r;
    sd_from_q(qx, qy, r)
}

#[inline]
pub(crate) fn sd_from_q(qx: f32, qy: f32, r: f32) -> f32 {
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    let ext = if ax == 0.0 { ay } else if ay == 0.0 { ax } else { (ax * ax + ay * ay).sqrt() };
    ext + qx.max(qy).min(0.0) - r
}

/// Quadratic polynomial smooth-minimum yielding C1-continuous concave saddle fillets.
#[inline]
pub(crate) fn smin_poly(a: f32, b: f32, k: f32) -> f32 {
    if k <= 1e-4 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Sampled dock end-cap deformation handed to the renderer for one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CapPose {
    pub(crate) pull_dx: f32,
    pub(crate) neck_k: f32,
    pub(crate) stretch_t: f32,
}

impl CapPose {
    pub(crate) fn is_active(self) -> bool {
        self.pull_dx > 0.08 || self.neck_k > 0.08
    }
}

/// Current kinematics of the dock-anchored notification card (`idx == 0` in horizontal floating mode).
#[derive(Clone, Copy, Debug)]
pub(crate) struct AnchorSample {
    pub(crate) uid: u64,
    pub(crate) shape: CardShape,
    pub(crate) target_w: f32,
    pub(crate) target_gap: f32,
    pub(crate) bridge: DockBridge,
    pub(crate) exiting: bool,
}

/// Tracks the single elastic dock endpoint reacting to the bottom notification without touching `BAR`.
/// Retains `last_bridge` after the final card vanishes so the cap recoil settles smoothly before hiding.
pub(crate) struct DockCapState {
    pull_dx: Animated,
    neck_k: Animated,
    active_uid: Option<u64>,
    pinched_uid: Option<u64>,
    last_bridge: Option<DockBridge>,
}

impl Default for DockCapState {
    fn default() -> Self {
        let now = Instant::now();
        Self { pull_dx: Animated::new(0.0, now), neck_k: Animated::new(0.0, now), active_uid: None, pinched_uid: None, last_bridge: None }
    }
}

impl DockCapState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Updates spring targets from the dock-anchored card, preserving velocity on interruptions and card removal.
    pub(crate) fn update(&mut self, now: Instant, sample: Option<AnchorSample>, scale: f32, square: bool, reduced: bool) {
        if reduced {
            self.pull_dx.set(0.0, now);
            self.neck_k.set(0.0, now);
            self.active_uid = sample.map(|s| s.uid);
            self.pinched_uid = sample.filter(|s| !s.exiting).map(|s| s.uid);
            self.last_bridge = None;
            return;
        }
        let Some(s) = sample else {
            self.active_uid = None;
            self.pinched_uid = None;
            self.pull_dx.go(now, 0.0, Some(CAP_RECOIL_SPRING));
            self.neck_k.go(now, 0.0, Some(NECK_SPRING));
            if !self.cap_only_moving(now) && self.pose(now, scale).pull_dx <= 0.08 {
                self.last_bridge = None;
            }
            return;
        };
        if self.last_bridge.is_some_and(|b| b.right_side != s.bridge.right_side) {
            self.pull_dx.set(0.0, now);
            self.neck_k.set(0.0, now);
            self.pinched_uid = None;
        }
        self.last_bridge = Some(s.bridge);
        if self.active_uid != Some(s.uid) {
            self.active_uid = Some(s.uid);
            self.pinched_uid = None;
        }
        let dir = if s.bridge.right_side { 1.0 } else { -1.0 };
        let near_x = if s.bridge.right_side { s.shape.x } else { s.shape.x + s.shape.w };
        let dist = ((near_x - s.bridge.edge_x) * dir).max(0.0);
        let gap = s.target_gap.max(1.0);
        let dist_p = (dist / gap).clamp(0.0, 1.0);
        let size_p = (s.shape.w / s.target_w.max(1.0)).clamp(0.0, 1.0);

        let engage = if s.exiting {
            self.pinched_uid = None;
            dist_p < 0.98 || size_p < 0.95
        } else if self.pinched_uid == Some(s.uid) {
            // Re-engage only if genuinely pulled back toward the dock (interrupted dismissal/retarget).
            if dist_p < 0.72 || size_p < 0.72 {
                self.pinched_uid = None;
                true
            } else {
                false
            }
        } else if dist_p >= 0.90 && size_p >= 0.82 {
            self.pinched_uid = Some(s.uid);
            false
        } else {
            true
        };

        if engage {
            let close_d = 1.0 - (dist_p / 0.96).clamp(0.0, 1.0);
            let close_w = 1.0 - ((size_p - 0.36) / 0.50).clamp(0.0, 1.0);
            let tether = close_d.max(close_w * 0.86).clamp(0.0, 1.0);
            let pull_to = (9.0 * scale * tether.powf(0.85)).max(0.0);
            let neck_to = if square { 0.0 } else { (s.bridge.dock_h * 0.40 * tether.powf(0.82)).max(0.0) };
            self.pull_dx.go(now, pull_to, Some(CAP_PULL_SPRING));
            self.neck_k.go(now, neck_to, Some(NECK_SPRING));
        } else {
            self.pull_dx.go(now, 0.0, Some(CAP_RECOIL_SPRING));
            self.neck_k.go(now, 0.0, Some(NECK_SPRING));
        }
    }

    pub(crate) fn pose(&self, now: Instant, scale: f32) -> CapPose {
        let pull_dx = self.pull_dx.value(now).max(0.0);
        let neck_k = self.neck_k.value(now).max(0.0);
        let stretch_t = (pull_dx / (9.0 * scale).max(1.0)).clamp(0.0, 1.0);
        CapPose { pull_dx, neck_k, stretch_t }
    }

    pub(crate) fn cap_only_moving(&self, now: Instant) -> bool {
        let (px, pv) = self.pull_dx.at(now);
        !self.pull_dx.settled(now) && !(px <= 0.08 && pv <= 0.0 && self.pull_dx.target() <= 0.08)
    }

    /// Returns the retreating dock bridge while cap recoil remains visibly displaced after the last card leaves.
    pub(crate) fn active_bridge(&self, now: Instant, scale: f32) -> Option<(DockBridge, CapPose)> {
        let br = self.last_bridge?;
        let pose = self.pose(now, scale);
        (pose.pull_dx > 0.08).then_some((br, pose))
    }

    pub(crate) fn is_moving(&self, now: Instant) -> bool {
        let (nx, nv) = self.neck_k.at(now);
        let neck_done = self.neck_k.settled(now) || (nx <= 0.08 && nv <= 0.0 && self.neck_k.target() <= 0.08);
        self.cap_only_moving(now) || !neck_done
    }
}

/// Precomputed analytical parameters for rasterizing one bridged card + deformed dock end-cap.
pub(crate) struct LiquidGeom {
    pub(super) dock_cx: f32, pub(super) dock_cy: f32, pub(super) dock_hw: f32, pub(super) dock_hh: f32, pub(super) dock_r: f32,
    pub(super) tip_cx: f32, pub(super) tip_hw: f32, pub(super) tip_r: f32,
    pub(super) c_cx: f32, pub(super) c_cy: f32, pub(super) c_hw: f32, pub(super) c_hh: f32, pub(super) c_r: f32,
    pub(crate) neck_k: f32, pub(super) scale: f32,
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct LiquidSample {
    pub(crate) d_union: f32,
    pub(crate) dock_allow: f32,
    pub(crate) border_hide: f32,
    pub(crate) bridge_op: f32,
    pub(crate) shadow_allow: f32,
}

impl LiquidGeom {
    pub(crate) fn new(shape: CardShape, card_r: f32, br: DockBridge, cap: CapPose, scale: f32, square: bool) -> Self {
        let dir = if br.right_side { 1.0 } else { -1.0 };
        let dock_hw = 64.0 * scale;
        let dock_hh = (br.dock_h * 0.5).max(1.0);
        let dock_r = if square { 0.0 } else { br.dock_r.max(0.0).min(dock_hh) };
        let dock_cx = br.edge_x - dir * dock_hw;
        let tip_hw = dock_hw + cap.pull_dx * 0.5;
        let tip_cx = dock_cx + dir * cap.pull_dx * 0.5;
        let tip_r = if square { 0.0 } else { (dock_r * (1.0 - 0.14 * cap.stretch_t)).min(dock_hh) };
        let c_hw = (shape.w * 0.5).max(1.0);
        let c_hh = (shape.h * 0.5).max(1.0);
        let c_r = if square { 0.0 } else { card_r.max(0.0).min(c_hw).min(c_hh) };
        Self {
            dock_cx, dock_cy: br.cy, dock_hw, dock_hh, dock_r,
            tip_cx, tip_hw, tip_r,
            c_cx: shape.x + c_hw, c_cy: shape.y + c_hh, c_hw, c_hh, c_r,
            neck_k: if square { 0.0 } else { cap.neck_k.max(0.0) },
            scale: scale.max(0.5),
        }
    }

    /// Cap-only geometry used after the final notification exits so the dock cap relaxes smoothly to rest.
    pub(crate) fn cap_only(br: DockBridge, cap: CapPose, scale: f32, square: bool) -> Self {
        let dir = if br.right_side { 1.0 } else { -1.0 };
        let far_x = br.edge_x + dir * 100_000.0;
        let far_card = CardShape { x: far_x, y: br.cy - 20.0, w: 40.0, h: 40.0, r: 0.0 };
        Self::new(far_card, 0.0, br, CapPose { neck_k: 0.0, ..cap }, scale, square)
    }

    /// Tight monitor-clamped bounds covering a cap-only recoil silhouette and its drop shadow.
    pub(crate) fn cap_only_bounds(br: DockBridge, cap: CapPose, scale: f32, mon: [i32; 4]) -> [i32; 4] {
        let dir = if br.right_side { 1.0 } else { -1.0 };
        let pad = (24.0 * scale).ceil() as i32;
        let reach_in = (br.dock_r + 6.0 * scale).ceil() as i32;
        let reach_out = (cap.pull_dx + 6.0 * scale).ceil() as i32 + pad;
        let (x0, x1) = if dir > 0.0 {
            (br.edge_x.floor() as i32 - reach_in, br.edge_x.ceil() as i32 + reach_out)
        } else {
            (br.edge_x.floor() as i32 - reach_out, br.edge_x.ceil() as i32 + reach_in)
        };
        let hh = (br.dock_h * 0.5).ceil() as i32;
        [x0.max(mon[0]), (br.cy.floor() as i32 - hh - pad).max(mon[1]), x1.min(mon[2]), (br.cy.ceil() as i32 + hh + pad).min(mon[3])]
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn sample(&self, px: f32, py: f32) -> LiquidSample {
        let d_rest = sd_round_box(px, py, self.dock_cx, self.dock_cy, self.dock_hw, self.dock_hh, self.dock_r);
        let d_tip = sd_round_box(px, py, self.tip_cx, self.dock_cy, self.tip_hw, self.dock_hh, self.tip_r);
        let d_card = sd_round_box(px, py, self.c_cx, self.c_cy, self.c_hw, self.c_hh, self.c_r);
        let d_union = smin_poly(d_tip, d_card, self.neck_k);
        let delta = (d_rest - d_union).max(0.0);
        let mouth = smoothstep(0.03 * self.scale, 0.55 * self.scale, delta);
        let mouth_hide = smoothstep(0.02 * self.scale, 0.45 * self.scale, delta);
        let card_zone = 1.0 - smoothstep(0.0, 2.5 * self.scale, d_card);
        let inward = smoothstep(-2.4 * self.scale, -self.scale, d_rest);
        let dock_allow = (if d_rest >= 0.0 { mouth } else { inward * mouth }).max(card_zone * inward);
        let border_hide = mouth_hide * inward * (1.0 - smoothstep(-0.15 * self.scale, 0.85 * self.scale, d_rest));
        let bridge_op = mouth * (1.0 - smoothstep(0.5 * self.scale, 14.0 * self.scale, d_rest.max(0.0)));
        let shadow_allow = smoothstep(0.5 * self.scale, 4.5 * self.scale, d_rest) * mouth.max(1.0 - smoothstep(0.0, 18.0 * self.scale, d_card));
        LiquidSample { d_union, dock_allow, border_hide, bridge_op, shadow_allow }
    }

    /// Tight local screen-space bounds covering card, stretched tip, neck fillet, and shadow reach.
    pub(crate) fn region(&self, pad: i32, bounds: [i32; 4], dir_right: bool, edge_x: f32) -> [i32; 4] {
        let extra = (self.neck_k * 0.65).ceil() as i32;
        let reach_in = (self.dock_r + 6.0 * self.scale).ceil() as i32;
        let x_in = if dir_right { (edge_x.floor() as i32) - reach_in } else { (edge_x.ceil() as i32) + reach_in };
        let c_x0 = (self.c_cx - self.c_hw).floor() as i32;
        let c_x1 = (self.c_cx + self.c_hw).ceil() as i32;
        let t_x0 = (self.tip_cx + self.tip_hw).ceil() as i32;
        let t_x1 = (self.tip_cx - self.tip_hw).floor() as i32;
        let (rx0, rx1) = if dir_right {
            (x_in.min(c_x0) - extra, c_x1.max(t_x0) + pad + extra)
        } else {
            (c_x0.min(t_x1) - pad - extra, x_in.max(c_x1) + extra)
        };
        let ry0 = (self.c_cy - self.c_hh).min(self.dock_cy - self.dock_hh).floor() as i32 - pad - extra;
        let ry1 = (self.c_cy + self.c_hh).max(self.dock_cy + self.dock_hh).ceil() as i32 + pad + extra;
        [rx0.max(bounds[0]), ry0.max(bounds[1]), rx1.min(bounds[2]), ry1.min(bounds[3])]
    }
}
