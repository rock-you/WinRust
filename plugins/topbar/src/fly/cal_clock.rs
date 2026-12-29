//! Calendar flyout live clock formatting and visibility/layout rules (#2709).
//! Pure layout helpers live here so `calendar.rs`, `layout.rs`, `tiles.rs`,
//! `quick_time.rs`, `rem_rows.rs`, and `draw/pages/cal.rs` stay in sync and testable.

use super::*;

pub(super) const CAL_CLOCK_H: i32 = 76;

/// Arabic reads the week from the right: the month is mirrored.
pub(super) fn cal_rtl() -> bool {
    lang!() == i18n::Lang::Ar
}

/// Left edge, in the month's units, of day column `col` (0 = the week's first day).
pub(super) fn col_left(col: i32, rtl: bool) -> i32 {
    18 + 42 * if rtl { 6 - col } else { col }
}

/// A span of the month's header, from the other edge when it is mirrored.
pub(super) fn head_span(left: i32, right: i32, rtl: bool) -> (i32, i32) {
    mirror_span(CAL_W, left, right, rtl)
}

/// [`head_span`] on the panel.
pub(super) fn head_rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    let (left, right) = head_span(left, right, cal_rtl());
    rm(left, top, right, bottom)
}

/// A span of a panel `w` wide, from the other edge when it is mirrored.
pub(super) fn mirror_span(w: i32, left: i32, right: i32, rtl: bool) -> (i32, i32) {
    if rtl { (w - right, w - left) } else { (left, right) }
}

/// [`r`] in a panel `w` wide, mirrored for Arabic.
pub(super) fn side_r(w: i32, left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    let (left, right) = mirror_span(w, left, right, cal_rtl());
    r(left, top, right, bottom)
}

/// The key as the grid sees it: mirrored, Left is the next day.
pub(super) fn grid_key(vk: u16, rtl: bool) -> u16 {
    match vk {
        VK_LEFT if rtl => VK_RIGHT,
        VK_RIGHT if rtl => VK_LEFT,
        _ => vk,
    }
}

/// Height of the live digital clock header above the calendar month grid (logical px).
pub(super) fn cal_clock_height(show_clock: bool, mini: bool) -> i32 {
    if show_clock && !mini { CAL_CLOCK_H } else { 0 }
}

/// Whether the Reminders section is shown below the calendar month grid.
pub(super) fn cal_show_reminders(hide_opt: bool, mini: bool) -> bool {
    !mini && !hide_opt
}

/// Whether the Notifications section is shown in the calendar flyout.
pub(super) fn cal_show_notifs(hide_opt: bool, mini: bool) -> bool {
    !mini && !hide_opt
}

pub(super) const NOTES_EMPTY_H: i32 = 74;

/// Height of the Reminders block in logical px for `rows` reminders (shrinks in 30 px steps, capped at `REM_ROWS`).
pub(super) fn rem_height(rows: usize) -> i32 {
    REM_BASE_H + 30 * rows.min(REM_ROWS) as i32
}

/// Height of the Notifications block in logical px for `rows` notifications (full height while reading one).
pub(super) fn notes_height(rows: usize, reading: bool) -> i32 {
    if reading { NOTES_H } else if rows == 0 { NOTES_EMPTY_H } else { 40 + 56 * rows.min(crate::notif::ROWS) as i32 + 8 }
}

/// Vertical layout of the calendar flyout sections in logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CalMetrics {
    pub(super) clock_h: i32,
    pub(super) rem_y: i32,
    pub(super) rem_h: i32,
    pub(super) note_y: i32,
    pub(super) note_h: i32,
    pub(super) total_h: i32,
    pub(super) show_clock: bool,
    pub(super) show_rem: bool,
    pub(super) show_notifs: bool,
}

