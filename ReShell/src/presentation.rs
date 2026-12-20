//! Opt-in Presentation Spotlight (double-tap Left Ctrl) & Native Keycast Pill (#WinRust).
//! Zero hooks, zero worker threads, and zero overlay windows are created when both features are disabled.
#![allow(unsafe_op_in_unsafe_fn)]
#![allow(dead_code)] // fork WIP: no caller routes this subsystem from main() yet (fork HEAD state, kept for the upcoming wiring)
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const DOUBLE_TAP_WINDOW_MS: u64 = 320;
const MAX_HOLD_TAP_MS: u64 = 280;
const KEYCAST_TIMER_ID: usize = 1;
const WM_KEYCAST_UPDATE: u32 = WM_APP + 41;

static ENABLED: AtomicBool = AtomicBool::new(false);
static SPOTLIGHT_ENABLED: AtomicBool = AtomicBool::new(false);
static KEYCAST_ENABLED: AtomicBool = AtomicBool::new(false);
static KEYCAST_MODS_ONLY: AtomicBool = AtomicBool::new(false);

static SPOTLIGHT_RADIUS: AtomicU32 = AtomicU32::new(160);
static SPOTLIGHT_ZOOM_X100: AtomicU32 = AtomicU32::new(200);
static SPOTLIGHT_DIM_ALPHA: AtomicU8 = AtomicU8::new(165);
static KEYCAST_DURATION_MS: AtomicU32 = AtomicU32::new(1400);

static SPOTLIGHT_HWND: AtomicIsize = AtomicIsize::new(0);
static KEYCAST_HWND: AtomicIsize = AtomicIsize::new(0);
static KEYCAST_STARTING: AtomicBool = AtomicBool::new(false);

static DETECTOR: Mutex<DoubleTapDetector> = Mutex::new(DoubleTapDetector::new());
static KEYCAST_TEXT: Mutex<String> = Mutex::new(String::new());

/// Pure-Rust double-tap detector for Left Ctrl (`VK_LCONTROL`).
/// Rejects chords such as `Ctrl+C` or `Ctrl+V` and resets cleanly after triggering.
#[derive(Debug, Default)]
pub struct DoubleTapDetector {
    held: bool,
    press_ms: u64,
    interrupted: bool,
    last_clean_tap_ms: Option<u64>,
}

impl DoubleTapDetector {
    pub const fn new() -> Self {
        Self {
            held: false,
            press_ms: 0,
            interrupted: false,
            last_clean_tap_ms: None,
        }
    }

    pub fn feed(&mut self, vk: u32, down: bool, now_ms: u64) -> bool {
        if vk == VK_LCONTROL as u32 || vk == VK_CONTROL as u32 {
            if down {
                if !self.held {
                    self.held = true;
                    self.press_ms = now_ms;
                    self.interrupted = false;
                }
                return false;
            }
            if !self.held {
                return false;
            }
            self.held = false;
            let hold_ok = now_ms.saturating_sub(self.press_ms) <= MAX_HOLD_TAP_MS;
            if self.interrupted || !hold_ok {
                self.last_clean_tap_ms = None;
                return false;
            }
            if let Some(prev) = self.last_clean_tap_ms {
                if now_ms.saturating_sub(prev) <= DOUBLE_TAP_WINDOW_MS {
                    self.last_clean_tap_ms = None;
                    return true;
                }
            }
            self.last_clean_tap_ms = Some(now_ms);
            return false;
        }

        if down {
            if self.held {
                self.interrupted = true;
            }
            self.last_clean_tap_ms = None;
        }
        false
    }
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk as u16,
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL | VK_LSHIFT | VK_RSHIFT | VK_SHIFT | VK_LMENU | VK_RMENU | VK_MENU | VK_LWIN | VK_RWIN
    )
}

