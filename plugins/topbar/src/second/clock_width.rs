//! Natural horizontal clock width, shared by the primary and secondary bars.
//! The displayed time keeps its own glyphs; only its reservation is measured
//! from the day's localized hour shapes and the widest digit advances.

use super::*;
use crate::clock::WidthContext;

/// A font as DirectWrite measures it (dwrite::render::active_font). Its
/// handle is not a key: bar_fonts may delete and reuse handles.
pub(super) type FontId = (i32, i32, u8, [u16; 32]);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub(super) scale: u32,
    pub(super) fonts: [FontId; 2],
    pub(super) context: WidthContext,
}

struct Entry {
    key: Key,
    width: i32,
    live: Option<(String, String)>,
}

/// A bounded cache for several monitor/face combinations. Exceptional live
/// glyphs may enlarge their own reservation, never shrink it on the next tick.
#[derive(Default)]
pub(super) struct Cache(Vec<Entry>);

impl Cache {
    pub(super) fn width(&mut self, key: Key, texts: (String, String), reserve: impl FnOnce(&Key) -> i32, live: impl FnOnce(&(String, String)) -> i32) -> i32 {
        let mut entry = self.0.iter().position(|e| e.key == key).map(|i| self.0.remove(i)).unwrap_or_else(|| {
            let width = reserve(&key);
            Entry { key, width, live: None }
        });
        if entry.live.as_ref() != Some(&texts) {
            entry.width = entry.width.max(live(&texts));
            entry.live = Some(texts);
        }
        let width = entry.width;
        if self.0.len() >= 8 { self.0.remove(0); }
        self.0.push(entry);
        width
    }
}

thread_local! {
    static WIDTH: RefCell<Cache> = RefCell::new(Cache::default());
}

unsafe fn font_id(f: HFONT) -> Option<FontId> {
    let mut lf: LOGFONTW = zeroed();
    let got = GetObjectW(f, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as *mut _);
    (got >= size_of::<LOGFONTW>() as i32).then_some((lf.lfHeight, lf.lfWeight, lf.lfItalic, lf.lfFaceName))
}

fn digit_shape(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect()
}

/// A measured bound for a numeric time shape. Per-character ceiling makes the
/// digit budget slightly conservative, while measuring the non-digit runs in
/// their own context retains the locale's separators and AM/PM text. Also
/// measure complete repeated-digit labels for fonts with contextual shaping.
fn numeric_width(shape: &str, measure: &impl Fn(&str) -> i32) -> i32 {
    let widest_digit = ('0'..='9').map(|d| measure(&d.to_string())).max().unwrap_or(0);
    let runs = shape.split('0').map(measure).sum::<i32>();
    let digit_budget = shape.bytes().filter(|&c| c == b'0').count() as i32 * widest_digit + runs;
    let complete = ('0'..='9').map(|d| measure(&shape.replace('0', &d.to_string()))).max().unwrap_or(0);
    digit_budget.max(complete)
}

/// Time shapes across all 24 formatted hours, with minute/second digits
/// reserved from the actual font. The other (date-only) line stays natural.
/// One-line formats contain both in the first line.
pub(crate) fn natural_reserve(samples: &[(String, String)], time_first: bool, first: impl Fn(&str) -> i32, second: impl Fn(&str) -> i32) -> (i32, i32) {
    let mut a = 0;
    let mut b = 0;
    let mut seen = std::collections::BTreeSet::new();
    for (x, y) in samples {
        let pair = if time_first { (digit_shape(x), y.clone()) } else { (x.clone(), digit_shape(y)) };
        if !seen.insert(pair.clone()) { continue; }
        a = a.max(if time_first { numeric_width(&pair.0, &first) } else { first(&pair.0) });
        b = b.max(if time_first { second(&pair.1) } else { numeric_width(&pair.1, &second) });
    }
    (a, b)
}

unsafe fn live_width(f_bold: HFONT, f_small: HFONT, texts: &(String, String)) -> i32 {
    let dc = CreateCompatibleDC(null_mut());
    let w = clock_cell_w(text_size(dc, f_bold, &texts.0).0, text_size(dc, f_small, &texts.1).0);
    DeleteDC(dc);
    w
}

unsafe fn reserve_width(f_bold: HFONT, f_small: HFONT, c: WidthContext) -> i32 {
    let samples = crate::clock::width_samples(c);
    let dc = CreateCompatibleDC(null_mut());
    let (a, b) = natural_reserve(&samples, c.time_first(), |s| text_size(dc, f_bold, s).0, |s| text_size(dc, f_small, s).0);
    DeleteDC(dc);
    clock_cell_w(a, b)
}

