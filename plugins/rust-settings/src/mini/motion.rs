//! One clock for all cells. Only transitions request frames.
use super::*;

#[derive(Clone,Copy,Default)]
struct Fade {
    started: Option<Instant>,
    from: f32,
    to: f32,
    hold: bool,
}

impl Fade {
    fn value(self, now: Instant) -> (f32,bool) {
        let Some(start)=self.started else { return (0.,false); };
        let ms = now.saturating_duration_since(start).as_secs_f32()*1000.;
        let t = (ms / if self.hold { 67. } else { 124. }).min(1.);
        let k = t*t*(3.-2.*t);
        if self.hold || t<1. { return (self.from+(self.to-self.from)*k,t<1.); }
        (self.to,false)
    }
    fn aim(&mut self, now: Instant, hot: bool) {
        let mut from = self.value(now).0;
        // A row crossed within one refresh still gets a short, faint trail.
        if self.hold && !hot { from = from.max(0.27); }
        *self = Self { started: Some(now),from,to: if hot { 1. } else { 0. },hold:hot };
    }
}

thread_local! {
    static HOT: Cell<Option<usize>> = const { Cell::new(None) };
    static FX: RefCell<[Fade;N]> = const { RefCell::new([Fade{ started:None,from:0.,to:0.,hold:false };N]) };
    static PULSE: Cell<Option<(Instant,f32)>> = const { Cell::new(None) };
}

pub(super) fn hot() -> Option<usize> { HOT.get() }

pub(super) fn reset() {
    KEY.set(None);
    LAST.set(None);
    PRESS.set(None);
    HOT.set(None);
    PULSE.set(None);
    FX.with_borrow_mut(|fx|fx.fill(Fade::default()));
}

pub(super) fn hover(hwnd: HWND, hot: Option<usize>) {
    let old = HOT.replace(hot);
    if old==hot { return; }
    let now = Instant::now();
    FX.with_borrow_mut(|fx| {
        if let Some(i)=old { fx[i].aim(now,false); }
        if let Some(i)=hot { fx[i].aim(now,true); }
    });
    unsafe { InvalidateRect(hwnd,null(),0); }
}

pub(super) fn track(hwnd: HWND, hot: Option<usize>, cells:&Cells, x:i32,y:i32) {
    let prev = LAST.replace(Some((x,y)));
    if let Some((px,py))=prev {
        // Interpolate missed pointer samples, including diagonal passes between columns.
        let steps = ((x-px).abs().max((y-py).abs()) / 12).min(64);
        let now=Instant::now();
        if steps>1 && hot!=HOT.get() {
            FX.with_borrow_mut(|fx| {
                for n in 1..steps {
                    let Some(i)=target(cells,px+(x-px)*n/steps,py+(y-py)*n/steps) else { continue; };
                    if i>=EXIT || hot==Some(i) { continue; }
                    let f=&mut fx[i];
                    let lit=f.value(now).0.max(0.39*n as f32/steps as f32);
                    *f=Fade {started:Some(now),from:lit,to:0.,hold:false};
                }
            });
        }
    }
    hover(hwnd,hot);
}

pub(super) fn frame() -> ([f32;N],bool) {
    let now=Instant::now();
    let mut moving=false;
    let levels=FX.with_borrow(|fx|fx.map(|f|{
        let (level,next)=f.value(now);
        moving |= next;
        level
    }));
    (levels,moving)
}

fn strength(now: Instant) -> f32 {
    let Some((start,from))=PULSE.get() else { return 0.; };
    let ms=now.saturating_duration_since(start).as_secs_f32()*1000.;
    let ease = |k:f32| k*k*(3.-2.*k);
    if ms<47. { return from+(1.-from)*ease(ms/47.); }
    if ms<235. { return 1.-ease((ms-47.)/188.); }
    PULSE.set(None);
    0.
}

pub(super) fn pulse(hwnd: HWND) {
    let now=Instant::now();
    PULSE.set(Some((now,strength(now))));
    unsafe { InvalidateRect(hwnd,null(),0); }
}

pub(crate) unsafe fn flash(dc:HDC,r:RECT) -> bool {
    if PULSE.get().is_none() { return false; }
    let amount=strength(Instant::now());
    if amount>0. {
        let t=theme();
        let color=if t.light { t.accent } else { rgb(255,255,255) };
        unsafe { glass::with_canvas(dc,|g|glass::fill_rounded_on(g,r,color,0.076*amount,0)); }
    }
    PULSE.get().is_some()
}
