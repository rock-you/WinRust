//! The text form of the values in a mod's settings and memory files. A value comes back as the kind of its `default`.
use super::*;

/// A list or a map as JSON, the rest as printed.
pub(super) fn text_of(v: &Dynamic) -> String {
    if v.is_array() || v.is_map() { json(v) } else { v.to_string() }
}

/// true / false, numbers, lists and maps are read as such when the default is one. Text that is no such value stays text for
/// a plain default (a mod may keep a date where the default is 0); in place of a list or a map the mod gets the default.
pub(super) fn value_of(text: String, default: Dynamic) -> Dynamic {
    if default.is_array() || default.is_map() {
        return parse(&text).filter(|v| v.is_array() == default.is_array() && v.is_map() == default.is_map()).unwrap_or(default);
    }
    let float = || text.parse::<f64>().ok().filter(|n| n.is_finite()).map(Dynamic::from);
    let v = if default.is_bool() {
        text.parse::<bool>().ok().map(Dynamic::from)
    } else if default.is_int() {
        text.parse::<i64>().ok().map(Dynamic::from).or_else(float) // 2.5 where the default is 2
    } else if default.is_float() {
        float()
    } else {
        None
    };
    v.unwrap_or_else(|| text.into())
}

/// Not rhai::format_map_as_json: it writes a no-break or zero-width space as \u{a0}, which parse_json cannot read.
fn json(v: &Dynamic) -> String {
    if let Ok(a) = v.as_array_ref() {
        return format!("[{}]", a.iter().map(json).collect::<Vec<_>>().join(", "));
    }
    if let Ok(m) = v.as_map_ref() {
        return format!("{{{}}}", m.iter().map(|(k, v)| format!("{}: {}", quote(k), json(v))).collect::<Vec<_>>().join(", "));
    }
    match v.as_float() {
        Ok(n) if n.is_finite() => format!("{n:?}"),
        _ if v.is_bool() || v.is_int() => v.to_string(),
        _ if v.is_unit() => "null".into(),
        _ => quote(&v.to_string()),
    }
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

/// parse_json reads only maps, and it runs what it reads as an expression: an engine without functions, capped, is enough.
fn parse(text: &str) -> Option<Dynamic> {
    let mut e = Engine::new_raw();
    e.set_max_operations(2_000_000);
    e.parse_json(format!("{{\"v\": {text}}}"), true).ok()?.remove("v")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(name: &str, src: &str) -> Script {
        let dir = crate::script::tests::dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        load(src, Arc::new(NullHost), Ctx { name: name.into(), dir }).unwrap()
    }
    fn write(f: PathBuf, text: &str) {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }
    /// What the script's commands return, in order, one per line.
    fn results(s: &Script) -> String {
        s.commands.iter().map(|(n, f)| s.call(f, ()).map_or_else(|e| format!("{n}: {e}\n"), |v| format!("{n}: {v}\n"))).collect()
    }

    #[test]
    fn memory_and_settings_keep_the_kind_of_value() {
        let s = script("kinds", r##"
            let captured = [1];
            command "save" { save("b", true); save("n", 41); save("f", 2.0); save("a", ["x", 2, 0.5, (), [true]]); save("m", #{k: "v", "a b": -7}); save("s", captured); save("t", "7") }
            command "bool" { if load("b", false) { "yes" } else { "no" } }
            command "int" { load("n", 0) + 1 }
            command "float" { load("f", 0.5) / 4 }
            command "list" { let a = load("a", []); `${a.len()} ${a[0]} ${a[1] + 1} ${a[2] * 2} ${a[3] == ()} ${a[4][0]}` }
            command "map" { let m = load("m", #{}); `${m.k} ${m["a b"] + 1}` }
            command "captured" { load("s", []).len() }
            command "text" { load("t", "") + load("n", "") }
            command "missing" { load("none", 5) + 1 }
            command "first" { setting("limit", 85) - 5 }
            command "again" { let l = setting("limit", 85); `${90 >= l} ${parse_int(l)} ${parse_float(l)}` }
            command "list setting" { setting("apps", ["a", "b"]).len() + setting("apps", []).len() }
        "##);
        assert_eq!(results(&s), "save: \nbool: yes\nint: 42\nfloat: 0.5\nlist: 5 x 3 1.0 true true\nmap: v -6\ncaptured: 1\ntext: 741\nmissing: 6\nfirst: 80\nagain: true 85 85.0\nlist setting: 4\n");
    }

    #[test]
    fn text_that_is_not_of_the_kind_stays_text() {
        let s = script("old", r#"
            command "date" { load("date", 0) == "2026-12-24" }
            command "number" { load("half", 1) + 1 }
            command "text" { load("one", "") == "1" && setting("one", "0") == "1" }
            command "list" { load("list", [])[0] }
            command "broken list" { load("broken", ["default"])[0] }
            command "code" { load("code", ["default"])[0] }
            command "loop" { load("loop", ["default"])[0] }
        "#);
        // as written by earlier versions: a list looked almost like JSON already
        write(s.ctx.file("data", "txt"), "date = 2026-12-24\nhalf = 1.5\none = 1\nlist = [\"a\", \"b\"]\nbroken = [\"a\ncode = [load(\"code\", [])]\nloop = [loop {}]\n");
        write(s.ctx.settings_file(), "one = 1\n");
        assert_eq!(results(&s), "date: true\nnumber: 2.5\ntext: true\nlist: a\nbroken list: default\ncode: default\nloop: default\n");
    }

    #[test]
    fn lists_keep_every_text_and_number() {
        let texts = ["", " a ", "\"q\" \\ \\n \\u{a0} ' ` ${x} /", "a\r\nb\tc", "\u{A0}\u{200B}\u{FEFF}\u{0}\u{7F}\u{85}\u{2028}", "日本 😀 e\u{301}", "null", "// x /* y"];
        let numbers = [0.1 + 0.2, 1e300, 5e-324, -0.0, f64::MAX];
        let mut a: Array = texts.iter().map(|t| Dynamic::from(t.to_string())).collect();
        a.extend(numbers.map(Dynamic::from));
        a.extend([i64::MIN, -1, i64::MAX].map(Dynamic::from));
        let mut m = Map::new();
        texts.iter().for_each(|t| _ = m.insert((*t).into(), true.into()));
        let back = value_of(text_of(&a.clone().into()), Array::new().into()).cast::<Array>();
        assert_eq!(format!("{back:?}"), format!("{a:?}"));
        assert_eq!(format!("{:?}", value_of(text_of(&m.clone().into()), Map::new().into())), format!("{:?}", Dynamic::from(m)));
        let long: Dynamic = (0..100_000i64).map(Dynamic::from).collect::<Array>().into();
        assert_eq!(value_of(text_of(&long), Array::new().into()).cast::<Array>().len(), 100_000, "the longest list a mod can make");
    }

    /// Mods of the store folder that keep numbers, true / false and a list: every block runs twice, the second time from what was saved.
    #[test]
    fn repo_scripts_use_their_memory() {
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods");
        let mut errors = vec![];
        for name in ["pomodoro", "clipboard-history"] {
            let Ok(src) = std::fs::read_to_string(d.join(format!("{name}.rhai"))) else { continue }; // no longer in the store
            let s = script(name, &src);
            for _ in 0..2 {
                let plain = s.commands.iter().map(|x| &x.1).chain(s.every.iter().map(|x| &x.1)).chain(s.widgets.iter().map(|x| &x.2));
                errors.extend(plain.filter_map(|f| s.call(f, ()).err()).map(|e| format!("{name}: {e}")));
                let texts = s.on.iter().filter(|x| x.0 == "clipboard").map(|x| &x.1).chain(&s.search);
                errors.extend(texts.filter_map(|f| s.call(f, ("copied".to_string(),)).err()).map(|e| format!("{name}: {e}")));
            }
        }
        assert!(errors.is_empty(), "{errors:#?}");
    }
}
