use super::*;

// Keep the full sidebar order and IDs. Probe installation only when resizing,
// never on pointer movement or animation frames.
thread_local! {
    pub(super) static HAS_BAR: Cell<bool> = const { Cell::new(true) };
}

fn visible() -> impl Iterator<Item=usize> {
    let bar = HAS_BAR.get();
    (0..EXIT).filter(move |&i|page_visible_with(i,bar))
}

const FOOT: i32 = 46;

pub(super) fn inset(dpi:i32) -> i32 { 6*dpi/96 }
pub(super) fn panel_diameter(dpi:i32) -> i32 { 32*dpi/96 }
// Both corners share the same centre, even when DPI scaling rounds the inset.
pub(super) fn window_diameter(dpi:i32) -> i32 { panel_diameter(dpi)+2*inset(dpi) }
pub(super) type Cells = [RECT; N];

pub(super) fn size(dpi: i32) -> (i32,i32) {
    (308*dpi/96, (36*visible().count() as i32+12+FOOT)*dpi/96)
}

pub(super) fn cells(prefs: Prefs, dpi: i32, w: i32, h: i32) -> Cells {
    let p = |v:i32| v*dpi/96;
    let rect = |left,top,right,bottom| RECT{left,top,right,bottom};
    let mut cells = [RECT::default();N];
    let margin = inset(dpi);
    let top = margin;
    let bottom = h-p(FOOT)-margin-p(2);
    // Split into two parallel lists on very short work areas.
    let cols = columns(dpi,w,h);
    let pages = visible().count();
    let rows = pages.div_ceil(cols) as i32;
    let gap = if cols==1 {0} else {p(2)};
    let width = w-2*margin+gap;
    for (n,id) in visible().enumerate() {
        let row=(n/cols) as i32;
        let col=(n%cols) as i32;
        let count = (pages - row as usize*cols).min(cols);
        let x = margin+width*(cols-count) as i32/(2*cols as i32);
        let y = |i| top+(bottom-top)*i/rows;
        let x = |i| x+width*i/cols as i32;
        cells[id] = rect(x(col),y(row),x(col+1)-gap,y(row+1)-gap);
    }
    if prefs.hide_all {
        // Measure from the actual last row, including any gap between columns.
        let last = cells[EXIT-1];
        cells[EXIT] = rect(cells[0].left,last.bottom+margin,w-margin,h-margin);
    } else {
        let fw = (w-2*margin).min(p(352));
        let l = (w-fw)/2;
        cells[EXIT] = rect(l,h-p(40),l+fw*2/5-p(3),h-margin);
        cells[FULL] = rect(l+fw*2/5+p(3),h-p(40),l+fw,h-margin);
    }
    cells
}

pub(super) fn columns(dpi:i32, w:i32,h:i32) -> usize {
    let min = (12+FOOT+visible().count() as i32*27)*dpi/96;
    if h < min && w >= 300*dpi/96 { 2 } else { 1 }
}

pub(super) fn target(cells:&Cells,x:i32,y:i32) -> Option<usize> {
    cells.iter().position(|r|x>=r.left && x<r.right && y>=r.top && y<r.bottom)
}

pub(super) fn neighbor(c:&Cells,id:usize,key:u16,reverse:bool) -> usize {
    let seq = (0..N)
        .filter(|&i|c[i].right>c[i].left).collect::<Vec<_>>();
    // If a footer button was hidden while focused, start from the remaining one.
    let id = if id==FULL && c[FULL].right==0 { EXIT } else { id };
    match key {
        VK_HOME => return 0,
        VK_END => return seq.last().copied().unwrap_or(EXIT),
        VK_TAB => {
            let at = seq.iter().position(|&i|i==id).unwrap_or_default();
            return seq[(at+if reverse {seq.len()-1} else {1})%seq.len()];
        }
        _ => {}
    }
    let xy = |r:RECT| ((r.left+r.right)/2,(r.top+r.bottom)/2);
    let (x,y) = xy(c[id]);
    seq.into_iter().filter_map(|i| {
        let (xx,yy)=xy(c[i]);
        let (d,off)=match key {
            VK_UP => (y-yy,xx-x), VK_DOWN => (yy-y,xx-x),
            VK_LEFT => (x-xx,yy-y), _ => (xx-x,yy-y),
        };
        (d>2).then_some((d*d + 2*off*off,i))
    }).min().map_or(id, |(_,i)|i)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_bar_leaves_no_gap_or_dead_tab_stop() {
        HAS_BAR.set(false);
        let (w,h) = size(96);
        for height in [h,380] {
            let c = cells(Prefs { hide_all:true, ..Prefs::default() },96,w,height);
            assert_eq!(c[TOPBAR_PAGE].right,0);
            assert_eq!(neighbor(&c,WALL_PAGE,VK_TAB,false),MENU_PAGE);
            assert_eq!(neighbor(&c,MENU_PAGE,VK_TAB,true),WALL_PAGE);
            assert_eq!(c[EXIT].right+c[EXIT].left,w);
        }
        HAS_BAR.set(true);
        assert_eq!(size(96).1,h+36);
    }

    #[test]
    fn cells_are_separate_and_reachable() {
        for dpi in [96,120,144,168,192] {
            for hide_all in [true,false] {
                let p=Prefs {hide_all,mini:true,..Prefs::default()};
                let (w,hh)=size(dpi);
                for h in [hh,hh.min(380*dpi/96)] {
                    let c=cells(p,dpi,w,h);
                    for (id,r) in c.iter().enumerate() {
                        if hide_all && id==FULL {
                            assert_eq!((r.left,r.top,r.right,r.bottom),(0,0,0,0));
                            continue;
                        }
                        assert!(r.left>=0 && r.top>=0 && r.right<=w && r.bottom<=h && r.bottom>r.top);
                        assert_eq!(target(&c,(r.left+r.right)/2,(r.top+r.bottom)/2),Some(id));
                        assert!(!c[..id].iter().any(|a| a.left<r.right && a.right>r.left && a.top<r.bottom && a.bottom>r.top));
                    }
                    assert_eq!(neighbor(&c,0,VK_DOWN,false),columns(dpi,w,h));
                    let first=0;
                    let last=if hide_all {EXIT} else {FULL};
                    assert_eq!(neighbor(&c,first,VK_END,false),last);
                    assert_eq!(neighbor(&c,last,VK_HOME,false),0);
                    assert_eq!(neighbor(&c,first,VK_TAB,true),last);
                    assert_eq!(neighbor(&c,last,VK_TAB,false),first);
                    assert_eq!(neighbor(&c,EXIT,VK_TAB,false),if hide_all {first} else {FULL});
                    assert_eq!(h-c[EXIT].bottom,6*dpi/96);
                    if hide_all {
                        assert_eq!(c[EXIT].left+c[EXIT].right,w);
                        let button=c[EXIT];
                        let last=c[EXIT-1];
                        let margin=inset(dpi);
                        assert_eq!([button.left,w-button.right,button.top-last.bottom,h-button.bottom],[margin;4]);
                        assert_eq!(button.top+button.bottom,last.bottom+h);
                        assert_eq!(button.left*2+panel_diameter(dpi),window_diameter(dpi));
                        for x in [c[EXIT].left,w/2,c[EXIT].right-1] {
                            assert_eq!(target(&c,x,h-20*dpi/96),Some(EXIT));
                        }
                        for id in 0..N {
                            for key in [VK_UP,VK_DOWN,VK_LEFT,VK_RIGHT] {
                                assert_ne!(neighbor(&c,id,key,false),FULL);
                            }
                        }
                    }
                }
            }
        }
    }
}
