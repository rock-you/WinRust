//! Five-scalar anchored card geometry + opacity + timed unstretched content reveal.

use super::spring::{Animated, CONTENT_IN_S, CONTENT_OUT_S, FOLLOW_SPRING, PANEL_SPRING, RETARGET_SPRING, RETREAT_SPRING, Spring};
use std::time::Instant;

/// Geometry of a card at any instant (screen coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CardShape {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) r: f32,
}

/// Sampled animation state handed to the renderer for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShapeFrame {
    pub(crate) shape: CardShape,
    pub(crate) opacity: f32,
    pub(crate) content_alpha: f32,
}

/// Five anchored shape scalars (`px, py, w, h, r`) move together so rounded corners and edges never drift apart.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CardAnim {
    px: Animated,
    py: Animated,
    w: Animated,
    h: Animated,
    r: Animated,
    opacity: Animated,
    anchor: (f32, f32),
    content_from: f32,
    content_to: f32,
    content_start: Instant,
    content_dur: f32,
    target_shape: CardShape,
    floating: bool,
    exiting: bool,
}

fn anchor_pos(s: CardShape, anchor: (f32, f32)) -> (f32, f32) {
    (s.x + s.w * anchor.0, s.y + s.h * anchor.1)
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl CardAnim {
    pub(crate) fn spawn(now: Instant, seed: CardShape, target: CardShape, anchor: (f32, f32), floating: bool, reduced: bool) -> Self {
        let (sx, sy) = anchor_pos(seed, anchor);
        let mut anim = Self {
            px: Animated::new(sx, now),
            py: Animated::new(sy, now),
            w: Animated::new(seed.w, now),
            h: Animated::new(seed.h, now),
            r: Animated::new(seed.r, now),
            opacity: Animated::new(0.0, now),
            anchor,
            content_from: 0.0,
            content_to: 0.0,
            content_start: now,
            content_dur: 0.0,
            target_shape: target,
            floating,
            exiting: false,
        };
        anim.retarget(now, target, PANEL_SPRING, 1.0, CONTENT_IN_S, false, reduced);
        anim
    }

    pub(crate) fn content_alpha(&self, now: Instant) -> f32 {
        if self.content_dur <= 0.0 {
            return self.content_to;
        }
        let t = now.saturating_duration_since(self.content_start).as_secs_f32() / self.content_dur;
        (self.content_from + (self.content_to - self.content_from) * smoothstep(t)).clamp(0.0, 1.0)
    }

    fn set_content_target(&mut self, now: Instant, to: f32, dur: f32, reduced: bool) {
        if reduced || dur <= 0.0 {
            self.content_from = to;
            self.content_to = to;
            self.content_start = now;
            self.content_dur = 0.0;
            return;
        }
        if (self.content_to - to).abs() < 0.005 {
            return;
        }
        self.content_from = self.content_alpha(now);
        self.content_to = to;
        self.content_start = now;
        self.content_dur = dur;
    }

    fn retarget(&mut self, now: Instant, target: CardShape, spring: Spring, to_opacity: f32, content_dur: f32, exiting: bool, reduced: bool) {
        let sp = (!reduced).then_some(spring);
        let (tx, ty) = anchor_pos(target, self.anchor);
        self.px.go(now, tx, sp);
        self.py.go(now, ty, sp);
        self.w.go(now, target.w, sp);
        self.h.go(now, target.h, sp);
        self.r.go(now, target.r, sp);
        self.opacity.go(now, to_opacity, (!reduced).then_some(if exiting { RETREAT_SPRING } else { Spring::new(22.0, 1.0) }));
        self.set_content_target(now, if exiting { 0.0 } else { 1.0 }, content_dur, reduced);
        self.target_shape = target;
        self.exiting = exiting;
    }

    pub(crate) fn set_anchor(&mut self, now: Instant, anchor: (f32, f32)) {
        if self.anchor == anchor {
            return;
        }
        let (w, vw) = self.w.at(now);
        let (h, vh) = self.h.at(now);
        let (dx, dy) = (anchor.0 - self.anchor.0, anchor.1 - self.anchor.1);
        self.px.shift(now, dx * w.max(2.0), dx * vw);
        self.py.shift(now, dy * h.max(2.0), dy * vh);
        self.anchor = anchor;
    }

    pub(crate) fn retarget_open(&mut self, now: Instant, target: CardShape, reduced: bool) {
        let spring = if self.exiting { RETARGET_SPRING } else { FOLLOW_SPRING };
        if !self.exiting && self.target_shape == target {
            return;
        }
        self.retarget(now, target, spring, 1.0, CONTENT_IN_S, false, reduced);
    }

    pub(crate) fn retarget_exit(&mut self, now: Instant, seed: CardShape, reduced: bool) {
        if self.exiting && (!self.floating || self.target_shape == seed) {
            return;
        }
        self.retarget(now, seed, RETREAT_SPRING, 0.0, CONTENT_OUT_S, true, reduced);
    }

    pub(crate) fn sample(&self, now: Instant) -> ShapeFrame {
        let px = self.px.value(now);
        let py = self.py.value(now);
        let w = self.w.value(now).max(2.0);
        let h = self.h.value(now).max(2.0);
        let r = self.r.value(now).max(0.0).min(w * 0.5).min(h * 0.5);
        let shape = CardShape { x: px - w * self.anchor.0, y: py - h * self.anchor.1, w, h, r };
        let opacity = self.opacity.value(now).clamp(0.0, 1.0);
        let size_gate = if self.floating {
            let rw = (w / self.target_shape.w.max(1.0)).clamp(0.0, 1.0);
            let rh = (h / self.target_shape.h.max(1.0)).clamp(0.0, 1.0);
            smoothstep(((rw.min(rh) - 0.55) / 0.33).clamp(0.0, 1.0))
        } else {
            1.0
        };
        let content_alpha = (self.content_alpha(now) * size_gate).clamp(0.0, 1.0);
        ShapeFrame { shape, opacity, content_alpha }
    }

    pub(crate) fn is_moving(&self, now: Instant) -> bool {
        let content_moving = self.content_dur > 0.0
            && now.saturating_duration_since(self.content_start).as_secs_f32() < self.content_dur;
        content_moving
            || !self.px.settled(now)
            || !self.py.settled(now)
            || !self.w.settled(now)
            || !self.h.settled(now)
            || !self.r.settled(now)
            || !self.opacity.settled(now)
    }

    pub(crate) fn exit_done(&self, now: Instant, reduced: bool) -> bool {
        reduced || (self.exiting && (!self.is_moving(now) || self.opacity.value(now) <= 0.02))
    }
}
