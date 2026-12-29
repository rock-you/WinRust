//! The model of the desktop's cards: rectangles, the calendar's month grid, the layout file and the column the
//! cards are stacked in. No Windows call here; tested at the bottom.
use super::*;

/// The width every card has, so that they stack into one column: the calendar's seven day cells and its margins.
pub(super) fn column_width() -> i32 { ui::sc(62) * 7 + ui::sc(16) * 2 }

/// A rectangle of the model: the Windows `RECT` is a bare struct, it neither compares nor prints.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) struct Rect { pub l: i32, pub t: i32, pub r: i32, pub b: i32 }

impl Rect {
    pub(super) fn win(self) -> RECT { RECT { left: self.l, top: self.t, right: self.r, bottom: self.b } }
    pub(super) fn of(m: RECT) -> Rect { Rect { l: m.left, t: m.top, r: m.right, b: m.bottom } }
    pub(super) fn has(self, x: i32, y: i32) -> bool { x >= self.l && x < self.r && y >= self.t && y < self.b }
    pub(super) fn size(self) -> (i32, i32) { (self.r - self.l, self.b - self.t) }
}

/// The month the calendar shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Month { pub y: i32, pub m: i32 }

impl Month {
    /// `delta` months on, or back when it is negative; the year carries.
    pub fn shift(self, delta: i32) -> Month {
        let t = self.y * 12 + self.m - 1 + delta;
        Month { y: t.div_euclid(12), m: t.rem_euclid(12) + 1 }
    }
    /// The column of the 1st (Monday first), the days of the month, the rows its grid takes.
    pub fn grid(self) -> (i32, i32, i32) {
        let leap = self.y % 4 == 0 && (self.y % 100 != 0 || self.y % 400 == 0);
        let dim = match self.m { 2 => if leap { 29 } else { 28 }, 4 | 6 | 9 | 11 => 30, _ => 31 };
        let first = winrust_common::lunar::weekday(self.y, self.m, 1);
        (first, dim, (first + dim + 6) / 7)
    }
}

/// The month to show after `delta` steps from `shown` (None = today's month was on show). None again once the
/// steps lead back to today's own month: that one is followed, not pinned, so the card moves on at a month's end.
pub(super) fn leafed(today: Month, shown: Option<Month>, delta: i32) -> Option<Month> {
    let to = shown.unwrap_or(today).shift(delta);
    (to != today).then_some(to)
}

/// The days topbar keeps reminders for: its file is `yyyy-mm-dd hh:mm|text`, one per line
/// (`plugins/topbar/src/rem.rs`). Only the date is read here.
pub(super) fn reminder_days(text: &str) -> HashSet<(i32, i32, i32)> {
    text.lines().filter_map(|l| {
        let mut n = l.split(|c: char| !c.is_ascii_digit());
        Some((n.next()?.parse().ok()?, n.next()?.parse().ok()?, n.next()?.parse().ok()?))
    }).collect()
}

/// The day's reminders as (`hh:mm`, text), sorted by time: the lines of topbar's file dated `y-m-d`.
pub(super) fn reminders_of_day(text: &str, y: i32, m: i32, d: i32) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = text.lines().filter_map(|l| {
        let (date, rest) = l.split_once(' ')?;
        let (time, text) = rest.split_once('|')?;
        let mut n = date.split('-');
        if (n.next()?.parse().ok()?, n.next()?.parse().ok()?, n.next()?.parse().ok()?) != (y, m, d) { return None; }
        let text = text.trim();
        (!text.is_empty()).then(|| (time.trim().to_string(), text.to_string()))
    }).collect();
    v.sort();
    v
}

/// The agenda's room under the grid when `n` reminders are listed: the section's title row, at most five rows
/// and the bottom padding; none when there are no reminders today.
pub(super) fn list_h(n: i32, s: &dyn Fn(i32) -> i32) -> i32 {
    if n > 0 { s(30) + n.min(5) * s(26) + s(6) } else { 0 }
}

