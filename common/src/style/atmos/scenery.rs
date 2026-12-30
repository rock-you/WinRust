//! Small hand-plotted 120 × 44 vignettes. Transparent outside the silhouettes.
use super::{Theme, config, current, bitmap::Bitmap};
use crate::style::mix;
use std::cell::RefCell;
use windows_sys::Win32::Graphics::Gdi::HDC;

struct Art<'a>(&'a mut [u32]);
impl Art<'_> {
    fn rect(&mut self, x:i32,y:i32,w:i32,h:i32,color:u32) {
        for j in y.max(0)..(y+h).min(44) {
            for i in x.max(0)..(x+w).min(120) {
                self.0[(j*120+i) as usize]=color;
            }
        }
    }
    fn disk(&mut self,x:i32,y:i32,r:i32,q:u32) {
        for j in -r..=r {
            let d=((r*r-j*j) as f32).sqrt() as i32;
            self.rect(x-d,y+j,2*d+1,1,q);
        }
    }
    fn ridge(&mut self,points:&[(i32,i32)],q:u32) {
        for p in points.windows(2) {
            let ((x,y),(u,v))=(p[0],p[1]);
            for i in x..=u {
                let t=y+((v-y) as f32*(i-x) as f32/(u-x) as f32).round() as i32;
                self.rect(i,t,1,44-t,q);
            }
        }
    }
    fn tree(&mut self,x:i32,y:i32,h:i32,q:u32) {
        self.rect(x,y-h,1,h,q);
        for j in 2..h-1 {
            let w=(j*22+(j%4)*37)/100;
            self.rect(x-w,y-h+j,1+w*2,1,q);
        }
    }
    fn draw(&mut self,n:u8,t:&Theme) {
        let color=|c:u32|0xff000000|(c&255)<<16|(c&0xff00)|((c>>16)&255);
        let shade=|f|color(mix(t.surface,t.pal.accent,f));
        let (dark,mid,hi,a,light)=(shade(0.19),shade(0.42),shade(0.72),color(t.pal.accent),color(t.pal.text));
        for (x,y) in [(22,29),(32,19),(45,9),(51,15),(57,6),(62,21),(82,3),(95,16),(109,9),(116,19),(17,17),(38,6),(88,23)] {
            self.rect(x,y,1,1,hi);
            if x==32 || x==95 {
                self.rect(x-1,y,3,1,light);
                self.rect(x,y-2,1,5,light);
            }
        }
        match n {
            1=>{
                self.disk(74,13,8,light);
                self.disk(78,10,8,0);
                self.ridge(&[(0,44),(22,36),(34,31),(42,34),(62,21),(70,28),(78,26),(88,31),(103,22),(119,25)],dark);
                self.ridge(&[(16,44),(36,36),(46,38),(58,30),(68,34),(87,26),(98,34),(117,27),(119,27)],mid);
                for x in (45..120).step_by(4){self.tree(x,39-x%7,5+(x*3)%10,mid);}
                self.ridge(&[(0,44),(25,40),(50,36),(68,39),(86,36),(96,39),(119,32)],hi);
                for (x,y,h) in [(31,42,10),(40,42,19),(48,41,12),(93,41,15),(100,39,26),(109,38,33),(117,39,19)] {
                    self.tree(x,y,h,a);
                }
                self.ridge(&[(0,44),(22,42),(45,40),(58,43),(85,42),(119,37)],a);
            }
            2=>{
                self.disk(92,13,8,mid);
                self.ridge(&[(4,44),(31,32),(50,16),(58,24),(68,20),(83,31),(100,19),(116,29),(119,26)],dark);
                self.ridge(&[(10,44),(43,31),(53,25),(60,26),(75,7),(88,23),(94,20),(109,31),(119,27)],hi);
                self.ridge(&[(36,44),(57,30),(75,7),(68,30),(81,21),(92,33),(107,22),(119,34)],mid);
                for j in 0..12 {
                    self.rect(75-j,7+(j*12+5)/10,1,1.max(8-j+j%3),light);
                    self.rect(75+j,7+(j*12+5)/10,1,1.max(6-j*7/10+j%2),light);
                }
                self.ridge(&[(0,44),(40,37),(59,32),(70,36),(90,30),(101,32),(119,22)],dark);
                for y in 37..44 { for x in (18..116).step_by(5) {
                    if x*y%9<3 {self.rect(x,y,2+(x+y)%8,1,if (x+y)%2==1{mid}else{hi});}
                }}
                for (x,h) in [(27,9),(38,11),(111,13),(118,15)]{self.tree(x,41,h,a);}
            }
            3=>{
                self.disk(71,21,15,color(mix(t.pal.accent,t.pal.text,0.72)));
                for y in [21,24,27,30,33]{self.rect(54,y,34,if y<27{1}else{2},0);}
                self.ridge(&[(0,44),(22,38),(31,36),(41,32),(50,18),(54,18),(59,31),(68,33),(83,27),(89,23),(96,22),(105,28),(119,23)],mid);
                self.ridge(&[(4,44),(24,40),(35,33),(42,14),(46,14),(51,30),(60,34),(75,37),(85,34),(99,34),(119,28)],hi);
                self.ridge(&[(8,44),(36,38),(52,40),(76,38),(92,34),(106,35),(119,31)],dark);
                for (x,h,y) in [(101,20,37),(114,11,36),(27,10,43)] {
                    self.rect(x,y-h,2,h,a);
                    self.rect(x-4,y-h*6/10,2,h*3/10+1,a);
                    self.rect(x-3,y-h/3,4,2,a);
                    self.rect(x+4,y-h*8/10,2,h*3/10+1,a);
                    self.rect(x,y-h/2,5,2,a);
                }
                self.ridge(&[(12,44),(26,42),(39,43),(63,41),(95,37),(102,36),(119,36)],a);
            }
            4=>{
                self.disk(72,14,10,hi);
                self.disk(70,13,8,a);
                for x in -20i32..=20 {
                    let d=(1.-(x*x) as f32/400.).sqrt()*3.;
                    let y=15.-x as f32*0.32;
                    self.rect(72+x,(y+d).round() as i32,1,1,light);
                    if x.abs()>9 { self.rect(72+x,(y-d).round() as i32,1,1,light); }
                }
                for (start,step,extra,shade) in [(10,5,4,dark),(23,6,0,hi)] {
                    for x in (start..119).step_by(step) {
                        let h=2+((x*13)%23)*x/140+extra;
                        let y=44-h;
                        self.rect(x,y,5,h,shade);
                        if h>12 { self.rect(x+2,y-4,1,4,mid); }
                        for j in (y+2..44).step_by(3){
                            if (x+j)%3!=1 {self.rect(x+1,j,1,1,light);}
                            if (x+j)%5<2 {self.rect(x+3,j,1,1,0);}
                        }
                    }
                }
                self.rect(97,13,1,18,a);
                self.rect(96,19,3,18,a);
                self.rect(94,24,7,20,mid);
                self.ridge(&[(0,44),(23,42),(50,39),(64,42),(89,39),(109,35),(119,37)],dark);
            }
            _=>{
                // a village of clay houses under a low sun
                self.disk(80,14,9,a);
                self.ridge(&[(0,44),(20,33),(38,27),(56,34),(74,25),(95,31),(119,22)],dark);
                self.ridge(&[(8,44),(30,37),(52,39),(78,34),(100,37),(119,30)],mid);
                for (x,y,w) in [(28,33,15),(43,27,13),(56,32,17),(76,29,12),(88,34,18)] {
                    self.rect(x,y,w,44-y,a);
                    self.rect(x,y,w,1,light);
                    self.rect(x+w-3,y+1,3,43-y,hi);
                    for i in (x+2..x+w-3).step_by(4) { self.rect(i,y+3,1,2,dark); }
                    self.rect(x+w/2-1,40,3,4,dark);
                }
                for (x,h) in [(20,13),(72,17),(110,14)] {
                    self.rect(x,43-h,1,h,hi);
                    for (dx,dy) in [(-3,2),(-2,1),(-1,0),(1,0),(2,1),(3,2)] { self.rect(x+dx,43-h+dy,1,2,mid); }
                }
                self.ridge(&[(0,44),(26,42),(60,43),(92,41),(119,40)],dark);
            }
        }
    }
}