pub(super) fn cal_metrics_for(show_clock_opt: bool, hide_rem: bool, hide_notifs: bool, mini: bool, rem_rows: usize, note_rows: usize, reading_note: bool) -> CalMetrics {
    let clock_h = cal_clock_height(show_clock_opt, mini);
    let show_rem = cal_show_reminders(hide_rem, mini);
    let show_notifs = cal_show_notifs(hide_notifs, mini);
    let rem_y = clock_h + CAL_H;
    let rem_h = if show_rem { rem_height(rem_rows) } else { 0 };
    let note_y = rem_y + rem_h;
    let note_h = if show_notifs { notes_height(note_rows, reading_note) } else { 0 };
    let total_h = if mini { mz(CAL_H) } else { note_y + note_h };
    CalMetrics { clock_h, rem_y, rem_h, note_y, note_h, total_h, show_clock: clock_h > 0, show_rem, show_notifs }
}

pub(super) fn cal_metrics() -> CalMetrics {
    let (hide_rem, hide_notifs, mini) = (crate::opt(Opt::CalNoReminders) != 0, crate::opt(Opt::CalNoNotifs) != 0, CAL_MINI.get());
    let rem_rows = if !mini && !hide_rem { rem_rows::in_view(pick_day()).0.len() } else { 0 };
    let (note_rows, reading_note) = if !mini && !hide_notifs {
        let list = crate::notif::LIST.lock().unwrap();
        let n = list.as_ref().map_or(0, Vec::len);
        let reading = READING.get().is_some_and(|id| list.as_ref().is_some_and(|l| l.iter().any(|x| x.id == id)));
        (n, reading)
    } else {
        (0, false)
    };
    cal_metrics_for(crate::opt(Opt::CalClock) != 0, hide_rem, hide_notifs, mini, rem_rows, note_rows, reading_note)
}

pub(super) fn cal_clock_on() -> bool { cal_metrics().show_clock }
pub(super) fn cal_reminders_on() -> bool { cal_metrics().show_rem }
pub(super) fn cal_notifs_on() -> bool { cal_metrics().show_notifs }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClockMode {
    System,
    H12,
    H24,
}

/// Picks 12h/24h/system formatting for the calendar live clock from topbar's clock settings.
pub(super) fn resolve_clock_mode(hour_setting: u8, forced_24h: Option<bool>, has_offset: bool) -> ClockMode {
    match hour_setting {
        12 => ClockMode::H12,
        24 => ClockMode::H24,
        _ if forced_24h.unwrap_or(has_offset) => ClockMode::H24,
        _ => ClockMode::System,
    }
}

/// Pure digital clock formatting with seconds (`HH:MM:SS` or `h:mm:ss AM/PM`).
pub(super) fn format_clock_hms(hour: u16, minute: u16, second: u16, mode: ClockMode) -> String {
    let (h, m, s) = (hour % 24, minute % 60, second % 60);
    match mode {
        ClockMode::H12 => {
            let h12 = match h % 12 { 0 => 12, v => v };
            let suffix = if h < 12 { "AM" } else { "PM" };
            format!("{h12}:{m:02}:{s:02} {suffix}")
        }
        ClockMode::H24 | ClockMode::System => format!("{h:02}:{m:02}:{s:02}"),
    }
}

/// Formats `t` with seconds for the Calendar live clock, honoring topbar's 12h/24h preferences.
pub(super) unsafe fn cal_clock_time(t: &SYSTEMTIME) -> String {
    let (off, h24) = crate::clock_prefs();
    match resolve_clock_mode(crate::settings::clock_format::hour_mode(), h24, off.is_some()) {
        ClockMode::H24 => format_clock_hms(t.wHour, t.wMinute, t.wSecond, ClockMode::H24),
        ClockMode::H12 => {
            let mut buf = [0u16; 40];
            let pat = wide("h:mm:ss tt");
            let n = GetTimeFormatW(0x0400, 0, t, pat.as_ptr(), buf.as_mut_ptr(), buf.len() as i32);
            if n > 1 {
                String::from_utf16_lossy(&buf[..n as usize - 1])
            } else {
                format_clock_hms(t.wHour, t.wMinute, t.wSecond, ClockMode::H12)
            }
        }
        ClockMode::System => {
            let mut buf = [0u16; 40];
            let n = GetTimeFormatW(0x0400, 0, t, null(), buf.as_mut_ptr(), buf.len() as i32);
            if n > 1 {
                String::from_utf16_lossy(&buf[..n as usize - 1])
            } else {
                format_clock_hms(t.wHour, t.wMinute, t.wSecond, ClockMode::H24)
            }
        }
    }
}