/// A set of days as one number: the same for the same days whatever order they are kept in.
pub(super) fn digest(days: &HashSet<(i32, i32, i32)>) -> u64 {
    let mut v: Vec<(i32, i32, i32)> = days.iter().copied().collect();
    v.sort_unstable();
    v.into_iter().fold(0xcbf2_9ce4_8422_2325_u64, |a, d| (a ^ (d.0 as u64) << 20 ^ (d.1 as u64) << 10 ^ d.2 as u64).wrapping_mul(0x100_0000_01b3))
}

/// Several numbers as one, for a repaint to be owed only when one of them changed.
pub(super) fn mix(parts: impl IntoIterator<Item = u64>) -> u64 {
    parts.into_iter().fold(0xcbf2_9ce4_8422_2325_u64, |a, p| (a ^ p).wrapping_mul(0x100_0000_01b3))
}

/// One number for the agenda's contents: a repaint is owed when a time or a text changed.
pub(super) fn digest_agenda(rows: &[(String, String)]) -> u64 {
    let h = |s: &str| s.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |a, b| (a ^ b as u64).wrapping_mul(0x100_0000_01b3));
    rows.iter().fold(0xcbf2_9ce4_8422_2325_u64, |a, (t, x)| (a ^ h(t) ^ h(x)).wrapping_mul(0x100_0000_01b3))
}

/// What one line of the layout file says of a card.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Note { Off, At(i32, i32), Form(String) }

impl Note {
    /// A line of the layout file: the card's id, then `off`, or `x y` (the card's top-left from the primary
    /// monitor's top-left, px), or `form` and the form's name. None when the line reads no other way, so a card of
    /// a newer build costs an older one nothing.
    fn parse(line: &str) -> Option<(&str, Note)> {
        let mut p = line.split_whitespace();
        let id = p.next()?;
        let a = p.next()?;
        if a == "form" {
            let form = p.collect::<Vec<_>>().join(" ");
            return (!form.is_empty()).then_some((id, Note::Form(form)));
        }
        let note = match p.next() {
            None if a == "off" => Note::Off,
            Some(y) => Note::At(a.parse().ok()?, y.parse().ok()?),
            None => return None,
        };
        Some((id, note))
    }
}

/// What the layout file says of one card altogether: nothing of it means shown, at its default place, in its first form.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(super) struct Saved { pub at: Option<(i32, i32)>, pub off: bool, pub form: Option<String> }

/// The layout file: what it says of each card it names, in the order it names them (a later line wins).
pub(super) fn parse_layout(text: &str) -> Vec<(String, Saved)> {
    let mut cards: Vec<(String, Saved)> = Vec::new();
    for (id, note) in text.lines().filter_map(Note::parse) {
        let i = match cards.iter().position(|(k, _)| k == id) {
            Some(i) => i,
            None => { cards.push((id.to_string(), Saved::default())); cards.len() - 1 }
        };
        let saved = &mut cards[i].1;
        match note {
            Note::Off => saved.off = true,
            Note::At(x, y) => saved.at = Some((x, y)),
            Note::Form(f) => saved.form = Some(f),
        }
    }
    cards
}

/// The lines the layout file keeps about a card.
pub(super) fn layout_lines(id: &str, saved: &Saved) -> String {
    let mut s = String::new();
    if saved.off { s.push_str(&format!("{id} off\n")); }
    if let Some((x, y)) = saved.at { s.push_str(&format!("{id} {x} {y}\n")); }
    if let Some(f) = &saved.form { s.push_str(&format!("{id} form {f}\n")); }
    s
}

/// A dragged card stays on the screens: whole, or at the screen's corner when it is larger than one.
pub(super) fn kept_on_screen((x, y): (i32, i32), (w, h): (i32, i32), (vw, vh): (i32, i32)) -> (i32, i32) {
    let keep = |p: i32, size: i32, room: i32| if size >= room { 0 } else { p.clamp(0, room - size) };
    (keep(x, w, vw), keep(y, h, vh))
}

/// A moved card's corner counts while it is on a monitor (one may be gone since); None = the default spot.
pub(super) fn on_a_monitor(saved: Option<(i32, i32)>, monitors: &[Rect]) -> Option<(i32, i32)> {
    saved.filter(|&(x, y)| monitors.iter().any(|m| m.has(x, y)))
}

