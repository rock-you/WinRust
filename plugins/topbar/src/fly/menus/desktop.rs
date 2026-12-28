//! Match Explorer's desktop menu without changing the style of other flyouts.
use super::*;
use winrust_common::{barmenu::Item, style::{ALL, MAC_LIGHT, OwnStyle, PALS, Pal}};

thread_local! { pub(super) static LOOK: Cell<Option<Look>> = const { Cell::new(None) }; }

#[derive(Clone, Copy)]
pub(in crate::fly) struct Look {
    style: Style,
    colors: Pal,
    glyphs: [&'static str; crate::barmenu::CATALOG.len() + 1],
}

pub(in crate::fly) fn current(k: Kind) -> Option<Look> {
    if k == Kind::Menu { LOOK.get() } else { None }
}

fn glyph(item: Option<Item>) -> &'static str {
    use Item::*;
    match item {
        None => "\u{E7A7}",
        Some(Cascade) => "\u{E8A7}",
        Some(Stacked) => "\u{E8FD}",
        Some(SideBySide) => "\u{E89F}",
        Some(ShowDesktop) => "\u{E7F4}",
        Some(TaskMgr) => "\u{E9D9}",
        Some(Lock) => "\u{E72E}",
        Some(BarSettings) => "\u{E91B}",
        Some(QuickSettings) => "\u{E9E9}",
        Some(WinSettings) => "\u{E713}",
        Some(Personalization) => "\u{E771}",
        Some(DiskCleaner) => "\u{EDA2}",
        Some(Hardware) => "\u{E88E}",
        Some(Opacity) => "\u{E790}",
        Some(Oxid) => "\u{E7F8}",
        Some(Purge) => "\u{E74D}",
        Some(CloseBar) => "\u{E711}",
    }
}

impl Look {
    pub(super) fn load(ids: &[Option<Item>]) -> Self {
        let file = crate::appdata_file(r"WinRust\folder-style.txt");
        // An elevated bar reads this user preference only as a short style name.
        use std::io::Read;
        let mut saved = String::new();
        if let Ok(f) = std::fs::File::open(file) { let _ = f.take(64).read_to_string(&mut saved); }
        let own = if std::env::var_os("WINRUST_STYLE").is_some() { OwnStyle::Bar } else { OwnStyle::parse(&saved) };
        let (style, colors) = match own {
            OwnStyle::Bar => (style(), *pal()),
            _ => {
                let selected = match own {
                    OwnStyle::Fixed(s) => s,
                    _ if crate::quick::windows_light()[0] => Style::Win11Light,
                    _ => Style::Win11Dark,
                };
                let i = ALL.iter().position(|&s| s == selected).unwrap_or(0);
                let light = selected == Style::Mac && winrust_common::style::mac_light();
                (selected, if light { MAC_LIGHT } else { PALS[i] })
            }
        };
        let mut glyphs = [""; crate::barmenu::CATALOG.len() + 1];
        for (slot, id) in glyphs.iter_mut().zip(ids) { *slot = glyph(*id); }
        Self { style, colors, glyphs }
    }

    pub(in crate::fly) fn diameter(self, dip: i32) -> i32 {
        if self.style.square() { 0 } else { sc(dip) }
    }

    pub(in crate::fly) unsafe fn paint(self, canvas: &mut crate::surface::Surface, cr: RECT) {
        let dc = canvas.dc;
        let p = self.colors;
        let face = if self.style == style() || winrust_common::style::custom_ui_font().is_some() { ui_face() }
            else if self.style.mono() { "Consolas" }
            else if self.style == Style::Win98 { "Tahoma" }
            else if self.style == Style::Mac { winrust_common::style::mac_face() }
            else { winrust_common::style::sans_face() };
        let label = canvas.font(face, sc(14), 400);
        let symbol = canvas.font(winrust_common::style::icon_face(), sc(15), 400);
        SetBkMode(dc, TRANSPARENT as i32);
        fill(dc, cr, p.bg, 0);
        winrust_common::dwrite::begin_text_frame(dc, cr.right, cr.bottom);
        let rows = rects(Kind::Menu);
        MITEMS.with_borrow(|items| {
            for (row, act) in rows {
                let Act::Menu(index) = act else { continue };
                let i = index as usize;
                let item = &items[i];
                if item.sep {
                    let y = row.top - sc(5);
                    fill(dc, RECT { top: y, bottom: y + 1, ..row }, p.line, 0);
                }
                if OVER.get() == Some(act) {
                    fill(dc, row, if item.danger { mix(p.bg, BAD, 0.22) } else { p.hover }, self.diameter(8));
                }
                SelectObject(dc, symbol);
                let icon = RECT { left: sc(14), right: sc(40), ..row };
                text(dc, self.glyphs.get(i).copied().unwrap_or(""), icon, p.dim, DT_CENTER);
                let mut bounds = RECT { left: sc(40), right: cr.right - sc(40), ..row };
                if item.on {
                    text(dc, "\u{E73E}", RECT { left: bounds.right, right: cr.right - sc(14), ..row }, p.accent, DT_CENTER);
                }
                SelectObject(dc, label);
                if !item.hint.is_empty() {
                    let width = winrust_common::dwrite::measure_text(dc, &item.hint, 0, DT_SINGLELINE | DT_NOPREFIX).0;
                    let start = (bounds.right - width).max(bounds.left + sc(64));
                    text(dc, &item.hint, RECT { left: start, ..bounds }, p.dim, DT_RIGHT);
                    bounds.right = start - sc(12);
                }
                text(dc, &item.label, bounds, if item.danger { BAD } else { p.text }, DT_LEFT);
            }
        });
        winrust_common::dwrite::finish_text_frame();
    }
}

#[test]
fn desktop_look_is_scoped_to_the_bar_menu() {
    let ids = [None, Some(Item::WinSettings), Some(Item::TaskMgr)];
    let look = Look::load(&ids);
    assert_eq!(&look.glyphs[..3], &ids.map(glyph));
    LOOK.set(Some(look));
    assert!(current(Kind::Menu).is_some());
    assert!(current(Kind::Start).is_none());
    LOOK.set(None);
    assert!(current(Kind::Menu).is_none());
}
