//! Off-screen bitmap for the optional landscape.
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::*;

pub(super) struct Bitmap {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w:i32,
    h:i32,
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe { SelectObject(self.dc,self.old); DeleteObject(self.bmp); DeleteDC(self.dc); }
    }
}
impl Bitmap {
    pub fn new(w:i32,h:i32) -> Option<Self> {
        if !(1..=512).contains(&w) || !(1..=512).contains(&h) {return None;}
        unsafe {
            let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize:size_of::<BITMAPINFOHEADER>() as u32,
                biWidth:w, biHeight:-h, biPlanes:1, biBitCount:32, biCompression:BI_RGB, ..Default::default() }, ..Default::default() };
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() { return None; }
            let mut raw = null_mut();
            let bmp = CreateDIBSection(dc,&info,DIB_RGB_COLORS,&mut raw,null_mut(),0);
            if bmp.is_null() || raw.is_null() {
                if !bmp.is_null() { DeleteObject(bmp); }
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc,bmp);
            if old.is_null() { DeleteObject(bmp); DeleteDC(dc); return None; }
            let mut b = Self { dc,bmp,old,bits:raw.cast(),w,h };
            b.pixels().fill(0);
            Some(b)
        }
    }
    pub fn pixels(&mut self) -> &mut [u32] {
        unsafe { GdiFlush(); std::slice::from_raw_parts_mut(self.bits,(self.w*self.h) as usize) }
    }
    pub unsafe fn blit(&self, dc:HDC,x:i32,y:i32,w:i32,h:i32) -> bool {
        let blend = BLENDFUNCTION { BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8 };
        unsafe { GdiAlphaBlend(dc,x,y,w,h,self.dc,0,0,self.w,self.h,blend) != 0 }
    }
}
