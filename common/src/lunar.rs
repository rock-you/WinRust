//! 农历: solar → lunar conversion from the classic packed-year table (1900–2100), with ganzhi, zodiac, the 24
//! solar terms and Chinese festivals. The tables come from the battle-tested solarlunar/calendar.js data.

use crate::lunar_data::{LUNAR_INFO, TERM_INFO};

/// A date on the lunar calendar.
#[derive(Debug)]
pub struct LunarDate {
    pub year: i32,  // the lunar year (the one 春节 starts)
    pub month: i32, // 1..12
    pub day: i32,   // 1..30
    pub leap: bool, // the leap instance of `month`
}

fn info(y: i32) -> u32 { LUNAR_INFO[(y - 1900) as usize] }
fn leap_month(y: i32) -> i32 { (info(y) & 0xF) as i32 }
fn leap_days(y: i32) -> i32 { if leap_month(y) != 0 { if info(y) & 0x1_0000 != 0 { 30 } else { 29 } } else { 0 } }
fn month_days(y: i32, m: i32) -> i32 { if info(y) & (0x1_0000 >> m) != 0 { 30 } else { 29 } }
fn year_days(y: i32) -> i32 {
    // 12×29 base days, +1 per big month (bits 0x8000..0x0010), + the leap month's days
    let mut sum = 348 + leap_days(y);
    for b in 0..12 { if info(y) & (0x8000 >> b) != 0 { sum += 1; } }
    sum
}

/// Days since 1970-01-01 (the inverse of Howard Hinnant's civil-from-days).
fn days_from_civil(y: i32, m: i32, d: i32) -> i32 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The weekday of a solar day: 0 = Monday .. 6 = Sunday.
pub fn weekday(y: i32, m: i32, d: i32) -> i32 { (days_from_civil(y, m, d) + 3).rem_euclid(7) }

/// The lunar date of the solar day y-m-d. Supports solar 1901 through lunar 2099.
pub fn from_ymd(y: i32, m: i32, d: i32) -> Option<LunarDate> {
    // 正月初一 of 1900 = solar 1900-01-31; offset = the 1-based day within the lunar year
    let mut offset = days_from_civil(y, m, d) - days_from_civil(1900, 1, 31) + 1;
    if offset < 1 { return None; }
    let mut year = 1900i32;
    loop {
        let yd = year_days(year);
        if offset <= yd { break; }
        offset -= yd;
        year += 1;
        if year > 2100 { return None; }
    }
    // the month sequence of the lunar year: 1..12, with the leap instance right after its month
    let leap = leap_month(year);
    let mut seq: Vec<(i32, bool)> = Vec::with_capacity(14);
    for mm in 1..=12 {
        seq.push((mm, false));
        if leap != 0 && mm == leap { seq.push((mm, true)); }
    }
    for (mm, mleap) in seq {
        let len = if mleap { leap_days(year) } else { month_days(year, mm) };
        if offset <= len { return Some(LunarDate { year, month: mm, day: offset, leap: mleap }); }
        offset -= len;
    }
    None
}

const GAN: [&str; 10] = ["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸"];
const ZHI: [&str; 12] = ["子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉", "戌", "亥"];
const ZODIAC: [&str; 12] = ["鼠", "牛", "虎", "兔", "龙", "蛇", "马", "羊", "猴", "鸡", "狗", "猪"];
const MONTH_CN: [&str; 12] = ["正", "二", "三", "四", "五", "六", "七", "八", "九", "十", "冬", "腊"];

/// The lunar year's ganzhi, e.g. 丙午 for 2026.
pub fn year_ganzhi(y: i32) -> String {
    format!("{}{}", GAN[(y - 4).rem_euclid(10) as usize], ZHI[(y - 4).rem_euclid(12) as usize])
}

/// The lunar year's zodiac animal, e.g. 马 for 2026.
pub fn year_zodiac(y: i32) -> &'static str { ZODIAC[(y - 4).rem_euclid(12) as usize] }

/// The lunar month's name, e.g. 正月 / 闰六月.
pub fn month_name(m: i32, leap: bool) -> String {
    format!("{}{}月", if leap { "闰" } else { "" }, MONTH_CN[(m - 1) as usize])
}

