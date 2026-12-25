use crate::{
    APP, App, BG, FULL_SCALE_MAX_PIXELS, HQ_DELAY_MS, SCALE_GEN, TIMER_HQ, WM_SCALED,
    buttons, cache, decode, view, wide,
};
use std::{
    ptr::null_mut,
    sync::{Arc, atomic::Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::*,
};

/// Source and destination rectangles for `StretchDIBits`, clipped to the visible client area.
/// `src_y` is top-down; convert with `gdi_src_y(sh)` before passing to `StretchDIBits`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct BlitRect {
    pub(crate) dst_x: i32,
    pub(crate) dst_y: i32,
    pub(crate) dst_w: i32,
    pub(crate) dst_h: i32,
    pub(crate) src_x: i32,
    pub(crate) src_y: i32,
    pub(crate) src_w: i32,
    pub(crate) src_h: i32,
}

impl BlitRect {
    /// StretchDIBits measures ySrc from the bottom of the DIB even when biHeight is negative (top-down).
    pub(crate) const fn gdi_src_y(self, sh: i32) -> i32 {
        sh - (self.src_y + self.src_h)
    }
}

/// Clips a `sw` x `sh` DIB drawn at `(x, y)` with scale `(sx, sy)` to the client area `cw` x `ch`.
/// Keeps `StretchDIBits` near the window size so GDI's `COLORONCOLOR` 32,767 px stretch limit never blanks
/// wide images or deeply zoomed views.
pub(crate) fn clip_blit(cw: i32, ch: i32, sw: i32, sh: i32, x: f64, y: f64, sx: f64, sy: f64) -> Option<BlitRect> {
    if cw <= 0 || ch <= 0 || sw <= 0 || sh <= 0 || sx <= 0.0 || sy <= 0.0 {
        return None;
    }
    let axis = |c: i32, s: i32, origin: f64, scale: f64| -> Option<(i32, i32, i32, i32)> {
        let s0 = ((-origin) / scale).floor().clamp(0.0, s as f64) as i32;
        let s1 = ((c as f64 - origin) / scale).ceil().clamp(0.0, s as f64) as i32;
        if s0 >= s1 {
            return None;
        }
        let d0 = (origin + s0 as f64 * scale + 0.5).floor();
        let d1 = (origin + s1 as f64 * scale + 0.5).floor();
        let dw = (d1 - d0) as i32;
        if dw <= 0 {
            return None;
        }
        Some((d0 as i32, dw, s0, s1 - s0))
    };
    let (dst_x, dst_w, src_x, src_w) = axis(cw, sw, x, sx)?;
    let (dst_y, dst_h, src_y, src_h) = axis(ch, sh, y, sy)?;
    Some(BlitRect { dst_x, dst_y, dst_w, dst_h, src_x, src_y, src_w, src_h })
}

pub(crate) fn wheel_zoom_factor(delta: i16) -> f64 {
    1.15_f64.powf(delta as f64 / 120.0)
}

/// The wheel stops at the fitted size (or 100 % for a small picture): below it the picture just shrank away (#1511).
pub(crate) fn zoomed(z: f64, k: f64, fit: f64) -> f64 {
    (z * k).clamp(fit.min(1.0).min(z), 32.0)
}

