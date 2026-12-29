//! The calendar card: the month grid with the lunar line under each day, festivals and solar terms, a dot under the
//! days that carry a reminder, the header that leafs through the months (‹ ›, ● back to today's), and today's
//! agenda under the grid — the reminders dated today, five at most.
use super::*;
use windows_sys::Win32::Graphics::Gdi::{DT_CENTER, DT_LEFT, DT_TOP, DT_VCENTER, DeleteObject, HDC, SelectObject};

thread_local! {
    pub(super) static MONTH: Cell<Option<Month>> = const { Cell::new(None) }; // the month the user leafed to; None = today's is on show and followed
    pub(super) static REMINDERS: RefCell<(Option<std::time::SystemTime>, String)> = const { RefCell::new((None, String::new())) }; // topbar's file when last read, and its text
}

pub(super) fn size() -> (i32, i32) { let c = cal(); (c.w, c.h + list_h(agenda().len() as i32, &ui::sc)) }

/// The calendar's sizes for the month on show.
pub(super) fn cal() -> Cal { Cal::new(month().grid().2, &ui::sc) }

/// The month on show: the one the user leafed to, else today's (read fresh, so it moves on at a month's end).
pub(super) fn month() -> Month {
    MONTH.get().unwrap_or_else(|| { let (y, m, _) = unsafe { today() }; Month { y, m } })
}

/// Whether pressing `hit` does anything: ● has no way back while today's month is the one on show.
pub(super) fn armed(hit: Hit) -> bool {
    match hit { Hit::Prev | Hit::Next => true, Hit::Today => MONTH.get().is_some(), _ => false }
}

/// A header button was pressed: the calendar leafs a month on or back, or returns to today's.
pub(super) unsafe fn press(h: HWND, hit: Hit) {
    match hit {
        Hit::Prev | Hit::Next => { let (y, m, _) = today(); MONTH.set(leafed(Month { y, m }, MONTH.get(), if hit == Hit::Next { 1 } else { -1 })); }
        Hit::Today => MONTH.set(None),
        _ => {}
    }
    settle(h);
}

/// topbar's reminders, read again when its file changed: a reminder added in the bar is a dot here within 2 s.
pub(super) fn follow_reminders() {
    let f = PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("topbar-reminders.txt");
    let stamp = fs::metadata(&f).and_then(|m| m.modified()).ok();
    if REMINDERS.with_borrow(|r| r.0 == stamp) { return; }
    let Ok(text) = fs::read_to_string(&f) else { return }; // being written in the bar, or unreadable: asked again next time
    REMINDERS.with_borrow_mut(|r| *r = (stamp, text));
}

/// Today's agenda from the text read last: (`hh:mm`, text), sorted by time.
fn agenda() -> Vec<(String, String)> {
    let (ty, tm, td) = unsafe { today() };
    REMINDERS.with_borrow(|r| reminders_of_day(&r.1, ty, tm, td))
}

/// What the card shows that a repaint must follow: the month, the day (today's mark moves at midnight), the
/// reminders and today's agenda, the hovered button.
pub(super) fn key() -> Vec<u64> {
    let (ty, tm, td) = unsafe { today() };
    let m = month();
    let text = REMINDERS.with_borrow(|r| r.1.clone());
    let (days, agenda) = (digest(&reminder_days(&text)), digest_agenda(&agenda()));
    vec![m.y as u64, m.m as u64, (ty * 372 + tm * 31 + td) as u64, days, agenda, HOVER.get() as u64]
}