/// The lunar day's name, e.g. 初一 / 十五 / 廿八 / 三十.
pub fn day_name(d: i32) -> String {
    match d {
        10 => return "初十".into(),
        20 => return "二十".into(),
        30 => return "三十".into(),
        _ => {}
    }
    let t = ["初", "十", "廿", "卅"];
    let u = ["一", "二", "三", "四", "五", "六", "七", "八", "九"];
    format!("{}{}", t[(d - 1) as usize / 10], u[(d - 1) as usize % 10])
}

/// The lunar festival on a day (leap months have none), e.g. 春节 / 中秋节.
pub fn lunar_festival(m: i32, d: i32, leap: bool) -> Option<&'static str> {
    if leap { return None; }
    match (m, d) {
        (1, 1) => Some("春节"), (1, 15) => Some("元宵节"), (2, 2) => Some("龙抬头"),
        (5, 5) => Some("端午节"), (7, 7) => Some("七夕节"), (7, 15) => Some("中元节"),
        (8, 15) => Some("中秋节"), (9, 9) => Some("重阳节"), (12, 8) => Some("腊八节"),
        _ => None,
    }
}

/// 除夕: the last day of the last lunar month (the day before 春节).
pub fn is_chuxi(y: i32, m: i32, d: i32, leap: bool) -> bool {
    !leap && m == 12 && d == month_days(y, 12)
}

/// The solar festival on a day, e.g. 元旦 / 国庆节.
pub fn solar_festival(m: i32, d: i32) -> Option<&'static str> {
    match (m, d) {
        (1, 1) => Some("元旦"), (2, 14) => Some("情人节"), (3, 8) => Some("妇女节"), (3, 12) => Some("植树节"),
        (4, 1) => Some("愚人节"), (5, 1) => Some("劳动节"), (5, 4) => Some("青年节"), (6, 1) => Some("儿童节"),
        (7, 1) => Some("建党节"), (8, 1) => Some("建军节"), (9, 10) => Some("教师节"), (10, 1) => Some("国庆节"),
        (12, 25) => Some("圣诞节"),
        _ => None,
    }
}

const TERM_CN: [&str; 24] = ["小寒", "大寒", "立春", "雨水", "惊蛰", "春分", "清明", "谷雨", "立夏", "小满", "芒种", "夏至", "小暑", "大暑", "立秋", "处暑", "白露", "秋分", "寒露", "霜降", "立冬", "小雪", "大雪", "冬至"];

/// The day of the month that solar term `n` (1 = 小寒 .. 24 = 冬至) falls on in year `y`; two terms per month.
pub fn term_day(y: i32, n: usize) -> Option<i32> {
    if !(1900..=2100).contains(&y) || !(1..=24).contains(&n) { return None; }
    let t = TERM_INFO[(y - 1900) as usize];
    let chunk = (n - 1) / 4;
    let part = (n - 1) % 4;
    if t.len() != 30 { return None; }
    let num = i64::from_str_radix(&t[chunk * 5..chunk * 5 + 5], 16).ok()?;
    let s = num.to_string();
    let day = match part {
        0 => s.get(0..1)?,
        1 => s.get(1..3)?,
        2 => s.get(3..4)?,
        _ => s.get(4..6)?,
    };
    day.parse::<i32>().ok()
}

/// The solar term on solar day y-m-d, e.g. 立春, if the day is one.
pub fn solar_term(y: i32, m: i32, d: i32) -> Option<&'static str> {
    for (k, name) in TERM_CN.iter().enumerate() {
        let n = k + 1;
        let tm = (n + 1).div_ceil(2);
        if tm == m as usize && term_day(y, n) == Some(d) { return Some(name); }
    }
    None
}