/// Fast nearest-neighbour sampler into `out` (top-down BGRA) used as an instant preview when the source
/// rectangle exceeds GDI's 32,767 px `COLORONCOLOR` limit before the background WIC copy arrives.
pub(crate) fn nearest_sample(src: &[u8], sw: i32, rx: i32, ry: i32, rw: i32, rh: i32, dw: i32, dh: i32, out: &mut Vec<u8>) {
    if rw <= 0 || rh <= 0 || dw <= 0 || dh <= 0 {
        out.clear();
        return;
    }
    let total = dw as usize * dh as usize * 4;
    out.resize(total, 0);
    let src_stride = sw as usize;
    let dst_w = dw as usize;
    for dy in 0..dh as usize {
        let sy = ry as usize + ((dy as u64 * rh as u64) / dh as u64) as usize;
        let srow = sy * src_stride + rx as usize;
        let drow = dy * dst_w;
        for dx in 0..dst_w {
            let sx = srow + ((dx as u64 * rw as u64) / dw as u64) as usize;
            let s = sx * 4;
            let d = (drow + dx) * 4;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
}

pub(crate) fn cancel_hq(hwnd: HWND) {
    SCALE_GEN.fetch_add(1, Relaxed);
    APP.with_borrow_mut(|a| a.pending_scale = None);
    unsafe { KillTimer(hwnd, TIMER_HQ) };
}

pub(crate) fn spawn_hq_scale(hwnd: HWND, img: Arc<decode::Img>, key: cache::ScaleKey) {
    let g = SCALE_GEN.fetch_add(1, Relaxed) + 1;
    let h = hwnd as isize;
    std::thread::spawn(move || {
        decode::com_init();
        if g != SCALE_GEN.load(Relaxed) {
            return;
        }
        let Some(px) = decode::scaled_rect(&img, key.src_x, key.src_y, key.src_w, key.src_h, key.dst_w, key.dst_h) else {
            return;
        };
        if g != SCALE_GEN.load(Relaxed) {
            return;
        }
        let ptr = Box::into_raw(Box::new((g, key, px)));
        if unsafe { PostMessageW(h as HWND, WM_SCALED, 0, ptr as isize) } == 0 {
            drop(unsafe { Box::from_raw(ptr) });
        }
    });
}

/// Computes the desired WIC cache key when zoomed out (`z < 1.0`), along with the full-image clipped blit rect
/// and whether the key covers the whole picture (allowing instant panning without re-scaling).
pub(crate) fn wanted_scale(a: &App, cw: i32, ch: i32) -> Option<(cache::ScaleKey, BlitRect, bool)> {
    let (z, x, y) = view(a, cw as f64, ch as f64)?;
    if z >= 1.0 {
        return None;
    }
    let i = a.img.as_ref()?;
    let (dw, dh) = ((i.w as f64 * z).round() as i32, (i.h as f64 * z).round() as i32);
    let r = clip_blit(cw, ch, i.w, i.h, x, y, z, z)?;
    if dw > 0 && dh > 0 && (dw as i64) * (dh as i64) <= FULL_SCALE_MAX_PIXELS {
        Some((cache::ScaleKey::full(a.img_gen, i.w, i.h, dw, dh), r, true))
    } else {
        let key = cache::ScaleKey { shot: a.img_gen, src_x: r.src_x, src_y: r.src_y, src_w: r.src_w, src_h: r.src_h, dst_w: r.dst_w, dst_h: r.dst_h };
        Some((key, r, false))
    }
}

pub(crate) unsafe fn blit_dib(mem: HDC, sw: i32, sh: i32, px: &[u8], dst_x: i32, dst_y: i32, dst_w: i32, dst_h: i32, src_x: i32, src_y_gdi: i32, src_w: i32, src_h: i32) {
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: sw, biHeight: -sh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
        SetStretchBltMode(mem, COLORONCOLOR as _);
        SetBrushOrgEx(mem, 0, 0, null_mut());
        StretchDIBits(mem, dst_x, dst_y, dst_w, dst_h, src_x, src_y_gdi, src_w, src_h, px.as_ptr() as _, &bi, DIB_RGB_COLORS, SRCCOPY);
    }
}

pub(crate) unsafe fn paint(hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (cw, ch) = (rc.right, rc.bottom);
        thread_local!(static FRAME: winrust_common::backbuf::BackBuffer = const { winrust_common::backbuf::BackBuffer::new() });
        let mem = FRAME.with(|f| f.get(dc, cw, ch));
        if mem.is_null() {
            EndPaint(hwnd, &ps);
            return;
        }
        let b = CreateSolidBrush(BG[2] as u32 | (BG[1] as u32) << 8 | (BG[0] as u32) << 16);
        FillRect(mem, &rc, b);
        DeleteObject(b as _);
        let mut start_hq: Option<(Arc<decode::Img>, cache::ScaleKey)> = None;
        let mut arm_timer = false;
        APP.with_borrow_mut(|a| {
            if let Some((z, x, y)) = view(a, cw as f64, ch as f64) {
                let Some(i) = a.img.clone() else { return };
                if z < 1.0 {
                    let Some((key, r, is_full)) = wanted_scale(a, cw, ch) else { return };
                    if let Some(p) = a.small.get(key) {
                        if is_full {
                            if let Some(fr) = clip_blit(cw, ch, key.dst_w, key.dst_h, x, y, 1.0, 1.0) {
                                blit_dib(mem, key.dst_w, key.dst_h, p, fr.dst_x, fr.dst_y, fr.dst_w, fr.dst_h, fr.src_x, fr.gdi_src_y(key.dst_h), fr.src_w, fr.src_h);
                            }
                        } else {
                            blit_dib(mem, key.dst_w, key.dst_h, p, r.dst_x, r.dst_y, r.dst_w, r.dst_h, 0, 0, key.dst_w, key.dst_h);
                        }
                        return;
                    }
                    // Instant preview while WIC refines off the UI thread.
                    if r.src_w >= 32768 || r.src_h >= 32768 || r.dst_w >= 32768 || r.dst_h >= 32768 {
                        nearest_sample(&i.bgra, i.w, r.src_x, r.src_y, r.src_w, r.src_h, r.dst_w, r.dst_h, &mut a.scratch);
                        blit_dib(mem, r.dst_w, r.dst_h, &a.scratch, r.dst_x, r.dst_y, r.dst_w, r.dst_h, 0, 0, r.dst_w, r.dst_h);
                    } else if i.w > r.src_w * 2 {
                        decode::crop_bgra(&i.bgra, i.w, r.src_x, r.src_y, r.src_w, r.src_h, &mut a.scratch);
                        blit_dib(mem, r.src_w, r.src_h, &a.scratch, r.dst_x, r.dst_y, r.dst_w, r.dst_h, 0, 0, r.src_w, r.src_h);
                    } else {
                        blit_dib(mem, i.w, i.h, &i.bgra, r.dst_x, r.dst_y, r.dst_w, r.dst_h, r.src_x, r.gdi_src_y(i.h), r.src_w, r.src_h);
                    }
                    if a.pending_scale != Some(key) {
                        if a.immediate_hq {
                            a.immediate_hq = false;
                            a.pending_scale = Some(key);
                            start_hq = Some((i, key));
                        } else {
                            arm_timer = true;
                        }
                    }
                } else if let Some(r) = clip_blit(cw, ch, i.w, i.h, x, y, z, z) {
                    if i.w > r.src_w * 2 {
                        decode::crop_bgra(&i.bgra, i.w, r.src_x, r.src_y, r.src_w, r.src_h, &mut a.scratch);
                        blit_dib(mem, r.src_w, r.src_h, &a.scratch, r.dst_x, r.dst_y, r.dst_w, r.dst_h, 0, 0, r.src_w, r.src_h);
                    } else {
                        blit_dib(mem, i.w, i.h, &i.bgra, r.dst_x, r.dst_y, r.dst_w, r.dst_h, r.src_x, r.gdi_src_y(i.h), r.src_w, r.src_h);
                    }
                }
            } else {
                let old = SelectObject(mem, a.font as _);
                SetBkMode(mem, TRANSPARENT as _);
                SetTextColor(mem, 0x93_8e_8e);
                let mut r = rc;
                let t = wide(if a.files.is_empty() { winrust_common::t!("Откройте фото этой программой или перетащите его сюда", "Open a picture with this program, or drop one here", ja: "このプログラムで画像を開くか、ここにドロップしてください", pt: "Abra uma imagem com este programa ou solte uma aqui", zh: "用它打开一张图片，或把图片拖到这里", es: "Abre una imagen con este programa o suéltala aquí", de: "Öffnen Sie ein Bild mit diesem Programm oder ziehen Sie eines hierher", fr: "Ouvrez une image avec ce programme ou déposez-la ici", tr: "Bu programla bir resim aç veya buraya sürükle", tw: "使用此程式開啟圖片，或將圖片拖曳至此", uk: "Відкрийте фото цією програмою або перетягніть його сюди") } else { &a.note });
                DrawTextW(mem, t.as_ptr(), -1, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(mem, old); // the DC is kept, the font changes with the DPI
            }
        });
        if let Some((img, key)) = start_hq {
            spawn_hq_scale(hwnd, img, key);
        } else if arm_timer {
            SetTimer(hwnd, TIMER_HQ, HQ_DELAY_MS, None);
        }
        buttons::draw(mem, cw, ch);
        FRAME.with(|f| f.show(dc, &rc));
        EndPaint(hwnd, &ps);
    }
}