/// The calendar on its card's surface (`w`×`h`): the header with the month, the lunar year and zodiac, and the
/// buttons ‹ ● ›; the weekday row; the day cells with the lunar line and a dot where a reminder is.
pub(super) unsafe fn draw(dc: HDC, w: i32, h: i32) {
    let pal = winrust_common::style::pal();
    let m = month();
    let (ty, tm, td) = today();
    let (first, dim, rows) = m.grid();
    let c = cal();
    let hover = HOVER.get();
    surface(dc, w, h);
    // a font for as long as the card is painted, then freed: it is repainted on every hover
    let face = ui::ui_face();
    let (f_head, f_sub, f_wd, f_day, f_lu) = (ui::font(15, 600, face), ui::font(12, 400, face), ui::font(11, 600, face), ui::font(14, 600, face), ui::font(10, 400, face));
    let old_font = SelectObject(dc, f_head as _);
    // the header: the month, then the lunar year and zodiac of the month on show
    let room = c.title_room().1;
    let head = |l: i32, r: i32| RECT { left: l, top: 0, right: r, bottom: c.head };
    let title = month_title(m.y, m.m);
    line(dc, &title, head(c.pad, room), pal.text, DT_LEFT | DT_VCENTER);
    if let Some(l) = winrust_common::lunar::from_ymd(m.y, m.m, 15) {
        let gz = format!("{}年 · {}", winrust_common::lunar::year_ganzhi(l.year), winrust_common::lunar::year_zodiac(l.year));
        let gx = c.pad + text_width(dc, &title) + c.nav / 3;
        if room - gx > ui::sc(24) {
            SelectObject(dc, f_sub as _);
            line(dc, &gz, head(gx, room), pal.dim, DT_LEFT | DT_VCENTER);
            SelectObject(dc, f_head as _);
        }
    }
    // the header's buttons: the next month, the previous one, back to today's (a dot: filled while there is a way back)
    let way_back = MONTH.get().is_some();
    for (i, hit, on) in [(0, Hit::Next, true), (1, Hit::Prev, true), (2, Hit::Today, way_back)] {
        let r = c.nav(i);
        if hover == hit && on { ui::fill(dc, r.win(), pal.hover, ui::sc(8)); }
        let (cx, cy) = ((r.l + r.r) / 2, (r.t + r.b) / 2);
        let ink = if hover == hit { pal.text } else { pal.dim };
        match hit {
            Hit::Prev => chevron(dc, cx, cy, -1, ink),
            Hit::Next => chevron(dc, cx, cy, 1, ink),
            _ => circle(dc, cx, cy, ui::sc(3), on.then_some(pal.accent), ink),
        }
    }
    // the weekday initials, Monday first like the grid
    SelectObject(dc, f_wd as _);
    for (col, d) in weekday_initials().iter().enumerate() {
        let col = col as i32;
        line(dc, d, RECT { left: c.pad + col * c.cell_w, top: c.head, right: c.pad + (col + 1) * c.cell_w, bottom: c.head + c.wd }, pal.dim, DT_CENTER | DT_VCENTER);
    }
    // the day cells: the solar number with the lunar line (festival / term / lunar day) under it, and the reminder dot
    let dots = REMINDERS.with_borrow(|r| reminder_days(&r.1));
    for i in 0..rows * 7 {
        let d = i - first + 1;
        if d < 1 || d > dim { continue; }
        let cell = c.cell(i % 7, i / 7);
        let today_cell = m.y == ty && m.m == tm && d == td;
        if today_cell { ui::fill(dc, cell.win(), pal.accent, ui::sc(12)); }
        let (lunar, special) = winrust_common::lunar::day_label(m.y, m.m, d);
        let ink = if today_cell { pal.bg } else { pal.accent };
        SelectObject(dc, f_day as _);
        line(dc, &d.to_string(), RECT { left: cell.l, top: cell.t + ui::sc(4), right: cell.r, bottom: cell.t + ui::sc(32) }, if today_cell { pal.bg } else { pal.text }, DT_CENTER | DT_VCENTER);
        SelectObject(dc, f_lu as _);
        line(dc, &lunar, RECT { left: cell.l, top: cell.t + ui::sc(32), right: cell.r, bottom: cell.b - ui::sc(3) }, if today_cell { pal.bg } else if special { pal.accent } else { pal.dim }, DT_CENTER | DT_TOP);
        if dots.contains(&(m.y, m.m, d)) {
            let (cx, cy, r) = c.dot(cell);
            circle(dc, cx, cy, r, Some(ink), ink); // accent on the card, the card's colour on today's accent
        }
    }
    // today's agenda under the grid: the times and the texts of the reminders dated today, five at most — the
    // card grew for them in `size`, the window follows on the next sync
    let rows = agenda();
    let n = rows.len() as i32;
    if n > 0 {
        ui::fill(dc, RECT { left: c.pad, top: c.h + ui::sc(1), right: c.w - c.pad, bottom: c.h + ui::sc(2) }, pal.hover, 0);
        SelectObject(dc, f_wd as _);
        let today = t!("Сегодня", "Today", ja: "今日", pt: "Hoje", zh: "今天", cs: "Dnes", es: "Hoy", de: "Heute", fr: "Aujourd’hui", tr: "Bugün", tw: "今天", ko: "오늘");
        line(dc, &format!("{today} · {n}"), RECT { left: c.pad, top: c.h + ui::sc(2), right: c.w - c.pad, bottom: c.h + ui::sc(30) }, pal.dim, DT_LEFT | DT_VCENTER);
        for (i, (time, text)) in rows.iter().take(5).enumerate() {
            let top = c.h + ui::sc(30) + i as i32 * ui::sc(26);
            let row = RECT { left: 0, top, right: c.w, bottom: top + ui::sc(26) };
            SelectObject(dc, f_lu as _);
            line(dc, time, RECT { left: c.pad, ..row }, pal.accent, DT_LEFT | DT_VCENTER);
            SelectObject(dc, f_sub as _);
            line(dc, text, RECT { left: c.pad + ui::sc(50), ..row }, pal.text, DT_LEFT | DT_VCENTER);
        }
    }
    SelectObject(dc, old_font);
    for f in [f_head, f_sub, f_wd, f_day, f_lu] { DeleteObject(f as _); }
}
