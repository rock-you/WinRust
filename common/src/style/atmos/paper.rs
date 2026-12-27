//! Stationary, neutral grain. GDI tiles a small cached brush across all dirty rectangles.
//! No framebuffer readback, animation, background process, or per-frame noise generation.
use super::{config, rgb};
use std::cell::RefCell;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

const N: usize = 128;
#[repr(C)]
struct Tile { header: BITMAPINFOHEADER, bits: [u32; N*N] }

fn tile(base: u32, amount: u16) -> Box<Tile> {
    let mut tile = Box::new(Tile {
        header: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: N as i32,
            biHeight: N as i32, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..Default::default() },
        bits: [0; N*N],
    });
    let mut state = 0x7e589u32;
    let noise = std::array::from_fn::<_, {N*N}, _>(|_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 24) as i32
    });
    // Suppress streaks and clumps evenly in both axes. Wrap the neighbours
    // at tile boundaries so the repeated brush never has a visible seam.
    for (i,p) in tile.bits.iter_mut().enumerate() {
        let (x,y) = (i%N,i/N);
        let at = |a:usize,b:usize| noise[(b%N)*N + a%N];
        let neighbours = at(x+1,y)+at(x+N-1,y)+at(x,y+1)+at(x,y+N-1);
        let v = (4*noise[i]-neighbours) * i32::from(amount);
        let delta = (v + v.signum()*4000)/8000;
        let ch = |shift: u32| (((base >> shift) & 255) as i32 + delta).clamp(0,255) as u8;
        *p = rgb(ch(16), ch(8), ch(0));
    }
    tile
}

struct Brush(u32,u16,HBRUSH);
impl Drop for Brush {
    fn drop(&mut self) { unsafe { DeleteObject(self.2); } }
}
thread_local! { static CACHE:RefCell<Vec<Brush>> = const { RefCell::new(Vec::new()) }; }

/// Paint a solid background or a cached, seamless, finely dithered variant.
/// # Safety
/// The caller owns a valid device context for the duration of this call.
pub unsafe fn fill(dc: HDC,x:i32,y:i32,w:i32,h:i32,color:u32) {
    if w <= 0 || h <= 0 { return; }
    let amount = config().grain;
    let rect = RECT { left:x,top:y,right:x+w,bottom:y+h };
    unsafe {
        if amount > 0 && CACHE.with_borrow_mut(|cache| {
            let b = if let Some(b) = cache.iter().find(|b| b.0 == color && b.1 == amount) {
                b.2
            } else {
                let t = tile(color,amount);
                let brush = CreateDIBPatternBrushPt(std::ptr::from_ref(&*t).cast(),DIB_RGB_COLORS);
                if brush.is_null() { return false; }
                if cache.len() >= 8 { cache.remove(0); }
                cache.push(Brush(color,amount,brush));
                brush
            };
            FillRect(dc,&rect,b) != 0
        }) { return; }
        let old = SetDCBrushColor(dc,color);
        FillRect(dc,&rect,GetStockObject(DC_BRUSH));
        SetDCBrushColor(dc,old);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strong_grain_increases_contrast_without_changing_the_pattern() {
        let base = rgb(128,128,128);
        let original = tile(base,100);
        for factor in [3,5] {
            let stronger = tile(base,100*factor);
            for (p,q) in original.bits.iter().zip(&stronger.bits) {
                let a = (p & 255) as i32 - 128;
                let b = (q & 255) as i32 - 128;
                assert!((b-a*i32::from(factor)).abs() <= 3);
            }
        }
    }
    #[test]
    fn sand_is_fine_and_has_no_row_or_column_bias() {
        let t = tile(rgb(50,50,50),20);
        let d = |i:usize| (t.bits[i] & 255) as i32 - 50;
        assert!((0..N*N).all(|i| d(i).abs() <= 3));
        assert!((0..N*N).filter(|&i| d(i) != 0).count() > N*N/3);
        for i in 0..N {
            assert!((0..N).map(|j|d(i*N+j)).sum::<i32>().abs() < 36);
            assert!((0..N).map(|j|d(i+j*N)).sum::<i32>().abs() < 36);
        }
    }
    #[test]
    fn only_luma_varies_and_texture_is_stationary() {
        let c = rgb(55,64,78);
        let a = tile(c,30);
        assert!(tile(c,0).bits.iter().all(|&b| b==0x37404e));
        assert_eq!(a.bits,tile(c,30).bits);
        assert_ne!(a.bits,tile(c,70).bits);
        for b in a.bits {
            let d = (b & 255) as i32 - 78;
            assert!(d.abs()<=7);
            assert_eq!(((b>>8)&255) as i32,64+d);
            assert_eq!((b>>16) as i32,55+d);
        }
    }
}