fn key_display_name(vk: u32) -> Option<String> {
    if is_modifier_vk(vk) {
        return None;
    }
    let name = match vk as u16 {
        VK_ESCAPE => "Esc".into(),
        VK_RETURN => "Enter".into(),
        VK_SPACE => "Space".into(),
        VK_TAB => "Tab".into(),
        VK_BACK => "Backspace".into(),
        VK_DELETE => "Del".into(),
        VK_INSERT => "Ins".into(),
        VK_HOME => "Home".into(),
        VK_END => "End".into(),
        VK_PRIOR => "PgUp".into(),
        VK_NEXT => "PgDn".into(),
        VK_LEFT => "Left".into(),
        VK_UP => "Up".into(),
        VK_RIGHT => "Right".into(),
        VK_DOWN => "Down".into(),
        VK_CAPITAL => "CapsLock".into(),
        VK_SNAPSHOT => "PrtSc".into(),
        0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        _ => format!("VK_{vk:02X}"),
    };
    Some(name)
}

/// Formats a keyboard event into a human-readable keycast label, respecting `modifiers_only`.
pub fn format_chord(ctrl: bool, alt: bool, shift: bool, win: bool, vk: u32, modifiers_only: bool) -> Option<String> {
    let key = key_display_name(vk)?;
    let has_mod = ctrl || alt || shift || win;
    if modifiers_only && !has_mod {
        return None;
    }
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if win {
        parts.push("Win");
    }
    if parts.is_empty() {
        Some(key)
    } else {
        let mut out = parts.join(" + ");
        out.push_str(" + ");
        out.push_str(&key);
        Some(out)
    }
}

/// Synchronizes cached atomic configuration on startup and whenever `WINRUST_CONFIG_CHANGED` fires.
pub fn sync() {
    let cfg = winrust_common::config::load().presentation;
    SPOTLIGHT_ENABLED.store(cfg.spotlight_enabled, Relaxed);
    KEYCAST_ENABLED.store(cfg.keycast_enabled, Relaxed);
    KEYCAST_MODS_ONLY.store(cfg.keycast_modifiers_only, Relaxed);
    SPOTLIGHT_RADIUS.store(cfg.spotlight_radius.clamp(80, 360), Relaxed);
    let zoom_x100 = (cfg.spotlight_zoom.clamp(1.25, 4.0) * 100.0).round() as u32;
    SPOTLIGHT_ZOOM_X100.store(zoom_x100, Relaxed);
    SPOTLIGHT_DIM_ALPHA.store(cfg.spotlight_dim_alpha.clamp(40, 230), Relaxed);
    KEYCAST_DURATION_MS.store(cfg.keycast_duration_ms.clamp(400, 4000), Relaxed);
    ENABLED.store(cfg.spotlight_enabled || cfg.keycast_enabled, Relaxed);

    if !cfg.spotlight_enabled {
        close_window_if_open(&SPOTLIGHT_HWND);
    }
    if !cfg.keycast_enabled {
        close_window_if_open(&KEYCAST_HWND);
    }
}

fn close_window_if_open(slot: &AtomicIsize) {
    let hw = slot.load(Relaxed);
    if hw != 0 {
        unsafe { PostMessageW(hw as HWND, WM_CLOSE, 0, 0) };
    }
}

/// Hook dispatch entrypoint called for non-injected, non-remote keyboard events.
pub unsafe fn handle_key(vk: u32, down: bool, ctrl: bool, alt: bool, shift: bool, win: bool) {
    if !ENABLED.load(Relaxed) {
        return;
    }

    if SPOTLIGHT_ENABLED.load(Relaxed) {
        let now = crate::remote::now_ms();
        let triggered = DETECTOR
            .lock()
            .map(|mut d| d.feed(vk, down, now))
            .unwrap_or(false);
        if triggered {
            toggle_spotlight();
        }
    }

    if KEYCAST_ENABLED.load(Relaxed) && down {
        if vk == VK_ESCAPE as u32 && SPOTLIGHT_HWND.load(Relaxed) != 0 {
            return;
        }
        let mods_only = KEYCAST_MODS_ONLY.load(Relaxed);
        let Some(label) = format_chord(ctrl, alt, shift, win, vk, mods_only) else {
            return;
        };
        let fg = GetForegroundWindow();
        if let Some(exe) = crate::remote::hwnd_exe_name(fg) {
            let cfg = winrust_common::config::load();
            if crate::remote::matches_process_list(&exe, &cfg.clipboard.excluded_processes) {
                return;
            }
        }
        show_keycast(label);
    }
}

