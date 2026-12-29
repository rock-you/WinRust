//! A number of the calculator: always an f64, and next to it the whole number while that is known to the last digit.
use std::cell::Cell;

thread_local! { pub(super) static RADIANS: Cell<bool> = const { Cell::new(false) }; }

/// `x` as typed, in radians.
pub(super) fn angle(x: f64) -> f64 { if RADIANS.get() { x } else { x.to_radians() } }
/// An angle in radians as it is shown.
pub(super) fn shown(x: f64) -> f64 { if RADIANS.get() { x } else { x.to_degrees() } }

#[derive(Clone, Copy, Default)]
pub struct Num {
    pub v: f64,
    whole: Option<i128>,
}

impl From<f64> for Num {
    fn from(v: f64) -> Self { Self { v, whole: int(v).map(i128::from) } }
}
impl From<i128> for Num {
    fn from(i: i128) -> Self { Self { v: i as f64, whole: Some(i) } }
}

impl Num {
    /// `whole` where both are whole and the result fits, `v` otherwise.
    pub fn with(self, o: Num, v: fn(f64, f64) -> f64, whole: fn(i128, i128) -> Option<i128>) -> Num {
        self.whole.zip(o.whole).and_then(|(a, b)| whole(a, b)).map_or_else(|| v(self.v, o.v).into(), Num::from)
    }
    pub fn add(self, o: Num) -> Num { self.with(o, |a, b| a + b, i128::checked_add) }
    pub fn sub(self, o: Num) -> Num { self.with(o, |a, b| a - b, i128::checked_sub) }
    pub fn mul(self, o: Num) -> Num { self.with(o, |a, b| a * b, i128::checked_mul) }
    pub fn div(self, o: Num) -> Num { self.with(o, |a, b| a / b, |a, b| (a.checked_rem(b)? == 0).then(|| a / b)) }
    pub fn rem(self, o: Num) -> Num { self.with(o, rem, i128::checked_rem) }
    pub fn pow(self, o: Num) -> Num { self.with(o, f64::powf, |a, b| a.checked_pow(b.try_into().ok()?)) }

    /// Preserve an exact integer rather than round it through f64; i128::MIN falls back to f64.
    pub fn abs(self) -> Num { self.whole.and_then(i128::checked_abs).map_or_else(|| self.v.abs().into(), Num::from) }
    /// What the programmer's operators take: a whole number of 64 bits, signed or not.
    pub fn bits(self) -> Option<i128> { self.whole.filter(|i| (i64::MIN as i128..=u64::MAX as i128).contains(i)) }

    pub fn show(self) -> String { self.bits().map_or_else(|| show(self.v), |i| i.to_string()) }

    /// The result in the four bases; empty for fractions.
    pub fn bases(self) -> String {
        self.bits().map_or(String::new(), |i| {
            let b = i as u64; // two's complement
            format!("HEX  {b:X}\r\nDEC  {i}\r\nOCT  {b:o}\r\nBIN  {b:b}")
        })
    }
}

/// `a % b` for fractions. 0.1 is stored a little too large, so `1 % 0.1` leaves almost 0.1 (#3914): a rest that differs from
/// 0 or from `b` by no more than the rounding of `a` is 0. Not where that rounding is itself large next to `b`.
fn rem(a: f64, b: f64) -> f64 {
    let (r, slack) = (a % b, a.abs() * f64::EPSILON);
    let whole = slack < b.abs() * 1e-3 && (r.abs() <= slack || b.abs() - r.abs() <= slack);
    if whole { 0.0 } else { r }
}

/// The decimal number `s` starts with, and its length.
pub(super) fn literal(s: &[char]) -> Option<(Num, usize)> {
    let digits = |from: usize| from + s[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut n = s.iter().take_while(|c| c.is_ascii_digit() || **c == '.').count();
    if s.get(n) == Some(&'E') {
        n = digits(n + 1 + usize::from(matches!(s.get(n + 1), Some('+' | '-'))));
    }
    let s: String = s[..n].iter().collect();
    let v = s.parse::<i128>().map(Num::from).ok().or_else(|| s.parse().ok().filter(|v: &f64| v.is_finite()).map(Num::from))?;
    Some((v, n))
}

/// Whether the letter at `i` is the one in 1.5E+10, also before the digits after it are typed. A small e is Euler's number as
/// well: with a sign after it, `euler` says so (2e+1), and without digits it always is.
pub(super) fn exponent(s: &[char], i: usize, euler: bool) -> bool {
    let digit = |i: usize| s.get(i).is_some_and(char::is_ascii_digit);
    let signed = matches!(s.get(i + 1), Some('+' | '-' | '−'));
    let follows = match s[i] {
        'E' => digit(i + 1) || i + 1 == s.len() || signed && (digit(i + 2) || i + 2 == s.len()),
        'e' => digit(i + 1) || signed && digit(i + 2) && !euler,
        _ => return false,
    };
    let hex = || s[..i].iter().rposition(|c| !c.is_ascii_hexdigit()).is_some_and(|x| x > 0 && s[x - 1..=x] == ['0', 'x']);
    follows && i > 0 && (digit(i - 1) || s[i - 1] == '.') && !hex()
}

fn int(v: f64) -> Option<i64> {
    (v.fract() == 0.0 && v.abs() < 9e15).then_some(v as i64)
}

/// Whole numbers that `int` counts as exact keep every digit. Anything else gets 15 significant digits, so 0.1+0.2 reads as 0.3.
/// The output parses back in the calculator. Non-finite values return an empty string.
pub(super) fn show(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if let Some(n) = int(v) {
        return n.to_string();
    }
    let r: f64 = format!("{v:.14e}").parse().ok().filter(|x: &f64| x.is_finite()).unwrap_or(v);
    if r != 0.0 && !(1e-9..1e15).contains(&r.abs()) {
        let s = format!("{r:e}");
        if let Some((m, e)) = s.split_once('e') {
            // Split a subnormal exponent so each power of ten stays in the normal range.
            if r.is_subnormal() && let Ok(exponent) = e.parse::<i32>() {
                return format!("({m}*10^-300*10^{})", exponent + 300);
            }
            return format!("({m}*10^{e})");
        }
    }
    format!("{}", r + 0.0)
}
