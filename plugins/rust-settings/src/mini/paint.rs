//! Render text and glyphs once per layout. Animated frames only blend highlights.
use super::*;
use std::rc::Rc;

const EXIT_RED: u32 = rgb(232,87,98);

struct Surface { dc:HDC, bitmap:HBITMAP, old:HGDIOBJ, bits:*mut u32 }
impl Surface {
    unsafe fn new(dc:HDC,w:i32,h:i32, background:Option<&Theme>) -> Option<Self> {
        unsafe {
            let (bitmap,bits) = glass::dib(dc,w,h)?;
            if let Some(t) = background {
                let pixels = std::slice::from_raw_parts_mut(bits, w as usize * h as usize);
                glass::write_backdrop_pixels(pixels, w as usize, h as usize, t.bg,
                    if t.light { 0.45 } else { 1.0 }, winrust_common::style::style(), glass::aurora_enabled());
            }
            let dc = CreateCompatibleDC(dc);
            if dc.is_null() { DeleteObject(bitmap); return None; }
            let old = SelectObject(dc,bitmap);
            Some(Self { dc,bitmap,old,bits })
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc,self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

struct Panel {
    size: (i32,i32),
    base: Surface,
    work: Surface,
    mask: corners::Mask,
    cells: Cells,
    hz: u32,
    dpi: i32,
    t: Theme,
}
thread_local! {
    static PRESENTING: Cell<bool> = const { Cell::new(false) };
    static CACHE: RefCell<Option<Rc<Panel>>> = const { RefCell::new(None) };
    static DIRTY: Cell<bool> = const { Cell::new(true) };
}

pub(super) fn invalidate() { DIRTY.set(true); }
pub(super) fn release() { CACHE.with_borrow_mut(|c|*c=None); invalidate(); }

impl Panel {
    unsafe fn build(hwnd:HWND,dc:HDC,rc:RECT) -> Option<Rc<Self>> {
        unsafe {
            let (w,h) = (rc.right,rc.bottom);
            let t = theme();
            let base = Surface::new(dc,w,h,Some(&t))?;
            let work = Surface::new(dc,w,h,None)?;
            let hz = frame::display_refresh_hz(hwnd);
            let dpi = APP.with_borrow(|a|a.dpi);
            let prefs = PREF.get();
            let cells = cells(prefs,dpi,w,h);
            let mem = base.dc;
            let p = |v:i32| v*dpi/96;
            let rd = |v| if t.square {0} else {p(v)};
            let panel_d = if t.square {0} else {panel_diameter(dpi)};
            let mut ink=Ink::new(rc,1.);
            let labels=input::labels();
            APP.with_borrow(|a| {
                glass::with_canvas(mem,|g| {
                    // Paint the outer rim once, on the same curve as the window region.
                    let outer = if t.square {0} else {window_diameter(dpi)};
                    glass::outline(g,rc,frame_color(&t),1.,(dpi as f32/64.).max(1.),outer);
                    let one = columns(dpi,w,h)==1;
                    let last = cells[EXIT-1];
                    let panel = RECT {right:w-layout::inset(dpi),bottom:last.bottom,..cells[0]};
                    if one || t.glass {
                        glass::card(g,panel,&t,panel_d);
                        glass::menu_edge(g,panel,&t,panel_d,dpi);
                    }
                    for (i,&r) in cells[..EXIT].iter().enumerate() {
                        if r.right<=r.left { continue; }
                        if !one && !t.glass { glass::card(g,r,&t,panel_d); }
                        let (glyph,tint) = ICONS[i];
                        let color = if t.square {t.accent} else if t.light {mix(tint,t.fg,0.22)} else {mix(tint,rgb(255,255,255),0.29)};
                        let title = &a.pages[i].title;
                        let name = RECT {left:r.left+p(43),right:r.right-p(26),..r};
                        ink.body(14.,title,name,t.fg,DT_LEFT);
                        ink.icon(9.,"\u{E76C}",RECT {left:r.right-p(31),..r},mix(t.dim,t.fg,0.28),DT_CENTER);
                        let icon = RECT {right:r.left+p(44),..r};
                        let px = 16;
                        if i==APPS_PAGE {
                            let (x,y) = ((icon.left+icon.right)/2,(icon.top+icon.bottom)/2);
                            let side=p((px-2)/2);
                            let gap=p(2).max(2);
                            for left in [x-side-gap/2,x+(gap+1)/2] {
                                for top in [y-side-gap/2,y+(gap+1)/2] {
                                    glass::fill_rounded_on(g,RECT{left,top,right:left+side,bottom:top+side},color,1.,rd(3));
                                }
                            }
                        } else {
                            ink.icon(px as f32,glyph,icon,color,DT_CENTER);
                        }
                    }
                    for i in EXIT..N {
                        let r=cells[i];
                        if r.right==0 { continue; }
                        let color = if i==EXIT && prefs.hide_all {
                            // Use the same glass edge as All settings, tinted only for this action.
                            let exit = Theme { accent: EXIT_RED, ..t };
                            glass::chosen(g,r,&exit,panel_d);
                            mix(t.fg,EXIT_RED,if t.light {0.35} else {0.10})
                        } else {
                            if i==FULL { glass::chosen(g,r,&t,panel_d); }
                            else { glass::field(g,r,&t,panel_d,0.); }
                            t.fg
                        };
                        // Centre the visible glyphs of the standalone label within the outline.
                        let label = if i==EXIT && prefs.hide_all {
                            let dy = p(1);
                            RECT { top:r.top-dy,bottom:r.bottom-dy,..r }
                        } else { r };
                        ink.bold(13.,labels[i-EXIT],label,color,DT_CENTER);
                    }
                });
                ink.flush(mem,rc,a);
            });
            let d=if t.square {0} else {window_diameter(dpi)};
            let mask=corners::Mask::new(w,h,d,frame_color(&t));
            Some(Rc::new(Self { size:(w,h),base,work,mask,cells,hz,dpi,t }))
        }
    }

    unsafe fn draw(&self, hwnd:HWND, dc:HDC, rc:RECT) -> bool {
        unsafe {
            let mem = self.work.dc;
            BitBlt(mem,0,0,rc.right,rc.bottom,self.base.dc,0,0,SRCCOPY);
            let (levels,moving)=motion::frame();
            let rd=if self.t.square {0} else {panel_diameter(self.dpi)};
            if levels.iter().any(|&a|a>0.) || PRESS.get().is_some() {
                glass::with_canvas(mem,|g| {
                    for (i,k) in levels.into_iter().enumerate() {
                        let press=PRESS.get()==Some(i) && motion::hot()==Some(i);
                        let solo = i==EXIT && self.cells[FULL].right==0;
                        let alpha = k*0.095 + if press {0.064} else {0.};
                        if alpha>0. && self.cells[i].right>self.cells[i].left {
                            let color = if solo {EXIT_RED} else if KEY.get()==Some(i) {self.t.accent} else {self.t.fg};
                            glass::fill_rounded_on(g,self.cells[i],color,alpha,rd);
                        }
                    }
                });
            }
            let pulse=flash(mem,rc);
            if window::layered(hwnd) {
                GdiFlush();
                let (w,h)=self.size;
                let px=std::slice::from_raw_parts_mut(self.work.bits,w as usize*h as usize);
                self.mask.apply(px);
                let size=SIZE {cx:w,cy:h};
                let blend=BLENDFUNCTION { BlendOp:AC_SRC_OVER as u8,BlendFlags:0,
                    SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8 };
                PRESENTING.set(true);
                let ok=UpdateLayeredWindow(hwnd,null_mut(),null(),&size,mem,&POINT::default(),0,&blend,ULW_ALPHA);
                if ok==0 {
                    window::set_layered(hwnd,false);
                    window::round_fallback(hwnd);
                    InvalidateRect(hwnd,null(),0);
                }
                PRESENTING.set(false);
                if ok!=0 { return moving || pulse; }
            }
            if !dc.is_null() { BitBlt(dc,0,0,rc.right,rc.bottom,mem,0,0,SRCCOPY); }
            moving || pulse
        }
    }
}

pub(super) unsafe fn prepare(hwnd: HWND,w:i32,h:i32) {
    unsafe {
        refresh_fonts();
        let dc=GetDC(hwnd);
        let rc=RECT {left:0,top:0,right:w,bottom:h};
        let next=Panel::build(hwnd,dc,rc);
        ReleaseDC(hwnd,dc);
        DIRTY.set(next.is_none());
        CACHE.with_borrow_mut(|c|*c=next);
    }
}

pub(super) fn presenting() -> bool { PRESENTING.get() }

/// Keep a reference while Windows sends synchronous messages during presentation.
fn current() -> Option<Rc<Panel>> { CACHE.with_borrow(Clone::clone) }

pub(super) unsafe fn prime(hwnd:HWND) {
    if let Some(p)=current() {
        let (right,bottom)=p.size;
        unsafe { p.draw(hwnd,null_mut(),RECT{left:0,top:0,right,bottom}); }
    }
}

pub(super) unsafe fn print(dc:HDC) {
    if let Some(p)=current() {
        let (w,h)=p.size;
        unsafe { BitBlt(dc,0,0,w,h,p.work.dc,0,0,SRCCOPY); }
    }
}

pub(super) unsafe fn panel(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd,&mut ps);
        let mut rc=RECT::default();
        GetClientRect(hwnd,&mut rc);
        if !presenting() && rc.right>0 && rc.bottom>0 && IsIconic(hwnd)==0 {
            if DIRTY.replace(false) || CACHE.with_borrow(|c|c.as_ref().is_none_or(|p|p.size!=(rc.right,rc.bottom))) {
                refresh_fonts();
                let next=Panel::build(hwnd,dc,rc);
                CACHE.with_borrow_mut(|c|*c=next);
            }
            if let Some(p)=current() {
                frame::set_animating(hwnd,p.hz,p.draw(hwnd,dc,rc));
            } else {
                if window::layered(hwnd) { window::set_layered(hwnd,false); window::round_fallback(hwnd); }
                shape(dc,rc,theme().bg,0);
                DIRTY.set(true);
            }
        }
        EndPaint(hwnd,&ps);
    }
}
