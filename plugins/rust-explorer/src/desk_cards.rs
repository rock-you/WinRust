//! The desktop's cards: windows of their own above the icon list. A card cannot be painted on the desktop window
//! itself: while the icon list (a child covering the whole desktop) is visible, the parent's own paint is not
//! presented. A layered child of its own always composites, the wallpaper shows through its layered alpha, and it
//! takes the mouse of its own. Which cards show, where they stand and in which form is the user's choice
//! (`desktop-cards.txt`); the icon grid leaves their cells free (`desk::card_cells`).
//! This file is what every card shares: the windows, the layout, the menu and the mouse. What needs no Windows call
//! is in `desk_cards/model.rs`, what they are painted with in `desk_cards/draw.rs`; a card is a module of its own:
//! `calendar` (the month grid with the lunar line and the reminders, today's agenda under the grid), `clock` (the
//! time, the date and the lunar date of today), `resources` (the processor, the memory, the network; its second form
//! adds the last minutes of the two loads as lines), `note` (a sticky note, written in place).
//! A card is dragged by its header — the calendar's and the note's top row, any other card's whole face; the
//! desktop's menu opens over it like over the wallpaper.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::{cell::{Cell, RefCell}, collections::HashSet};
use windows_sys::Win32::{Foundation::SYSTEMTIME, Graphics::Gdi::{BeginPaint, CreateRoundRectRgn, EndPaint, HDC, PAINTSTRUCT, SetWindowRgn}, System::SystemInformation::GetLocalTime, UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent}};

mod model;
use model::{Cal, Hit, Month, Rect, Saved, column_width, digest, digest_agenda, kept_on_screen, layout_lines, leafed, list_h, mix, month_title, on_a_monitor, parse_layout, reminder_days, reminders_of_day, stacked, weekday_initials};
mod draw;
use draw::{bar, chevron, circle, line, polyline, surface, text_width};
mod calendar;
mod clock;
mod resources;
mod note;

/// The cards there are; the menu lists them and the default column stacks them in this order (the note is last: a
/// note that grows moves no other card).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Card { Clock, Calendar, Resources, Note }
const CARDS: [Card; 4] = [Card::Clock, Card::Calendar, Card::Resources, Card::Note];

/// Ids of the desktop menu's items about the cards, all routed here by `main.rs` (`60..=LAST`, the menu's own i32):
/// the opacity steps, each card's own line (shown or hidden), each form of a card that has more than one, the way
/// back to the default places (`HOME` leaves room for the forms, `FORM` for the cards; `the_menu_ids_have_room`
/// keeps it so).
const OPACITY: i32 = 60;
const SHOW: i32 = 65;
const FORM: i32 = 70;
const HOME: i32 = 89;
pub const LAST: i32 = HOME;
const OPACITIES: [u32; 5] = [30, 50, 70, 85, 100];

thread_local! {
    static WINDOWS: RefCell<Vec<Win>> = const { RefCell::new(Vec::new()) }; // a card's window, from its first show on
    static SAVED: RefCell<Vec<Option<Saved>>> = const { RefCell::new(Vec::new()) }; // what the layout file says of each card; empty = not read yet
    static HOVER: Cell<Hit> = const { Cell::new(Hit::None) }; // the calendar's button under the pointer
    static LEAVE: Cell<bool> = const { Cell::new(false) }; // WM_MOUSELEAVE is armed
    static DRAG: Cell<Option<(isize, POINT, (i32, i32))>> = const { Cell::new(None) }; // the window dragged, the pointer and the card's corner where the drag began (screen px, desktop client px)
}

/// A card's window, and what it shows: `rect` = where it stands in desktop-window client px, `frame` = what it was
/// painted with last. Nothing of either until it is first placed.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Win { card: Card, hwnd: isize, rect: Option<Rect>, alpha: u8, frame: u64 }

