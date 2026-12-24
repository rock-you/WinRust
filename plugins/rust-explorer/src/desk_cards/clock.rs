//! The clock card: the time in the user's own format; under it, unless the card is in its minimal form, the date
//! and the lunar date of today.
use super::*;
use windows_sys::Win32::{Foundation::SYSTEMTIME, Globalization::{DATE_LONGDATE, GetDateFormatW, GetLocaleInfoW, GetTimeFormatW, LOCALE_SLONGDATE, LOCALE_USER_DEFAULT, TIME_NOSECONDS}, Graphics::Gdi::{DT_CENTER, DT_LEFT, DT_VCENTER, DeleteObject, HDC, SelectObject}};

/// Whether the card shows the time alone (`form` is one of the card's forms).
fn minimal(form: &str) -> bool { form == "minimal" }

pub(super) fn size(form: &str) -> (i32, i32) {
    let pad = ui::sc(16);
    (column_width(), pad * 2 + ui::sc(58) + if minimal(form) { 0 } else { ui::sc(26) + ui::sc(22) })
}

/// A time or a date of `st` in the user's own format: the locale's, or the one its `picture` asks for.
unsafe fn formatted(date: bool, flags: u32, picture: *const u16, st: &SYSTEMTIME) -> String {
    let mut out = [0u16; 128];
    let n = if date { GetDateFormatW(LOCALE_USER_DEFAULT, flags, st, picture, out.as_mut_ptr(), out.len() as i32) } else { GetTimeFormatW(LOCALE_USER_DEFAULT, flags, st, picture, out.as_mut_ptr(), out.len() as i32) };
    String::from_utf16_lossy(&out[..n.max(1) as usize - 1])
}

/// The date under the clock, with the day of the week. The locale's long date has it in some languages ("Thursday,
/// December 24, 2026") and not in others; where it has not, a date that leads with its year ("2026年12月24日") takes
/// the day's name after it, any other ("24 декабря 2026 г.") before it.
unsafe fn date_text(st: &SYSTEMTIME) -> String {
    let (long, weekday) = (formatted(true, DATE_LONGDATE, ptr::null(), st), formatted(true, 0, w("dddd").as_ptr(), st));
    let mut pattern = [0u16; 80];
    GetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_SLONGDATE, pattern.as_mut_ptr(), pattern.len() as i32);
    let pattern = String::from_utf16_lossy(&pattern[..pattern.iter().position(|&c| c == 0).unwrap_or(pattern.len())]);
    if weekday.is_empty() || pattern.to_lowercase().contains("dddd") { return long; }
    if pattern.trim_start().starts_with('y') { return format!("{long} {weekday}"); }
    let mut name = weekday.chars();
    let lead = match name.next() { Some(c) => c.to_uppercase().collect::<String>() + name.as_str(), None => String::new() }; // "четверг" -> "Четверг"
    format!("{lead}, {long}")
}

/// The day in the lunar calendar, "丙午年 冬月十六", and the festival or solar term of that day when it is one.
fn lunar_line(y: i32, m: i32, d: i32) -> (String, Option<String>) {
    use winrust_common::lunar;
    let text = lunar::from_ymd(y, m, d).map(|l| format!("{}年 {}{}", lunar::year_ganzhi(l.year), lunar::month_name(l.month, l.leap), lunar::day_name(l.day))).unwrap_or_default();
    let (label, special) = lunar::day_label(y, m, d);
    (text, special.then_some(label))
}

/// What the card shows that a repaint must follow: the minute, the day, the form.
pub(super) unsafe fn key(form: &str) -> Vec<u64> {
    let st = now();
    let form = form.chars().fold(0x811c_9dc5_u64, |a, c| (a ^ c as u64).wrapping_mul(0x100_0000_01b3));
    vec![(st.wHour * 60 + st.wMinute) as u64, (st.wYear * 372 + st.wMonth * 31 + st.wDay) as u64, form]
}

