//! Region & window capture overlay: Per-Monitor V2 pixel freeze, window snap, dashed pixel magnifier
//! with 8 color formats (`C` copy, `Tab` cycle), `Shift+F1` repeat + `R` saved regions, vector markup toolbar,
//! live OCR, scrolling capture, and `F3` Pin handoff.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{
    markup::{self, Annotation, ArrowStyle, MarkupStack, Tool},
    ocr, pin, scroll,
};
use std::{
    cell::RefCell,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Dwm::DwmGetWindowAttribute,
        Gdi::*,
        GdiPlus::{GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToFile, GpBitmap, GpImage},
    },
    System::{DataExchange::*, LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime},
    UI::{HiDpi::SetThreadDpiAwarenessContext, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use winrust_common::{config, t};

pub static CAPTURE_OPEN: AtomicBool = AtomicBool::new(false);
static LAST_REGION: std::sync::Mutex<Option<RECT>> = std::sync::Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Selecting,
    Editing,
}

struct CapState {
    hwnd: HWND,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
    orig: HBITMAP,
    dim: HBITMAP,
    bgra: Vec<u8>,
    stage: Stage,
    sel: RECT,
    dragging_sel: bool,
    drag_a: (i32, i32),
    cursor: (i32, i32),
    snap_rects: Vec<RECT>,
    color_fmt: usize,
    tool: Tool,
    arrow_style: ArrowStyle,
    color: u32,
    stroke: f32,
    markup: MarkupStack,
    selected_ann: Option<u64>,
    drawing: bool,
    cur_ann: Option<Annotation>,
    tb_rects: Vec<(usize, RECT)>,
    font: HFONT,
    font_sm: HFONT,
    saved_idx: usize,
}

thread_local! {
    static CAP: RefCell<Option<CapState>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn norm_rect(a: (i32, i32), b: (i32, i32)) -> RECT {
    RECT { left: a.0.min(b.0), top: a.1.min(b.1), right: a.0.max(b.0), bottom: a.1.max(b.1) }
}

unsafe fn enum_visible_window_rects(vx: i32, vy: i32) -> Vec<RECT> {
    struct Ctx {
        vx: i32,
        vy: i32,
        out: Vec<RECT>,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> i32 {
        let ctx = unsafe { &mut *(l as *mut Ctx) };
        if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
            return 1;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, 14 /* DWMWA_CLOAKED */, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return 1;
        }
        let mut r: RECT = std::mem::zeroed();
        if DwmGetWindowAttribute(h, 9 /* DWMWA_EXTENDED_FRAME_BOUNDS */, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32) != 0 {
            GetWindowRect(h, &mut r);
        }
        r.left -= ctx.vx;
        r.right -= ctx.vx;
        r.top -= ctx.vy;
        r.bottom -= ctx.vy;
        if r.right - r.left >= 32 && r.bottom - r.top >= 32 {
            ctx.out.push(r);
        }
        1
    }
    let mut ctx = Ctx { vx, vy, out: Vec::new() };
    EnumWindows(Some(cb), &mut ctx as *mut Ctx as isize);
    ctx.out
}

unsafe fn capture_desktop() -> Option<(i32, i32, i32, i32, HBITMAP, HBITMAP, Vec<u8>)> {
    let prev = SetThreadDpiAwarenessContext(-4isize as _);
    let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    SetThreadDpiAwarenessContext(prev);
    if vw <= 0 || vh <= 0 {
        return None;
    }

    let sdc = GetDC(null_mut());
    let mem1 = CreateCompatibleDC(sdc);
    let orig = CreateCompatibleBitmap(sdc, vw, vh);
    let o1 = SelectObject(mem1, orig);
    BitBlt(mem1, 0, 0, vw, vh, sdc, vx, vy, SRCCOPY | 0x4000_0000);

    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = vw;
    bi.bmiHeader.biHeight = -vh;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;

    let mut bgra = vec![0u8; (vw * vh * 4) as usize];
    GetDIBits(mem1, orig, 0, vh as u32, bgra.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);

    let mut dim_bits = null_mut();
    let dim = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut dim_bits, null_mut(), 0);
    if !dim.is_null() && !dim_bits.is_null() {
        let dst = std::slice::from_raw_parts_mut(dim_bits as *mut u8, bgra.len());
        for (d, s) in dst.chunks_exact_mut(4).zip(bgra.chunks_exact(4)) {
            d[0] = (s[0] as u16 * 45 / 100) as u8;
            d[1] = (s[1] as u16 * 45 / 100) as u8;
            d[2] = (s[2] as u16 * 45 / 100) as u8;
            d[3] = 255;
        }
    }

    SelectObject(mem1, o1);
    DeleteDC(mem1);
    ReleaseDC(null_mut(), sdc);
    Some((vx, vy, vw, vh, orig, dim, bgra))
}