impl Card {
    fn id(self) -> &'static str {
        match self { Card::Clock => "clock", Card::Calendar => "calendar", Card::Resources => "resources", Card::Note => "note" }
    }
    fn glyph(self) -> &'static str {
        match self { Card::Clock => "\u{E823}", Card::Calendar => "\u{E787}", Card::Resources => "\u{E9D9}", Card::Note => "\u{E70B}" }
    }
    fn title(self) -> &'static str {
        match self {
            Card::Note => t!("Записка", "Note", ja: "付箋", pt: "Nota", zh: "便签", cs: "Poznámka", es: "Nota", de: "Notiz", fr: "Note", tr: "Not", tw: "便箋", ko: "메모"),
            Card::Clock => t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계"),
            Card::Calendar => t!("Календарь", "Calendar", ja: "カレンダー", pt: "Calendário", zh: "日历", cs: "Kalendář", es: "Calendario", de: "Kalender", fr: "Calendrier", tr: "Takvim", tw: "行事曆", ko: "달력"),
            Card::Resources => t!("Ресурсы", "Resources", ja: "リソース", pt: "Recursos", zh: "系统资源", cs: "Prostředky", es: "Recursos", de: "Ressourcen", fr: "Ressources", tr: "Kaynaklar", tw: "系統資源", ko: "리소스"),
        }
    }
    /// The forms a card comes in: the name the layout file keeps, and the menu's line. Empty = the card has one form.
    /// The first is the one a card is in that was given none.
    fn forms(self) -> Vec<(&'static str, &'static str)> {
        match self {
            Card::Clock => vec![
                ("big", t!("Часы с датой", "Clock with date", ja: "日付付き", pt: "Com data", zh: "显示日期", cs: "S datem", es: "Con fecha", de: "Mit Datum", fr: "Avec la date", tr: "Tarihli", tw: "顯示日期", ko: "날짜 포함")),
                ("minimal", t!("Только время", "Time only", ja: "時刻のみ", pt: "Somente hora", zh: "仅时间", cs: "Pouze čas", es: "Solo hora", de: "Nur Uhrzeit", fr: "Heure seule", tr: "Yalnızca saat", tw: "僅時間", ko: "시간만")),
            ],
            Card::Resources => vec![ // the bars alone by default: with the history the card is tall enough to push a following card into a new column
                ("plain", t!("Полосы", "Bars", ja: "バー", pt: "Barras", zh: "进度条", cs: "Pruhy", es: "Barras", de: "Balken", fr: "Barres", tr: "Çubuklar", tw: "進度列", ko: "막대")),
                ("history", t!("Полосы и история", "Bars and history", ja: "バーと履歴", pt: "Barras e histórico", zh: "进度条和历史曲线", cs: "Pruhy a historie", es: "Barras e historial", de: "Balken und Verlauf", fr: "Barres et historique", tr: "Çubuklar ve geçmiş", tw: "進度列和歷史曲線", ko: "막대 및 기록")),
            ],
            _ => Vec::new(),
        }
    }
    /// The form the card is in: the one it was given, else its first ("" when it has none, and its modules never ask).
    fn form(self) -> &'static str {
        let forms = self.forms();
        let given = saved(self).form;
        forms.iter().find(|(id, _)| Some(*id) == given.as_deref()).or_else(|| forms.first()).map_or("", |(id, _)| *id)
    }
    /// Its size now: the calendar is as tall as the rows of the month on show, the clock and the resources as tall
    /// as their form is, the note as tall as its text.
    fn size(self) -> (i32, i32) {
        match self { Card::Clock => clock::size(self.form()), Card::Calendar => calendar::size(), Card::Resources => resources::size(self.form()), Card::Note => note::size() }
    }
    /// What lies under the pointer: the calendar's buttons, its header, the note's body, or nothing; the clock and
    /// the resources drag anywhere.
    fn hit(self, x: i32, y: i32) -> Hit {
        match self {
            Card::Calendar => calendar::cal().hit(x, y),
            Card::Note => if y < note::head() { Hit::Header } else { Hit::Body }, // the body is written on, not dragged
            _ => Hit::Header,
        }
    }
    /// Whether pressing `hit` does anything (the calendar's buttons, the note's body).
    fn armed(self, hit: Hit) -> bool {
        match self { Card::Calendar => calendar::armed(hit), Card::Note => hit == Hit::Body, _ => false }
    }
    /// The pointer over `hit`: a hand over a button that does something, the beam over the note, the arrow elsewhere.
    fn cursor(self, hit: Hit) -> *const u16 {
        match (self, hit) { (Card::Note, Hit::Body) => IDC_IBEAM, (c, hit) if c.armed(hit) => IDC_HAND, _ => IDC_ARROW }
    }
    /// A header button was pressed, or the note's body at (`x`, `y`) was: `h` is the card, `root` the desktop's
    /// window, which settles what the press changed.
    unsafe fn press(self, h: HWND, root: HWND, hit: Hit, x: i32, y: i32) {
        match self {
            Card::Calendar => calendar::press(root, hit),
            Card::Note => note::begin(h, x, y),
            _ => {}
        }
    }
    /// What the card shows that a repaint must follow.
    unsafe fn key(self) -> Vec<u64> {
        match self { Card::Clock => clock::key(self.form()), Card::Calendar => calendar::key(), Card::Resources => resources::key(self.form()), Card::Note => note::key() }
    }
    unsafe fn draw(self, dc: HDC, w: i32, h: i32) {
        match self {
            Card::Clock => clock::draw(dc, self.form(), w, h),
            Card::Calendar => calendar::draw(dc, w, h),
            Card::Resources => resources::draw(dc, self.form(), w, h),
            Card::Note => note::draw(dc, w, h),
        }
    }
}

