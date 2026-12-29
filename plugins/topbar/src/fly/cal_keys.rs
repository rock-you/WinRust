//! The keys of the calendar: the arrows pick another day, PageUp and PageDown another month, Home is today.
//! The field below the month has no caret to move, so they are free while a reminder is typed.

use super::*;
use super::actions_panel::run_panel_act;

type Day = (i32, i32, i32);

fn turn(y: i32, m: i32) -> (i32, i32) {
    if m < 1 { (y - 1, 12) } else if m > 12 { (y + 1, 1) } else { (y, m) }
}

/// The day `vk` goes to from `(y, m, d)`; another month keeps the number, or takes its last day.
fn step((mut y, mut m, mut d): Day, vk: u16) -> Option<Day> {
    let days = match vk {
        VK_LEFT => -1,
        VK_RIGHT => 1,
        VK_UP => -7,
        VK_DOWN => 7,
        VK_PRIOR | VK_NEXT => {
            (y, m) = turn(y, if vk == VK_NEXT { m + 1 } else { m - 1 });
            return Some((y, m, d.min(cal_grid(y, m).1)));
        }
        _ => return None,
    };
    d += days;
    let last = cal_grid(y, m).1;
    if d > last {
        (y, m) = turn(y, m + 1);
        d -= last;
    } else if d < 1 {
        (y, m) = turn(y, m - 1);
        d += cal_grid(y, m).1;
    }
    Some((y, m, d))
}

/// The day the keys start from in the month in view: the picked one's number (year 0: none is picked), else today's.
/// The buttons may have left the month of either, and that number may be past the end of this one.
fn start((y, m): (i32, i32), picked: Day, today: Day) -> Day {
    let day = if picked.0 == 0 { today.2 } else { picked.2 };
    (y, m, day.min(cal_grid(y, m).1))
}

/// Picks the day a key of the calendar goes to; false for any other key.
pub(super) unsafe fn press(hw: HWND, vk: u16) -> bool {
    if vk == VK_HOME {
        run_panel_act(Act::CalToday, RECT::default(), 0);
    } else {
        let Some(to) = step(start(CAL.get(), SELDAY.get(), cal_today()), grid_key(vk, cal_rtl())) else { return false };
        CAL.set((to.0, to.1));
        SELDAY.set(to);
        REM_PAST.set(false);
    }
    quick_time::dismiss();
    refresh_calendar();
    hover_calendar(hw);
    InvalidateRect(hw, null(), 0);
    true
}

#[test]
fn keys_start_from_the_picked_day_or_the_calendars_today() {
    let (none, today) = ((0, 0, 0), (2026, 10, 1)); // by the bar's clock; the system's may still say 30 September (#3914)
    assert_eq!(step(start((2026, 10), none, today), VK_RIGHT), Some((2026, 10, 2)));
    assert_eq!(step(start((2026, 10), none, today), VK_LEFT), Some((2026, 9, 30)));
    assert_eq!(start((2026, 10), (2026, 10, 20), today), (2026, 10, 20));
    assert_eq!(start((2026, 11), (2026, 10, 31), today), (2026, 11, 30)); // another month in view
}

#[test]
fn keys_cross_months_and_years() {
    assert_eq!(step((2026, 12, 31), VK_RIGHT), Some((2027, 1, 1)));
    assert_eq!(step((2027, 1, 1), VK_LEFT), Some((2026, 12, 31)));
    assert_eq!(step((2028, 2, 27), VK_DOWN), Some((2028, 3, 5))); // a leap year
    assert_eq!(step((2026, 3, 3), VK_UP), Some((2026, 2, 24)));
    assert_eq!(step((2026, 1, 31), VK_NEXT), Some((2026, 2, 28)));
    assert_eq!(step((2026, 1, 15), VK_PRIOR), Some((2025, 12, 15)));
    assert_eq!(step((2026, 1, 15), VK_RETURN), None);
}