/// # Safety
/// Caller must supply a live device context and destination bounds.
pub unsafe fn scene(dc:HDC,x:i32,y:i32,w:i32,h:i32) {
    let c=config();
    if !c.scenery || w<=0 || h<=0 {return;}
    let Some(t)=current() else { return; };
    thread_local! { static ART:RefCell<Option<(u8,Bitmap)>>=const{RefCell::new(None)}; }
    ART.with_borrow_mut(|cache|{
        if cache.as_ref().is_none_or(|(n,_)|*n!=c.preset) {
            let Some(mut map)=Bitmap::new(120,44) else {return;};
            Art(map.pixels()).draw(c.preset,t);
            *cache=Some((c.preset,map));
        }
        if let Some((_,b))=cache { unsafe{ b.blit(dc,x,y,w,h); } }
    })
}
#[cfg(test)]
#[test]
fn landscapes_have_distinct_ink_and_transparent_sky() {
    let mut previous=Vec::new();
    for (i,t) in super::THEMES.iter().enumerate() {
        let mut pixels=vec![0;120*44];
        Art(&mut pixels).draw(i as u8+1,t);
        assert!(pixels.iter().filter(|&&c|c!=0).count()>600);
        assert!(pixels.iter().filter(|&&c|c==0).count()>1500);
        assert!(pixels.iter().all(|c|*c==0 || c>>24==255));
        assert_ne!(previous,pixels);
        previous=pixels;
    }
}