/// The corners of cards of the given sizes as the desktop keeps them while they were never moved: stacked from
/// `top` in a column whose right edge is `right`; a card that would cross `bottom` opens a new column `gap` to the
/// left of the one before it. A column's first card is placed even where it is too tall to fit.
pub(super) fn stacked(sizes: &[(i32, i32)], top: i32, bottom: i32, right: i32, gap: i32) -> Vec<(i32, i32)> {
    let (mut edge, mut left, mut y) = (right, right, top);
    sizes.iter().map(|&(w, h)| {
        if y > top && y + h > bottom { edge = left - gap; left = edge; y = top; }
        let at = (edge - w, y);
        left = left.min(at.0);
        y += h + gap;
        at
    }).collect()
}

/// What lies under the pointer: the calendar's header and buttons, or the note's body (a click there writes).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Hit { #[default] None, Header, Body, Prev, Today, Next }

/// The calendar's sizes in card px: a header with the month and the buttons, the weekday row, then the grid with
/// the lunar line under each day.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Cal { pub w: i32, pub h: i32, pub pad: i32, pub head: i32, pub wd: i32, pub cell_w: i32, pub cell_h: i32, pub nav: i32, pub rows: i32 }

impl Cal {
    /// `s` scales a design pixel to the window's; `rows` = the rows the month's grid takes.
    pub fn new(rows: i32, s: &dyn Fn(i32) -> i32) -> Cal {
        let (pad, head, wd, cell_w, cell_h, nav) = (s(16), s(62), s(28), s(62), s(60), s(30));
        Cal { w: cell_w * 7 + pad * 2, h: head + wd + rows * cell_h + pad, pad, head, wd, cell_w, cell_h, nav, rows }
    }
    /// The header's buttons from the right: 0 = the next month, 1 = the previous one, 2 = back to today.
    pub fn nav(&self, i: i32) -> Rect {
        let l = self.w - self.pad - self.nav * (i + 1) - self.nav / 7 * i;
        Rect { l, t: (self.head - self.nav) / 2, r: l + self.nav, b: (self.head + self.nav) / 2 }
    }
    /// The room left of the buttons: the month's title, then the lunar year and zodiac.
    pub fn title_room(&self) -> (i32, i32) { (self.pad, self.nav(2).l - self.nav / 6) }
    /// The day cell of `col` (Monday first) and `row`.
    pub fn cell(&self, col: i32, row: i32) -> Rect {
        Rect { l: self.pad + col * self.cell_w, t: self.head + self.wd + row * self.cell_h, r: self.pad + (col + 1) * self.cell_w, b: self.head + self.wd + (row + 1) * self.cell_h }
    }
    /// The reminder dot of a day cell: its centre and its radius.
    pub fn dot(&self, cell: Rect) -> (i32, i32, i32) { ((cell.l + cell.r) / 2, cell.b - self.cell_h / 10, self.cell_h / 24 + 1) }
    pub fn hit(&self, x: i32, y: i32) -> Hit {
        let top = self.nav(0).t;
        if y >= top && y < top + self.nav {
            for (i, hit) in [(0, Hit::Next), (1, Hit::Prev), (2, Hit::Today)] {
                if self.nav(i).has(x, y) { return hit; }
            }
        }
        if y < self.head { Hit::Header } else { Hit::None }
    }
}

