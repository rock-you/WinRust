//! Standard, scientific, programmer and unit converter modes, with history and memory.
use crate::gui::*;
mod eval;
mod history;
mod keys;
mod last;
mod num;
mod units;
mod ui;

use ui::{proc, set_mode};
use winrust_common::{Lang, lang};

pub(super) fn title_for(l: Lang) -> &'static str {
    match l {
        Lang::Ru => "Калькулятор", Lang::En => "Calculator", Lang::Ja => "電卓", Lang::Pt => "Calculadora",
        Lang::Zh => "计算器", Lang::Cs => "Kalkulačka", Lang::Es => "Calculadora", Lang::De => "Rechner",
        Lang::Fr => "Calculatrice", Lang::Tr => "Hesap Makinesi", Lang::ZhTw => "小算盤", Lang::Ko => "계산기", Lang::Uk => "Калькулятор", Lang::Ar => "الحاسبة", Lang::Pl => "Kalkulator",
    }
}

pub fn run() {
    let h = window("wintools-calc", title_for(lang!()), 560, 500, proc, MAIN, 0);
    keep_focus(h);
    set_mode(h, last::mode());
    let ctrl = |k: u8, id| (true, k as u16, id);
    crate::gui::run(h, &[(false, VK_RETURN, 8), (false, VK_ESCAPE, 9), ctrl(b'1', 10), ctrl(b'2', 11), ctrl(b'3', 12), ctrl(b'4', 13)]);
}

/// The new sum when `s` is the result `r` with a number, a bracket or a function typed after it; an operator goes on with the result.
fn after_result(r: &str, s: &str) -> Option<String> {
    // the programmer mode makes 0x15f of 15 and F
    let (hex, typed) = s.strip_prefix(r).map(|t| ("", t)).or_else(|| Some(("0x", s.strip_prefix("0x")?.strip_prefix(r)?)))?;
    let typed: String = typed.chars().map(eval::math_width).collect();
    let new = typed.starts_with(|c: char| c.is_ascii_digit() || ".,(√π".contains(c)) || typed == "e" || eval::FUNCS.iter().chain(&["exp"]).any(|f| typed.starts_with(f));
    (new || !hex.is_empty()).then(|| format!("{hex}{typed}"))
}

#[cfg(test)]
mod tests {
    use super::{eval::{calc_with, clean, convert, eval}, keys::{memory_step, negated, with_hex_digit}, num::{Num, show}, ui::{Mode::{self, *}, closed, show_converted}};

    #[test]
    fn the_sign_key_keeps_brackets_paired() {
        assert_eq!(negated("5"), "-(5)");
        assert_eq!(negated("-(5)"), "5");
        assert_eq!(negated("-((1+2)*3)"), "(1+2)*3");
        assert_eq!(negated("-(5)*(3+1)"), "-(-(5)*(3+1))");
        assert_eq!(eval(&negated("-(5)*(3+1)")), Some(20.0));
    }

    #[test]
    fn a_number_typed_after_a_result_starts_a_new_sum() {
        for (r, s, new) in [("56", "567", "7"), ("56", "56.", "."), ("56", "56(", "("), ("56", "56sqrt(", "sqrt("), ("56", "56e", "e"), ("56", "56exp(", "exp("), ("15", "0x15f", "0xf"), ("-3", "-32", "2")] {
            assert_eq!(super::after_result(r, s).as_deref(), Some(new), "{s}");
        }
        for (r, s) in [("56", "56+"), ("56", "56%"), ("56", "56!"), ("56", "56and"), ("56", "56 mod"), ("56", "5"), ("56", "-(56)"), ("56", "576"), ("56", "")] {
            assert_eq!(super::after_result(r, s), None, "{s}");
        }
    }

    #[test]
    fn a_hex_digit_button_takes_the_digits_before_it() {
        for (s, want) in [("", "0xf"), ("1", "0x1f"), ("0x1", "0x1f"), ("0xf+10", "0xf+0x10f"), ("0xf+", "0xf+0xf")] {
            assert_eq!(with_hex_digit(s, "f"), want);
        }
    }