// ---------- Spotlight Overlay ----------

struct SpotlightState {
    vx: i32,
    vy: i32,
    w: i32,
    h: i32,
    src_pixels: Vec<u32>,
    dim_pixels: Vec<u32>,
    dst_dc: HDC,
    dst_bmp: HBITMAP,
    dst_old: HGDIOBJ,
    dst_ptr: *mut u32,
    cursor_x: i32,
    cursor_y: i32,
    radius: i32,
    zoom_x100: i32,
    prev_box: Option<(i32, i32, i32, i32)>,
}

impl SpotlightState {
    unsafe fn capture_and_create(vx: i32, vy: i32, w: i32, h: i32, cx: i32, cy: i32) -> Option<Self> {
        if w <= 0 || h <= 0 {
            return None;
        }
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            bmiColors: [std::mem::zeroed()],
        };

        let src_dc = CreateCompatibleDC(screen_dc);
        let mut src_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let src_bmp = CreateDIBSection(src_dc, &bmi, DIB_RGB_COLORS, &mut src_ptr, std::ptr::null_mut(), 0);
        if src_dc.is_null() || src_bmp.is_null() || src_ptr.is_null() {
            if !src_bmp.is_null() { DeleteObject(src_bmp); }
            if !src_dc.is_null() { DeleteDC(src_dc); }
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return None;
        }
        let old_src = SelectObject(src_dc, src_bmp);
        BitBlt(src_dc, 0, 0, w, h, screen_dc, vx, vy, SRCCOPY);
        let total = (w as usize) * (h as usize);
        let raw_slice = std::slice::from_raw_parts(src_ptr as *const u32, total);

        let dim_alpha = SPOTLIGHT_DIM_ALPHA.load(Relaxed) as u32;
        let keep = 255u32.saturating_sub(dim_alpha);
        let mut src_pixels = Vec::with_capacity(total);
        let mut dim_pixels = Vec::with_capacity(total);
        for &px in raw_slice {
            let b = px & 0xFF;
            let g = (px >> 8) & 0xFF;
            let r = (px >> 16) & 0xFF;
            src_pixels.push(0xFF00_0000 | (r << 16) | (g << 8) | b);
            let db = (b * keep + 127) / 255;
            let dg = (g * keep + 127) / 255;
            let dr = (r * keep + 127) / 255;
            dim_pixels.push(0xFF00_0000 | (dr << 16) | (dg << 8) | db);
        }

        SelectObject(src_dc, old_src);
        DeleteObject(src_bmp);
        DeleteDC(src_dc);

        let dst_dc = CreateCompatibleDC(screen_dc);
        let mut dst_ptr_void: *mut std::ffi::c_void = std::ptr::null_mut();
        let dst_bmp = CreateDIBSection(dst_dc, &bmi, DIB_RGB_COLORS, &mut dst_ptr_void, std::ptr::null_mut(), 0);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        if dst_dc.is_null() || dst_bmp.is_null() || dst_ptr_void.is_null() {
            if !dst_bmp.is_null() { DeleteObject(dst_bmp); }
            if !dst_dc.is_null() { DeleteDC(dst_dc); }
            return None;
        }
        let dst_old = SelectObject(dst_dc, dst_bmp);
        let dst_ptr = dst_ptr_void as *mut u32;
        std::ptr::copy_nonoverlapping(dim_pixels.as_ptr(), dst_ptr, total);