/// January..December in the UI language.
fn month_name(m: i32) -> &'static str {
    [
        t!("Январь", "January", pt: "Janeiro", cs: "leden", es: "Enero", de: "Januar", fr: "Janvier", tr: "Ocak"),
        t!("Февраль", "February", pt: "Fevereiro", cs: "únor", es: "Febrero", de: "Februar", fr: "Février", tr: "Şubat"),
        t!("Март", "March", pt: "Março", cs: "březen", es: "Marzo", de: "März", fr: "Mars", tr: "Mart"),
        t!("Апрель", "April", pt: "Abril", cs: "duben", es: "Abril", de: "April", fr: "Avril", tr: "Nisan"),
        t!("Май", "May", pt: "Maio", cs: "květen", es: "Mayo", de: "Mai", fr: "Mai", tr: "Mayıs"),
        t!("Июнь", "June", pt: "Junho", cs: "červen", es: "Junio", de: "Juni", fr: "Juin", tr: "Haziran"),
        t!("Июль", "July", pt: "Julho", cs: "červenec", es: "Julio", de: "Juli", fr: "Juillet", tr: "Temmuz"),
        t!("Август", "August", pt: "Agosto", cs: "srpen", es: "Agosto", de: "August", fr: "Août", tr: "Ağustos"),
        t!("Сентябрь", "September", pt: "Setembro", cs: "září", es: "Septiembre", de: "September", fr: "Septembre", tr: "Eylül"),
        t!("Октябрь", "October", pt: "Outubro", cs: "říjen", es: "Octubre", de: "Oktober", fr: "Octobre", tr: "Ekim"),
        t!("Ноябрь", "November", pt: "Novembro", cs: "listopad", es: "Noviembre", de: "November", fr: "Novembre", tr: "Kasım"),
        t!("Декабрь", "December", pt: "Dezembro", cs: "prosinec", es: "Diciembre", de: "Dezember", fr: "Décembre", tr: "Aralık"),
    ][(m.clamp(1, 12) - 1) as usize]
}

/// The calendar's title: "Сентябрь 2026"; Japanese, Chinese and Korean lead with the year, "2026年9月".
pub(super) fn month_title(y: i32, m: i32) -> String {
    use winrust_common::Lang;
    match winrust_common::lang!() {
        Lang::Ja | Lang::Zh | Lang::ZhTw => format!("{y}年{m}月"),
        Lang::Ko => format!("{y}년 {m}월"),
        _ => format!("{} {y}", month_name(m)),
    }
}

