//! Pure analytical damped harmonic oscillators and interruptible scalar values.
//! Independently implemented (inspired by `smooth-motion`, MIT OR Apache-2.0): closed-form sampling
//! avoids drift across 60/120/144/165 Hz displays and delayed frames while preserving velocity.

use std::time::Instant;

/// Mass-1 damped harmonic oscillator parameterized by angular frequency `omega` (rad/s) and damping `zeta`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spring {
    pub(crate) omega: f32,
    pub(crate) zeta: f32,
}

impl Spring {
    pub(crate) const fn new(omega: f32, zeta: f32) -> Self {
        Self { omega, zeta }
    }

    /// Exact position and velocity `t` seconds after starting at `(x0, v0)` toward `target`.
    pub(crate) fn sample(&self, x0: f32, v0: f32, target: f32, t: f32) -> (f32, f32) {
        if t <= 0.0 {
            return (x0, v0);
        }
        let (w, z, d) = (self.omega, self.zeta, x0 - target);
        if (z - 1.0).abs() < 1e-3 {
            let c = v0 + w * d;
            let e = (-w * t).exp();
            let p = d + c * t;
            return (target + p * e, (c - w * p) * e);
        }
        if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * t).exp();
            let b = (v0 + z * w * d) / wd;
            let (s, c) = (wd * t).sin_cos();
            let x = e * (d * c + b * s);
            let v = -z * w * x + e * wd * (b * c - d * s);
            return (target + x, v);
        }
        let q = w * (z * z - 1.0).sqrt();
        let (r1, r2) = (-z * w + q, -z * w - q);
        let c2 = (v0 - r1 * d) / (r2 - r1);
        let c1 = d - c2;
        let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
        (target + c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
    }

    /// Time in seconds until the envelope stays within `eps` of the starting displacement.
    pub(crate) fn settle(&self, eps: f32) -> f32 {
        let decay = if self.zeta <= 1.0 {
            self.zeta * self.omega
        } else {
            self.omega * (self.zeta - (self.zeta * self.zeta - 1.0).sqrt())
        };
        -eps.max(1e-5).ln() / decay.max(1e-4)
    }

    #[cfg(test)]
    pub(crate) fn overshoot(&self) -> f32 {
        if self.zeta >= 1.0 {
            0.0
        } else {
            (-self.zeta * std::f32::consts::PI / (1.0 - self.zeta * self.zeta).sqrt()).exp()
        }
    }
}

pub(crate) const PANEL_SPRING: Spring = Spring::new(15.5, 0.80);   // ~1.5% overshoot
pub(crate) const RETREAT_SPRING: Spring = Spring::new(20.0, 1.0);  // critically damped, 0% overshoot
pub(crate) const FOLLOW_SPRING: Spring = Spring::new(21.0, 0.88);  // ~0.3% overshoot for stack shifts
pub(crate) const RETARGET_SPRING: Spring = Spring::new(22.0, 0.85);
pub(crate) const CONTENT_IN_S: f32 = 0.14;
pub(crate) const CONTENT_OUT_S: f32 = 0.075;

/// One interruptible scalar value driven by an analytical spring.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Animated {
    spring: Spring,
    from: f32,
    velocity: f32,
    target: f32,
    start: Instant,
    instant: bool,
}

impl Animated {
    pub(crate) fn new(value: f32, now: Instant) -> Self {
        Self { spring: RETREAT_SPRING, from: value, velocity: 0.0, target: value, start: now, instant: true }
    }

    pub(crate) fn at(&self, now: Instant) -> (f32, f32) {
        if self.instant {
            return (self.target, 0.0);
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32();
        if t >= self.spring.settle(0.0005) {
            return (self.target, 0.0);
        }
        self.spring.sample(self.from, self.velocity, self.target, t)
    }

    pub(crate) fn value(&self, now: Instant) -> f32 {
        self.at(now).0
    }

    pub(crate) fn target(&self) -> f32 {
        self.target
    }

    pub(crate) fn settled(&self, now: Instant) -> bool {
        self.instant || now.saturating_duration_since(self.start).as_secs_f32() >= self.spring.settle(0.0005)
    }

    pub(crate) fn set(&mut self, value: f32, now: Instant) {
        *self = Self::new(value, now);
    }

    /// Shifts current position and velocity instantaneously without resetting the spring curve (used on live anchor changes).
    pub(crate) fn shift(&mut self, now: Instant, dx: f32, dv: f32) {
        if dx == 0.0 && dv == 0.0 {
            return;
        }
        let (x, v) = self.at(now);
        *self = Self { spring: self.spring, from: x + dx, velocity: v + dv, target: self.target + dx, start: now, instant: self.instant };
    }

    /// Retargets smoothly while preserving exact current position and velocity.
    pub(crate) fn go(&mut self, now: Instant, target: f32, spring: Option<Spring>) {
        let Some(spring) = spring else {
            self.set(target, now);
            return;
        };
        if (self.target - target).abs() < 0.01 && self.spring == spring {
            return;
        }
        let (x, v) = self.at(now);
        let done = (x - target).abs() < 0.05 && v.abs() < 0.5;
        *self = Self { spring, from: if done { target } else { x }, velocity: if done { 0.0 } else { v }, target, start: now, instant: done };
    }
}