/// Every form of every card in the order the menu lists them: a form's id is `FORM` + its place here.
fn forms() -> Vec<(Card, &'static str, &'static str)> {
    CARDS.iter().flat_map(|&c| c.forms().into_iter().map(move |(id, label)| (c, id, label))).collect()
}

/// What a card shows that a repaint must follow, the language and the colours included.
unsafe fn frame(card: Card) -> u64 {
    let pal = winrust_common::style::pal();
    mix(card.key().into_iter().chain([winrust_common::lang!() as u64, pal.bg as u64, pal.text as u64, pal.dim as u64, pal.accent as u64, pal.hover as u64, pal.line as u64]))
}

unsafe fn now() -> SYSTEMTIME {
    let mut st: SYSTEMTIME = std::mem::zeroed();
    GetLocalTime(&mut st);
    st
}

unsafe fn today() -> (i32, i32, i32) {
    let st = now();
    (st.wYear as i32, st.wMonth as i32, st.wDay as i32)
}

fn index(card: Card) -> usize { CARDS.iter().position(|c| *c == card).unwrap_or(0) }

fn layout_file() -> PathBuf { icons_marker().with_file_name("desktop-cards.txt") }

/// What the layout file says of a card; nothing of it means shown, at its default place, in its first form.
fn saved(card: Card) -> Saved {
    SAVED.with_borrow_mut(|s| {
        if s.is_empty() {
            *s = vec![None; CARDS.len()];
            for (id, note) in parse_layout(&fs::read_to_string(layout_file()).unwrap_or_default()) {
                if let Some(j) = CARDS.iter().position(|c| c.id() == id) { s[j] = Some(note); }
            }
        }
        s[index(card)].clone().unwrap_or_default()
    })
}

/// Remembers what the layout file says of a card (`edit` changes it), for the next start to read back.
fn change(card: Card, edit: impl FnOnce(&mut Saved)) {
    saved(card); // the file is read first, so that this card's line does not wipe the others'
    let text: String = SAVED.with_borrow_mut(|s| {
        let i = index(card);
        let mut note = s[i].clone().unwrap_or_default();
        edit(&mut note);
        s[i] = (note != Saved::default()).then_some(note); // nothing left to say: no line, the defaults
        s.iter().zip(CARDS).map(|(note, c)| note.as_ref().map_or_else(String::new, |n| layout_lines(c.id(), n))).collect()
    });
    let f = layout_file();
    if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
    let _ = fs::write(f, text);
}