/// The weekday initials of the grid's first row, Monday first.
pub(super) fn weekday_initials() -> [&'static str; 7] {
    [
        t!("Пн", "Mo", ja: "月", pt: "seg", zh: "一", cs: "po", es: "Lu", de: "Mo", fr: "Lu", tr: "Pt", tw: "一", ko: "월"),
        t!("Вт", "Tu", ja: "火", pt: "ter", zh: "二", cs: "út", es: "Ma", de: "Di", fr: "Ma", tr: "Sa", tw: "二", ko: "화"),
        t!("Ср", "We", ja: "水", pt: "qua", zh: "三", cs: "st", es: "Mi", de: "Mi", fr: "Me", tr: "Ça", tw: "三", ko: "수"),
        t!("Чт", "Th", ja: "木", pt: "qui", zh: "四", cs: "čt", es: "Ju", de: "Do", fr: "Je", tr: "Pe", tw: "四", ko: "목"),
        t!("Пт", "Fr", ja: "金", pt: "sex", zh: "五", cs: "pá", es: "Vi", de: "Fr", fr: "Ve", tr: "Cu", tw: "五", ko: "금"),
        t!("Сб", "Sa", ja: "土", pt: "sáb", zh: "六", cs: "so", es: "Sá", de: "Sa", fr: "Sa", tr: "Ct", tw: "六", ko: "토"),
        t!("Вс", "Su", ja: "日", pt: "dom", zh: "日", cs: "ne", es: "Do", de: "So", fr: "Di", tr: "Pz", tw: "日", ko: "일"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(v: i32) -> i32 { v }

    #[test]
    fn month_shift_carries_the_year() {
        let dec = Month { y: 2026, m: 12 };
        assert_eq!(dec.shift(1), Month { y: 2027, m: 1 });
        assert_eq!(dec.shift(-1), Month { y: 2026, m: 11 });
        assert_eq!(Month { y: 2027, m: 1 }.shift(-1), dec);
        assert_eq!(dec.shift(13), Month { y: 2028, m: 1 });
    }

    #[test]
    fn month_grid() {
        assert_eq!(Month { y: 2026, m: 12 }.grid(), (1, 31, 5)); // December 2026 starts on a Tuesday
        assert_eq!(Month { y: 2026, m: 8 }.grid(), (5, 31, 6)); // August 2026 starts on a Saturday: six rows
        assert_eq!(Month { y: 2027, m: 2 }.grid(), (0, 28, 4)); // February 2027 starts on a Monday: four rows
        assert_eq!(Month { y: 2028, m: 2 }.grid(), (1, 29, 5)); // a leap year
        assert_eq!(Month { y: 2100, m: 2 }.grid(), (0, 28, 4)); // a century without a leap day
    }

    #[test]
    fn leafing_pins_a_month_until_it_is_todays_again() {
        let now = Month { y: 2026, m: 12 };
        assert_eq!(leafed(now, None, 1), Some(Month { y: 2027, m: 1 })); // from today's month on
        assert_eq!(leafed(now, Some(Month { y: 2027, m: 1 }), 1), Some(Month { y: 2027, m: 2 }));
        assert_eq!(leafed(now, Some(Month { y: 2027, m: 1 }), -1), None); // back on today's month: followed again
        assert_eq!(leafed(now, Some(Month { y: 2026, m: 11 }), -12), Some(Month { y: 2025, m: 11 }));
    }

    #[test]
    fn cal_places_its_parts() {
        let c = Cal::new(5, &id);
        assert_eq!((c.w, c.h), (62 * 7 + 32, 62 + 28 + 5 * 60 + 16));
        assert_eq!(c.nav(0), Rect { l: 420, t: 16, r: 450, b: 46 }); // next: at the right edge
        assert_eq!(c.nav(1).l, 386); // previous, a gap to its left
        assert_eq!(c.nav(2).r, 382); // today's dot
        assert_eq!(c.title_room(), (16, 347));
        assert_eq!(c.cell(0, 0), Rect { l: 16, t: 90, r: 78, b: 150 });
        assert_eq!(c.dot(c.cell(6, 4)), (419, 384, 3)); // under the lunar line, at the cell's bottom
    }

    #[test]
    fn cal_knows_what_is_under_the_pointer() {
        let c = Cal::new(5, &id);
        assert_eq!(c.hit(435, 30), Hit::Next);
        assert_eq!(c.hit(400, 30), Hit::Prev);
        assert_eq!(c.hit(366, 30), Hit::Today);
        assert_eq!(c.hit(418, 30), Hit::Header); // the gap between the buttons drags too
        assert_eq!(c.hit(100, 30), Hit::Header);
        assert_eq!(c.hit(40, 100), Hit::None); // the weekday row and the grid are the wallpaper's
    }

    #[test]
    fn reminder_days_reads_topbar_s_file() {
        let text = "2026-12-25 09:00|buy a tree\n2026-12-25 18:30|wrap the gifts\n2027-01-01 00:00|year\nnot a line\n\n";
        let days: HashSet<_> = [(2026, 12, 25), (2027, 1, 1)].into_iter().collect();
        assert_eq!(reminder_days(text), days);
        assert!(reminder_days("").is_empty());
    }

    #[test]
    fn the_day_s_reminders_come_out_sorted_by_time() {
        let text = "2026-12-30 09:00|buy a tree\n2026-12-30 07:15|water it\n2026-12-31 08:00|next year\n2026-12-30 18:30|wrap the gifts\nnot a line\n2026-12-30 10:00|\n\n";
        assert_eq!(reminders_of_day(text, 2026, 12, 30), vec![
            ("07:15".to_string(), "water it".to_string()),
            ("09:00".to_string(), "buy a tree".to_string()),
            ("18:30".to_string(), "wrap the gifts".to_string()),
        ]);
        assert_eq!(reminders_of_day(text, 2026, 12, 31).len(), 1); // another day's own
        assert!(reminders_of_day("", 2026, 12, 30).is_empty());
    }

    #[test]
    fn the_agenda_room_grows_with_the_rows_it_lists() {
        assert_eq!(list_h(0, &id), 0); // no reminders today: the grid alone
        assert_eq!(list_h(1, &id), 30 + 26 + 6);
        assert_eq!(list_h(3, &id), 30 + 3 * 26 + 6);
        assert_eq!(list_h(9, &id), 30 + 5 * 26 + 6); // five listed, however many there are
        let row = [("09:00".to_string(), "a".to_string())];
        assert_eq!(digest_agenda(&row), digest_agenda(&row));
        assert_ne!(digest_agenda(&row), digest_agenda(&[("09:05".to_string(), "a".to_string())]));
        assert_ne!(digest_agenda(&row), digest_agenda(&[("09:00".to_string(), "b".to_string())]));
    }

    #[test]
    fn a_digest_follows_the_days_not_their_order() {
        let a: HashSet<_> = [(2026, 12, 25), (2027, 1, 1)].into_iter().collect();
        let b: HashSet<_> = [(2027, 1, 1), (2026, 12, 25)].into_iter().collect();
        assert_eq!(digest(&a), digest(&b));
        let one: HashSet<_> = [(2026, 12, 25)].into_iter().collect();
        assert_ne!(digest(&a), digest(&one));
        assert_ne!(mix([1, 2, 3]), mix([1, 2, 4])); // a repaint is owed when one number changed
        assert_eq!(mix([1, 2, 3]), mix([1, 2, 3]));
    }

    #[test]
    fn the_layout_file_round_trips() {
        let text = "calendar 120 40\nclock off\nclock form minimal\nclock form a b\ncalendar\njunk here\n\nnotes -8 900\nclock 3 4\n";
        assert_eq!(parse_layout(text), vec![
            ("calendar".to_string(), Saved { at: Some((120, 40)), off: false, form: None }),
            ("clock".to_string(), Saved { at: Some((3, 4)), off: true, form: Some("a b".to_string()) }), // a later line wins
            ("notes".to_string(), Saved { at: Some((-8, 900)), off: false, form: None }),
        ]);
        let all = Saved { at: Some((3, 4)), off: true, form: Some("minimal".to_string()) };
        assert_eq!(layout_lines("clock", &all), "clock off\nclock 3 4\nclock form minimal\n");
        assert_eq!(layout_lines("clock", &Saved::default()), "");
    }

    #[test]
    fn a_dragged_card_stays_on_the_screens() {
        assert_eq!(kept_on_screen((500, 300), (100, 50), (1920, 1080)), (500, 300)); // inside: where it was dropped
        assert_eq!(kept_on_screen((1900, -20), (100, 50), (1920, 1080)), (1820, 0)); // over the edges: back inside
        assert_eq!(kept_on_screen((-40, 1070), (100, 50), (1920, 1080)), (0, 1030));
        assert_eq!(kept_on_screen((700, 700), (2000, 2000), (1920, 1080)), (0, 0)); // larger than the screen: its corner
    }

    #[test]
    fn a_moved_card_counts_while_on_a_monitor() {
        let screens = [Rect { l: -1920, t: 0, r: 0, b: 1080 }, Rect { l: 0, t: 0, r: 2560, b: 1440 }];
        assert_eq!(on_a_monitor(Some((-500, 20)), &screens), Some((-500, 20))); // the monitor left of the primary
        assert_eq!(on_a_monitor(Some((2500, 1400)), &screens), Some((2500, 1400)));
        assert_eq!(on_a_monitor(Some((2560, 10)), &screens), None); // unplugged since
        assert_eq!(on_a_monitor(None, &screens), None);
    }

    #[test]
    fn cards_stack_down_the_right_edge_and_wrap_to_a_new_column() {
        // the clock over the calendar, their right edges at 1920
        assert_eq!(stacked(&[(466, 138), (466, 406)], 84, 1040, 1920, 20), vec![(1454, 84), (1454, 242)]);
        // the third card would cross the bottom: a column of its own to the left, from the top again
        assert_eq!(stacked(&[(466, 400), (466, 400), (466, 300)], 84, 910, 1920, 20), vec![(1454, 84), (1454, 504), (968, 84)]);
        // the first card of a column is placed even where it is too tall to fit
        assert_eq!(stacked(&[(466, 2000)], 84, 900, 1920, 20), vec![(1454, 84)]);
        assert!(stacked(&[], 84, 900, 1920, 20).is_empty());
    }

    #[test]
    fn the_title_names_the_month_in_the_ui_language() { // Russian under test
        assert_eq!(month_title(2026, 12), "Декабрь 2026");
        assert_eq!(weekday_initials()[0], "Пн");
    }
}
