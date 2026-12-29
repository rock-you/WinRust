//! File Explorer's date display preference. Sorting and grouping use the original timestamps.
use super::*;
use std::sync::{OnceLock, atomic::AtomicU8};
use windows_sys::Win32::Foundation::SYSTEMTIME;

pub(super) const FIRST: usize = viewmode::CHECKS + 1;
pub(super) const LAST: usize = FIRST + 3; // toggle Today / Yesterday separately from the order
const ABSOLUTE: u8 = 4;
static FORMAT: AtomicU8 = AtomicU8::new(0);

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Format(u8);

impl Format {
    fn parse(text: &str) -> Self {
        let mut fields = text.split_whitespace();
        let order = match fields.next() {
            Some("ymd") => 0,
            Some("dmy") => 1,
            Some("mdy") => 2,
            _ => return Self::default(),
        };
        Self(order | if fields.next() == Some("absolute") { ABSOLUTE } else { 0 })
    }

    fn text(self) -> String {
        let order = ["ymd", "dmy", "mdy"][self.index()];
        let mode = if self.relative() { "relative" } else { "absolute" };
        format!("{order} {mode}\n")
    }

    fn index(self) -> usize { (self.0 & !ABSOLUTE) as usize }
    pub(crate) fn relative(self) -> bool { self.0 & ABSOLUTE == 0 }

    fn picked(self, id: usize) -> Option<Self> {
        match id {
            LAST => Some(Self(self.0 ^ ABSOLUTE)),
            FIRST..LAST => Some(Self((self.0 & ABSOLUTE) | (id - FIRST) as u8)),
            _ => None,
        }
    }

    pub(crate) fn display(self, t: &SYSTEMTIME) -> String {
        let (y, m, d, h, min) = (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute);
        match self.index() {
            1 => format!("{d:02}.{m:02}.{y:04} {h:02}:{min:02}"),
            2 => format!("{m:02}/{d:02}/{y:04} {h:02}:{min:02}"),
            _ => format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}"),
        }
    }
}

pub(crate) fn current() -> Format { Format(FORMAT.load(Relaxed)) }

fn file() -> std::io::Result<PathBuf> {
    env::var_os("APPDATA").map(PathBuf::from).filter(|p| p.is_absolute())
        .map(|p| p.join("rust-explorer").join("date-format.txt"))
        .ok_or_else(|| std::io::ErrorKind::NotFound.into())
}

pub(super) fn reload() -> bool {
    let v = file().and_then(fs::read_to_string).map(|s| Format::parse(&s)).unwrap_or_default();
    FORMAT.swap(v.0, Relaxed) != v.0
}

fn msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w("WinRustExplorerDateFormat").as_ptr()) })
}

pub(super) fn changed(m: u32) -> bool { m >= 0xc000 && m == msg() && reload() }

pub(super) fn repaint() {
    let list = ST.with_borrow(|st| st.list);
    if !list.is_null() && !desk() {
        unsafe {
            ui::measure_columns(list, true);
            InvalidateRect(list, ptr::null(), 0);
        }
        details::refresh();
    }
}

pub(super) fn pick(h: HWND, id: usize) {
    let Some(next) = current().picked(id) else { return };
    if next == current() { return; }
    if let Err(e) = file().and_then(|path| winrust_common::style::write_atomic_bytes(&path, next.text().as_bytes())) {
        warn(h, &e.to_string());
        return;
    }
    FORMAT.store(next.0, Relaxed);
    repaint();
    let m = msg();
    if m != 0 { unsafe { PostMessageW(HWND_BROADCAST, m, 0, 0); } }
}

pub(super) unsafe fn append(m: HMENU) {
    let now = current();
    unsafe {
        let sub = CreatePopupMenu();
        if sub.is_null() { return; }
        for (i, label) in ["2026-12-27", "27.12.2026", "12/27/2026"].iter().enumerate() {
            menu::item(sub, FIRST + i, "", label, now.index() == i);
        }
        menu::sep(sub);
        menu::item(sub, LAST, "", t!("Сегодня / Вчера", "Today / Yesterday", ar: "اليوم / أمس", ja: "今日 / 昨日", pt: "Hoje / Ontem", zh: "今天 / 昨天", cs: "Dnes / Včera", es: "Hoy / Ayer", de: "Heute / Gestern", fr: "Aujourd’hui / Hier", tr: "Bugün / Dün", tw: "今天 / 昨天", ko: "오늘 / 어제", uk: "Сьогодні / Вчора", pl: "Dzisiaj / Wczoraj"), now.relative());
        menu::submenu(m, "\u{E787}", t!("Формат даты", "Date format", ar: "تنسيق التاريخ", ja: "日付の形式", pt: "Formato de data", zh: "日期格式", cs: "Formát data", es: "Formato de fecha", de: "Datumsformat", fr: "Format de date", tr: "Tarih biçimi", tw: "日期格式", ko: "날짜 형식", uk: "Формат дати", pl: "Format daty"), sub);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_menu_order_retains_time_and_relative_choice() {
        let stamp = SYSTEMTIME { wYear: 2026, wMonth: 11, wDay: 8, wHour: 3, wMinute: 7, ..Default::default() };
        const { assert!(FIRST > viewmode::CHECKS && LAST < ownstyle::FIRST); }
        for (i, expected) in ["2026-11-08 03:07", "08.11.2026 03:07", "11/08/2026 03:07"].iter().enumerate() {
            let f = Format::default().picked(FIRST + i).unwrap();
            let abs = f.picked(LAST).unwrap();
            for choice in [f, abs] {
                assert_eq!(choice.display(&stamp), *expected);
                assert_eq!(Format::parse(&choice.text()), choice);
            }
            assert!(f.relative() && !abs.relative());
            assert_eq!(abs.picked(LAST), Some(f));
            assert!(!abs.picked(FIRST).unwrap().relative());
        }
    }

    #[test]
    fn missing_preference_keeps_previous_layout() {
        for s in ["", "invalid", "not-a-date absolute"] { assert_eq!(Format::parse(s), Format::default()); }
        assert_eq!(Format::default().picked(viewmode::CHECKS), None);
        assert_eq!(Format::default().picked(ownstyle::FIRST), None);
    }
}
