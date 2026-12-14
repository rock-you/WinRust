//! Compact zero-dependency Chinese Pinyin initials matcher using Windows CP936 (GB2312 sorted table)
//! plus common multi-tone overrides. Used across `rust-search`, `topbar` clipboard & `Alt+Tab` filter.
use windows_sys::Win32::Globalization::WideCharToMultiByte;

// GB2312 Level-1 Hanzi boundaries in unsigned big-endian (hi << 8 | lo) where each initial letter begins.
// Standard GB2312 order: A(0xB0A1)..Z(0xD7FA). Note: GB2312 has no I, U, V initials.
const GB2312_INITIALS: &[(u16, char)] = &[
    (0xB0A1, 'a'),
    (0xB0C5, 'b'),
    (0xB2C1, 'c'),
    (0xB4EE, 'd'),
    (0xB6EA, 'e'),
    (0xB7A2, 'f'),
    (0xB8C1, 'g'),
    (0xB9FE, 'h'),
    (0xBBF7, 'j'),
    (0xBFA6, 'k'),
    (0xC0AC, 'l'),
    (0xC2E8, 'm'),
    (0xC4C3, 'n'),
    (0xC5B6, 'o'),
    (0xC5BE, 'p'),
    (0xC6DA, 'q'),
    (0xC8BB, 'r'),
    (0xC8F6, 's'),
    (0xCBFA, 't'),
    (0xCDDA, 'w'),
    (0xCEF4, 'x'),
    (0xD1B9, 'y'),
    (0xD4D1, 'z'),
];

/// Returns the primary Pinyin initial ('a'..'z') for a CJK character if resolvable via GB2312/common overrides.
pub fn cjk_initial(ch: char) -> Option<char> {
    match ch {
        '重' | '长' | '查' | '朝' | '传' | '差' => return Some('c'),
        '调' | '的' | '地' | '得' | '都' => return Some('d'),
        '发' => return Some('f'),
        '给' => return Some('g'),
        '行' | '还' | '和' | '会' => return Some('h'),
        '校' => return Some('j'),
        '了' | '乐' => return Some('l'),
        '秘' => return Some('m'),
        '数' | '说' | '什' => return Some('s'),
        '为' => return Some('w'),
        '着' | '中' | '只' | '种' => return Some('z'),
        _ => {}
    }
    if !('\u{4E00}'..='\u{9FFF}').contains(&ch) {
        return None;
    }
    let mut utf16 = [0u16; 2];
    let n = ch.encode_utf16(&mut utf16).len();
    let mut gbk = [0u8; 4];
    let len = unsafe { WideCharToMultiByte(936, 0, utf16.as_ptr(), n as i32, gbk.as_mut_ptr(), gbk.len() as i32, std::ptr::null(), std::ptr::null_mut()) };
    if len != 2 {
        return None;
    }
    let code = ((gbk[0] as u16) << 8) | (gbk[1] as u16);
    if !(0xB0A1..=0xD7F9).contains(&code) {
        return None;
    }
    let mut res = 'a';
    for &(start, letter) in GB2312_INITIALS {
        if code >= start {
            res = letter;
        } else {
            break;
        }
    }
    Some(res)
}

/// Converts text into a string of ASCII lowercase characters and Pinyin initials (1 char per CJK character).
pub fn initials(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_ascii() {
            out.push(ch.to_ascii_lowercase());
        } else if let Some(ini) = cjk_initial(ch) {
            out.push(ini);
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

/// Matches `query` against `haystack` using case-insensitive substring OR Pinyin initials subsequence/substring.
pub fn matches_pinyin(haystack: &str, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    if haystack.to_lowercase().contains(&q) {
        return true;
    }
    // Only apply initials matching on ASCII query letters/digits
    if !q.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    let ini = initials(haystack);
    if ini.contains(&q) {
        return true;
    }
    // Also check word-boundary initials subsequence for short queries (len >= 2)
    if q.len() >= 2 {
        let mut qi = q.as_bytes().iter().peekable();
        for b in ini.bytes() {
            if qi.peek() == Some(&&b) {
                qi.next();
                if qi.peek().is_none() {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_initials_match() {
        assert_eq!(initials("微信"), "wx");
        assert_eq!(initials("项目计划"), "xmjh");
        assert_eq!(initials("系统设置2026"), "xtsz2026");
        assert!(matches_pinyin("微信WeChat.exe", "wx"));
        assert!(matches_pinyin("我的项目计划.docx", "xmjh"));
        assert!(!matches_pinyin("记事本", "wx"));
    }
}
