use std::ffi::c_void;

/// Fits `src` (32-bit with alpha) onto a transparent `t x (t + top)` bitmap for `ImageList_Add`.
/// Scales proportionally with GDI+ bicubic whenever `src` exceeds `t` or `scale_up` is set
/// (so undersized folder thumbnails returned by Windows Shell match neighboring plain folder icons).
pub(super) unsafe fn pad(src: *mut c_void, t: i32, top: i32, scale_up: bool) -> *mut c_void {
    use windows_sys::Win32::Graphics::{Gdi::*, GdiPlus::*};
    unsafe {
        if t <= 0 { return std::ptr::null_mut(); }
        let mut bm: BITMAP = std::mem::zeroed();
        if GetObjectW(src as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _) == 0 {
            return std::ptr::null_mut();
        }
        let (sw, sh) = (bm.bmWidth, bm.bmHeight.abs());
        if sw <= 0 || sh <= 0 { return std::ptr::null_mut(); }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: t,
            biHeight: -(t + top),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits = std::ptr::null_mut();
        let dst = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if dst.is_null() { return std::ptr::null_mut(); }

        let need_scale = sw > t || sh > t || (scale_up && sw.max(sh) < t);
        if need_scale && !bits.is_null() {
            let mut sbi: BITMAPINFO = std::mem::zeroed();
            sbi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sw,
                biHeight: -sh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut src_px = vec![0u32; (sw as usize).saturating_mul(sh as usize)];
            let scr = GetDC(std::ptr::null_mut());
            let got = GetDIBits(scr, src as _, 0, sh as u32, src_px.as_mut_ptr() as _, &mut sbi, DIB_RGB_COLORS);
            ReleaseDC(std::ptr::null_mut(), scr);
            if got != 0 {
                if src_px.iter().all(|&p| (p >> 24) == 0) {
                    for p in &mut src_px { *p |= 0xFF00_0000; }
                }
                let ratio = (t as f32 / sw as f32).min(t as f32 / sh as f32);
                let dw = ((sw as f32 * ratio).round() as i32).clamp(1, t);
                let dh = ((sh as f32 * ratio).round() as i32).clamp(1, t);
                let (dx, dy) = ((t - dw) / 2, top + (t - dh) / 2);
                let (mut gsrc, mut gdst) = (std::ptr::null_mut(), std::ptr::null_mut());
                if GdipCreateBitmapFromScan0(sw, sh, sw * 4, crate::desk_icons::PX_PARGB, src_px.as_mut_ptr() as *mut u8, &mut gsrc) == 0 && !gsrc.is_null() {
                    if GdipCreateBitmapFromScan0(t, t + top, t * 4, crate::desk_icons::PX_PARGB, bits as *mut u8, &mut gdst) == 0 && !gdst.is_null() {
                        let mut g: *mut GpGraphics = std::ptr::null_mut();
                        let ok = GdipGetImageGraphicsContext(gdst as *mut GpImage, &mut g) == 0 && !g.is_null();
                        if ok {
                            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
                            GdipSetSmoothingMode(g, SmoothingModeHighQuality);
                            GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
                            GdipDrawImageRectI(g, gsrc as *mut GpImage, dx, dy, dw, dh);
                            GdipDeleteGraphics(g);
                        }
                        GdipDisposeImage(gdst as *mut GpImage);
                        GdipDisposeImage(gsrc as *mut GpImage);
                        if ok { return dst; }
                    } else {
                        GdipDisposeImage(gsrc as *mut GpImage);
                    }
                }
            }
        }

        let (dc, sdc) = (CreateCompatibleDC(std::ptr::null_mut()), CreateCompatibleDC(std::ptr::null_mut()));
        let (o1, o2) = (SelectObject(dc, dst), SelectObject(sdc, src as _));
        if need_scale {
            let ratio = (t as f32 / sw as f32).min(t as f32 / sh as f32);
            let dw = ((sw as f32 * ratio).round() as i32).clamp(1, t);
            let dh = ((sh as f32 * ratio).round() as i32).clamp(1, t);
            SetStretchBltMode(dc, HALFTONE);
            StretchBlt(dc, (t - dw) / 2, top + (t - dh) / 2, dw, dh, sdc, 0, 0, sw, sh, SRCCOPY);
        } else {
            BitBlt(dc, (t - sw) / 2, top + (t - sh) / 2, sw, sh, sdc, 0, 0, SRCCOPY);
        }
        SelectObject(dc, o1);
        SelectObject(sdc, o2);
        DeleteDC(dc);
        DeleteDC(sdc);
        dst
    }
}

/// Like `pad`, but for the grouped icon view: leaves `top` transparent pixels above `src` for the date heading.
pub unsafe fn pad_group(src: *mut c_void) -> *mut c_void {
    unsafe { pad(src, crate::thumb(), crate::ui::sc(crate::GROUP_HEAD_PAD), false) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::*;

    unsafe fn make_solid_dib(w: i32, h: i32, argb: u32) -> *mut c_void {
        unsafe {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = std::ptr::null_mut();
            let hbm = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            assert!(!hbm.is_null() && !bits.is_null());
            let slice = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
            slice.fill(argb);
            hbm
        }
    }

    unsafe fn read_pixels(hbm: *mut c_void, w: i32, h: i32) -> Vec<u32> {
        unsafe {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut out = vec![0u32; (w * h) as usize];
            let scr = GetDC(std::ptr::null_mut());
            let got = GetDIBits(scr, hbm as _, 0, h as u32, out.as_mut_ptr() as _, &mut bi, DIB_RGB_COLORS);
            ReleaseDC(std::ptr::null_mut(), scr);
            assert!(got > 0);
            out
        }
    }

    #[test]
    fn pad_scales_up_undersized_folder_thumbs_when_requested() {
        use windows_sys::Win32::Graphics::GdiPlus::{GdiplusStartup, GdiplusStartupInput};
        unsafe {
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
            inp.GdiplusVersion = 1;
            assert_eq!(GdiplusStartup(&mut tok, &inp, std::ptr::null_mut()), 0);
            let src = make_solid_dib(32, 32, 0xFF_33_88_CC);
            let unscaled = pad(src, 64, 0, false);
            let scaled = pad(src, 64, 0, true);
            assert!(!unscaled.is_null() && !scaled.is_null());
            let px_unscaled = read_pixels(unscaled, 64, 64);
            let px_scaled = read_pixels(scaled, 64, 64);
            // Corner pixel (2, 2) stays transparent when unscaled, filled when scaled up.
            assert_eq!(px_unscaled[2 * 64 + 2] >> 24, 0);
            assert!(px_scaled[2 * 64 + 2] >> 24 > 200);
            DeleteObject(unscaled as _);
            DeleteObject(scaled as _);
            DeleteObject(src as _);
        }
    }
}