unsafe fn extract_region_bgra(st: &CapState, r: RECT) -> Option<(i32, i32, Vec<u8>)> {
    let w = (r.right - r.left).max(1);
    let h = (r.bottom - r.top).max(1);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for yy in 0..h {
        let sy = (r.top + yy).clamp(0, st.vh - 1);
        let src_off = ((sy * st.vw + r.left.clamp(0, st.vw - 1)) * 4) as usize;
        let copy_w = w.min(st.vw - r.left.clamp(0, st.vw - 1)).max(0) as usize * 4;
        let dst_off = (yy * w * 4) as usize;
        if src_off + copy_w <= st.bgra.len() && dst_off + copy_w <= out.len() {
            out[dst_off..dst_off + copy_w].copy_from_slice(&st.bgra[src_off..src_off + copy_w]);
        }
    }
    // Apply pixel mosaic annotations directly into BGRA
    for a in &st.markup.items {
        if a.tool == Tool::Mosaic {
            let mr = RECT {
                left: a.start.0.min(a.end.0) - r.left,
                top: a.start.1.min(a.end.1) - r.top,
                right: a.start.0.max(a.end.0) - r.left,
                bottom: a.start.1.max(a.end.1) - r.top,
            };
            markup::apply_mosaic_bgra(&mut out, w, h, mr, 10);
        }
    }
    Some((w, h, out))
}

/// Renders final region bitmap including vector markups + optional Beauty Frame.
unsafe fn build_final_bitmap(st: &CapState) -> Option<(HBITMAP, i32, i32, Vec<u8>)> {
    let r = st.sel;
    let (w, h, bgra) = extract_region_bgra(st, r)?;
    let sdc = GetDC(null_mut());
    let mem = CreateCompatibleDC(sdc);
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bits = null_mut();
    let bmp = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        DeleteDC(mem);
        ReleaseDC(null_mut(), sdc);
        return None;
    }
    std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
    let old = SelectObject(mem, bmp);
    markup::render_annotations(mem, &st.markup.items, -r.left, -r.top, st.font);
    SelectObject(mem, old);
    let mut final_bgra = std::slice::from_raw_parts(bits as *const u8, bgra.len()).to_vec();

    if st.markup.beauty_frame {
        if let Some((fbmp, fw, fh)) = markup::wrap_beauty_frame(bmp, w, h) {
            DeleteObject(bmp);
            let mem2 = CreateCompatibleDC(sdc);
            let old2 = SelectObject(mem2, fbmp);
            bi.bmiHeader.biWidth = fw;
            bi.bmiHeader.biHeight = -fh;
            final_bgra.resize((fw * fh * 4) as usize, 0);
            GetDIBits(mem2, fbmp, 0, fh as u32, final_bgra.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
            SelectObject(mem2, old2);
            DeleteDC(mem2);
            DeleteDC(mem);
            ReleaseDC(null_mut(), sdc);
            return Some((fbmp, fw, fh, final_bgra));
        }
    }
    DeleteDC(mem);
    ReleaseDC(null_mut(), sdc);
    Some((bmp, w, h, final_bgra))
}