    #[test]
    fn whole_numbers_keep_every_digit_up_to_the_exact_limit() {
        for (v, s) in [(1234567890123457.0, "1234567890123457"), (-8999999999999999.0, "-8999999999999999"), (1e15, "1000000000000000")] {
            assert_eq!(show(v), s);
            assert_eq!(eval(s), Some(v));
        }
        // fractions and larger numbers are rounded as before
        assert_eq!(show(1234567890123456.5), "(1.23456789012346*10^15)");
        assert_eq!(show(9e15), "(9*10^15)");
    }

    #[test]
    fn displayed_subnormal_results_can_be_used_in_the_next_calculation() {
        for expr in ["2^-1074", "-(2^-1074)", "2^-1073", "2^-1060", "2^-1023"] {
            let result = calc_with(expr, false).unwrap();
            assert!(result.v.is_subnormal());
            let shown = result.show();
            let reused = calc_with(&shown, false).unwrap().v;
            assert!((reused / result.v - 1.0).abs() < 1e-14, "{expr} displayed as {shown} and evaluated as {reused:e}");
        }
    }

    #[test]
    fn whole_numbers_of_64_bits_are_exact() {
        for (s, v) in [("0xffffffffffffffff", "18446744073709551615"), ("1<<62", "4611686018427387904"), ("1<<63", "9223372036854775808"), ("9007199254740993", "9007199254740993"), ("2^53+1", "9007199254740993"),
            ("2^64-1", "18446744073709551615"), ("-2^63", "-9223372036854775808"), ("20!", "2432902008176640000"), ("9007199254740993/3", "3002399751580331"), ("7/2", "3.5"), ("2^-1", "0.5"),
            ("~0xffffffff", "-4294967296"), ("~0xffffffffffffffff", "0"), ("2^64", "(1.84467440737096*10^19)"), ("1,000+1", "1001"), ("1,234,567.5*2", "2469135"), ("0.5*4", "2"),
            ("200+10%", "220"), ("200-10%-20", "160"), ("50%*200", "100"), ("200*10%", "20"), ("-5%", "-0.05")] {
            assert_eq!(calc_with(s, false).map(|n| n.show()).as_deref(), Some(v), "{s}");
        }
        assert!(["1<<64", "0x10000000000000000", "5 mod 0", "2^64 and 1"].iter().all(|s| calc_with(s, false).is_none()));
        assert_eq!(calc_with("1,000+1", true).unwrap().show(), "2");
        assert!(calc_with("-1", false).unwrap().bases().starts_with("HEX  FFFFFFFFFFFFFFFF\r\nDEC  -1\r\n"));
    }

    #[test]
    fn grouped_decimal_comma_input() {
        assert_eq!(calc_with("1.234,56+1", true).map(|n| n.show()).as_deref(), Some("1235.56"));
        assert_eq!(calc_with("1.234.567,5*2", true).map(|n| n.show()).as_deref(), Some("2469135"));
        assert!(calc_with("1.234,56+1", false).is_none());
        assert_eq!(calc_with("1.234+1", true).map(|n| n.show()).as_deref(), Some("2.234"));
        assert_eq!(calc_with("1,234.56+1.234,56", true).map(|n| n.show()).as_deref(), Some("2469.12"));
        for s in ["1.23,56+1", "1.234,5,6+1", "0.123,45+1", "1..234,56+1"] {
            assert!(calc_with(s, true).is_none(), "{s}");
        }
    }

