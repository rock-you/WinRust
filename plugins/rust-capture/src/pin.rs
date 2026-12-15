//! `F3` Always-on-top Pin windows: cursor-anchored smooth zoom, 8-way resize, `Ctrl+Wheel` opacity,
//! click-through ghost mode, color groups + one-click snap-tiling, Cold Memory Governor (`zipx::deflate`),
//! and right-click OCR / translation integration.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{ocr, translate};
use std::{
    cell::RefCell,
    collections::HashMap,
    ptr::{null, null_mut},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Graphics::GdiPlus::{GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToFile, GpBitmap, GpImage},
    System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, SystemInformation::GetLocalTime},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use winrust_common::{config, t, zipx};

pub static ACTIVE_PINS: AtomicUsize = AtomicUsize::new(0);
pub static ON_ZERO_PINS: std::sync::Mutex<Option<Box<dyn Fn() + Send + Sync>>> = std::sync::Mutex::new(None);

const GROUP_COLORS: [u32; 8] = [
    0x0044_8AFF, // Blue
    0x0052_D681, // Green
    0x00FF_B74D, // Amber
    0x00FF_5252, // Red
    0x00BA_68C8, // Purple
    0x0026_C6DA, // Cyan
    0x00FF_8A65, // Coral
    0x0090_A4AE, // Slate
];

/// Cold-compressible BGRA backing store for idle 4K pins.
pub struct ColdBuffer {
    pub w: i32,
    pub h: i32,
    raw: Option<Vec<u8>>,
    compressed: Option<Vec<u8>>,
}

impl ColdBuffer {
    pub fn new(w: i32, h: i32, bgra: Vec<u8>) -> Self {
        Self { w, h, raw: Some(bgra), compressed: None }
    }

    pub fn compress_cold(&mut self) -> bool {
        if let Some(raw) = self.raw.take() {
            self.compressed = Some(zipx::deflate(&raw));
            true
        } else {
            false
        }
    }

    pub fn ensure_warm(&mut self) -> Option<&[u8]> {
        if self.raw.is_none() {
            if let Some(comp) = self.compressed.take() {
                let mut out = Vec::with_capacity((self.w * self.h * 4).max(0) as usize);
                if zipx::inflate(&comp[..], &mut out, &mut |_| true).is_ok() {
                    self.raw = Some(out);
                } else {
                    self.compressed = Some(comp);
                }
            }
        }
        self.raw.as_deref()
    }

    pub fn is_cold(&self) -> bool {
        self.raw.is_none() && self.compressed.is_some()
    }
}

struct PinState {
    hwnd: HWND,
    buf: ColdBuffer,
    hbmp: Option<HBITMAP>,
    zoom: f32,
    alpha: u8,
    ghost: bool,
    group: u8,
    last_active: Instant,
    dragging: bool,
    drag_start: POINT,
    win_start: RECT,
    overlay_text: Option<String>,
}

thread_local! {
    static PINS: RefCell<HashMap<isize, PinState>> = RefCell::new(HashMap::new());
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

unsafe fn bgra_to_hbitmap(w: i32, h: i32, bgra: &[u8]) -> Option<HBITMAP> {
    let sdc = GetDC(null_mut());
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bits = null_mut();
    let hbmp = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    ReleaseDC(null_mut(), sdc);
    if hbmp.is_null() || bits.is_null() {
        return None;
    }
    let expected = (w * h * 4) as usize;
    if bgra.len() >= expected {
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, expected);
    }
    Some(hbmp)
}

