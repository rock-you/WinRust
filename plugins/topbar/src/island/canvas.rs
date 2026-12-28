//! Reusable island picture and coverage mask.

use super::*;

/// The island's picture and its coverage mask, kept from one frame to the next. During an open/close spring this
/// window is redrawn at the display's refresh rate: allocating a fresh DIB and a fresh mask vector on every frame was
/// needless GDI and heap churn (and kept the allocator's high-water mark up) for a picture that only changes size a
/// handful of times.
struct Canvas {
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u32,
    w: i32,
    h: i32,
    mask: Vec<u8>,
}

impl Canvas {
    const fn new() -> Self {
        Self { dc: null_mut(), bmp: null_mut(), bits: null_mut(), w: 0, h: 0, mask: Vec::new() }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.is_null() {
                DeleteDC(self.dc); // first: a bitmap still selected is not deleted
            }
            if !self.bmp.is_null() {
                DeleteObject(self.bmp);
            }
        }
    }
}

thread_local! {
    static CANVAS: RefCell<Canvas> = const { RefCell::new(Canvas::new()) };
}

/// A DIB of at least `w` x `h` (the island is redrawn into it) and its mask storage. Returns null on failure.
pub(super) unsafe fn prepare(screen: HDC, w: i32, h: i32) -> (HDC, *mut u32, *mut u8) {
    CANVAS.with_borrow_mut(|c| {
        if c.dc.is_null() {
            c.dc = CreateCompatibleDC(screen);
        }
        if c.dc.is_null() {
            return (null_mut(), null_mut(), null_mut());
        }
        if c.w != w || c.h != h || c.bmp.is_null() {
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
            let mut bits: *mut std::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(c.dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                return (null_mut(), null_mut(), null_mut());
            }
            let old = SelectObject(c.dc, bmp);
            if !c.bmp.is_null() && old == c.bmp {
                DeleteObject(c.bmp);
            }
            (c.bmp, c.bits, c.w, c.h) = (bmp, bits.cast(), w, h);
        }
        c.mask.resize((w * h) as usize, 0);
        (c.dc, c.bits, c.mask.as_mut_ptr())
    })
}