/// Where the cards stand, in desktop-window client px; None = a hidden one. Figured out the same way before a
/// window exists, so the icon grid keeps the spots free from the first layout on. A card the user moved keeps its
/// corner while that is on a monitor. Every other shown card stands in the default column: down the primary
/// monitor's right edge, from under the bar; a card that would cross the bottom opens a column to the left.
unsafe fn layout() -> Vec<Option<Rect>> {
    let (vx, vy, ..) = virt();
    let gap = ui::sc(20);
    let screens: Vec<Rect> = wall::monitors(vx, vy).into_iter().map(Rect::of).collect();
    // per card: None = hidden; Some(None) = to stack; Some(Some(corner)) = where it was left
    let kept: Vec<Option<Option<(i32, i32)>>> = CARDS.iter().map(|&c| {
        let s = saved(c);
        (!s.off).then(|| on_a_monitor(s.at.map(|(x, y)| (x - vx, y - vy)), &screens)) // the file counts from the primary monitor's corner
    }).collect();
    let free: Vec<(i32, i32)> = CARDS.iter().zip(&kept).filter(|(_, k)| k == &&Some(None)).map(|(c, _)| c.size()).collect();
    let (right, top, bottom) = (-vx + GetSystemMetrics(SM_CXSCREEN) - gap, -vy + desk_top() + gap, -vy + GetSystemMetrics(SM_CYSCREEN) - desk_bottom() - gap);
    let mut spots = stacked(&free, top, bottom, right, gap).into_iter();
    CARDS.iter().zip(kept).map(|(c, k)| {
        let (w, h) = c.size();
        let (x, y) = match k {
            None => return None,
            Some(Some(at)) => at,
            Some(None) => spots.next().unwrap_or_default(),
        };
        Some(Rect { l: x, t: y, r: x + w, b: y + h })
    }).collect()
}

/// Where the cards stand, desktop-window client px: the zones the icon grid keeps free.
pub fn rects() -> Vec<RECT> { unsafe { layout() }.into_iter().flatten().map(Rect::win).collect() }

/// Where the cards' translucency setting lives, and what it is: 10..100 %, 85 by default. The file is the
/// calendar's from the first build, when it was the one card: its setting became every card's.
pub fn calendar_opacity_file() -> PathBuf { icons_marker().with_file_name("calendar-opacity.txt") }
pub fn opacity() -> u32 {
    fs::read_to_string(calendar_opacity_file()).ok().and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|v| (10..=100).contains(v)).unwrap_or(85)
}

/// A card's window: a layered child of the desktop (class `rs-card`), not shown until it is placed. It takes the
/// mouse, so it is a drop target too, the desktop's own: a file dragged over a card is over the desktop, not over
/// nothing (the target hit-tests the icon list, which keeps the card's cells free).
unsafe fn make(parent: HWND, card: Card) -> Option<Win> {
    let c = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w("rs-card").as_ptr(), ptr::null(), WS_CHILD | WS_CLIPCHILDREN, 0, 0, 0, 0, parent, 0 as _, GetModuleHandleW(ptr::null()), ptr::null()); // clip: the card's paint never runs over the note's edit box
    if c.is_null() { return None; }
    let _ = sh::register_drop(c, parent as isize);
    let win = Win { card, hwnd: c as isize, rect: None, alpha: 0, frame: 0 };
    WINDOWS.with_borrow_mut(|v| { v.retain(|w| w.card != card); v.push(win); });
    Some(win)
}

/// Keeps every card's window in step: made at its first show, placed above the icons and sized to what it shows,
/// hidden or shown, its translucency, and repainted once what it shows changed. The cards read what they show
/// here too (topbar's reminders, the machine's load), so it is the 2 s desk timer that calls this. true = a card's
/// footprint moved or went: the icons are to be laid out again.
pub unsafe fn sync(h: HWND) -> bool {
    use windows::Win32::System::Ole::RevokeDragDrop; // the crate the drop targets are registered through
    calendar::follow_reminders();
    note::follow();
    resources::sample();
    let want = layout();
    let mut moved = false;
    for (i, &card) in CARDS.iter().enumerate() {
        let want = want[i];
        let mut win = WINDOWS.with_borrow(|v| v.iter().find(|w| w.card == card).copied());
        if win.and_then(|w| w.rect) != want { moved = true; }
        let Some(r) = want else {
            if let Some(w) = win.filter(|w| IsWindow(w.hwnd as HWND) != 0) {
                let _ = RevokeDragDrop(windows::Win32::Foundation::HWND(w.hwnd as _)); // before its window goes
                DestroyWindow(w.hwnd as HWND);
            }
            WINDOWS.with_borrow_mut(|v| v.retain(|w| w.card != card));
            continue;
        };
        if win.is_none_or(|w| IsWindow(w.hwnd as HWND) == 0) { win = make(h, card); }
        let Some(mut w) = win else { continue };
        let hwnd = w.hwnd as HWND;
        if DRAG.get().is_some_and(|d| d.0 == w.hwnd) { continue; } // being dragged: it goes where the pointer takes it
        let (cw, ch) = r.size();
        let was = w.rect;
        if was != Some(r) {
            // a child takes its parent's client px (what r already is); the screen px would park it a virtual screen away
            SetWindowPos(hwnd, ptr::null_mut(), r.l, r.t, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE | if was.is_none() { SWP_SHOWWINDOW } else { 0 });
            if was.map(|o| o.size() != (cw, ch)).unwrap_or(true) {
                SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, cw + 1, ch + 1, ui::sc(20), ui::sc(20)), 1);
            }
            w.rect = Some(r);
        }
        // above the icons and the wallpaper's click surface; a child of the desktop stays under the apps
        SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        if card == Card::Note { note::place(hwnd); } // its edit box, while one is up, keeps covering the text
        let alpha = (opacity() * 255 / 100) as u8;
        if w.alpha != alpha { SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA); w.alpha = alpha; }
        let frame = frame(card);
        if w.frame != frame { InvalidateRect(hwnd, ptr::null(), 0); }
        WINDOWS.with_borrow_mut(|v| { if let Some(x) = v.iter_mut().find(|x| x.card == card) { *x = w; } });
    }
    moved
}