    #[test]
    fn abs_preserves_exact_integers_and_fractional_behavior() {
        for decimal_comma in [false, true] {
            for (s, v) in [
                ("(2^53+1)-2^53", "1"),
                ("abs(2^53+1)-2^53", "1"),
                ("abs(-(2^53+1))-2^53", "1"),
                ("abs(-(2^63-1))-2^63", "-1"),
                ("abs(-2^63)", "9223372036854775808"),
                ("abs(-(2^100+1))-2^100", "1"),
                ("abs(-(2^53+1))&1", "1"),
                ("abs(-3)", "3"),
                ("abs(-1/2)", "0.5"),
                ("abs(0)", "0"),
                ("abs(-3)^2", "9"),
            ] {
                let s = clean(s, Programmer);
                assert_eq!(calc_with(&s, decimal_comma).map(|n| n.show()).as_deref(), Some(v), "{s}, decimal_comma={decimal_comma}");
            }
        }
        let min = calc_with("abs(-(2^126)-2^126)", false).unwrap();
        assert_eq!(min.v, (i128::MIN as f64).abs());
        assert!(min.bits().is_none());
    }

    #[test]
    fn letters_are_dropped() {
        assert_eq!(clean("2+аб3qz*(4,5)", Standard), "2+3*(4,5)");
        assert_eq!(clean("sqrt(9)z", Standard), "sqrt(9)");
        assert_eq!(clean("sin(90)+0xFF", Programmer), "sin(90)+0xff");
        assert_eq!(clean("0xff", Standard), "0");
    }

    #[test]
    fn an_exponent_belongs_to_its_number() {
        // as pasted from a spreadsheet, a log or a program
        let all = [Standard, Scientific, Programmer, Converter];
        let value = |s: &str, mode: Mode, decimal_comma| calc_with(&clean(s, mode), decimal_comma).map(|n| n.show());
        for (s, v) in [("1.5E+10", "15000000000"), ("1,5E+10", "15000000000"), ("1.5E-3", "0.0015"), ("2E3", "2000"), ("2e3*2", "4000"), ("-2.5E-1", "-0.25"), ("1.E2", "100"), ("３Ｅ２", "300"),
            ("1E−3", "0.001"), ("2^1E1", "1024"), ("sqrt(1E4)+1", "101"), ("log1E5", "5"), ("5E1%", "0.5"), ("1E-9/1E-9", "1"), ("1E-400", "0"), ("2(1E1)", "20")] {
            for (mode, decimal_comma) in all.into_iter().flat_map(|m| [(m, false), (m, true)]) {
                assert_eq!(value(s, mode, decimal_comma).as_deref(), Some(v), "{s} {mode:?}");
            }
        }
        // dotted or comma thousands in front of it
        assert_eq!((value("1,234.5E1", Standard, false).as_deref(), value("1.234,5E1", Standard, true).as_deref()), (Some("12345"), Some("12345")));
        // the small e is Euler's number where there is a button for it
        for (s, plain, scientific) in [("1e-5", "0.00001", "-2.28171817154095"), ("2e+1", "20", "6.43656365691809")] {
            assert_eq!([Standard, Programmer, Converter, Scientific].map(|m| value(s, m, false).unwrap()), [plain, plain, plain, scientific], "{s}");
        }
        assert!(["1E400", "1/1E400", "1E", "1E+", "1E5E5"].iter().all(|s| value(s, Standard, false).is_none()));
    }

    #[test]
    fn only_an_exponent_keeps_its_e() {
        // still being typed; cleaning again changes nothing
        for s in ["1.5E", "1.5E+", "1.5E-", "1.5E-3", "2E3+1"] {
            for mode in [Standard, Scientific, Programmer, Converter] {
                assert_eq!(clean(s, mode), s, "{mode:?}");
            }
        }
        for (s, want) in [("5EUR", "5"), ("5 E", "5 "), ("5E*3", "5*3"), ("5E+(3)", "5+(3)"), ("E5", "5"), ("3e", "3e"), ("3e*2", "3e*2"), ("2exp(1)", "2exp(1)"), ("1e", "1e"), ("1e-", "1e-"), ("πe-1", "πe-1")] {
            assert_eq!(clean(s, Standard), want);
        }
        for (s, want, v) in [("0x1E5", "0x1e5", "485"), ("0x1e+5", "0x1e+5", "35"), ("0xA1E+0xE", "0xa1e+0xe", "2604"), ("0xffand1", "0xffand1", "1"), ("0xF xor 1E1", "0xf xor 1E1", "5")] {
            assert_eq!(clean(s, Programmer), want);
            assert_eq!(calc_with(want, false).map(|n| n.show()).as_deref(), Some(v), "{s}");
        }
    }