/// The label a calendar shows under a solar day: the festival / solar term wins, the 1st shows the lunar
/// month's name, else the lunar day's name. bool = a festival or term (draw it accented).
pub fn day_label(y: i32, m: i32, d: i32) -> (String, bool) {
    let Some(l) = from_ymd(y, m, d) else { return (String::new(), false) };
    if let Some(f) = lunar_festival(l.month, l.day, l.leap) { return (f.to_string(), true); }
    // chuxi is judged on the lunar date: passing the solar y/m/d here misfires whenever the solar
    // month/day happen to equal the last lunar month and its length (e.g. solar 2026-12-29)
    if is_chuxi(l.year, l.month, l.day, l.leap) { return ("除夕".to_string(), true); }
    if let Some(f) = solar_festival(m, d) { return (f.to_string(), true); }
    if let Some(t) = solar_term(y, m, d) { return (t.to_string(), true); }
    (if l.day == 1 { month_name(l.month, l.leap) } else { day_name(l.day) }, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_festival_2026() {
        let cny = from_ymd(2026, 2, 17).unwrap();
        assert_eq!((cny.year, cny.month, cny.day, cny.leap), (2026, 1, 1, false));
        assert_eq!(year_ganzhi(2026), "丙午");
        assert_eq!(year_zodiac(2026), "马");
        assert_eq!(month_name(1, false), "正月");
        assert_eq!(day_name(1), "初一");
    }

    #[test]
    fn leap_sixth_month_2025() {
        let ld = from_ymd(2025, 7, 25).unwrap();
        assert_eq!((ld.month, ld.day, ld.leap), (6, 1, true));
        assert_eq!(month_name(6, true), "闰六月");
        // a day later in the leap month
        let ld2 = from_ymd(2025, 7, 26).unwrap();
        assert_eq!((ld2.month, ld2.day, ld2.leap), (6, 2, true));
        // the normal sixth month runs 2025-06-25 .. 2025-07-24 (30 days), the leap one follows
        let first = from_ymd(2025, 6, 25).unwrap();
        assert_eq!((first.month, first.day, first.leap), (6, 1, false));
        let last = from_ymd(2025, 7, 24).unwrap();
        assert_eq!((last.month, last.day, last.leap), (6, 30, false));
    }

    #[test]
    fn day_names_cover_the_month() {
        assert_eq!(day_name(15), "十五");
        assert_eq!(day_name(21), "廿一");
        assert_eq!(day_name(29), "廿九");
        assert_eq!(day_name(8), "初八");
    }

    #[test]
    fn terms_fall_on_their_days() {
        // 立春 2026-02-04
        assert_eq!(term_day(2026, 3), Some(4));
        assert_eq!(solar_term(2026, 2, 4), Some("立春"));
        // 冬至 2026-12-22
        assert_eq!(term_day(2026, 24), Some(22));
        assert_eq!(solar_term(2026, 12, 22), Some("冬至"));
    }

    #[test]
    fn festivals_resolve() {
        assert_eq!(solar_festival(10, 1), Some("国庆节"));
        assert_eq!(lunar_festival(8, 15, false), Some("中秋节"));
        assert_eq!(lunar_festival(8, 15, true), None);
    }

    #[test]
    fn chuxi_is_the_day_before_spring_festival() {
        // 2026-02-16 is 除夕 (the day before 2026-02-17 春节; 腊月 of the previous lunar year has 29 days)
        let ld = from_ymd(2026, 2, 16).unwrap();
        assert_eq!((ld.month, ld.day), (12, 29));
        assert!(is_chuxi(2026, ld.month, ld.day, ld.leap));
    }

    #[test]
    fn day_label_shows_chuxi_on_the_solar_eve_only() {
        // regression: the solar y/m/d was passed to is_chuxi, so solar 2026-12-29 (lunar 冬月廿一)
        // matched "month 12, day == the lunar year's 腊月 length" and was labelled 除夕
        assert_eq!(day_label(2026, 12, 29), ("廿一".to_string(), false));
        // 2027 春节 = solar 2027-02-06, so the eve is 2027-02-05 (丙午年腊月廿九)
        let cny = from_ymd(2027, 2, 6).unwrap();
        assert_eq!((cny.year, cny.month, cny.day), (2027, 1, 1));
        assert_eq!(day_label(2027, 2, 5), ("除夕".to_string(), true));
        // the day before the eve is 腊月廿八 — which happens to be 立春 2027, so the term wins
        assert_eq!(day_label(2027, 2, 4), ("立春".to_string(), true));
        assert_eq!(day_label(2027, 2, 3), ("廿七".to_string(), false));
    }
}