/// A card changed what it shows or where it stands: its window follows, and the icons dodge its new footprint.
unsafe fn settle(h: HWND) {
    let moved = sync(h);
    let list = ST.with_borrow(|st| st.p().list); // read after: `sync` runs no window procedure of the list's
    if moved { desk::relayout(list); }
}

/// The desktop menu's part about the cards: which of them show (a card with forms has a submenu of its own: its
/// line, then its forms), the way back to the default places, and how much wallpaper the cards let through.
pub unsafe fn menu(m: HMENU) {
    let cards = CreatePopupMenu();
    let mut next = FORM; // the id of the next form line
    for (i, card) in CARDS.iter().enumerate() {
        let (title, on) = (card.title(), !saved(*card).off);
        let forms = card.forms();
        if forms.is_empty() {
            menu::item(cards, SHOW as usize + i, card.glyph(), title, on);
            continue;
        }
        let sub = CreatePopupMenu();
        menu::item(sub, SHOW as usize + i, card.glyph(), title, on);
        menu::sep(sub);
        let current = card.form();
        for (id, label) in forms { menu::item(sub, next as usize, card.glyph(), label, id == current); next += 1; }
        menu::submenu(cards, card.glyph(), title, sub);
    }
    menu::sep(cards);
    menu::item(cards, HOME as usize, "\u{E72C}", t!("Вернуть карточки на место", "Reset card positions", ja: "カードの位置を元に戻す", pt: "Redefinir posições dos cartões", zh: "重置卡片位置", cs: "Obnovit pozice karet", es: "Restablecer posiciones de tarjetas", de: "Kartenpositionen zurücksetzen", fr: "Réinitialiser les positions des cartes", tr: "Kart konumlarını sıfırla", tw: "重設卡片位置", ko: "카드 위치 초기화"), false);
    menu::submenu(m, "\u{E8A9}", t!("Карточки на рабочем столе", "Desktop cards", ja: "デスクトップのカード", pt: "Cartões da área de trabalho", zh: "桌面卡片", cs: "Karty na ploše", es: "Tarjetas del escritorio", de: "Desktop-Karten", fr: "Cartes du bureau", tr: "Masaüstü kartları", tw: "桌面卡片", ko: "바탕 화면 카드"), cards);
    let ops = CreatePopupMenu();
    for (i, pct) in OPACITIES.into_iter().enumerate() { menu::item(ops, OPACITY as usize + i, "\u{E793}", &format!("{pct}%"), opacity() == pct); }
    menu::submenu(m, "\u{E793}", t!("Прозрачность карточек", "Card opacity", ja: "カードの透明度", pt: "Opacidade dos cartões", zh: "卡片透明度", cs: "Průhlednost karet", es: "Opacidad de las tarjetas", de: "Deckkraft der Karten", fr: "Opacité des cartes", tr: "Kart opaklığı", tw: "卡片透明度", ko: "카드 불투명도"), ops);
}

