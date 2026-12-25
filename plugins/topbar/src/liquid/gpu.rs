//! Background headless GPU worker thread for Liquid Glass rendering.

use super::*;

pub(super) struct Job {
    /// The surface it is for: painted again when the answer is there.
    pub(super) hwnd: isize,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) ppp: f32,
    pub(super) bg: Vec<u8>,
    /// The glass, in pixels of the frame: x, y, width, height, corner radius.
    pub(super) shape: [f32; 5],
    pub(super) mat: Mat,
    pub(super) tint: f32,
    pub(super) clarity: f32,
    pub(super) light: bool,
}

pub(super) static TX: Mutex<Option<SyncSender<(Job, SyncSender<Vec<u8>>)>>> = Mutex::new(None);
/// Which worker the statics below speak for: `stop` moves it on, so that a retiring one leaves them alone.
static EPOCH: AtomicU32 = AtomicU32::new(0);
pub(super) static READY: AtomicBool = AtomicBool::new(false);
/// 0 = not tried, 1 = starting, 2 = running, 3 = no GPU (or it stopped answering).
pub(super) static STATE: AtomicU8 = AtomicU8::new(0);
pub(super) static FAILS: AtomicU32 = AtomicU32::new(0); // ms waited in a row for renders the GPU did not answer
pub(super) static PAUSED: AtomicU64 = AtomicU64::new(0); // plain surfaces until this moment, ms

/// Starts the GPU worker in the background (it takes seconds on a cold start). Safe to call often.
pub(crate) fn warm() {
    if STATE.compare_exchange(0, 1, Relaxed, Relaxed).is_err() {
        return;
    }
    let (tx, rx) = sync_channel::<(Job, SyncSender<Vec<u8>>)>(4);
    let mine = {
        let mut slot = TX.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(tx);
        EPOCH.load(Relaxed)
    };
    std::thread::spawn(move || {
        struct Reset(u32);
        impl Drop for Reset {
            fn drop(&mut self) {
                if_current(self.0, || {
                    READY.store(false, Relaxed);
                    STATE.store(3, Relaxed);
                });
            }
        }
        let _reset = Reset(mine);
        if winrust_common::vulkan::crashed() {
            rust_glass::avoid_vulkan();
        }
        if unsafe { cards() } == 1 {
            rust_glass::one_card();
        }
        let Ok(mut hl) = Headless::new(64, 64, 1.0) else {
            return;
        };
        hl.set_full_redraw(true);
        let mut scene = Scene { img: None, next: None, shape: [0.0; 5], mat: Mat::Panel, tint: 0.3, clarity: 0.4, light: true };
        // one frame first: shaders and pipelines are built before the first surface needs them
        hl.step(&mut scene, 1.0 / 60.0, &[]);
        if_current(mine, || {
            READY.store(true, Relaxed);
            STATE.store(2, Relaxed);
        });
        // the dock was painted plain so far: now it can be glass
        unsafe { InvalidateRect(crate::BAR.load(Relaxed) as HWND, std::ptr::null(), 0) };
        while let Ok((mut job, mut reply)) = rx.recv() {
            // only the newest is wanted: a surface whose render is dropped here asks again
            while let Ok(newer) = rx.try_recv() {
                let other = job.hwnd;
                (job, reply) = newer; // the older one's reply goes: its surface finds that out and asks again
                if other != job.hwnd {
                    unsafe { InvalidateRect(other as HWND, std::ptr::null(), 0) };
                }
            }
            hl.resize(job.w, job.h, job.ppp);
            scene.next = Some((job.w, job.h, job.bg));
            scene.shape = job.shape;
            scene.mat = job.mat;
            scene.tint = job.tint;
            scene.clarity = job.clarity;
            scene.light = job.light;
            hl.step(&mut scene, 1.0 / 60.0, &[]);
            let _ = reply.send(hl.pixels());
            unsafe { InvalidateRect(job.hwnd as HWND, std::ptr::null(), 0) };
        }
    });
}