        Some(Self {
            vx,
            vy,
            w,
            h,
            src_pixels,
            dim_pixels,
            dst_dc,
            dst_bmp,
            dst_old,
            dst_ptr,
            cursor_x: cx - vx,
            cursor_y: cy - vy,
            radius: SPOTLIGHT_RADIUS.load(Relaxed) as i32,
            zoom_x100: SPOTLIGHT_ZOOM_X100.load(Relaxed) as i32,
            prev_box: None,
        })
    }

    unsafe fn render(&mut self, hwnd: HWND) {
        let total = (self.w as usize) * (self.h as usize);
        let dst = std::slice::from_raw_parts_mut(self.dst_ptr, total);

        if let Some((px0, py0, px1, py1)) = self.prev_box.take() {
            for y in py0..py1 {
                let row_off = (y as usize) * (self.w as usize) + (px0 as usize);
                let len = (px1 - px0) as usize;
                dst[row_off..row_off + len].copy_from_slice(&self.dim_pixels[row_off..row_off + len]);
            }
        }

        let r_out = self.radius.clamp(80, 360);
        let r_in = (r_out - 2).max(1);
        let r_out2 = (r_out as i64) * (r_out as i64);
        let r_in2 = (r_in as i64) * (r_in as i64);
        let bx0 = (self.cursor_x - r_out - 2).clamp(0, self.w);
        let by0 = (self.cursor_y - r_out - 2).clamp(0, self.h);
        let bx1 = (self.cursor_x + r_out + 3).clamp(0, self.w);
        let by1 = (self.cursor_y + r_out + 3).clamp(0, self.h);

        let inv_zoom_fp = (100i64 << 16) / (self.zoom_x100.clamp(125, 400) as i64);
        let cx_i = self.cursor_x as i64;
        let cy_i = self.cursor_y as i64;
        let max_x = self.w - 1;
        let max_y = self.h - 1;

        for y in by0..by1 {
            let dy = (y as i64) - cy_i;
            let dy2 = dy * dy;
            let row_off = (y as usize) * (self.w as usize);
            let sy = (cy_i + ((dy * inv_zoom_fp) >> 16)).clamp(0, max_y as i64) as usize;
            let src_row = sy * (self.w as usize);
            for x in bx0..bx1 {
                let dx = (x as i64) - cx_i;
                let d2 = dx * dx + dy2;
                if d2 <= r_in2 {
                    let sx = (cx_i + ((dx * inv_zoom_fp) >> 16)).clamp(0, max_x as i64) as usize;
                    dst[row_off + x as usize] = self.src_pixels[src_row + sx];
                } else if d2 <= r_out2 {
                    dst[row_off + x as usize] = 0xFF_F0_F6_FF;
                }
            }
        }
        self.prev_box = Some((bx0, by0, bx1, by1));

        let dst_pt = POINT { x: self.vx, y: self.vy };
        let src_pt = POINT { x: 0, y: 0 };
        let sz = SIZE { cx: self.w, cy: self.h };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let screen_dc = GetDC(std::ptr::null_mut());
        UpdateLayeredWindow(hwnd, screen_dc, &dst_pt, &sz, self.dst_dc, &src_pt, 0, &blend, ULW_ALPHA);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
    }
}

impl Drop for SpotlightState {
    fn drop(&mut self) {
        unsafe {
            if !self.dst_dc.is_null() {
                SelectObject(self.dst_dc, self.dst_old);
                if !self.dst_bmp.is_null() {
                    DeleteObject(self.dst_bmp);
                }
                DeleteDC(self.dst_dc);
            }
        }
    }
}

fn toggle_spotlight() {
    let existing = SPOTLIGHT_HWND.load(Relaxed);
    if existing != 0 {
        unsafe { PostMessageW(existing as HWND, WM_CLOSE, 0, 0) };
        return;
    }
    std::thread::spawn(run_spotlight_window);
}