pub unsafe fn spawn_pin_bgra(x: i32, y: i32, w: i32, h: i32, bgra: Vec<u8>) {
    let hi = GetModuleHandleW(null());
    let cls = wide("WinRustPinWnd");
    static REG: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    REG.get_or_init(|| {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(pin_proc);
        wc.hInstance = hi;
        wc.hCursor = LoadCursorW(null_mut(), IDC_SIZEALL);
        wc.lpszClassName = cls.as_ptr();
        RegisterClassW(&wc);
    });

    let hw = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        cls.as_ptr(),
        wide("WinRust Pin").as_ptr(),
        WS_POPUP | WS_THICKFRAME,
        x, y, w.max(40), h.max(40),
        null_mut(), null_mut(), hi, null(),
    );
    if hw.is_null() {
        return;
    }
    let hbmp = bgra_to_hbitmap(w, h, &bgra);
    SetLayeredWindowAttributes(hw, 0, 255, LWA_ALPHA);
    SetTimer(hw, 1, 5000, None); // Cold memory governor sweep

    PINS.with_borrow_mut(|m| {
        m.insert(
            hw as isize,
            PinState {
                hwnd: hw,
                buf: ColdBuffer::new(w, h, bgra),
                hbmp,
                zoom: 1.0,
                alpha: 255,
                ghost: false,
                group: 0,
                last_active: Instant::now(),
                dragging: false,
                drag_start: POINT { x: 0, y: 0 },
                win_start: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                overlay_text: None,
            },
        );
    });
    ACTIVE_PINS.fetch_add(1, Relaxed);
    ShowWindow(hw, SW_SHOW);
    UpdateWindow(hw);
}

/// Pins the current clipboard image (or renders clipboard text into a clean card).
pub unsafe fn pin_from_clipboard() {
    if OpenClipboard(null_mut()) == 0 {
        return;
    }
    let mut pinned = false;
    if IsClipboardFormatAvailable(8 /* CF_DIB */) != 0 {
        let h = GetClipboardData(8);
        if !h.is_null() {
            let p = GlobalLock(h as _) as *const u8;
            let sz = GlobalSize(h as _);
            if !p.is_null() && sz >= 40 {
                let dib = std::slice::from_raw_parts(p, sz).to_vec();
                GlobalUnlock(h as _);
                CloseClipboard();
                if let Some((w, h_px, bgra)) = dib_to_bgra(&dib) {
                    let mut pt: POINT = std::mem::zeroed();
                    GetCursorPos(&mut pt);
                    spawn_pin_bgra(pt.x - w / 2, pt.y - h_px / 2, w, h_px, bgra);
                    pinned = true;
                }
            } else {
                GlobalUnlock(h as _);
                CloseClipboard();
            }
        } else {
            CloseClipboard();
        }
    } else if IsClipboardFormatAvailable(13 /* CF_UNICODETEXT */) != 0 {
        let h = GetClipboardData(13);
        let mut txt = String::new();
        if !h.is_null() {
            let p = GlobalLock(h as _) as *const u16;
            if !p.is_null() {
                let cap = GlobalSize(h as _) / 2;
                let n = (0..cap).take_while(|&i| *p.add(i) != 0).count();
                txt = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                GlobalUnlock(h as _);
            }
        }
        CloseClipboard();
        if !txt.trim().is_empty() {
            let (w, h_px, bgra) = render_text_card(&txt);
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            spawn_pin_bgra(pt.x - w / 2, pt.y - h_px / 2, w, h_px, bgra);
            pinned = true;
        }
    } else {
        CloseClipboard();
    }
    if !pinned {
        // Fallback: no pin spawned
        maybe_quit_when_empty();
    }
}

