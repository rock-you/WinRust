//! The Caelestia screen frame: rounded border and inner shadow. Its own thread; it shows only under that style.

mod config;
mod overlay;
mod place;
mod theme;

use overlay::paint_overlay;
use place::{PER_FRAME, layout, sink, spots};

use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

static THICKNESS: AtomicI32 = AtomicI32::new(10); // at 100% scaling
static RADIUS: AtomicI32 = AtomicI32::new(20);
const SHADOW: i32 = 18;
static SHADOW_PERCENT: AtomicI32 = AtomicI32::new(38);

// Per monitor: three strips, then the overlay that draws the corners and the shadow.
thread_local! { static WINDOWS: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) }; }

/// A copy, so no borrow is held while Windows calls back into us. Empty = the frame is not up.
fn windows() -> Vec<isize> {
    WINDOWS.with_borrow(|w| w.clone())
}
/// Set to lay out and draw again.
static DIRTY: AtomicBool = AtomicBool::new(true);
/// The frame colour, 0xRRGGBB.
static COLOR: AtomicU32 = AtomicU32::new(0x0E1422);
static TICKS: AtomicU32 = AtomicU32::new(0);
/// Explorer (or WinRust's tray) announces a restart with this message.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn appbar(h: HWND) -> APPBARDATA {
    let mut ab: APPBARDATA = unsafe { zeroed() };
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = h;
    ab.uCallbackMessage = WM_APP;
    ab
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            tick();
            0
        }
        WM_ERASEBKGND => {
            let rgb = COLOR.load(Relaxed);
            let brush = CreateSolidBrush(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | (rgb >> 16));
            let mut r: RECT = zeroed();
            GetClientRect(h, &mut r);
            FillRect(w as HDC, &r, brush);
            DeleteObject(brush as _);
            1
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            BeginPaint(h, &mut ps);
            EndPaint(h, &ps);
            0
        }
        WM_DISPLAYCHANGE => {
            DIRTY.store(true, Relaxed);
            0
        }
        _ if msg != 0 && msg == TASKBAR_CREATED.load(Relaxed) => {
            layout(true);
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

/// Takes over changes made to caelestia.ini.
fn apply_config() {
    let c = config::load();
    let changed = [(&THICKNESS, c.frame), (&RADIUS, c.corner), (&SHADOW_PERCENT, c.shadow)].into_iter().fold(false, |any, (kept, now)| (kept.swap(now, Relaxed) != now) | any);
    if changed {
        DIRTY.store(true, Relaxed); // lay out and draw again
    }
}

/// Every 250 ms: keep the frame up, follow the bar, stay under the apps and follow the wallpaper.
unsafe fn tick() {
    let n = TICKS.fetch_add(1, Relaxed);
    let up = !windows().is_empty();
    if !winrust_common::style::caelestia() {
        // the style was left: clean up and end the thread
        if up { hide(); }
        crate::system_theme::restore_apps(); // the new style's `sync` owns the other switch
        PostQuitMessage(0);
        return;
    }
    // colours first, so trouble with the frame cannot hold them back
    if n.is_multiple_of(8) || !up {
        apply_config();
        theme::follow_wallpaper();
    }
    if !up {
        show();
    }
    if n.is_multiple_of(4) {
        if let Some(rgb) = theme::saved_background() {
            if COLOR.swap(rgb, Relaxed) != rgb {
                DIRTY.store(true, Relaxed); // redraw the overlay
                for frame in windows().chunks(PER_FRAME) {
                    for &strip in &frame[..3] {
                        InvalidateRect(strip as HWND, null(), 1);
                    }
                }
            }
        }
    }
    if !layout(false) {
        // a bar appeared or left a monitor
        hide();
        show();
    }
    sink();
}

unsafe fn window(class: &[u16], ex: u32) -> HWND {
    CreateWindowExW(
        ex | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        class.as_ptr(), class.as_ptr(), WS_POPUP,
        0, 0, 0, 0,
        null_mut(), null_mut(), GetModuleHandleW(null()), null(),
    )
}

/// Reserves the edges and puts the frame up.
unsafe fn show() {
    let strip = wide("CaeFrameStrip");
    let mut new: Vec<isize> = Vec::new();
    for _ in spots() {
        new.extend((0..3).map(|_| window(&strip, 0) as isize));
        new.push(window(&strip, WS_EX_LAYERED | WS_EX_TRANSPARENT) as isize);
    }
    WINDOWS.set(new);
    apply_config();
    DIRTY.store(true, Relaxed);
    layout(true);
    for win in windows() {
        ShowWindow(win as HWND, SW_SHOWNOACTIVATE);
    }
    sink();
}

/// Gives the edges back.
unsafe fn hide() {
    for win in WINDOWS.take() {
        SHAppBarMessage(ABM_REMOVE, &mut appbar(win as HWND));
        DestroyWindow(win as HWND);
    }
}

unsafe fn run() {
    // real pixels on every monitor, whatever its scale
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let class = wide("CaeFrameMain");
    let strip_class = wide("CaeFrameStrip");
    for name in [&class, &strip_class] {
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(null()), lpszClassName: name.as_ptr(), ..zeroed() };
        RegisterClassW(&wc);
    }
    TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Relaxed);
    // hidden and top-level, so it hears the taskbar's restart
    let main = CreateWindowExW(0, class.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), GetModuleHandleW(null()), null());
    SetTimer(main, 1, 250, None);
    let mut msg: MSG = zeroed();
    while winrust_common::msg::next(&mut msg) {
        DispatchMessageW(&msg);
    }
    DestroyWindow(main);
}

/// Called by the bar: runs the frame's thread while the style is Caelestia.
pub(crate) fn sync() {
    static FIRST: AtomicBool = AtomicBool::new(true);
    static RUNNING: AtomicBool = AtomicBool::new(false);
    let on = winrust_common::style::caelestia();
    // the bar may have closed before it could give Windows its theme back
    if FIRST.swap(false, Relaxed) && !on {
        crate::shared::spawn(crate::system_theme::restore_apps);
    }
    if on {
        crate::shared::spawn_one(&RUNNING, || unsafe { run() });
    }
}