/// The ordinary horizontal clock at the scale in effect. Both main and
/// secondary bars use this same reservation. A date, format or font change
/// chooses a new key; routine ticks keep the reserved size. Measure live
/// text only once per changed label, as a safety floor for unusual fonts or
/// non-ASCII numeric formatting that the digit samples may not bound.
pub(crate) fn clock_cell() -> i32 {
    unsafe {
        let [_, f_small, _, f_bold] = bar_fonts();
        let context = crate::clock::width_context();
        let texts = clock_texts();
        let (Some(bold), Some(small)) = (font_id(f_bold), font_id(f_small)) else {
            return live_width(f_bold, f_small, &texts);
        };
        let key = Key { scale: SCALE.get().to_bits(), fonts: [bold, small], context };
        WIDTH.with_borrow_mut(|c| {
            c.width(key, texts, |k| reserve_width(f_bold, f_small, k.context), |s| live_width(f_bold, f_small, s))
        })
    }
}

/// Regional settings, theme, monitor scale or explicit clock preferences changed.
pub(crate) fn forget() {
    WIDTH.with_borrow_mut(|c| c.0.clear());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_reserve_keeps_the_date_natural_and_time_stable() {
        // A proportional face: 1 is narrow, 8 is wide; AM and PM differ.
        let measure = |s: &str| s.chars().map(|c| match c { '1' => 3, '8' => 8, '0'..='9' => 6, 'P' => 7, _ => 5 }).sum::<i32>();
        let samples = [("1:00:00 AM".into(), "12/28/2026".into()), ("10:00:00 PM".into(), "12/28/2026".into())];
        let (time, date) = natural_reserve(&samples, true, measure, measure);
        assert_eq!(date, measure("12/28/2026"));
        for s in ["1:11:11 AM", "9:58:58 PM", "10:58:58 PM", "12:00:00 AM"] { assert!(measure(s) <= time); }
        let date_first = samples.iter().map(|(t, d)| (d.clone(), t.clone())).collect::<Vec<_>>();
        assert_eq!(natural_reserve(&date_first, false, measure, measure), (date, time));
        let inline = samples.iter().map(|(t, d)| (format!("{d}  {t}"), String::new())).collect::<Vec<_>>();
        let (combined, empty) = natural_reserve(&inline, true, measure, measure);
        assert_eq!(empty, 0);
        assert!(combined >= measure("12/28/2026  10:58:58 PM"));
    }

    #[test]
    fn native_en_us_seconds_never_exceed_natural_clock_reservation() {
        // Real Windows DirectWrite through text_size, with the stock UI face
        // and exact stock sizes/weights. Exhaust the formatter's day at 100%,
        // then representative minute/second transitions at the other scales.
        let old = SCALE.get();
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            SCALE.set(scale);
            unsafe {
                let face = wide("Segoe UI Variable Text");
                let font = |px: i32, weight| CreateFontW(-sc(px).max(1), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
                let bold = font(13, 600);
                let small = font(12, 400);
                let dc = CreateCompatibleDC(null_mut());
                assert!(!bold.is_null() && !small.is_null() && !dc.is_null());
                let previous = SelectObject(dc, bold);
                let mut t: SYSTEMTIME = zeroed();
                (t.wYear, t.wMonth, t.wDay) = (2026, 12, 28);
                let samples = (0..24).map(|h| { t.wHour = h; clock_texts_for(&t, 0x0409, false, true) }).collect::<Vec<_>>();
                let (tw, dw) = natural_reserve(&samples, true, |s| text_size(dc, bold, s).0, |s| text_size(dc, small, s).0);
                let reserved = clock_cell_w(tw, dw);
                let mut largest = 0;
                let minutes: Vec<u16> = if scale == 1.0 { (0..60).collect() } else { vec![0, 8, 11, 44, 59] };
                for h in 0..24 {
                    t.wHour = h;
                    for &m in &minutes {
                        t.wMinute = m;
                        for second in 0..60 {
                            t.wSecond = second;
                            let (time, date) = clock_texts_for(&t, 0x0409, false, true);
                            let actual = clock_cell_w(text_size(dc, bold, &time).0, text_size(dc, small, &date).0);
                            assert!(actual <= reserved, "{scale}x: {time} needs {actual}px, reserved {reserved}px");
                            largest = largest.max(actual);
                        }
                    }
                }
                assert!(reserved - largest <= sc(16), "reservation should remain natural at {scale}x");
                SelectObject(dc, previous);
                DeleteDC(dc);
                DeleteObject(bold);
                DeleteObject(small);
            }
        }
        SCALE.set(old);
    }
}