unsafe fn dib_to_bgra(dib: &[u8]) -> Option<(i32, i32, Vec<u8>)> {
    if dib.len() < 40 {
        return None;
    }
    let header_sz = u32::from_le_bytes(dib[0..4].try_into().unwrap()) as usize;
    let w = i32::from_le_bytes(dib[4..8].try_into().unwrap());
    let h = i32::from_le_bytes(dib[8..12].try_into().unwrap()).abs();
    let bpp = u16::from_le_bytes(dib[14..16].try_into().unwrap());
    let clr = u32::from_le_bytes(dib[32..36].try_into().unwrap()) as usize;
    let pal = if clr > 0 { clr } else if bpp <= 8 { 1usize << bpp } else { 0 };
    let off = header_sz + pal * 4;
    if w <= 0 || h <= 0 || off > dib.len() {
        return None;
    }
    let sdc = GetDC(null_mut());
    let hbmp = CreateDIBitmap(sdc, dib.as_ptr().cast(), CBM_INIT as u32, dib[off..].as_ptr().cast(), dib.as_ptr().cast(), DIB_RGB_COLORS);
    if hbmp.is_null() {
        ReleaseDC(null_mut(), sdc);
        return None;
    }
    let mem = CreateCompatibleDC(sdc);
    let old = SelectObject(mem, hbmp);
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    GetDIBits(mem, hbmp, 0, h as u32, bgra.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
    SelectObject(mem, old);
    DeleteDC(mem);
    DeleteObject(hbmp);
    ReleaseDC(null_mut(), sdc);
    Some((w, h, bgra))
}

unsafe fn render_text_card(text: &str) -> (i32, i32, Vec<u8>) {
    let w = 420;
    let lines = text.lines().count().clamp(2, 16) as i32;
    let h = (lines * 22 + 28).clamp(80, 420);
    let sdc = GetDC(null_mut());
    let mem = CreateCompatibleDC(sdc);
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bits = null_mut();
    let hbmp = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    let old = SelectObject(mem, hbmp);
    let pal = winrust_common::style::pal();
    let bg = CreateSolidBrush(pal.bg);
    FillRect(mem, &RECT { left: 0, top: 0, right: w, bottom: h }, bg);
    DeleteObject(bg);
    SetBkMode(mem, TRANSPARENT as i32);
    SetTextColor(mem, pal.text);
    let font = CreateFontW(-16, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Consolas").as_ptr());
    let of = SelectObject(mem, font as _);
    let mut r = RECT { left: 14, top: 14, right: w - 14, bottom: h - 14 };
    let mut wt = wide(text);
    DrawTextW(mem, wt.as_mut_ptr(), -1, &mut r, DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX);
    SelectObject(mem, of);
    DeleteObject(font as _);
    let bgra = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
    SelectObject(mem, old);
    DeleteDC(mem);
    DeleteObject(hbmp);
    ReleaseDC(null_mut(), sdc);
    (w, h, bgra)
}

pub fn compute_tile_rects(work: RECT, sizes: &[(i32, i32)], gap: i32) -> Vec<RECT> {
    let mut out = Vec::with_capacity(sizes.len());
    let mut x = work.left + 16;
    let mut y = work.top + 16;
    let mut row_h = 0i32;
    for &(w, h) in sizes {
        let w = w.max(40);
        let h = h.max(40);
        if x > work.left + 16 && x + w > work.right - 16 {
            x = work.left + 16;
            y += row_h + gap;
            row_h = 0;
        }
        out.push(RECT { left: x, top: y, right: x + w, bottom: y + h });
        x += w + gap;
        row_h = row_h.max(h);
    }
    out
}

unsafe fn tile_group(group: u8) {
    let hwnds: Vec<(HWND, i32, i32)> = PINS.with_borrow(|m| {
        m.values()
            .filter(|p| p.group == group)
            .map(|p| (p.hwnd, ((p.buf.w as f32) * p.zoom) as i32, ((p.buf.h as f32) * p.zoom) as i32))
            .collect()
    });
    if hwnds.is_empty() {
        return;
    }
    let mon = MonitorFromWindow(hwnds[0].0, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(mon, &mut mi);
    let sizes: Vec<(i32, i32)> = hwnds.iter().map(|&(_, w, h)| (w, h)).collect();
    for ((hw, _, _), dst) in hwnds.into_iter().zip(compute_tile_rects(mi.rcWork, &sizes, 12)) {
        SetWindowPos(hw, HWND_TOPMOST, dst.left, dst.top, dst.right - dst.left, dst.bottom - dst.top, SWP_NOACTIVATE);
    }
}

unsafe fn copy_beautified_pin_image(hw: HWND) {
    let data = PINS.with_borrow_mut(|m| {
        let p = m.get_mut(&(hw as isize))?;
        p.last_active = Instant::now();
        let bgra = p.buf.ensure_warm()?.to_vec();
        Some((p.buf.w, p.buf.h, bgra))
    });
    if let Some((w, h, bgra)) = data {
        let (framed, ow, oh) = crate::markup::beautify_bgra(&bgra, w, h, 24, 14, 0x002B_324B, 0x0018_1C2B);
        if let Some(hbmp) = bgra_to_hbitmap(ow, oh, &framed) {
            if OpenClipboard(hw) != 0 {
                EmptyClipboard();
                if SetClipboardData(2, hbmp as _).is_null() {
                    DeleteObject(hbmp);
                }
                CloseClipboard();
            } else {
                DeleteObject(hbmp);
            }
        }
    }
}

unsafe fn maybe_quit_when_empty() {
    if ACTIVE_PINS.load(Relaxed) == 0 {
        if let Some(cb) = ON_ZERO_PINS.lock().unwrap().as_ref() {
            cb();
        }
    }
}

unsafe fn copy_pin_image(hw: HWND) {
    let data = PINS.with_borrow_mut(|m| {
        let p = m.get_mut(&(hw as isize))?;
        p.last_active = Instant::now();
        let bgra = p.buf.ensure_warm()?.to_vec();
        Some((p.buf.w, p.buf.h, bgra))
    });
    if let Some((w, h, bgra)) = data {
        if let Some(hbmp) = bgra_to_hbitmap(w, h, &bgra) {
            if OpenClipboard(hw) != 0 {
                EmptyClipboard();
                if SetClipboardData(2, hbmp as _).is_null() {
                    DeleteObject(hbmp);
                }
                CloseClipboard();
            } else {
                DeleteObject(hbmp);
            }
        }
    }
}

unsafe fn save_pin_png(hw: HWND) {
    let data = PINS.with_borrow_mut(|m| {
        let p = m.get_mut(&(hw as isize))?;
        let bgra = p.buf.ensure_warm()?.to_vec();
        Some((p.buf.w, p.buf.h, bgra))
    });
    if let Some((w, h, bgra)) = data {
        if let Some(hbmp) = bgra_to_hbitmap(w, h, &bgra) {
            let dir = std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(r"Pictures\Screenshots");
            let _ = std::fs::create_dir_all(&dir);
            let mut t: SYSTEMTIME = std::mem::zeroed();
            GetLocalTime(&mut t);
            let p = dir.join(format!("Pin {:04}-{:02}-{:02} {:02}-{:02}-{:02}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond));
            let mut gb: *mut GpBitmap = null_mut();
            if GdipCreateBitmapFromHBITMAP(hbmp, null_mut(), &mut gb) == 0 && !gb.is_null() {
                let png = windows_sys::core::GUID { data1: 0x557c_f406, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e] };
                GdipSaveImageToFile(gb as *mut GpImage, wide(&p.to_string_lossy()).as_ptr(), &png, null());
                GdipDisposeImage(gb as *mut GpImage);
            }
            DeleteObject(hbmp);
        }
    }
}

unsafe fn show_pin_menu(hw: HWND, x: i32, y: i32) {
    let (group, ghost) = PINS.with_borrow(|m| m.get(&(hw as isize)).map(|p| (p.group, p.ghost)).unwrap_or((0, false)));
    let m = CreatePopupMenu();
    let add = |id: usize, txt: &str| { AppendMenuW(m, MF_STRING, id, wide(txt).as_ptr()); };
    add(1, t!("Копировать изображение", "Copy image", zh: "复制图片"));
    add(9, t!("Копировать в красивой рамке (B)", "Beautify & Copy (B)", zh: "美框阴影并复制 (B)"));
    add(2, t!("Сохранить PNG", "Save PNG", zh: "保存为 PNG"));
    add(3, t!("Распознать текст (OCR)", "Extract Text (OCR)", zh: "识别文字 (OCR)"));
    if config::load().capture.translate.enabled {
        add(4, t!("Перевести 1:1", "Translate 1:1", zh: "1:1 原位翻译"));
    }
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    add(5, if ghost { t!("Отключить сквозной клик", "Disable click-through", zh: "关闭鼠标穿透") } else { t!("Сквозной клик (Призрак)", "Enable click-through", zh: "开启鼠标穿透") });
    add(6, &format!("{} ({})", t!("Выровнять группу", "Tile group", zh: "一键平铺当前颜色组"), group + 1));
    add(7, t!("Следующий цвет группы", "Next group color", zh: "切换分组颜色"));
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    add(8, t!("Закрыть (Esc)", "Close Pin (Esc)", zh: "关闭贴图 (Esc)"));

    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, x, y, 0, hw, null());
    DestroyMenu(m);
    match cmd {
        1 => copy_pin_image(hw),
        2 => save_pin_png(hw),
        3 => {
            let res = PINS.with_borrow_mut(|m| {
                let p = m.get_mut(&(hw as isize))?;
                let bgra = p.buf.ensure_warm()?.to_vec();
                Some((p.buf.w as u32, p.buf.h as u32, bgra))
            });
            if let Some((w, h, bgra)) = res {
                std::thread::spawn(move || {
                    if let Ok(out) = ocr::recognize_best(&bgra, w, h) {
                        ocr::show_ocr_result_window("WinRust Live Text OCR", &out.full_text());
                    }
                });
            }
        }
        4 => {
            let res = PINS.with_borrow_mut(|m| {
                let p = m.get_mut(&(hw as isize))?;
                if p.overlay_text.is_some() {
                    p.overlay_text = None;
                    return None;
                }
                let bgra = p.buf.ensure_warm()?.to_vec();
                Some((p.buf.w as u32, p.buf.h as u32, bgra))
            });
            if let Some((w, h, bgra)) = res {
                let tcfg = config::load().capture.translate;
                if let Ok(o) = ocr::recognize_best(&bgra, w, h) {
                    let src_lines: Vec<String> = o.lines.into_iter().map(|l| l.text).collect();
                    if let Ok(tr) = translate::translate_lines(&tcfg, &src_lines) {
                        PINS.with_borrow_mut(|m| {
                            if let Some(p) = m.get_mut(&(hw as isize)) {
                                p.overlay_text = Some(tr.join("\n"));
                            }
                        });
                    }
                }
            }
            InvalidateRect(hw, null(), 0);
        }
        5 => {
            PINS.with_borrow_mut(|m| {
                if let Some(p) = m.get_mut(&(hw as isize)) {
                    p.ghost = !p.ghost;
                    let ex = GetWindowLongW(hw, GWL_EXSTYLE);
                    let new_ex = if p.ghost { ex | WS_EX_TRANSPARENT as i32 } else { ex & !(WS_EX_TRANSPARENT as i32) };
                    SetWindowLongW(hw, GWL_EXSTYLE, new_ex);
                }
            });
        }
        6 => tile_group(group),
        7 => {
            PINS.with_borrow_mut(|m| {
                if let Some(p) = m.get_mut(&(hw as isize)) {
                    p.group = (p.group + 1) % GROUP_COLORS.len() as u8;
                }
            });
            InvalidateRect(hw, null(), 0);
        }
        8 => {
            DestroyWindow(hw);
        }
        9 => copy_beautified_pin_image(hw),
        _ => {}
    }
}

unsafe extern "system" fn pin_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let wdc = BeginPaint(hw, &mut ps);
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(hw, &mut cr);
            let (cw, ch) = (cr.right.max(1), cr.bottom.max(1));
            PINS.with_borrow_mut(|m| {
                if let Some(p) = m.get_mut(&(hw as isize)) {
                    p.last_active = Instant::now();
                    if p.hbmp.is_none() {
                        if let Some(raw) = p.buf.ensure_warm().map(|s| s.to_vec()) {
                            p.hbmp = bgra_to_hbitmap(p.buf.w, p.buf.h, &raw);
                        }
                    }
                    if let Some(hb) = p.hbmp {
                        let mem = CreateCompatibleDC(wdc);
                        let old = SelectObject(mem, hb as _);
                        SetStretchBltMode(wdc, HALFTONE as i32);
                        StretchBlt(wdc, 0, 0, cw, ch, mem, 0, 0, p.buf.w.max(1), p.buf.h.max(1), SRCCOPY);
                        SelectObject(mem, old);
                        DeleteDC(mem);
                    }
                    // Group color border indicator (2px vivid border when grouped 1..8, 1px hairline when ungrouped)
                    let col = if p.group == 0 {
                        0x004A_4A4A
                    } else {
                        GROUP_COLORS[(p.group as usize - 1) % GROUP_COLORS.len()]
                    };
                    let br = CreateSolidBrush(col);
                    FrameRect(wdc, &cr, br);
                    if p.group > 0 {
                        let inner = RECT { left: cr.left + 1, top: cr.top + 1, right: cr.right - 1, bottom: cr.bottom - 1 };
                        FrameRect(wdc, &inner, br);
                    }
                    DeleteObject(br);

                    if let Some(ref tr) = p.overlay_text {
                        let bg = CreateSolidBrush(0x001E_1E1E);
                        FillRect(wdc, &cr, bg);
                        DeleteObject(bg);
                        SetBkMode(wdc, TRANSPARENT as i32);
                        SetTextColor(wdc, 0x00F5_F5F5);
                        let mut r = RECT { left: 10, top: 10, right: cw - 10, bottom: ch - 10 };
                        let mut wt = wide(tr);
                        DrawTextW(wdc, wt.as_mut_ptr(), -1, &mut r, DT_LEFT | DT_TOP | DT_WORDBREAK);
                    }
                }
            });
            EndPaint(hw, &mut ps);
            0
        }
        WM_TIMER if wp == 1 => {
            let cold_sec = config::load().capture.pin_cold_compress_sec.max(5) as u64;
            PINS.with_borrow_mut(|m| {
                if let Some(p) = m.get_mut(&(hw as isize)) {
                    if !p.buf.is_cold() && p.last_active.elapsed().as_secs() >= cold_sec {
                        if let Some(hb) = p.hbmp.take() {
                            DeleteObject(hb as _);
                        }
                        p.buf.compress_cold();
                    }
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            let mut wr: RECT = std::mem::zeroed();
            GetWindowRect(hw, &mut wr);
            PINS.with_borrow_mut(|m| {
                if let Some(p) = m.get_mut(&(hw as isize)) {
                    p.last_active = Instant::now();
                    p.dragging = true;
                    p.drag_start = pt;
                    p.win_start = wr;
                }
            });
            SetCapture(hw);
            0
        }
        WM_MOUSEMOVE => {
            let dragging = PINS.with_borrow(|m| m.get(&(hw as isize)).is_some_and(|p| p.dragging));
            if dragging {
                let mut pt: POINT = std::mem::zeroed();
                GetCursorPos(&mut pt);
                PINS.with_borrow_mut(|m| {
                    if let Some(p) = m.get_mut(&(hw as isize)) {
                        let dx = pt.x - p.drag_start.x;
                        let dy = pt.y - p.drag_start.y;
                        let w = p.win_start.right - p.win_start.left;
                        let h = p.win_start.bottom - p.win_start.top;
                        SetWindowPos(hw, HWND_TOPMOST, p.win_start.left + dx, p.win_start.top + dy, w, h, SWP_NOACTIVATE);
                    }
                });
            }
            0
        }
        WM_LBUTTONUP => {
            PINS.with_borrow_mut(|m| {
                if let Some(p) = m.get_mut(&(hw as isize)) {
                    p.dragging = false;
                }
            });
            ReleaseCapture();
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as f32 / 120.0;
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            PINS.with_borrow_mut(|m| {
                if let Some(p) = m.get_mut(&(hw as isize)) {
                    p.last_active = Instant::now();
                    if ctrl {
                        let na = (p.alpha as i32 + (delta * 20.0) as i32).clamp(40, 255) as u8;
                        p.alpha = na;
                        SetLayeredWindowAttributes(hw, 0, na, LWA_ALPHA);
                    } else {
                        let factor = if delta > 0.0 { 1.1 } else { 0.9 };
                        p.zoom = (p.zoom * factor).clamp(0.25, 6.0);
                        let mut wr: RECT = std::mem::zeroed();
                        GetWindowRect(hw, &mut wr);
                        let nw = ((p.buf.w as f32) * p.zoom).round() as i32;
                        let nh = ((p.buf.h as f32) * p.zoom).round() as i32;
                        SetWindowPos(hw, HWND_TOPMOST, wr.left, wr.top, nw.max(40), nh.max(40), SWP_NOACTIVATE);
                        InvalidateRect(hw, null(), 0);
                    }
                }
            });
            0
        }
        WM_RBUTTONUP => {
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            show_pin_menu(hw, pt.x, pt.y);
            0
        }
        WM_LBUTTONDBLCLK => {
            copy_pin_image(hw);
            DestroyWindow(hw);
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u16;
            if vk == VK_ESCAPE {
                DestroyWindow(hw);
            } else if (b'0' as u16..=b'8' as u16).contains(&vk) {
                let g = (vk - b'0' as u16) as u8;
                PINS.with_borrow_mut(|m| {
                    if let Some(p) = m.get_mut(&(hw as isize)) {
                        p.group = g;
                        p.last_active = Instant::now();
                    }
                });
                InvalidateRect(hw, null(), 0);
            } else if vk == b'T' as u16 {
                let g = PINS.with_borrow(|m| m.get(&(hw as isize)).map(|p| p.group).unwrap_or(0));
                tile_group(g);
            } else if vk == b'B' as u16 {
                copy_beautified_pin_image(hw);
            }
            0
        }
        WM_DESTROY => {
            PINS.with_borrow_mut(|m| {
                if let Some(p) = m.remove(&(hw as isize)) {
                    if let Some(hb) = p.hbmp {
                        DeleteObject(hb as _);
                    }
                }
            });
            let left = ACTIVE_PINS.fetch_sub(1, Relaxed).saturating_sub(1);
            if left == 0 {
                maybe_quit_when_empty();
            }
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_buffer_compress_and_warm_round_trip() {
        let raw = vec![42u8; 64 * 64 * 4];
        let mut buf = ColdBuffer::new(64, 64, raw.clone());
        assert!(!buf.is_cold());
        assert!(buf.compress_cold());
        assert!(buf.is_cold());
        let restored = buf.ensure_warm().unwrap();
        assert_eq!(restored, raw.as_slice());
        assert!(!buf.is_cold());
    }

    #[test]
    fn tile_rects_wrap_rows_inside_work_area() {
        let work = RECT { left: 0, top: 0, right: 500, bottom: 500 };
        let rects = compute_tile_rects(work, &[(220, 100), (220, 120), (220, 80)], 12);
        assert_eq!(rects.len(), 3);
        // First two fit on row 1; 3rd wraps below row 1 (y = 16 + 120 + 12 = 148)
        assert_eq!((rects[0].left, rects[0].top), (16, 16));
        assert_eq!((rects[1].left, rects[1].top), (248, 16));
        assert_eq!((rects[2].left, rects[2].top), (16, 148));
    }
}
