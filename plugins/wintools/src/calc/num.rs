//! A number of the calculator: always an f64, and next to it the whole number while that is known to the last digit.
use super::eval::show;

#[derive(Clone, Copy, Default)]
pub struct Num {
    pub v: f64,
    whole: Option<i128>,
}

impl From<f64> for Num {
    fn from(v: f64) -> Self { Self { v, whole: super::eval::int(v).map(i128::from) } }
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
    pub fn rem(self, o: Num) -> Num { self.with(o, |a, b| a % b, i128::checked_rem) }
    pub fn pow(self, o: Num) -> Num { self.with(o, f64::powf, |a, b| a.checked_pow(b.try_into().ok()?)) }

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