/// The desktop menu's commands about the cards (see `menu`). The caller has nothing left to do after it.
pub unsafe fn command(h: HWND, id: i32) {
    let all = forms(); // a form's id is FORM + its place here
    if id == HOME {
        for card in CARDS { change(card, |s| s.at = None); }
    } else if let Some(card) = id.checked_sub(SHOW).and_then(|i| CARDS.get(i as usize)).copied() { // a card's own line: shown or hidden
        change(card, |s| s.off = !s.off);
    } else if let Some(&(card, form, _)) = id.checked_sub(FORM).and_then(|i| all.get(i as usize)) { // one of a card's forms
        change(card, |s| s.form = Some(form.to_string()));
    } else if (OPACITY..OPACITY + OPACITIES.len() as i32).contains(&id) { // the cards' translucency: saved; the windows' layered alpha follows at once
        let f = calendar_opacity_file();
        if let Some(parent) = f.parent() { let _ = fs::create_dir_all(parent); }
        let _ = fs::write(f, OPACITIES[(id - OPACITY) as usize].to_string());
    }
    settle(h);
}

pub unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // the panic net, same contract as the desktop's `proc`: a TLS re-entry logs via the hook and the card stays alive
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { body(h, m, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(h, m, wp, lp) })
}

unsafe fn body(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(card) = WINDOWS.with_borrow(|v| v.iter().find(|w| w.hwnd == h as isize).map(|w| w.card)) else { return DefWindowProcW(h, m, wp, lp) };
    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32); // the pointer of a mouse message, in card px
    match m {
        WM_ERASEBKGND => 1,
        WM_PAINT => { paint(h, card); 0 }
        WM_SETCURSOR => { // a hand over the buttons that do something, the beam over the note, the arrow elsewhere
            let mut p: POINT = std::mem::zeroed();
            GetCursorPos(&mut p);
            ScreenToClient(h, &mut p);
            SetCursor(LoadCursorW(0 as _, card.cursor(card.hit(p.x, p.y))));
            1
        }
        WM_CTLCOLOREDIT => note::colors(wp as HDC), // the note's edit box sits on the card's surface and is painted like it
        WM_MOUSEMOVE => {
            match DRAG.get() {
                // the card follows the pointer; where it lands is settled on release
                Some((_, from, corner)) => {
                    let mut p: POINT = std::mem::zeroed();
                    GetCursorPos(&mut p);
                    SetWindowPos(h, ptr::null_mut(), corner.0 + p.x - from.x, corner.1 + p.y - from.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
                None => {
                    hover(h, card.hit(x, y));
                    if !LEAVE.replace(true) {
                        let mut t: TRACKMOUSEEVENT = std::mem::zeroed();
                        t.cbSize = size_of::<TRACKMOUSEEVENT>() as u32;
                        t.dwFlags = TME_LEAVE;
                        t.hwndTrack = h;
                        TrackMouseEvent(&mut t);
                    }
                }
            }
            0
        }
        WM_MOUSELEAVE => { LEAVE.set(false); hover(h, Hit::None); 0 }
        WM_LBUTTONDOWN => {
            note::blur(); // a note being written is kept before anything else is done with the cards
            let hit = card.hit(x, y);
            if card.armed(hit) {
                card.press(h, GetAncestor(h, GA_ROOT), hit, x, y);
            } else if hit == Hit::Header {
                let mut p: POINT = std::mem::zeroed();
                let mut wr: RECT = std::mem::zeroed();
                GetCursorPos(&mut p);
                GetWindowRect(h, &mut wr);
                let (vx, vy, ..) = virt();
                SetCapture(h);
                DRAG.set(Some((h as isize, p, (wr.left - vx, wr.top - vy))));
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some((_, _, corner)) = DRAG.get().filter(|d| d.0 == h as isize) {
                DRAG.set(None);
                ReleaseCapture();
                let mut wr: RECT = std::mem::zeroed();
                GetWindowRect(h, &mut wr);
                let (vx, vy, vw, vh) = virt();
                let at = kept_on_screen((wr.left - vx, wr.top - vy), card.size(), (vw, vh));
                if at != corner { change(card, |s| s.at = Some((at.0 + vx, at.1 + vy))); } // the file counts from the primary monitor's corner
                settle(GetAncestor(h, GA_ROOT)); // the window snaps to where it is kept; the icons dodge
            }
            0
        }
        WM_CAPTURECHANGED => {
            // a drag cut short (another window took the capture): back to where the model still has the card. Nothing
            // to do after a release: the pointer is up, DRAG is cleared before ReleaseCapture, and the drop is settled.
            if let Some((_, _, corner)) = DRAG.replace(None).filter(|d| d.0 == h as isize) {
                SetWindowPos(h, ptr::null_mut(), corner.0, corner.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            0
        }
        // the desktop's menu belongs over a card too: what surrounds it is the user's to arrange
        WM_CONTEXTMENU => { SendMessageW(GetAncestor(h, GA_ROOT), WM_CONTEXTMENU, h as usize, lp); 0 }
        WM_DESTROY => {
            if card == Card::Note { note::forget(); } // its edit box was a child of it: there is none left
            DefWindowProcW(h, m, wp, lp)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

/// The pointer moved onto another part of a card: what lights under it changes with it.
unsafe fn hover(h: HWND, hit: Hit) {
    if HOVER.replace(hit) == hit { return; }
    InvalidateRect(h, ptr::null(), 0);
}

/// The card onto its window, and remembered as painted with what it showed while it was painted.
unsafe fn paint(h: HWND, card: Card) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(h, &mut r);
    card.draw(dc, r.right, r.bottom);
    EndPaint(h, &ps);
    let shown = frame(card);
    WINDOWS.with_borrow_mut(|v| { if let Some(w) = v.iter_mut().find(|w| w.hwnd == h as isize) { w.frame = shown; } });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_and_the_resources_come_in_more_than_one_form() {
        assert_eq!(Card::Clock.forms().iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["big", "minimal"]);
        assert_eq!(Card::Resources.forms().iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["plain", "history"]);
        assert!(Card::Calendar.forms().is_empty() && Card::Note.forms().is_empty());
    }

    #[test]
    fn every_line_of_the_menu_has_an_id_of_its_own() {
        assert!((SHOW + CARDS.len() as i32) <= FORM, "the cards run into the forms");
        assert!((FORM + forms().len() as i32) <= HOME, "the forms run into the reset line");
    }

    #[test]
    fn the_menu_names_the_cards_in_the_ui_language() { // Russian under test
        assert_eq!(CARDS.iter().map(|c| c.title()).collect::<Vec<_>>(), ["Часы", "Календарь", "Ресурсы", "Записка"]);
    }

    #[test]
    fn the_pointer_tells_what_a_press_does() {
        assert_eq!(Card::Note.hit(40, 10), Hit::Header); // the note's top row drags it, its body is written on
        assert_eq!(Card::Note.hit(40, 60), Hit::Body);
        assert!(Card::Note.armed(Hit::Body) && !Card::Note.armed(Hit::Header));
        assert_eq!((Card::Note.cursor(Hit::Body), Card::Note.cursor(Hit::Header)), (IDC_IBEAM, IDC_ARROW));
        assert_eq!(Card::Calendar.cursor(Hit::Next), IDC_HAND);
        assert_eq!(Card::Clock.cursor(Hit::Header), IDC_ARROW); // and yet the whole clock drags
        assert!(!Card::Clock.armed(Hit::Header));
    }

    /// Not a check but a look: paints the cards as a 1920×1080 screen stacks them, at 125 %, into
    /// %TEMP%\rust-explorer-desktop-cards.bmp for a person to see (`cargo test -p rust-explorer paint_the_cards -- --ignored --nocapture`),
    /// and the resources card in its history form on a column of its own. The desktop itself must not be started to look at a card.
    #[test]
    #[ignore]
    fn paint_the_cards_to_a_file() {
        use windows_sys::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DeleteDC, DIB_RGB_COLORS, FillRect, GdiFlush, SRCCOPY, SelectClipRgn, SelectObject, DeleteObject};
        unsafe {
            ui::set_dpi(120);
            calendar::MONTH.set(Some(Month { y: 2026, m: 12 }));
            // topbar's file as it would read today: dots on 24/26/30/31 and five reminders dated today, all five listed
            calendar::REMINDERS.with_borrow_mut(|r| *r = (None, "2026-12-24 09:00|买牛奶\n2026-12-26 14:00|还书\n2026-12-30 09:00|团队周会\n2026-12-30 13:30|修水龙头\n2026-12-30 18:45|健身房\n2026-12-30 21:00|给花浇水\n2026-12-30 22:30|读书半小时\n2026-12-31 00:00|跨年\n".to_string()));
            resources::RES.set(resources::Res { cpu: 37, ram: 62, up: 12 * 1024, down: 1_500_000 });
            note::NOTE.with_borrow_mut(|n| *n = (None, "买牛奶、面包\nCall the dentist before Friday\n这一行很长，用来看自动换行：便签卡片的高度会跟着文字一起长，长到一定程度就不再长，多出来的字在编辑框里还能看到。\n\n浇花".to_string()));
            // the column of a 1920×1080 screen: the clock over the calendar over the resources over the note, the calendar's › hovered
            let gap = ui::sc(20);
            let sizes: Vec<(i32, i32)> = CARDS.iter().map(|c| c.size()).collect();
            let spots = stacked(&sizes, ui::sc(84), ui::sc(1080) - ui::sc(40), ui::sc(1920) - gap, gap);
            let (x0, w, h) = (ui::sc(1920) - ui::sc(1140), ui::sc(1140), ui::sc(1080)); // the screen's right part: the column, and the one a card opens that does not fit
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
            let mut bits: *mut std::ffi::c_void = ptr::null_mut();
            let bmp = CreateDIBSection(ptr::null_mut(), &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            let dc = CreateCompatibleDC(ptr::null_mut());
            let old = SelectObject(dc, bmp);
            let wallpaper = CreateSolidBrush(0x00C8_9646); // a colour of its own, so the cards' outlines show
            FillRect(dc, &RECT { left: 0, top: 0, right: w, bottom: h }, wallpaper);
            DeleteObject(wallpaper as _);
            // a card of `size` at (x, y) on the wallpaper, as `paint` draws it, through the window's rounded region: the corners stay wallpaper
            let blit = |x: i32, y: i32, size: (i32, i32), paint: &dyn Fn(HDC)| {
                let (cw, ch) = size;
                let mut card_info = info;
                card_info.bmiHeader.biWidth = cw;
                card_info.bmiHeader.biHeight = -ch;
                let mut card_bits: *mut std::ffi::c_void = ptr::null_mut();
                let card_bmp = CreateDIBSection(ptr::null_mut(), &card_info, DIB_RGB_COLORS, &mut card_bits, ptr::null_mut(), 0);
                let card_dc = CreateCompatibleDC(ptr::null_mut());
                let card_old = SelectObject(card_dc, card_bmp);
                paint(card_dc);
                GdiFlush();
                let rgn = CreateRoundRectRgn(x, y, x + cw + 1, y + ch + 1, ui::sc(20), ui::sc(20));
                SelectClipRgn(dc, rgn);
                BitBlt(dc, x, y, cw, ch, card_dc, 0, 0, SRCCOPY);
                SelectClipRgn(dc, ptr::null_mut());
                DeleteObject(rgn as _);
                SelectObject(card_dc, card_old);
                DeleteObject(card_bmp);
                DeleteDC(card_dc);
            };
            for (card, &(x, y)) in CARDS.iter().zip(&spots) {
                HOVER.set(if *card == Card::Calendar { Hit::Next } else { Hit::None });
                let size = card.size();
                blit(x - x0, y, size, &|card_dc| card.draw(card_dc, size.0, size.1));
            }
            // the resources card in its other form, the history under the rows, on a column to the left: three minutes of a wave and a slow rise
            let mut history = resources::History::EMPTY;
            for i in 0..90 { history.push((50.0 + 40.0 * ((i as f32) * 0.35).sin()) as u8, (40 + i * 40 / 90) as u8); }
            resources::HISTORY.set(history);
            let (rx, ry) = spots[2];
            let size = resources::size("history");
            blit(rx - gap - size.0 - x0, ry, size, &|card_dc| resources::draw(card_dc, "history", size.0, size.1));
            GdiFlush();
            let pixels = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            let header = std::slice::from_raw_parts(&info.bmiHeader as *const _ as *const u8, size_of::<BITMAPINFOHEADER>());
            let mut file: Vec<u8> = Vec::new();
            file.extend_from_slice(b"BM");
            file.extend_from_slice(&(54 + pixels.len() as u32).to_le_bytes());
            file.extend_from_slice(&[0; 4]);
            file.extend_from_slice(&54u32.to_le_bytes());
            file.extend_from_slice(header);
            file.extend_from_slice(pixels);
            let path = std::env::temp_dir().join("rust-explorer-desktop-cards.bmp");
            std::fs::write(&path, file).unwrap();
            println!("the cards: {} ({w}×{h})", path.display());
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
    }
}