/// Full localized date line shown under the Calendar live clock.
pub(super) unsafe fn cal_clock_date(t: &SYSTEMTIME) -> String {
    let mut buf = [0u16; 80];
    let n = GetDateFormatW(0x0400, 2 /* DATE_LONGDATE */, t, null(), buf.as_mut_ptr(), buf.len() as i32);
    if n > 1 {
        String::from_utf16_lossy(&buf[..n as usize - 1])
    } else {
        format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_weekday_initials_are_the_usual_narrow_ones() {
        // Tests run in Russian and scripts/check-zh-tw.py needs literal arms, so read the source.
        let body = include_str!("calendar.rs").split("fn weekday_initials").nth(1).unwrap();
        let body = body.split("\n}").next().unwrap();
        let ar: Vec<&str> = body.split("ar: \"").skip(1).filter_map(|s| s.split('"').next()).collect();
        assert_eq!(ar, ["ن", "ث", "ر", "خ", "ج", "س", "ح"]);
    }

    #[test]
    fn clock_height_and_visibility_helpers_respect_mini_and_options() {
        assert_eq!(cal_clock_height(false, false), 0);
        assert_eq!(cal_clock_height(true, false), CAL_CLOCK_H);
        assert_eq!(cal_clock_height(true, true), 0);
        assert_eq!(cal_clock_height(false, true), 0);

        assert!(cal_show_reminders(false, false));
        assert!(!cal_show_reminders(true, false));
        assert!(!cal_show_reminders(false, true));
        assert!(!cal_show_reminders(true, true));

        assert!(cal_show_notifs(false, false));
        assert!(!cal_show_notifs(true, false));
        assert!(!cal_show_notifs(false, true));
        assert!(!cal_show_notifs(true, true));
    }

    #[test]
    fn calendar_metrics_shrink_compactly_when_sections_are_hidden() {
        let full = cal_metrics_for(false, false, false, false, REM_ROWS, crate::notif::ROWS, false);
        assert_eq!((full.clock_h, full.rem_y, full.note_y, full.total_h), (0, CAL_H, CAL_H + REM_H, CAL_H + REM_H + NOTES_H));

        // 0 reminders and 0 notifications drop the reserved blank rows.
        let empty = cal_metrics_for(false, false, false, false, 0, 0, false);
        assert_eq!((empty.rem_h, empty.note_h), (REM_BASE_H, NOTES_EMPTY_H));
        assert_eq!(empty.total_h, CAL_H + REM_BASE_H + NOTES_EMPTY_H);
        assert_eq!(rem_height(1) - rem_height(0), 30);
        assert_eq!(rem_height(2) - rem_height(1), 30);
        assert_eq!(rem_height(3), REM_H);
        assert_eq!(rem_height(9), REM_H);
        assert_eq!(notes_height(1, false), 40 + 56 + 8);
        assert_eq!(notes_height(1, true), NOTES_H);

        let with_clock = cal_metrics_for(true, false, false, false, REM_ROWS, crate::notif::ROWS, false);
        assert_eq!(with_clock.clock_h, CAL_CLOCK_H);
        assert_eq!(with_clock.rem_y, CAL_CLOCK_H + CAL_H);
        assert_eq!(with_clock.note_y, CAL_CLOCK_H + CAL_H + REM_H);
        assert_eq!(with_clock.total_h, CAL_CLOCK_H + CAL_H + REM_H + NOTES_H);

        let clock_only = cal_metrics_for(true, true, true, false, 0, 0, false);
        assert_eq!(clock_only.total_h, CAL_CLOCK_H + CAL_H);
        assert!(!clock_only.show_rem && !clock_only.show_notifs && clock_only.show_clock);

        let bare = cal_metrics_for(false, true, true, false, 0, 0, false);
        assert_eq!(bare.total_h, CAL_H);

        let no_rem = cal_metrics_for(true, true, false, false, 0, crate::notif::ROWS, false);
        assert_eq!(no_rem.note_y, CAL_CLOCK_H + CAL_H);
        assert_eq!(no_rem.total_h, CAL_CLOCK_H + CAL_H + NOTES_H);

        let no_notifs = cal_metrics_for(false, false, true, false, 2, 0, false);
        assert_eq!(no_notifs.total_h, CAL_H + rem_height(2));

        // Mini mode ignores all three calendar options.
        let prev = CAL_MINI.replace(true);
        let mini = cal_metrics_for(true, false, false, true, REM_ROWS, crate::notif::ROWS, false);
        assert_eq!((mini.clock_h, mini.show_clock, mini.show_rem, mini.show_notifs), (0, false, false, false));
        assert_eq!(mini.total_h, mz(CAL_H));
        CAL_MINI.set(prev);
    }

    #[test]
    fn arabic_month_runs_from_the_right() {
        assert_eq!([0, 6].map(|c| col_left(c, false)), [18, 270]);
        assert_eq!([0, 6].map(|c| col_left(c, true)), [270, 18]);
        assert_eq!([VK_LEFT, VK_RIGHT, VK_UP].map(|k| grid_key(k, false)), [VK_LEFT, VK_RIGHT, VK_UP]);
        assert_eq!([VK_LEFT, VK_RIGHT, VK_UP].map(|k| grid_key(k, true)), [VK_RIGHT, VK_LEFT, VK_UP]);
    }

    #[test]
    fn arabic_month_header_is_mirrored() {
        assert_eq!(head_span(16, 230, false), (16, 230)); // the title
        assert_eq!(head_span(16, 230, true), (100, 314));
        assert_eq!(head_span(246, 278, true), (52, 84)); // the month before
        assert_eq!(head_span(282, 314, true), (16, 48)); // the month after
    }

    #[test]
    fn arabic_reminders_and_notifications_are_mirrored() {
        assert_eq!(mirror_span(330, 16, 222, false), (16, 222)); // the input
        assert_eq!(mirror_span(330, 16, 222, true), (108, 314));
        assert_eq!(mirror_span(330, 264, 314, true), (16, 66)); // Add
        assert_eq!(mirror_span(400, 286, 312, true), (88, 114)); // a wider panel
    }

    #[test]
    fn clock_mode_and_hms_formatting_cover_12h_and_24h() {
        assert_eq!(resolve_clock_mode(24, Some(false), false), ClockMode::H24);
        assert_eq!(resolve_clock_mode(12, Some(true), true), ClockMode::H12);
        assert_eq!(resolve_clock_mode(0, Some(true), false), ClockMode::H24);
        assert_eq!(resolve_clock_mode(0, Some(false), true), ClockMode::System);
        assert_eq!(resolve_clock_mode(0, None, true), ClockMode::H24);
        assert_eq!(resolve_clock_mode(0, None, false), ClockMode::System);

        assert_eq!(format_clock_hms(0, 5, 9, ClockMode::H24), "00:05:09");
        assert_eq!(format_clock_hms(13, 45, 59, ClockMode::H24), "13:45:59");
        assert_eq!(format_clock_hms(23, 59, 59, ClockMode::H24), "23:59:59");
        assert_eq!(format_clock_hms(0, 5, 9, ClockMode::H12), "12:05:09 AM");
        assert_eq!(format_clock_hms(12, 0, 0, ClockMode::H12), "12:00:00 PM");
        assert_eq!(format_clock_hms(13, 7, 8, ClockMode::H12), "1:07:08 PM");
        assert_eq!(format_clock_hms(23, 59, 59, ClockMode::H12), "11:59:59 PM");
    }
}