/// The clock on its card's surface (`w`×`h`): the time, and under it (big form) the date and the lunar date.
pub(super) unsafe fn draw(dc: HDC, form: &str, w: i32, h: i32) {
    let pal = winrust_common::style::pal();
    let st = now();
    surface(dc, w, h);
    let face = ui::ui_face();
    let (f_time, f_date, f_lunar) = (ui::font(46, 600, face), ui::font(15, 400, face), ui::font(12, 400, face));
    let old_font = SelectObject(dc, f_time as _);
    let pad = ui::sc(16);
    let time_h = ui::sc(58);
    line(dc, &formatted(false, TIME_NOSECONDS, ptr::null(), &st), RECT { left: pad, top: pad, right: w - pad, bottom: pad + time_h }, pal.text, DT_CENTER | DT_VCENTER);
    if !minimal(form) {
        SelectObject(dc, f_date as _);
        let (top, date_h, lunar_h) = (pad + time_h, ui::sc(26), ui::sc(22));
        line(dc, &date_text(&st), RECT { left: pad, top, right: w - pad, bottom: top + date_h }, pal.dim, DT_CENTER | DT_VCENTER);
        // the lunar date, and the festival or solar term after it in the accent colour: one line, centred as a whole
        SelectObject(dc, f_lunar as _);
        let (lunar, festival) = lunar_line(st.wYear as i32, st.wMonth as i32, st.wDay as i32);
        let (gap, top) = (ui::sc(8), top + date_h);
        let mut runs: Vec<(&str, u32)> = vec![(lunar.as_str(), pal.dim)];
        if let Some(f) = festival.as_ref() { runs.push((f.as_str(), pal.accent)); }
        let widths: Vec<i32> = runs.iter().map(|(s, _)| text_width(dc, s)).collect();
        let total: i32 = widths.iter().sum::<i32>() + gap * (runs.len() as i32 - 1);
        let mut x = (w - total) / 2;
        for ((s, color), width) in runs.iter().zip(widths) {
            line(dc, s, RECT { left: x, top, right: x + width + ui::sc(2), bottom: top + lunar_h }, *color, DT_LEFT | DT_VCENTER);
            x += width + gap;
        }
    }
    SelectObject(dc, old_font);
    for f in [f_time, f_date, f_lunar] { DeleteObject(f as _); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: u16, m: u16, d: u16, hh: u16, mm: u16) -> SYSTEMTIME {
        SYSTEMTIME { wYear: y, wMonth: m, wDay: d, wHour: hh, wMinute: mm, wSecond: 0, ..unsafe { std::mem::zeroed() } }
    }

    #[test]
    fn the_clock_is_as_tall_as_what_it_shows() {
        assert_eq!(size("big"), (62 * 7 + 32, 16 * 2 + 58 + 26 + 22)); // with ui::sc at 1:1 under test
        assert_eq!(size("minimal"), (62 * 7 + 32, 16 * 2 + 58));
        assert_eq!(size("big").0, size("minimal").0); // the calendar's width: the cards stack into one column
    }

    #[test]
    fn the_lunar_line_names_the_day_and_its_festival() {
        assert_eq!(lunar_line(2026, 12, 24), ("丙午年 冬月十六".to_string(), None));
        assert_eq!(lunar_line(2026, 12, 25), ("丙午年 冬月十七".to_string(), Some("圣诞节".to_string())));
        assert_eq!(lunar_line(2026, 12, 22), ("丙午年 冬月十四".to_string(), Some("冬至".to_string()))); // a solar term
        assert_eq!(lunar_line(1800, 1, 1), (String::new(), None)); // outside the lunar table
    }

    #[test]
    fn the_time_and_date_come_out_in_the_users_format() { // what they say is the locale's; that they say it is the card's
        let st = at(2026, 12, 24, 14, 5);
        let time = unsafe { formatted(false, TIME_NOSECONDS, ptr::null(), &st) };
        let date = unsafe { date_text(&st) };
        assert!(time.contains('5') && time.matches(':').count() == 1, "a time without its seconds: {time}");
        assert!(date.contains("2026") && date.chars().count() >= 6, "the long date, with the day of the week: {date}");
    }
}
