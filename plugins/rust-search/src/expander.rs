//! Declarative Text Expander helpers: 15 dynamic macros (`{{date+Nd}}`, `{{uuid}}`, `{{clip}}`, `{{cursor}}`, etc.),
//! CJK fullwidth/halfwidth trigger normalization, and password-manager guard.
#![allow(dead_code)]
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::*,
    System::SystemInformation::GetLocalTime,
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};
use winrust_common::proc as winproc;

const PASSWORD_MANAGERS: &[&str] = &["keepass.exe", "keepassxc.exe", "1password.exe", "bitwarden.exe", "lastpass.exe"];

/// Normalizes common CJK fullwidth punctuation to ASCII halfwidth so `;date` works even under Chinese IME (`；date`).
pub fn normalize_cjk_width(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '；' => ';',
            '：' => ':',
            '，' => ',',
            '。' => '.',
            '／' => '/',
            '－' => '-',
            '＿' => '_',
            '！' => '!',
            '？' => '?',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            other => other,
        })
        .collect()
}

pub fn is_password_manager_foreground() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        let Some(exe) = winproc::exe_name(pid) else { return false };
        PASSWORD_MANAGERS.iter().any(|p| p.eq_ignore_ascii_case(&exe))
    }
}

/// Evaluates all 15 dynamic macros and returns `(expanded_text, back_steps_for_cursor)`.
pub fn render_macros(template: &str, clipboard: &str) -> (String, usize) {
    let now_unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let st = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    render_macros_with_time(template, clipboard, now_unix, st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wDayOfWeek)
}

#[allow(clippy::too_many_arguments)]
pub fn render_macros_with_time(
    template: &str,
    clipboard: &str,
    unix_secs: u64,
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    min: u16,
    sec: u16,
    dow: u16,
) -> (String, usize) {
    let mut s = template.to_string();
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "pc".into());
    let weekday = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][dow as usize % 7];
    let uuid = format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        (unix_secs as u32).wrapping_mul(2654435761),
        (unix_secs >> 16) as u16,
        (unix_secs ^ 0x5A5A) as u16 & 0x0FFF,
        (unix_secs.wrapping_mul(1103515245) >> 12) as u16 & 0x0FFF,
        unix_secs.wrapping_mul(6364136223846793005) & 0xFFFF_FFFF_FFFF
    );

    let replacements = [
        ("{{date}}", format!("{year:04}-{month:02}-{day:02}")),
        ("{{time}}", format!("{hour:02}:{min:02}:{sec:02}")),
        ("{{datetime}}", format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}")),
        ("{{iso8601}}", format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}")),
        ("{{weekday}}", weekday.to_string()),
        ("{{timestamp}}", unix_secs.to_string()),
        ("{{uuid}}", uuid),
        ("{{user}}", user),
        ("{{host}}", host),
        ("{{clip}}", clipboard.to_string()),
        ("{{upper:clip}}", clipboard.to_uppercase()),
        ("{{lower:clip}}", clipboard.to_lowercase()),
        ("{{year}}", format!("{year:04}")),
        ("{{month}}", format!("{month:02}")),
    ];
    for (k, v) in replacements {
        if s.contains(k) {
            s = s.replace(k, &v);
        }
    }

    // Handle `{{date+Nd}}` / `{{date-Nd}}` offsets via civil day arithmetic
    while let Some(pos) = s.find("{{date") {
        let rest = &s[pos + 6..];
        let Some(end) = rest.find("}}") else { break };
        let spec = &rest[..end];
        let offset = if let Some(d) = spec.strip_prefix('+').and_then(|x| x.strip_suffix('d')).and_then(|n| n.parse::<i64>().ok()) {
            d
        } else if let Some(d) = spec.strip_prefix('-').and_then(|x| x.strip_suffix('d')).and_then(|n| n.parse::<i64>().ok()) {
            -d
        } else {
            break;
        };
        let shifted = shift_date(year as i64, month as i64, day as i64, offset);
        s.replace_range(pos..pos + 6 + end + 2, &shifted);
    }

    let back_steps = if let Some(cpos) = s.find("{{cursor}}") {
        let after = &s[cpos + "{{cursor}}".len()..];
        let count = after.chars().count();
        s = s.replacen("{{cursor}}", "", 1);
        count
    } else {
        0
    };
    (s, back_steps)
}

fn shift_date(y: i64, m: i64, d: i64, delta_days: i64) -> String {
    // Howard Hinnant civil-from-days / days-from-civil algorithm (exact Gregorian)
    let y0 = y - if m <= 2 { 1 } else { 0 };
    let era = y0.div_euclid(400);
    let yoe = y0 - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let z = era * 146097 + doe - 719468 + delta_days;

    let z2 = z + 719468;
    let era2 = z2.div_euclid(146097);
    let doe2 = z2 - era2 * 146097;
    let yoe2 = (doe2 - doe2 / 1460 + doe2 / 36524 - doe2 / 146096) / 365;
    let y2 = yoe2 + era2 * 400;
    let doy2 = doe2 - (365 * yoe2 + yoe2 / 4 - yoe2 / 100);
    let mp = (5 * doy2 + 2) / 153;
    let d2 = doy2 - (153 * mp + 2) / 5 + 1;
    let m2 = mp + if mp < 10 { 3 } else { -9 };
    let yf = y2 + if m2 <= 2 { 1 } else { 0 };
    format!("{yf:04}-{m2:02}-{d2:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_normalization_and_all_15_macros_work() {
        assert_eq!(normalize_cjk_width("；ｄａｔｅ"), ";date");
        assert_eq!(normalize_cjk_width("：sig"), ":sig");

        let (out, cursor_back) = render_macros_with_time(
            "Date={{date}} Next={{date+3d}} Prev={{date-1d}} Time={{time}} DT={{datetime}} ISO={{iso8601}} WD={{weekday}} TS={{timestamp}} U={{uuid}} User={{user}} Host={{host}} Clip={{clip}} Up={{upper:clip}} Lo={{lower:clip}} Yr={{year}} Mo={{month}} [{{cursor}}END]",
            "Hi",
            1_700_000_000,
            2026,
            12,
            30,
            21,
            5,
            9,
            3,
        );
        assert!(out.contains("Date=2026-12-30"));
        assert!(out.contains("Next=2027-01-02"));
        assert!(out.contains("Prev=2026-12-29"));
        assert!(out.contains("Time=21:05:09"));
        assert!(out.contains("WD=Wed"));
        assert!(out.contains("Up=HI"));
        assert!(out.contains("Lo=hi"));
        assert!(out.ends_with("[END]"));
        assert_eq!(cursor_back, 4); // "END]"
    }
}