    #[test]
    fn fullwidth_math_keeps_operands_and_operators() {
        for (input, normalized, value) in [
            ("１+2", "1+2", 3.0), ("1＋2", "1+2", 3.0), ("１＋２", "1+2", 3.0),
            ("（１．５＋２．５）＊２", "(1.5+2.5)*2", 8.0), ("１。５＋2", "1.5+2", 3.5),
            ("１，５+2", "1,5+2", 3.5), ("２００＋１０％", "200+10%", 220.0),
            ("３！", "3!", 6.0), ("２＜＜１", "2<<1", 4.0),
            ("２｜１", "2|1", 3.0), ("６＆３", "6&3", 2.0),
        ] {
            for decimal_comma in [false, true] {
                assert_eq!(clean(input, Programmer), normalized, "{input}");
                assert_eq!(calc_with(input, decimal_comma).map(|n| n.v), Some(value), "{input}");
                assert_eq!(calc_with(&clean(input, Programmer), decimal_comma).map(|n| n.v), Some(value), "{input}");
            }
        }
        assert_eq!(calc_with("１．２３４，５６+1", true).map(|n| n.show()).as_deref(), Some("1235.56"));
        assert_eq!(super::after_result("56", "56１").as_deref(), Some("1"));
        assert_eq!(super::after_result("56", "56＋"), None);
    }

    #[test]
    fn what_follows_a_bracketed_argument_applies_to_the_result() {
        for (s, v) in [("sin(30)^2", "0.25"), ("log(1000)^2", "9"), ("sqrt(16)!", "24"), ("abs(-3)!", "6"), ("√(9)!", "6"), ("exp(0)%", "0.01"), ("-abs(3)^2", "-9"),
            ("√16", "4"), ("sin -30", "-0.5"), ("√√16", "2")] {
            assert_eq!(eval(s).map(show).as_deref(), Some(v), "{s}");
        }
    }

    #[test]
    fn a_sum_can_be_typed_without_the_last_brackets_and_times_signs() {
        for (s, v) in [("sqrt(9", "3"), ("2*(3+(4-1", "12"), ("2(3+4)", "14"), ("(1+2)(3+4)", "21"), ("2^3(4)", "32"), ("2(3)^2", "18"), ("3sqrt(16)", "12"), ("2√16", "8"),
            ("6/2(3)", "9"), ("5!(2)", "240"), ("50%(200)", "100"), ("0xf(2)", "30"), ("6 xor 3", "5"), ("7 mod 4", "3"), ("5 and 3", "1"), ("2abs(-3)", "6"), ("-2(3)", "-6")] {
            assert_eq!(eval(s).map(show).as_deref(), Some(v), "{s}");
        }
        assert_eq!(eval("2π"), eval("2*pi"));
        assert_eq!((eval("2pi"), eval("3e"), eval("2exp(1)")), (eval("2*pi"), eval("3*e"), eval("2*e")));
        assert_eq!((closed("sqrt((9".into()), closed("(1)".into()), closed("1)".into())), ("sqrt((9))".into(), "(1)".into(), "1)".into()));
    }

    #[test]
    fn angles_are_in_degrees_or_radians() {
        assert_eq!((eval("sin(90)"), eval("atan(1)")), (Some(1.0), Some(45.0)));
        super::num::RADIANS.set(true);
        for (s, v) in [("sin(π/2)", "1"), ("cos(π)", "-1"), ("sin(π)", "0"), ("asin(1)-π/2", "0"), ("sin(1)", "0.8414709848079"), ("4*atan(1)-π", "0")] {
            assert_eq!(eval(s).map(show).as_deref(), Some(v), "{s}");
        }
        assert_eq!(eval("tan(π/2)"), None);
    }

