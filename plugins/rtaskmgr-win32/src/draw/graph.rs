use crate::{data::CAP, ui::*};
use std::collections::VecDeque;
use winapi::shared::windef::POINT;

// One set of buffers per paint, shared by thumbnails and all graph tiles.
#[derive(Default)]
pub(super) struct GraphBuffers {
    polygons: Vec<Vec<POINT>>,
}

impl GraphBuffers {
    fn polygon(&mut self, slot: usize, r: R, data: &VecDeque<f32>, ymax: f32) -> &[POINT] {
        let n = data.len();
        if self.polygons.len() <= slot {
            self.polygons.resize_with(slot + 1, Vec::new);
        }
        let pts = &mut self.polygons[slot];
        pts.clear();
        pts.reserve(n + 2);
        pts.extend(data.iter().enumerate().map(|(i, &v)| POINT {
            x: r.r - ((n - 1 - i) as i32) * r.w() / (CAP as i32 - 1),
            y: r.b - 1 - ((v / ymax.max(0.001)).clamp(0.0, 1.0) * (r.h() - 2) as f32) as i32,
        }));
        pts.push(POINT { x: r.r, y: r.b });
        pts.push(POINT { x: pts[0].x, y: r.b });
        pts
    }

    fn line(&self, slot: usize) -> &[POINT] {
        let pts = &self.polygons[slot];
        &pts[..pts.len() - 2] // omit the two vertices closing the fill
    }

    /// График: сетка, заливка под линией и сама линия; самое новое значение — справа.
    /// `shade` — слой одной заливкой, без линии (время ядра): рисуется поверх заливок рядов, но под их линиями.
    pub(super) fn draw(&mut self, g: &G, r: R, series: &[(&VecDeque<f32>, Rgb)], shade: Option<(&VecDeque<f32>, Rgb)>, ymax: f32, grid: bool) {
        let th = g.th;
        g.fill(r, th.bg.lerp(if th.dark { Rgb(0, 0, 0) } else { Rgb(255, 255, 255) }, 0.12));
        if grid {
            let (cols, rows) = (20, 10);
            let gc = th.border.lerp(th.bg, 0.25);
            for i in 1..cols {
                g.vline(r.l + r.w() * i / cols, r.t, r.b, gc);
            }
            for i in 1..rows {
                g.hline(r.l, r.r, r.t + r.h() * i / rows, gc);
            }
        }
        g.with_clip(r.inset(1), || {
            let lines = series.iter().filter(|(data, _)| data.len() >= 2).enumerate();
            for (i, &(data, color)) in lines.clone() {
                g.polygon(self.polygon(i, r, data, ymax), th.bg.lerp(color, 0.28));
            }
            if let Some((data, color)) = shade.filter(|(d, _)| d.len() >= 2) {
                g.polygon(self.polygon(series.len(), r, data, ymax), th.bg.lerp(color, 0.55));
            }
            for (i, &(_, color)) in lines {
                g.polyline(self.line(i), color, g.px(1.5).max(1));
            }
        });
        let first = series.first().map_or(th.border, |s| s.1);
        g.frame(r, th.bg.lerp(first, 0.75));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_buffers_keep_shade_separate_and_reuse_shorter_lines() {
        let mut buffers = GraphBuffers::default();
        let r = R::new(0, 0, CAP as i32 - 1, 102);
        let full = VecDeque::from(vec![50.0; CAP]);
        let short = VecDeque::from([-1.0, 120.0]);
        let ptr = buffers.polygon(0, r, &full, 100.0).as_ptr();
        buffers.polygon(1, r, &short, 100.0);
        assert_eq!(buffers.line(0).len(), CAP);
        assert_eq!(buffers.line(0)[0].y, 51);

        let pts = buffers.polygon(0, r, &short, 100.0);
        assert_eq!(pts.as_ptr(), ptr);
        let xy: Vec<_> = pts.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(buffers.line(0).len(), short.len());
        assert_eq!(xy, [(r.r - 1, 101), (r.r, 1), (r.r, 102), (r.r - 1, 102)]);
    }
}