unsafe extern "system" fn spotlight_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { spotlight_body(hwnd, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

unsafe fn spotlight_body(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lp as *const CREATESTRUCTW);
            let ptr = cs.lpCreateParams as isize;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
            let state = &mut *(ptr as *mut SpotlightState);
            state.render(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if ptr != 0 {
                let state = &mut *(ptr as *mut SpotlightState);
                let lx = (lp as u32 & 0xFFFF) as i16 as i32;
                let ly = ((lp as u32 >> 16) & 0xFFFF) as i16 as i32;
                state.cursor_x = lx;
                state.cursor_y = ly;
                state.render(hwnd);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if ptr != 0 {
                let state = &mut *(ptr as *mut SpotlightState);
                let delta = ((wp >> 16) as u16) as i16;
                let step = if delta >= 0 { 1 } else { -1 };
                if GetKeyState(VK_SHIFT as i32) < 0 {
                    state.radius = (state.radius + step * 16).clamp(80, 360);
                } else {
                    state.zoom_x100 = (state.zoom_x100 + step * 25).clamp(125, 400);
                }
                state.render(hwnd);
            }
            0
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => {
            DestroyWindow(hwnd);
            0
        }
        WM_RBUTTONDOWN | WM_LBUTTONDOWN | WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            SPOTLIGHT_HWND.store(0, Relaxed);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if ptr != 0 {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr as *mut SpotlightState));
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn run_spotlight_window() {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(GetSystemMetrics(SM_CXSCREEN));
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(GetSystemMetrics(SM_CYSCREEN));
        let mut pt = POINT { x: vx + w / 2, y: vy + h / 2 };
        let _ = GetCursorPos(&mut pt);

        let Some(state) = SpotlightState::capture_and_create(vx, vy, w, h, pt.x, pt.y) else {
            return;
        };
        let boxed = Box::into_raw(Box::new(state));

        let cls: Vec<u16> = "WinRustPresentationSpotlight\0".encode_utf16().collect();
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(spotlight_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: cls.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            cls.as_ptr(),
            cls.as_ptr(),
            WS_POPUP,
            vx,
            vy,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            boxed.cast(),
        );
        if hwnd.is_null() {
            drop(Box::from_raw(boxed));
            return;
        }
        SPOTLIGHT_HWND.store(hwnd as isize, Relaxed);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetForegroundWindow(hwnd);
        SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW));

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// ---------- Native Keycast Pill ----------

fn show_keycast(label: String) {
    if let Ok(mut guard) = KEYCAST_TEXT.lock() {
        *guard = label;
    }
    let hw = KEYCAST_HWND.load(Relaxed);
    if hw != 0 {
        unsafe { PostMessageW(hw as HWND, WM_KEYCAST_UPDATE, 0, 0) };
        return;
    }
    if KEYCAST_STARTING.compare_exchange(false, true, Relaxed, Relaxed).is_ok() {
        std::thread::spawn(run_keycast_window);
    }
}

unsafe fn position_and_show_keycast(hwnd: HWND, text: &str) {
    let screen_w = GetSystemMetrics(SM_CXSCREEN).max(640);
    let screen_h = GetSystemMetrics(SM_CYSCREEN).max(480);
    let est_w = ((text.chars().count() as i32) * 14 + 44).clamp(130, (screen_w * 3) / 4);
    let pill_h = 46;
    let x = (screen_w - est_w) / 2;
    let y = screen_h - pill_h - 86;

    let rgn: HRGN = CreateRoundRectRgn(0, 0, est_w + 1, pill_h + 1, 18, 18);
    SetWindowRgn(hwnd, rgn, 1);
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, est_w, pill_h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    InvalidateRect(hwnd, std::ptr::null(), 1);
    let duration = KEYCAST_DURATION_MS.load(Relaxed).clamp(400, 4000);
    SetTimer(hwnd, KEYCAST_TIMER_ID, duration, None);
}

unsafe extern "system" fn keycast_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { keycast_body(hwnd, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

unsafe fn keycast_body(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_KEYCAST_UPDATE => {
            let text = KEYCAST_TEXT.lock().map(|g| g.clone()).unwrap_or_default();
            if !text.is_empty() {
                position_and_show_keycast(hwnd, &text);
            }
            0
        }
        WM_TIMER if wp == KEYCAST_TIMER_ID => {
            KillTimer(hwnd, KEYCAST_TIMER_ID);
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);

            let bg = CreateSolidBrush(0x0024_1E1A); // dark slate BGR
            FillRect(hdc, &rc, bg);
            DeleteObject(bg);

            let text = KEYCAST_TEXT.lock().map(|g| g.clone()).unwrap_or_default();
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let font_name: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
            let font: HFONT = CreateFontW(
                -19,
                0,
                0,
                0,
                FW_SEMIBOLD as i32,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                font_name.as_ptr(),
            );
            let old_font = SelectObject(hdc, font);
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, 0x00FF_FFFF);
            DrawTextW(
                hdc,
                wide.as_mut_ptr(),
                wide.len() as i32,
                &mut rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP,
            );
            SelectObject(hdc, old_font);
            DeleteObject(font);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KEYCAST_HWND.store(0, Relaxed);
            KEYCAST_STARTING.store(false, Relaxed);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn run_keycast_window() {
    unsafe {
        let cls: Vec<u16> = "WinRustKeycastPill\0".encode_utf16().collect();
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(keycast_proc),
            hInstance: hinst,
            lpszClassName: cls.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            cls.as_ptr(),
            cls.as_ptr(),
            WS_POPUP,
            0,
            0,
            200,
            46,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            KEYCAST_STARTING.store(false, Relaxed);
            return;
        }
        SetLayeredWindowAttributes(hwnd, 0, 228, LWA_ALPHA);
        KEYCAST_HWND.store(hwnd as isize, Relaxed);
        KEYCAST_STARTING.store(false, Relaxed);
        PostMessageW(hwnd, WM_KEYCAST_UPDATE, 0, 0);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_tap_triggers_on_clean_lctrl_pair() {
        let mut d = DoubleTapDetector::new();
        let lctrl = VK_LCONTROL as u32;
        assert!(!d.feed(lctrl, true, 100));
        assert!(!d.feed(lctrl, false, 160));
        assert!(!d.feed(lctrl, true, 280));
        assert!(d.feed(lctrl, false, 340));
        // Must reset cleanly after firing so a 3rd tap does not fire again.
        assert!(!d.feed(lctrl, true, 410));
        assert!(!d.feed(lctrl, false, 470));
    }

    #[test]
    fn double_tap_rejects_ctrl_chord_and_slow_tap() {
        let mut d = DoubleTapDetector::new();
        let lctrl = VK_LCONTROL as u32;
        // Ctrl+C interrupted tap
        assert!(!d.feed(lctrl, true, 100));
        assert!(!d.feed(b'C' as u32, true, 120));
        assert!(!d.feed(lctrl, false, 150));
        assert!(!d.feed(lctrl, true, 220));
        assert!(!d.feed(lctrl, false, 270));

        // Slow gap (> 320 ms)
        let mut slow = DoubleTapDetector::new();
        assert!(!slow.feed(lctrl, true, 100));
        assert!(!slow.feed(lctrl, false, 150));
        assert!(!slow.feed(lctrl, true, 600));
        assert!(!slow.feed(lctrl, false, 650));
    }

    #[test]
    fn format_chord_formats_combos_and_respects_modifiers_only() {
        assert_eq!(format_chord(true, false, true, false, b'S' as u32, false), Some("Ctrl + Shift + S".into()));
        assert_eq!(format_chord(false, false, false, true, b'E' as u32, true), Some("Win + E".into()));
        assert_eq!(format_chord(false, false, false, false, VK_RETURN as u32, false), Some("Enter".into()));
        assert_eq!(format_chord(false, false, false, false, b'A' as u32, true), None);
        assert_eq!(format_chord(true, false, false, false, VK_LCONTROL as u32, false), None);
    }
}
