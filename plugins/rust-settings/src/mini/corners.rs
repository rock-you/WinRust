//! A binary window region drops partially covered pixels. Compute their coverage
//! just once, then mirror the same premultiplied rim to all four corners.
#[cfg(test)]
use super::*;

struct Cut { indices: [usize; 4], pixel: u32 }

pub(super) struct Mask(Vec<Cut>);

impl Mask {
    pub(super) fn new(w: i32, h: i32, diameter: i32, rim: u32) -> Self {
        let d = diameter.min(w).min(h).max(0);
        let mut cuts = Vec::new();
        for y in 0..(d+1)/2 {
            for x in 0..(d+1)/2 {
                let alpha = coverage(x, y, d);
                if alpha == 255 { break; }
                let a = (y*w+x) as usize;
                let b = (y*w+w-1-x) as usize;
                let end = (w*h-1) as usize;
                // COLORREF is BGR. The DIB passed to Windows uses premultiplied ARGB.
                let channel = |shift:u32| (((rim >> shift) & 255)*alpha+127)/255;
                let pixel = alpha<<24 | channel(0)<<16 | channel(8)<<8 | channel(16);
                cuts.push(Cut { indices:[a,b,end-a,end-b], pixel });
            }
        }
        Self(cuts)
    }

    pub(super) fn apply(&self, pixels:&mut [u32]) {
        // GDI and DirectWrite do not preserve the high byte on opaque surfaces.
        for p in &mut *pixels { *p |= 0xff00_0000; }
        for cut in &self.0 {
            for i in cut.indices { pixels[i] = cut.pixel; }
        }
    }
}

// 16 x 16 subpixels, entirely in integer units. The circle is centred at
// diameter/2, including at fractional scales with an odd number of pixels.
fn coverage(x:i32, y:i32, diameter:i32) -> u32 {
    const S:i32 = 16;
    let r = diameter*S;
    let dx = r-2*S*x;
    let dy = r-2*S*y;
    let inside = |a:i32,b:i32| a*a+b*b<=r*r;
    if inside(dx,dy) { return 255; }
    if !inside((dx-2*S).max(0),(dy-2*S).max(0)) { return 0; }
    let mut count=0;
    for j in 0..S {
        for i in 0..S {
            count += i32::from(inside(dx-2*i-1,dy-2*j-1));
        }
    }
    ((count*255+S*S/2)/(S*S)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coverage_is_mirrored_monotone_and_premultiplied() {
        for dpi in [96,120,144,168,192] {
            let (w,h)=(152usize,160usize);
            let d=window_diameter(dpi);
            let mut px=vec![0x00336699;w*h];
            let mask=Mask::new(w as i32,h as i32,d,rgb(101,105,118));
            mask.apply(&mut px);
            assert_eq!(px[0],0);
            assert_eq!(px[w*h/2+w/2],0xff336699);
            let mut partial=0;
            for y in 0..h/2 {
                let mut prev=0;
                for x in 0..w/2 {
                    let i=y*w+x;
                    let p=px[i];
                    let a=p>>24;
                    assert!(a>=prev);
                    prev=a;
                    assert_eq!(p,px[y*w+w-1-x]);
                    assert_eq!(p,px[(h-1-y)*w+x]);
                    assert_eq!(p,px[w*h-1-i]);
                    if (1..255).contains(&a) {
                        partial+=1;
                        assert!((0..3).all(|c| ((p>>(8*c)) & 255)<=a));
                    }
                }
            }
            assert!(partial>=d as usize/2);
            let original=px.clone();
            mask.apply(&mut px);
            assert_eq!(original,px);
        }
    }

    #[test]
    fn square_theme_preserves_every_pixel() {
        let mut px=[0x112233;24];
        Mask::new(6,4,0,0).apply(&mut px);
        assert!(px.iter().all(|&p|p==0xff112233));
    }
}