unsafe fn commit_finish(copy: bool, save: bool, pin_it: bool) {
    let res = CAP.with_borrow(|slot| {
        let st = slot.as_ref()?;
        let (bmp, w, h, bgra) = build_final_bitmap(st)?;
        *LAST_REGION.lock().unwrap() = Some(st.sel);
        Some((st.hwnd, st.vx + st.sel.left, st.vy + st.sel.top, bmp, w, h, bgra))
    });
    let Some((hw, px, py, bmp, w, h, bgra)) = res else { return };

    if save {
        let cfg = config::load().capture;
        let dir = if !cfg.save_dir.trim().is_empty() {
            PathBuf::from(cfg.save_dir)
        } else {
            PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(r"Pictures\Screenshots")
        };
        let _ = std::fs::create_dir_all(&dir);
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        let path = dir.join(format!("Screenshot {:04}-{:02}-{:02} {:02}-{:02}-{:02}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond));
        let mut gb: *mut GpBitmap = null_mut();
        if GdipCreateBitmapFromHBITMAP(bmp, null_mut(), &mut gb) == 0 && !gb.is_null() {
            let png = windows_sys::core::GUID { data1: 0x557c_f406, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e] };
            GdipSaveImageToFile(gb as *mut GpImage, wide(&path.to_string_lossy()).as_ptr(), &png, null());
            GdipDisposeImage(gb as *mut GpImage);
        }
    }

    if copy {
        if OpenClipboard(null_mut()) != 0 {
            EmptyClipboard();
            if SetClipboardData(2, bmp as _).is_null() {
                DeleteObject(bmp);
            }
            CloseClipboard();
        } else {
            DeleteObject(bmp);
        }
    } else {
        DeleteObject(bmp);
    }

    DestroyWindow(hw);
    if pin_it {
        pin::spawn_pin_bgra(px, py, w, h, bgra);
    } else if pin::ACTIVE_PINS.load(Relaxed) == 0 {
        PostQuitMessage(0);
    }
}

pub unsafe fn start_region(repeat_last: bool) {
    if CAPTURE_OPEN.swap(true, Relaxed) {
        return;
    }
    let Some((vx, vy, vw, vh, orig, dim, bgra)) = capture_desktop() else {
        CAPTURE_OPEN.store(false, Relaxed);
        return;
    };
    let snap_rects = enum_visible_window_rects(vx, vy);

    let hi = GetModuleHandleW(null());
    let cls = wide("WinRustCaptureOverlay");
    static REG: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    REG.get_or_init(|| {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(cap_proc);
        wc.hInstance = hi;
        wc.hCursor = LoadCursorW(null_mut(), IDC_CROSS);
        wc.lpszClassName = cls.as_ptr();
        RegisterClassW(&wc);
    });

    let hw = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        cls.as_ptr(),
        wide("WinRust Capture").as_ptr(),
        WS_POPUP,
        vx, vy, vw, vh,
        null_mut(), null_mut(), hi, null(),
    );
    if hw.is_null() {
        DeleteObject(orig);
        DeleteObject(dim);
        CAPTURE_OPEN.store(false, Relaxed);
        return;
    }

    let mut initial_sel = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let mut initial_stage = Stage::Selecting;
    if repeat_last {
        if let Some(last) = *LAST_REGION.lock().unwrap() {
            initial_sel = last;
            initial_stage = Stage::Editing;
        }
    }
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    let font = CreateFontW(-15, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
    let font_sm = CreateFontW(-12, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Consolas").as_ptr());

    CAP.with_borrow_mut(|slot| {
        *slot = Some(CapState {
            hwnd: hw,
            vx, vy, vw, vh,
            orig, dim, bgra,
            stage: initial_stage,
            sel: initial_sel,
            dragging_sel: false,
            drag_a: (0, 0),
            cursor: (pt.x - vx, pt.y - vy),
            snap_rects,
            color_fmt: 0,
            tool: Tool::Rect,
            arrow_style: ArrowStyle::Solid,
            color: 0xFF3B_30FF, // crisp red-coral 0xRRGGBB
            stroke: 3.0,
            markup: MarkupStack::default(),
            selected_ann: None,
            drawing: false,
            cur_ann: None,
            tb_rects: Vec::new(),
            font,
            font_sm,
            saved_idx: 0,
        });
    });
    ShowWindow(hw, SW_SHOW);
    SetForegroundWindow(hw);
}

unsafe fn paint_overlay(hw: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hw, &mut ps);
    CAP.with_borrow_mut(|slot| {
        let Some(st) = slot.as_mut() else { return };
        let dc = CreateCompatibleDC(wdc);
        let bmp = CreateCompatibleBitmap(wdc, st.vw, st.vh);
        let old = SelectObject(dc, bmp);

        let src_dc = CreateCompatibleDC(wdc);
        let o_dim = SelectObject(src_dc, st.dim);
        BitBlt(dc, 0, 0, st.vw, st.vh, src_dc, 0, 0, SRCCOPY);

        // Determine active highlight rect (either dragged/edited selection or hovered window snap)
        let active_sel = if st.sel.right > st.sel.left && st.sel.bottom > st.sel.top {
            Some(st.sel)
        } else {
            st.snap_rects
                .iter()
                .find(|r| st.cursor.0 >= r.left && st.cursor.0 <= r.right && st.cursor.1 >= r.top && st.cursor.1 <= r.bottom)
                .copied()
        };

        if let Some(r) = active_sel {
            SelectObject(src_dc, st.orig);
            BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, src_dc, r.left, r.top, SRCCOPY);
            let br = CreateSolidBrush(0x00FF_7800);
            FrameRect(dc, &r, br);
            DeleteObject(br);

            // Render committed + live annotations inside selection
            let clip_r = CreateRectRgn(r.left, r.top, r.right, r.bottom);
            SelectClipRgn(dc, clip_r);
            markup::render_annotations(dc, &st.markup.items, 0, 0, st.font);
            if let Some(ref cur) = st.cur_ann {
                markup::render_annotations(dc, std::slice::from_ref(cur), 0, 0, st.font);
            }
            if let Some(sel_id) = st.selected_ann {
                if let Some(ann) = st.markup.items.iter().find(|a| a.id == sel_id) {
                    let (al, at, ar, ab) = markup::annotation_bounds(ann);
                    let sel_r = RECT { left: al - 4, top: at - 4, right: ar + 4, bottom: ab + 4 };
                    let sbr = CreateSolidBrush(0x00FF_D400);
                    FrameRect(dc, &sel_r, sbr);
                    DeleteObject(sbr);
                }
            }
            SelectClipRgn(dc, null_mut());
            DeleteObject(clip_r);

            // Dimension badge
            SetBkMode(dc, TRANSPARENT as i32);
            SelectObject(dc, st.font_sm as _);
            let badge = RECT { left: r.left, top: (r.top - 24).max(4), right: r.left + 150, bottom: (r.top - 2).max(26) };
            let bbg = CreateSolidBrush(0x0020_2020);
            FillRect(dc, &badge, bbg);
            DeleteObject(bbg);
            SetTextColor(dc, 0x00FF_FFFF);
            let mut txt = wide(&format!("{} × {}", r.right - r.left, r.bottom - r.top));
            let mut br_t = badge;
            DrawTextW(dc, txt.as_mut_ptr(), -1, &mut br_t, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }

        // Magnifier during selection
        if st.stage == Stage::Selecting {
            let (cx, cy) = st.cursor;
            let mag_size = 110;
            let mx = if cx + 20 + mag_size < st.vw { cx + 20 } else { cx - 20 - mag_size };
            let my = if cy + 20 + mag_size + 42 < st.vh { cy + 20 } else { cy - 20 - mag_size - 42 };
            SelectObject(src_dc, st.orig);
            SetStretchBltMode(dc, COLORONCOLOR as i32);
            StretchBlt(dc, mx, my, mag_size, mag_size, src_dc, cx - 11, cy - 11, 22, 22, SRCCOPY);
            // Dashed crosshair inside magnifier
            let pen = CreatePen(PS_DASH as i32, 1, 0x0000_FFFF);
            let op = SelectObject(dc, pen as _);
            MoveToEx(dc, mx, my + mag_size / 2, null_mut());
            LineTo(dc, mx + mag_size, my + mag_size / 2);
            MoveToEx(dc, mx + mag_size / 2, my, null_mut());
            LineTo(dc, mx + mag_size / 2, my + mag_size);
            SelectObject(dc, op);
            DeleteObject(pen as _);

            let (pr, pg, pb) = sample_pixel(&st.bgra, st.vw, st.vh, cx, cy);
            let (fmt_name, fmt_val) = markup::format_color(pr, pg, pb, st.color_fmt);
            let info_r = RECT { left: mx, top: my + mag_size, right: mx + 170, bottom: my + mag_size + 40 };
            let ibg = CreateSolidBrush(0x001E_1E1E);
            FillRect(dc, &info_r, ibg);
            DeleteObject(ibg);
            SetTextColor(dc, 0x00EE_EEEE);
            SelectObject(dc, st.font_sm as _);
            let mut ir = info_r;
            let mut itxt = wide(&format!("{fmt_name}: {fmt_val}\nC: Copy · Tab: Format"));
            DrawTextW(dc, itxt.as_mut_ptr(), -1, &mut ir, DT_LEFT | DT_VCENTER);
        }

        // Markup toolbar when in Editing stage
        st.tb_rects.clear();
        if st.stage == Stage::Editing {
            let btns: &[(usize, &str)] = &[
                (1, "▭"),
                (2, "◯"),
                (3, "↗"),
                (4, "✎"),
                (5, "🖍"),
                (6, "①"),
                (7, "▦"),
                (8, "✦ Frame"),
                (9, "↶"),
                (10, "OCR"),
                (11, "Scroll"),
                (12, "📌 F3"),
                (13, "💾"),
                (14, "✓ Copy"),
            ];
            let bw = 54;
            let bh = 30;
            let total_w = btns.len() as i32 * (bw + 4);
            let tx0 = st.sel.left.clamp(8, (st.vw - total_w - 8).max(8));
            let ty0 = if st.sel.bottom + 40 < st.vh { st.sel.bottom + 8 } else { (st.sel.top - 38).max(8) };
            let bar_r = RECT { left: tx0 - 4, top: ty0 - 4, right: tx0 + total_w, bottom: ty0 + bh + 4 };
            let bg = CreateSolidBrush(0x0022_2222);
            FillRect(dc, &bar_r, bg);
            DeleteObject(bg);

            SelectObject(dc, st.font_sm as _);
            SetBkMode(dc, TRANSPARENT as i32);
            for (idx, (id, lbl)) in btns.iter().enumerate() {
                let br = RECT {
                    left: tx0 + idx as i32 * (bw + 4),
                    top: ty0,
                    right: tx0 + idx as i32 * (bw + 4) + bw,
                    bottom: ty0 + bh,
                };
                let active = matches!(
                    (id, st.tool),
                    (1, Tool::Rect) | (2, Tool::Ellipse) | (3, Tool::Arrow) | (4, Tool::Pen) | (5, Tool::Highlight) | (6, Tool::StepBadge) | (7, Tool::Mosaic)
                ) || (*id == 8 && st.markup.beauty_frame);
                let c = if *id == 14 { 0x008A_6500 } else if active { 0x0048_4848 } else { 0x002E_2E2E };
                let bb = CreateSolidBrush(c);
                FillRect(dc, &br, bb);
                DeleteObject(bb);
                SetTextColor(dc, 0x00FF_FFFF);
                let mut tr = br;
                let mut wt = wide(lbl);
                DrawTextW(dc, wt.as_mut_ptr(), -1, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                st.tb_rects.push((*id, br));
            }
        }

        SelectObject(src_dc, o_dim);
        DeleteDC(src_dc);
        BitBlt(wdc, 0, 0, st.vw, st.vh, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    });
    EndPaint(hw, &mut ps);
}

fn sample_pixel(bgra: &[u8], w: i32, h: i32, x: i32, y: i32) -> (u8, u8, u8) {
    let xx = x.clamp(0, w - 1);
    let yy = y.clamp(0, h - 1);
    let off = ((yy * w + xx) * 4) as usize;
    if off + 2 < bgra.len() {
        (bgra[off + 2], bgra[off + 1], bgra[off])
    } else {
        (0, 0, 0)
    }
}

unsafe extern "system" fn cap_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_overlay(hw);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp as i16) as i32, ((lp >> 16) as i16) as i32);
            CAP.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                st.cursor = (x, y);
                if st.stage == Stage::Selecting && st.dragging_sel {
                    st.sel = norm_rect(st.drag_a, (x, y));
                } else if st.stage == Stage::Editing && st.drawing {
                    if let Some(ref mut a) = st.cur_ann {
                        a.end = (x, y);
                        if matches!(a.tool, Tool::Pen | Tool::Highlight) {
                            a.points.push((x, y));
                        }
                    }
                }
            });
            InvalidateRect(hw, null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp as i16) as i32, ((lp >> 16) as i16) as i32);
            let tb_hit = CAP.with_borrow(|slot| {
                let st = slot.as_ref()?;
                if st.stage == Stage::Editing {
                    st.tb_rects.iter().find(|(_, r)| PtInRect(r, POINT { x, y }) != 0).map(|(id, _)| *id)
                } else {
                    None
                }
            });
            if let Some(id) = tb_hit {
                handle_toolbar_action(hw, id);
                return 0;
            }
            CAP.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                if st.stage == Stage::Selecting {
                    st.dragging_sel = true;
                    st.drag_a = (x, y);
                    st.sel = RECT { left: x, top: y, right: x + 1, bottom: y + 1 };
                } else if st.tool == Tool::Select {
                    st.selected_ann = st.markup.hit_test(x, y);
                } else {
                    st.selected_ann = None;
                    st.drawing = true;
                    st.cur_ann = Some(Annotation {
                        id: 0,
                        tool: st.tool,
                        color: st.color,
                        stroke: st.stroke,
                        arrow_style: st.arrow_style,
                        start: (x, y),
                        end: (x, y),
                        points: vec![(x, y)],
                        text: if st.tool == Tool::Text { "Note".into() } else { String::new() },
                        step_num: 0,
                    });
                }
            });
            SetCapture(hw);
            InvalidateRect(hw, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            CAP.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                if st.stage == Stage::Selecting && st.dragging_sel {
                    st.dragging_sel = false;
                    if st.sel.right - st.sel.left < 6 && st.sel.bottom - st.sel.top < 6 {
                        if let Some(win_r) = st.snap_rects.iter().find(|r| st.cursor.0 >= r.left && st.cursor.0 <= r.right && st.cursor.1 >= r.top && st.cursor.1 <= r.bottom).copied() {
                            st.sel = win_r;
                        }
                    }
                    if st.sel.right - st.sel.left >= 6 && st.sel.bottom - st.sel.top >= 6 {
                        st.stage = Stage::Editing;
                    }
                } else if st.stage == Stage::Editing && st.drawing {
                    st.drawing = false;
                    if let Some(a) = st.cur_ann.take() {
                        st.markup.push(a);
                    }
                }
            });
            InvalidateRect(hw, null(), 0);
            0
        }
        WM_RBUTTONUP => {
            DestroyWindow(hw);
            if pin::ACTIVE_PINS.load(Relaxed) == 0 {
                PostQuitMessage(0);
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            let cfg = config::load().capture;
            commit_finish(cfg.auto_copy, cfg.auto_save, false);
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u16;
            if vk == VK_ESCAPE {
                DestroyWindow(hw);
                if pin::ACTIVE_PINS.load(Relaxed) == 0 {
                    PostQuitMessage(0);
                }
            } else if vk == VK_TAB {
                CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.color_fmt = (st.color_fmt + 1) % 8; });
                InvalidateRect(hw, null(), 0);
            } else if vk == b'C' as u16 && GetKeyState(VK_CONTROL as i32) >= 0 {
                let txt = CAP.with_borrow(|s| {
                    let st = s.as_ref()?;
                    let (r, g, b) = sample_pixel(&st.bgra, st.vw, st.vh, st.cursor.0, st.cursor.1);
                    Some(markup::format_color(r, g, b, st.color_fmt).1)
                });
                if let Some(t) = txt {
                    ocr::copy_text_to_clipboard(&t);
                }
            } else if vk == b'R' as u16 {
                let regions = config::load().capture.saved_regions;
                if !regions.is_empty() {
                    CAP.with_borrow_mut(|s| {
                        if let Some(st) = s.as_mut() {
                            let [l, t, r, b] = regions[st.saved_idx % regions.len()];
                            st.sel = RECT { left: l, top: t, right: r, bottom: b };
                            st.stage = Stage::Editing;
                            st.saved_idx += 1;
                        }
                    });
                    InvalidateRect(hw, null(), 0);
                }
            } else if vk == b'A' as u16 {
                CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() {
                    st.tool = Tool::Arrow;
                    st.arrow_style = match st.arrow_style {
                        ArrowStyle::Solid => ArrowStyle::Hollow,
                        ArrowStyle::Hollow => ArrowStyle::Double,
                        ArrowStyle::Double => ArrowStyle::Solid,
                    };
                });
                InvalidateRect(hw, null(), 0);
            } else if vk == b'T' as u16 {
                CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() {
                    st.tool = if st.tool == Tool::Text { Tool::Select } else { Tool::Text };
                });
                InvalidateRect(hw, null(), 0);
            } else if vk == b'S' as u16 && GetKeyState(VK_CONTROL as i32) >= 0 {
                CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() {
                    st.tool = if st.tool == Tool::Select { Tool::Rect } else { Tool::Select };
                });
                InvalidateRect(hw, null(), 0);
            } else if vk == b'B' as u16 && GetKeyState(VK_CONTROL as i32) >= 0 {
                CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() {
                    st.markup.beauty_frame = !st.markup.beauty_frame;
                });
                InvalidateRect(hw, null(), 0);
            } else if (vk == VK_DELETE || vk == VK_BACK) && CAP.with_borrow(|s| s.as_ref().is_some_and(|st| st.selected_ann.is_some())) {
                CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() {
                    if let Some(id) = st.selected_ann.take() {
                        st.markup.remove_by_id(id);
                    }
                });
                InvalidateRect(hw, null(), 0);
            } else if (vk == b'Y' as u16 && GetKeyState(VK_CONTROL as i32) < 0)
                || (vk == b'Z' as u16 && GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_SHIFT as i32) < 0)
            {
                CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.markup.redo_last(); });
                InvalidateRect(hw, null(), 0);
            } else if vk == b'Z' as u16 && GetKeyState(VK_CONTROL as i32) < 0 {
                CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() {
                    st.markup.undo();
                    if let Some(id) = st.selected_ann {
                        if !st.markup.items.iter().any(|a| a.id == id) {
                            st.selected_ann = None;
                        }
                    }
                });
                InvalidateRect(hw, null(), 0);
            } else if vk == VK_F3 {
                commit_finish(false, false, true);
            } else if vk == VK_RETURN {
                let cfg = config::load().capture;
                commit_finish(cfg.auto_copy, cfg.auto_save, false);
            }
            0
        }
        WM_DESTROY => {
            CAPTURE_OPEN.store(false, Relaxed);
            CAP.with_borrow_mut(|slot| {
                if let Some(st) = slot.take() {
                    DeleteObject(st.orig);
                    DeleteObject(st.dim);
                    DeleteObject(st.font as _);
                    DeleteObject(st.font_sm as _);
                }
            });
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

unsafe fn handle_toolbar_action(hw: HWND, id: usize) {
    match id {
        1 => CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.tool = Tool::Rect; }),
        2 => CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.tool = Tool::Ellipse; }),
        3 => CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.tool = Tool::Arrow; }),
        4 => CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.tool = Tool::Pen; }),
        5 => CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.tool = Tool::Highlight; }),
        6 => CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.tool = Tool::StepBadge; }),
        7 => CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.tool = Tool::Mosaic; }),
        8 => CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.markup.beauty_frame = !st.markup.beauty_frame; }),
        9 => CAP.with_borrow_mut(|s| if let Some(st) = s.as_mut() { st.markup.undo(); }),
        10 => {
            let res = CAP.with_borrow(|s| {
                let st = s.as_ref()?;
                let (bmp, w, h, bgra) = build_final_bitmap(st)?;
                DeleteObject(bmp);
                Some((st.hwnd, w as u32, h as u32, bgra))
            });
            if let Some((ohw, w, h, bgra)) = res {
                DestroyWindow(ohw);
                if let Ok(out) = ocr::recognize_best(&bgra, w, h) {
                    ocr::show_ocr_result_window(t!("Текст с экрана (OCR)", "WinRust Live Text OCR", zh: "屏幕文字识别 (OCR)"), &out.full_text());
                }
                if pin::ACTIVE_PINS.load(Relaxed) == 0 {
                    PostQuitMessage(0);
                }
            }
            return;
        }
        11 => {
            let rect_opt = CAP.with_borrow(|s| {
                let st = s.as_ref()?;
                Some((
                    st.hwnd,
                    RECT {
                        left: st.vx + st.sel.left,
                        top: st.vy + st.sel.top,
                        right: st.vx + st.sel.right,
                        bottom: st.vy + st.sel.bottom,
                    },
                ))
            });
            if let Some((ohw, scr_rect)) = rect_opt {
                DestroyWindow(ohw);
                if let Some((bgra, w, h)) = scroll::run_scroll_capture(scr_rect) {
                    pin::spawn_pin_bgra(scr_rect.left, scr_rect.top, w.min(800), h.min(900), bgra);
                }
            }
            return;
        }
        12 => {
            commit_finish(false, false, true);
            return;
        }
        13 => {
            commit_finish(false, true, false);
            return;
        }
        14 => {
            let cfg = config::load().capture;
            commit_finish(true, cfg.auto_save, false);
            return;
        }
        _ => {}
    }
    InvalidateRect(hw, null(), 0);
}