/// The graphics cards of this machine, without the software one Windows always has.
unsafe fn cards() -> usize {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return 0 };
    (0..)
        .map_while(|i| unsafe { factory.EnumAdapters1(i) }.ok())
        .filter(|a| unsafe { a.GetDesc1() }.is_ok_and(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0))
        .count()
}

/// Lets the GPU go (the style has no glass any more): the worker ends and drops its device. `warm` starts a new one.
pub(crate) fn stop() {
    super::capture::CACHE.with_borrow_mut(|c| c.clear()); // the pictures of its surfaces are of no use to another style
    let mut slot = TX.lock().unwrap_or_else(|e| e.into_inner());
    *slot = None;
    EPOCH.fetch_add(1, Relaxed);
    READY.store(false, Relaxed);
    STATE.store(0, Relaxed);
    FAILS.store(0, Relaxed);
    PAUSED.store(0, Relaxed);
}

fn if_current(mine: u32, set: impl FnOnce()) {
    let _slot = TX.lock().unwrap_or_else(|e| e.into_inner());
    if EPOCH.load(Relaxed) == mine {
        set();
    }
}

pub(crate) fn ready() -> bool {
    READY.load(Relaxed) && STATE.load(Relaxed) == 2 && unsafe { crate::now_ms() } >= PAUSED.load(Relaxed)
}

struct Scene {
    img: Option<ImageId>,
    next: Option<(u32, u32, Vec<u8>)>,
    shape: [f32; 5],
    mat: Mat,
    tint: f32,
    clarity: f32,
    light: bool,
}

impl App for Scene {
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        if let Some((w, h, px)) = self.next.take() {
            if let Some(old) = self.img.take() {
                ctx.remove_image(old);
            }
            self.img = Some(ctx.add_image(w, h, px));
        }
        ctx.theme.dark = !self.light;
        ctx.theme.adaptive = false;
        ctx.theme.glass_tint = self.tint;
        let s = ctx.screen;
        let whole = rect(0.0, 0.0, 1.0, 1.0);
        if let Some(id) = self.img {
            // the copy covers the frame exactly; the stretched one under it fills what lies past the frame's edge
            ctx.background().image(s.expand(64.0), 0.0, id, whole, Color::WHITE);
            ctx.background().image(s, 0.0, id, whole, Color::WHITE);
        }
        let ppp = ctx.pixels_per_point;
        let [x, y, w, h, r] = self.shape;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        // rust-glass's own materials, as its author tuned them: the bar is its REGULAR glass, moving towards its
        // CLEAR glass as the clarity setting rises; panels are its THICK glass. Only what would be drawn outside
        // the shape is switched off (the window is exactly the shape: a shadow or a spill would be cut off square).
        let k = self.clarity.clamp(0.0, 1.0);
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let mut m = if self.mat == Mat::Bar {
            let (r, c, t) = (Material::REGULAR, Material::CLEAR, k * 0.85);
            Material {
                refraction: mix(r.refraction, c.refraction, t),
                depth: mix(r.depth, c.depth, t),
                outer_refraction: mix(r.outer_refraction, c.outer_refraction, t),
                dispersion: mix(r.dispersion, c.dispersion, t),
                blur: mix(r.blur * 1.25, c.blur, t),
                light_range: (mix(r.light_range.0, c.light_range.0, t), 1.0),
                dark_range: (mix(r.dark_range.0, c.dark_range.0, t), mix(r.dark_range.1, c.dark_range.1, t * 0.6)),
                saturation: mix(r.saturation, c.saturation, t),
                rim: mix(r.rim, c.rim, t),
                inner_glow: mix(r.inner_glow, c.inner_glow, t),
                inner_shadow: mix(r.inner_shadow, c.inner_shadow, t),
                ..r
            }
        } else {
            let mut m = Material::THICK;
            m.blur *= 1.35 - 0.7 * k;
            m
        };
        m.shadow = 0.0;
        m.light_spill = 0.0;
        Panel::new("surface", rect(x / ppp, y / ppp, w / ppp, h / ppp)).corner(Corner::Radius(r / ppp)).material(m).padding(0.0).show(ctx, |_| {});
    }
}