    #[test]
    fn mod_of_fractions_has_no_rounding_rest() {
        for (s, v) in [("1 mod 0.1", "0"), ("-1 mod 0.1", "0"), ("1 mod -0.1", "0"), ("0.3 mod 0.1", "0"), ("(0.1+0.2) mod 0.1", "0"), ("100 mod 0.01", "0"),
            ("1 mod 0.3", "0.1"), ("5.5 mod 2", "1.5"), ("-5.5 mod 2", "-1.5"), ("0.05 mod 0.1", "0.05"), ("1.0009765625 mod 1", "0.0009765625"), ("0 mod 0.1", "0")] {
            assert_eq!(eval(s).map(show).as_deref(), Some(v), "{s}");
        }
        assert_eq!(eval("1.5 mod 0"), None);
    }

    #[test]
    fn evaluates_with_precedence() {
        for (s, v) in [("1+2*3", "7"), ("0,1+0,2", "0.3"), ("-2^2", "-4"), ("2^3^2", "512"), ("sqrt(16)/2", "2"), ("50%*200", "100"), ("(1+2)×3", "9"),
            ("sin(180)", "0"), ("cos(60)", "0.5"), ("log(1000)", "3"), ("5!", "120"), ("0xff and 0x0f", "15"), ("1<<4|1", "17"), ("6 xor 3", "5"), ("7 mod 4", "3"), ("~0", "-1")] {
            assert_eq!(eval(s).map(show).as_deref(), Some(v), "{s}");
        }
        for s in ["", "1/0", "1+", "(", "1)", "(1)2", "2 3(", "abc", "tan(90)", "1.5 and 1", "1<<99", "200!", &"(".repeat(10_000), &"√".repeat(999)] {
            assert_eq!(eval(s), None, "{s}");
        }
        let big = eval("2^70").unwrap();
        assert!((eval(&show(big)).unwrap() / big - 1.0).abs() < 1e-9);
        assert_eq!(show(convert(5, 100.0, 0, 1)), "212");
        assert_eq!(show(convert(0, 1.0, 3, 2)), "1000");
    }

    #[test]
    fn the_other_categories_convert_too() {
        let to = |category: &str, v: f64, from: &str, to: &str| {
            let all = super::eval::categories();
            let c = all.iter().position(|c| c.0 == category).unwrap();
            let unit = |name: &str| all[c].1.iter().position(|u| u.0 == name).unwrap();
            show(convert(c, v, unit(from), unit(to)))
        };
        for (category, v, from, unit, want) in [("Объём", 1.0, "gal (US)", "l", "3.785411784"), ("Объём", 2.0, "cup (US)", "fl oz (US)", "16"), ("Время", 1.0, "wk", "h", "168"), ("Энергия", 1.0, "kWh", "kJ", "3600"),
            ("Энергия", 1.0, "kcal", "J", "4184"), ("Мощность", 100.0, "kW", "PS", "135.96216173039"), ("Давление", 1.0, "atm", "hPa", "1013.25"), ("Давление", 1.0, "mmHg", "Pa", "133.322387415"), ("Угол", 200.0, "gon", "°", "180")] {
            assert_eq!(to(category, v, from, unit), want, "{v} {from}");
        }
        assert_eq!(to("Угол", std::f64::consts::PI, "rad", "°"), "180");
    }

