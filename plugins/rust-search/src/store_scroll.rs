//! Scrolling of the two store windows (`store_win`, `apps_win`): the wheel, the keys and the bar at the right edge.
use super::*;

/// What is scrolled, in logical pixels: the list between `top` and `bottom`, the bar in the last `side` px of `width`.
#[derive(Clone, Copy)]
pub struct View {
    pub width: i32,
    pub side: i32,
    pub top: i32,
    pub bottom: i32,
    pub max: i32,  // the furthest position
    pub step: i32, // one notch of the wheel, one press of an arrow
    pub pos: i32,
}

impl View {
    /// The bar's thumb, top and bottom. None: everything fits.
    pub fn thumb(&self) -> Option<(i32, i32)> {
        let span = self.bottom - self.top;
        if self.max <= 0 { return None; }
        let len = (span * span / (span + self.max)).max(40);
        let y = self.top + (span - len) * self.pos.clamp(0, self.max) / self.max;
        Some((y, y + len))
    }
}

#[derive(Clone, Copy, Default)]
pub struct Bar {
    rest: i32,         // what small turns of the wheel (a touchpad) have not moved yet
    grab: Option<i32>, // the thumb is held, this far below its top
}

impl Bar {
    /// The new position when the message scrolls or belongs to the bar, None when it is the window's own.
    fn input(&mut self, v: &View, m: u32, wp: WPARAM, (x, y): (i32, i32)) -> Option<i32> {
        let page = v.bottom - v.top - v.step;
        let to = match m {
            WM_MOUSEWHEEL => {
                let d = ((wp >> 16) & 0xffff) as i16 as i32 * v.step;
                let sum = if self.rest.signum() * d < 0 { d } else { self.rest + d }; // turning back starts anew
                self.rest = sum % 120;
                v.pos - sum / 120
            }
            WM_KEYDOWN => match wp as u16 {
                VK_UP => v.pos - v.step,
                VK_DOWN => v.pos + v.step,
                VK_PRIOR => v.pos - page,
                VK_NEXT => v.pos + page,
                VK_HOME => 0,
                VK_END => v.max,
                _ => return None,
            },
            WM_LBUTTONDOWN if x >= v.width - v.side && (v.top..v.bottom).contains(&y) => match v.thumb()? {
                (t, _) if y < t => v.pos - page,
                (_, b) if y >= b => v.pos + page,
                (t, _) => {
                    self.grab = Some(y - t);
                    v.pos
                }
            },
            WM_MOUSEMOVE => {
                let (grab, (t, b)) = (self.grab?, v.thumb()?);
                let free = (v.bottom - v.top - (b - t)).max(1);
                ((y - grab - v.top) * v.max + free / 2) / free
            }
            WM_LBUTTONUP => {
                self.grab.take()?;
                v.pos
            }
            _ => return None,
        };
        Some(to.clamp(0, v.max))
    }

    /// `input` for a message of the window `h`: the mouse stays with it while the thumb is held. `keep` stores the bar
    /// before Windows is called, which can call the window back.
    pub unsafe fn message(mut self, h: HWND, v: &View, scale: f32, m: u32, wp: WPARAM, lp: LPARAM, keep: impl FnOnce(Bar, i32)) -> bool {
        if m == WM_CAPTURECHANGED {
            self.grab = None;
            keep(self, v.pos);
            return false;
        }
        let at = |v: isize| ((v & 0xffff) as i16 as f32 / scale) as i32;
        let held = self.grab.is_some();
        let Some(pos) = self.input(v, m, wp, (at(lp), at(lp >> 16))) else { return false };
        keep(self, pos);
        match (held, self.grab.is_some()) {
            (false, true) => _ = SetCapture(h),
            (true, false) => _ = ReleaseCapture(),
            _ => {}
        }
        if pos != v.pos {
            InvalidateRect(h, null(), 0);
        }
        true
    }
}

/// The scale at which a window of `w` x `h` logical pixels fits the work area: at 125% on a 1366x768 screen the store
/// was cut off below, with the end of the list out of reach (#3631).
pub fn fit(scale: f32, (w, h): (i32, i32), wa: &RECT) -> f32 {
    scale.min((wa.right - wa.left) as f32 / w as f32).min((wa.bottom - wa.top) as f32 / h as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: View = View { width: 940, side: 24, top: 186, bottom: 638, max: 1000, step: 70, pos: 300 };

    fn wheel(b: &mut Bar, d: i16) -> i32 {
        b.input(&V, WM_MOUSEWHEEL, (d as u16 as usize) << 16, (0, 0)).unwrap()
    }

    #[test]
    fn small_turns_of_the_wheel_add_up() {
        let mut b = Bar::default();
        assert_eq!(wheel(&mut b, -120), 370, "a notch");
        assert_eq!((0..120).map(|_| wheel(&mut b, -1) - V.pos).sum::<i32>(), 70, "a notch in 120 parts");
        wheel(&mut b, -1);
        assert_eq!(wheel(&mut b, 120), 230, "turning back does not pay for the rest");
    }

    #[test]
    fn keys_stay_inside_the_list() {
        let key = |k: u16| Bar::default().input(&V, WM_KEYDOWN, k as usize, (0, 0));
        assert_eq!((key(VK_DOWN), key(VK_UP), key(VK_NEXT), key(VK_PRIOR)), (Some(370), Some(230), Some(682), Some(0)));
        assert_eq!((key(VK_HOME), key(VK_END), key(VK_RETURN)), (Some(0), Some(1000), None));
    }

    #[test]
    fn the_thumb_follows_the_mouse() {
        let (t, b) = V.thumb().unwrap();
        let mut bar = Bar::default();
        assert_eq!(bar.input(&V, WM_MOUSEMOVE, 0, (930, t)), None, "not held: the window's own");
        assert_eq!(bar.input(&V, WM_LBUTTONDOWN, 0, (500, t)), None, "a card");
        assert_eq!(bar.input(&V, WM_LBUTTONDOWN, 0, (930, b + 1)), Some(682), "below the thumb: a page");
        assert_eq!(bar.input(&V, WM_LBUTTONDOWN, 0, (930, t + 5)), Some(300));
        assert_eq!(bar.input(&V, WM_MOUSEMOVE, 0, (100, 2000)), Some(1000), "also outside of the bar");
        assert_eq!(bar.input(&V, WM_MOUSEMOVE, 0, (930, V.top + 5)), Some(0));
        assert_eq!(bar.input(&V, WM_LBUTTONUP, 0, (930, t)), Some(300));
        assert_eq!(bar.input(&V, WM_LBUTTONUP, 0, (930, t)), None, "let go");
        assert_eq!(View { max: 0, ..V }.thumb(), None);
    }

    #[test]
    fn a_window_larger_than_the_screen_shrinks() {
        let wa = |right, bottom| RECT { left: 0, top: 0, right, bottom };
        assert_eq!(fit(1.25, (940, 700), &wa(1920, 1040)), 1.25);
        let s = fit(1.25, (940, 700), &wa(1366, 728));
        assert!((1.03..=1.04).contains(&s), "{s}");
    }
}