    #[test]
    fn non_finite_values_show_as_empty_without_panicking() {
        for v in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            assert_eq!(show(v), "");
            assert_eq!(Num::from(v).show(), "");
        }
        // f64::MAX / f64::MIN round past finite range under {:.14e}; show still formats them
        assert_eq!(show(f64::MAX), "(1.7976931348623157*10^308)");
        assert_eq!(show(f64::MIN), "(-1.7976931348623157*10^308)");
    }

    #[test]
    fn converter_temperature_identity_preserves_ordinary_fraction() {
        let n = calc_with("0.1", false).unwrap();
        for unit in [1, 2] {
            assert_eq!(show_converted(5, Some(n), unit, unit), "0.1", "unit {unit}");
        }
    }

    #[test]
    fn converter_identity_keeps_same_unit_value() {
        for (category, unit) in [(0, 0), (0, 3), (5, 1), (5, 2)] {
            for expr in ["0.1", "-0.1", "10^308", "-(10^308)", "2^-1074"] {
                let n = calc_with(expr, false).unwrap();
                assert_eq!(convert(category, n.v, unit, unit).to_bits(), n.v.to_bits(), "{expr}: {category}/{unit}");
                assert_eq!(show_converted(category, Some(n), unit, unit), n.show());
            }
        }
    }

    #[test]
    fn converter_finite_result_does_not_overflow_intermediate() {
        for expr in ["10^308", "-(10^308)"] {
            let n = calc_with(expr, false).unwrap();
            let expected = n.v * (1000.0 / 1609.344);
            let actual = convert(0, n.v, 3, 7);
            assert!(actual.is_finite() && (actual / expected - 1.0).abs() < 1e-14, "{expr}: {actual}");
            assert_eq!(show_converted(0, Some(n), 3, 7), show(expected));
        }
    }

    #[test]
    fn converter_finite_result_does_not_underflow_intermediate() {
        let n = calc_with("2^-1074", false).unwrap();
        assert!(n.v.is_subnormal());
        // cm to mm is a factor of ten; the intermediate conversion through meters underflows.
        assert_eq!(convert(0, n.v, 1, 0).to_bits(), 10);
        assert_ne!(show_converted(0, Some(n), 1, 0), "0");
    }

    #[test]
    fn converter_overflow_shows_empty_without_panicking() {
        assert_eq!(show(convert(0, 1e308, 7, 0)), ""); // 1e308 mi -> mm
        assert_eq!(show(convert(2, 1e300, 5, 0)), ""); // 1e300 TB -> bit
        assert_eq!(show_converted(0, Some(Num::from(1e308)), 7, 0), "");
        assert_eq!(show_converted(2, Some(Num::from(1e300)), 5, 0), "");
        assert_eq!(show_converted(5, Some(Num::from(1e308)), 0, 1), "");
        assert_eq!(show_converted(0, None, 3, 2), "");
        assert_eq!(show_converted(0, Some(Num::from(1.0)), 3, 2), "1000");
    }

    #[test]
    fn memory_overflow_keeps_previous_finite_value() {
        let big = Num::from(1e308);
        let stored = memory_step(Num::default(), big, true);
        assert_eq!(stored.v, 1e308);
        assert_eq!(stored.show(), "(1*10^308)");

        let after_add = memory_step(stored, big, true);
        assert!(after_add.v.is_finite());
        assert_eq!(after_add.v, 1e308);
        assert_eq!(after_add.show(), "(1*10^308)");

        let after_sub = memory_step(stored, Num::from(-1e308), false);
        assert!(after_sub.v.is_finite());
        assert_eq!(after_sub.v, 1e308);
        assert_eq!(after_sub.show(), "(1*10^308)");

        let sum = memory_step(Num::from(10), Num::from(3), true);
        assert_eq!(sum.show(), "13");
        assert_eq!(memory_step(sum, Num::from(5), false).show(), "8");
    }

    #[test]
    fn calculator_title_is_localized_across_all_ui_languages() {
        use winrust_common::{Lang::*, lang};
        assert_eq!(super::title_for(lang!()), "Калькулятор");
        assert_eq!(super::title_for(En), "Calculator");
        assert_eq!(super::title_for(Pt), "Calculadora");
        assert_eq!(super::title_for(Ja), "電卓");
        assert_eq!(super::title_for(Zh), "计算器");
        assert_eq!(super::title_for(ZhTw), "小算盤");
        assert_eq!(super::title_for(Ko), "계산기");
        assert_eq!(super::title_for(Cs), "Kalkulačka");
        for l in [Ru, Ja, Pt, Zh, Cs, Es, De, Fr, Tr, ZhTw, Ko, Uk] {
            assert_ne!(super::title_for(l), "Calculator", "missing calculator title for {l:?}");
        }
    }
}
