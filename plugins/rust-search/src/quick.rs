//! Instant rows of the search card, shown above the file results: a calculator, Windows tools and settings by name, the
//! commands of the user's mods, `kill <name>` for running programs. A row is one string
//! "\u{1}title\u{1}subtitle\u{1}glyph\u{1}action" so it travels in the same list as the file paths.
use winrust_common::{mods::{self, Mod}, t, tf};

pub const TAG: char = '\u{1}';
/// The command of a script mod's hotkey or search command: "rhai:<script>:<h|c><index>" (rs-launcher calls the closure).
pub const SCRIPT: &str = "rhai:";

pub fn row(title: &str, sub: &str, glyph: &str, act: &str) -> String {
    // the fields come from mods too: a TAG inside one would shift the next into the action
    let clean = |s: &str| s.chars().filter(|&c| !c.is_control() || matches!(c, '\t' | '\n' | '\r')).collect::<String>();
    let (title, sub, glyph, act) = (clean(title), clean(sub), clean(glyph), clean(act));
    format!("{TAG}{title}{TAG}{sub}{TAG}{glyph}{TAG}{act}")
}

/// (title, subtitle, glyph, action) of an instant row; None for a file path.
pub fn split(r: &str) -> Option<(&str, &str, &str, &str)> {
    let mut it = r.strip_prefix(TAG)?.splitn(4, TAG);
    Some((it.next()?, it.next()?, it.next()?, it.next()?))
}

pub fn answers(q: &str, mods: &[Mod], procs: impl FnOnce() -> Vec<(u32, String)>) -> Vec<String> {
    answers_with(q, mods, procs, list_windows)
}

pub fn answers_with(
    q: &str,
    mods: &[Mod],
    procs: impl FnOnce() -> Vec<(u32, String)>,
    windows: impl FnOnce() -> Vec<(usize, String)>,
) -> Vec<String> {
    answers_for_language(q, mods, procs, winrust_common::lang!(), windows)
}

fn answers_for_language(
    q: &str,
    mods: &[Mod],
    procs: impl FnOnce() -> Vec<(u32, String)>,
    lang: winrust_common::Lang,
    windows: impl FnOnce() -> Vec<(usize, String)>,
) -> Vec<String> {
    // A query typed in the opposite keyboard layout (EN/RU) is retried with the letters flipped (#3868).
    let mut procs = Some(procs);
    let mut windows = Some(windows);
    let direct = answers_direct(q, mods, &mut procs, lang, &mut windows);
    if !direct.is_empty() {
        return direct;
    }
    let flipped = winrust_common::search::flip_layout(q);
    if flipped == q {
        return direct;
    }
    answers_direct(&flipped, mods, &mut procs, lang, &mut windows)
}

fn answers_direct<F: FnOnce() -> Vec<(u32, String)>, W: FnOnce() -> Vec<(usize, String)>>(
    q: &str,
    mods: &[Mod],
    procs: &mut Option<F>,
    lang: winrust_common::Lang,
    windows: &mut Option<W>,
) -> Vec<String> {
    let q = q.trim();
    let ql = q.to_lowercase();
    let mut v = vec![];
    // the mod store: "mods", "мод", "store", "магазин"
    let first = ql.split(' ').next().unwrap_or("");
    if ["mod", "mods", "мод", "моды", "модов", "моди", "модів", "store", "магазин"].contains(&first) {
        store_rows(&mut v);
        return v;
    }
    if let Some(name) = ql.strip_prefix("kill ").map(str::trim).filter(|n| !n.is_empty()) {
        let mut p: Vec<(u32, String)> = procs.take().map(|f| f()).unwrap_or_default().into_iter().filter(|(pid, n)| *pid > 4 && n.to_lowercase().contains(name)).collect();
        p.sort_by_key(|a| a.1.to_lowercase());
        for (pid, n) in p.into_iter().take(6) {
            v.push(row(&tf!("Завершить {n}", "End {n}", ar: "إنهاء {n}", ja: "{n} を終了", pt: "Encerrar {n}", zh: "结束 {n}", es: "Finalizar {n}", de: "{n} beenden", fr: "Fin {n}", tr: "{n} işlemini sonlandır", tw: "結束 {n}", uk: "Завершити {n}", pl: "Zakończ {n}"), &format!("PID {pid}"), "\u{E711}", &format!("kill:{pid}")));
        }
        return v;
    }
    if let Some(rest) = ql.strip_prefix("w ").or_else(|| ql.strip_prefix("win ")).map(str::trim) {
        let mut wins: Vec<(usize, String)> = windows.take().map(|f| f()).unwrap_or_default()
            .into_iter()
            .filter(|(_, title)| rest.is_empty() || title.to_lowercase().contains(rest))
            .collect();
        wins.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        for (hwnd, title) in wins.into_iter().take(8) {
            v.push(row(&title, t!("Переключить окно  ·  ↵ фокус", "Switch window  ·  ↵ focus", ja: "ウィンドウ切替  ·  ↵ フォーカス", pt: "Alternar janela  ·  ↵ focar", zh: "切换窗口  ·  ↵ 聚焦"), "\u{E737}", &format!("focus:{hwnd}")));
        }
        return v;
    }
    if let Some(rest) = ql.strip_prefix("bm:").or_else(|| ql.strip_prefix("b:")).map(str::trim) {
        if winrust_common::config::load().search.enable_bookmarks {
            for b in crate::bookmarks::search(rest, 8) {
                let sub = if b.domain.is_empty() {
                    b.url.clone()
                } else {
                    format!("{} · {}", b.domain, b.url)
                };
                v.push(row(&format!("{} ({})", b.title, b.browser), &sub, "\u{E728}", &format!("url:{}", b.url)));
            }
        }
        return v;
    }
    if let Some(rest) = ql.strip_prefix("ws:").map(str::trim) {
        for ws in winrust_common::config::load().window_kit.workspaces {
            if rest.is_empty() || winrust_common::pinyin::matches_pinyin(&ws.name, rest) {
                v.push(row(
                    &ws.name,
                    t!("Рабочее пространство · ↵ восстановить", "Workspace · ↵ restore", zh: "工作区快照 · ↵ 恢复"),
                    "\u{E7F4}",
                    &format!("ws:{}", ws.name),
                ));
            }
        }
        return v;
    }
    if let Some(rows) = base_rows(q) {
        v.extend(rows);
        return v;
    }
    if let Some(rows) = color_rows(q) {
        v.extend(rows);
        return v;
    }
    if let Some((res, desc)) = convert_unit(&ql) {
        v.push(row(&format!("= {res}"), &tf!("{desc}  ·  ↵ копировать", "{desc}  ·  ↵ copy", ja: "{desc}  ·  ↵ コピー", pt: "{desc}  ·  ↵ copiar", zh: "{desc}  ·  ↵ 复制"), "\u{E8AB}", &format!("copy:{res}")));
    }
    if let Some(rows) = utility_rows(&ql) {
        v.extend(rows);
        return v;
    }
    if let Some(x) = calc(q) {
        let s = num(x);
        v.push(row(&format!("= {s}"), t!("Калькулятор  ·  ↵ копировать", "Calculator  ·  ↵ copy", ja: "電卓  ·  ↵ コピー", pt: "Calculadora  ·  ↵ copiar", zh: "计算器  ·  ↵ 复制", es: "Calculadora  ·  ↵ copiar", de: "Rechner  ·  ↵ kopieren", fr: "Calculatrice  ·  ↵ copier", tr: "Hesap makinesi · kopyalamak için Enter", tw: "小算盤  ·  ↵ 複製"), "\u{E8EF}", &format!("copy:{s}")));
    }
    let query_len = ql.chars().count();
    // A whole tool name can be two Han characters (for example Terminal in Chinese).
    // Keep the three-character minimum for ordinary prefixes and mod commands.
    let short_ideographs = query_len == 2 && ql.chars().all(|c| matches!(c,
        '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
        | '\u{20000}'..='\u{2ffff}' | '\u{30000}'..='\u{323af}'));
    if query_len < 3 && !short_ideographs {
        return v;
    }
    for m in mods.iter().filter(|_| query_len >= 3) {
        if let Mod::Command { name, cmd } = m {
            if name.to_lowercase().contains(&ql) {
                let shown = if cmd.starts_with(SCRIPT) { "" } else { cmd.as_str() }; // a script mod's command is its own name
                v.push(row(name, &tf!("Мод  ·  {shown}", "Mod  ·  {shown}", ar: "إضافة  ·  {shown}", ja: "MOD  ·  {shown}", pt: "Mod  ·  {shown}", zh: "模组  ·  {shown}", es: "Mod  ·  {shown}", tr: "Mod · {shown}", tw: "模組  ·  {shown}", uk: "Мод  ·  {shown}", de: "Mod  ·  {shown}", pl: "Mod  ·  {shown}"), "\u{EA86}", &format!("run:{cmd}")));
            }
        }
    }
    // wintools has its own Start Menu entry for these: keep Windows' row only when the command itself is typed
    let ours = !cfg!(test) && std::env::var_os("ProgramFiles").is_some_and(|p| std::path::Path::new(&p).join(r"wintools\wintools.exe").is_file());
    let replaced = |c: &str| ["notepad", "calc", "regedit", "devmgmt.msc", "diskmgmt.msc", "eventvwr.msc"].contains(&c);
    let description = |k: &(&'static str, &'static str, &'static str, &'static str, &'static str, &'static str, &'static str)| {
        use winrust_common::Lang;
        winrust_common::tables::text(lang, k.2).unwrap_or(match lang {
            Lang::Ru => k.1,
            Lang::Ja => k.3,
            Lang::Pt => k.4,
            Lang::Zh => k.5,
            Lang::Es => k.6,
            _ => k.2,
        })
    };
    // These destinations are suggestions for Rust Search, not Run history presets.
    const SETTINGS: &[(&str, &str, &str, &str, &str, &str, &str)] = &[
        ("ms-settings:regionlanguage", "Язык и регион", "Language and region", "言語と地域", "Idioma e região", "语言和区域", "Idioma y región"),
        ("ms-settings:dateandtime", "Дата и время, часовой пояс", "Date and time, time zone", "日付と時刻、タイム ゾーン", "Data e hora, fuso horário", "日期和时间、时区", "Fecha y hora, zona horaria"),
    ];
    // For a short localized Settings query, rank the Settings home above its individual pages and legacy applets.
    let settings_home = short_ideographs
        .then(|| crate::run::KNOWN.iter().find(|k| k.0 == "ms-settings:"))
        .flatten();
    let known = settings_home.into_iter()
        .chain(crate::run::KNOWN.iter().chain(SETTINGS).filter(|k| settings_home.is_none_or(|home| k.0 != home.0)))
        .filter(|k| !(ours && replaced(k.0) && !k.0.starts_with(&ql))).filter(|k| {
        let d = description(k).to_lowercase();
        d.contains(&ql) || (!short_ideographs && (k.2.to_lowercase().contains(&ql) || k.0.to_lowercase().starts_with(&ql)))
    });
    for k in known.take(3) {
        v.push(row(description(k), k.0, "\u{E756}", &format!("run:{}", k.0)));
    }
    v
}

/// A store action: (install?, checked by a moderator?, file) from "modadd:v:file" / "moddel:u:file" (the store window).
pub fn store_act(act: &str) -> Option<(bool, bool, &str)> {
    let (add, rest) = act.strip_prefix("modadd:").map(|r| (true, r)).or_else(|| act.strip_prefix("moddel:").map(|r| (false, r)))?;
    let (v, file) = rest.split_once(':')?;
    Some((add, v == "v", file))
}

/// "mods" in the search card: the store opens in its own window; the folder and the how-to are one Enter away too.
fn store_rows(v: &mut Vec<String>) {
    v.push(row(t!("Открыть магазин модов", "Open the mod store", ar: "فتح متجر الإضافات", ja: "MOD ストアを開く", pt: "Abrir a loja de mods", zh: "打开模组商店", es: "Abrir la tienda de mods", de: "Mod-Store öffnen", fr: "Ouvrir la boutique de mods", tr: "Mod mağazasını aç", tw: "開啟模組商店", uk: "Відкрити магазин модів", pl: "Otwórz sklep z modami"), t!("Фишки от сообщества, проверенные модератором", "Features from the community, checked by a moderator", ar: "ميزات من المجتمع، فحصها مشرف", ja: "コミュニティ製の機能、モデレーター確認済み", pt: "Recursos da comunidade, verificados por um moderador", zh: "社区制作的功能，经审核员审核", es: "Funciones de la comunidad, revisadas por un moderador", de: "Funktionen aus der Community, von einem Moderator geprüft", fr: "Fonctionnalités proposées par la communauté et vérifiées par un modérateur", tr: "Topluluk özellikleri, moderatör kontrolünden geçmiş", tw: "社群製作的功能，經審核員審查", uk: "Фішки від спільноти, перевірені модератором", pl: "Funkcje od społeczności, sprawdzone przez moderatora"), "\u{E719}", "store"));
    v.push(row(t!("Папка модов", "Mods folder", ar: "مجلد الإضافات", ja: "MOD フォルダー", pt: "Pasta de mods", zh: "模组文件夹", es: "Carpeta de mods", de: "Mods-Ordner", fr: "Dossier des mods", tr: "Mod klasörü", tw: "模組資料夾", uk: "Тека модів", pl: "Folder modów"), r"%APPDATA%\WinRust\mods", "\u{E838}", "mods"));
    v.push(row(t!("Сделать свой мод", "Make your own mod", ar: "إنشاء إضافتك الخاصة", ja: "自分の MOD を作る", pt: "Criar seu próprio mod", zh: "制作自己的模组", es: "Crea tu propio mod", de: "Eigenen Mod erstellen", fr: "Créez votre propre mod", tr: "Kendi modunu yap", tw: "製作自己的模組", uk: "Створити власний мод", pl: "Zrób własnego moda"), t!("Формат и как добавить его в магазин", "The format and how to add it to the store", ar: "التنسيق وكيفية إضافته إلى المتجر", ja: "形式とストアへの追加方法", pt: "O formato e como adicioná-lo à loja", zh: "格式以及如何加入商店", es: "El formato y cómo añadirlo a la tienda", de: "Das Format und wie man ihn zum Store hinzufügt", fr: "Le format et la procédure pour l’ajouter à la boutique", tr: "Biçim ve mağazaya ekleme rehberi", tw: "格式與如何新增至商店", uk: "Формат і як додати його до крамниці", pl: "Format i sposób dodania do sklepu"), "\u{E70F}", &format!("run:{}", mods::HOWTO)));
}

/// Normalize calculator input without changing the original search query.
pub fn expression(s: &str) -> Option<(String, usize)> {
    let mut value = String::new();
    let mut missing = 0usize;
    for c in s.chars().filter(|c| !c.is_whitespace()) {
        let c = match c {
            '（' => '(', '）' => ')', '＋' => '+', '－' | '−' => '-', '＊' | '×' | 'x' => '*',
            '／' | '÷' => '/', '，' => ',', '。' | '．' => '.', '％' => '%', '＾' => '^',
            '０'..='９' => (b'0' + (c as u32 - '０' as u32) as u8) as char,
            c => c,
        };
        match c {
            '(' => missing += 1,
            ')' => missing = missing.checked_sub(1)?,
            '0'..='9' | '+' | '-' | '*' | '/' | '%' | '^' | '.' | ',' => {}
            _ => return None,
        }
        value.push(c);
    }
    value.extend(std::iter::repeat_n(')', missing));
    Some((winrust_common::numbers::points(&value, winrust_common::numbers::decimal_comma()), missing))
}
/// The text as arithmetic (+ - * / % ^, parentheses, decimal point or comma), when it has at least one operator. `%` is the
/// remainder in 7%3 and percent in 200+10%; "100%" alone is a search.
pub fn calc(s: &str) -> Option<f64> {
    let t: Vec<char> = expression(s)?.0.chars().collect();
    let ops = t[..t.len() - usize::from(t.last() == Some(&'%'))].iter().skip(1).any(|c| "+-*/%^".contains(*c));
    if !ops || !t.iter().any(char::is_ascii_digit) {
        return None;
    }
    let mut p = Parser { t: &t, i: 0 };
    let v = p.sum()?;
    (p.i == t.len() && v.is_finite()).then_some(v)
}

struct Parser<'a> {
    t: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.t.get(self.i).copied()
    }
    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        while let Some(c @ ('+' | '-')) = self.peek() {
            self.i += 1;
            if let Some((p, n)) = winrust_common::numbers::percent_term(&self.t[self.i..]) {
                self.i += n;
                v += if c == '+' { v } else { -v } * p / 100.0;
                continue;
            }
            let r = self.product()?;
            v = if c == '+' { v + r } else { v - r };
        }
        Some(v)
    }
    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        while let Some(c @ ('*' | '/' | '%')) = self.peek() {
            self.i += 1;
            if c == '%' && matches!(self.peek(), None | Some('+' | '-' | '*' | '/' | ')')) {
                v /= 100.0;
                continue;
            }
            let r = self.unary()?;
            v = match c { '*' => v * r, '/' => v / r, _ => v % r };
        }
        Some(v)
    }
    /// A sign is weaker than a power: -2^2 is -4, as in the Calculator.
    fn unary(&mut self) -> Option<f64> {
        match self.peek()? {
            '-' => { self.i += 1; Some(-self.unary()?) }
            '+' => { self.i += 1; self.unary() }
            _ => self.power(),
        }
    }
    fn power(&mut self) -> Option<f64> {
        let b = self.atom()?;
        if self.peek() == Some('^') {
            self.i += 1;
            return Some(b.powf(self.unary()?)); // right-associative
        }
        Some(b)
    }
    fn atom(&mut self) -> Option<f64> {
        match self.peek()? {
            '(' => {
                self.i += 1;
                let v = self.sum()?;
                (self.peek() == Some(')')).then(|| self.i += 1)?;
                Some(v)
            }
            _ => {
                let st = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    self.i += 1;
                }
                self.t[st..self.i].iter().collect::<String>().parse().ok()
            }
        }
    }
}

/// 4 → "4", 0.1+0.2 → "0.3": at most 10 decimals, trailing zeros dropped. A small number keeps its digits, and one past what
/// f64 holds exactly is shown rounded, not with digits that are wrong.
fn num(x: f64) -> String {
    let a = x.abs();
    if a != 0.0 && (a < 1e-4 || a > 9_007_199_254_740_991.0) {
        let s = format!("{:e}", format!("{x:.14e}").parse().unwrap_or(x));
        return s.replace('e', "*10^");
    }
    let s = format!("{x:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Base conversions: `0xff`, `0b1010`, `0o755`, `hex 255`, `bin 42`.
fn base_rows(q: &str) -> Option<Vec<String>> {
    let ql = q.trim().to_lowercase();
    let copy_hint = t!("Система счисления  ·  ↵ копировать", "Base conversion  ·  ↵ copy", ja: "進数変換  ·  ↵ コピー", pt: "Conversão de base  ·  ↵ copiar", zh: "进制转换  ·  ↵ 复制");
    if let Some(rest) = ql.strip_prefix("hex ").map(str::trim) {
        let n = rest.replace('_', "").parse::<u64>().ok()?;
        let hex = format!("0x{n:X}");
        return Some(vec![row(&hex, copy_hint, "\u{E943}", &format!("copy:{hex}"))]);
    }
    if let Some(rest) = ql.strip_prefix("bin ").map(str::trim) {
        let n = rest.replace('_', "").parse::<u64>().ok()?;
        let bin = format!("0b{n:b}");
        return Some(vec![row(&bin, copy_hint, "\u{E943}", &format!("copy:{bin}"))]);
    }
    let (radix, raw) = if let Some(r) = ql.strip_prefix("0x") {
        (16, r)
    } else if let Some(r) = ql.strip_prefix("0b") {
        (2, r)
    } else {
        (8, ql.strip_prefix("0o")?)
    };
    let clean = raw.replace('_', "");
    if clean.is_empty() {
        return None;
    }
    let n = u64::from_str_radix(&clean, radix).ok()?;
    let dec = n.to_string();
    let mut rows = vec![row(&format!("= {dec}"), copy_hint, "\u{E943}", &format!("copy:{dec}"))];
    if radix != 16 {
        let hex = format!("0x{n:X}");
        rows.push(row(&format!("= {hex}"), copy_hint, "\u{E943}", &format!("copy:{hex}")));
    }
    if radix != 2 && n <= u32::MAX as u64 {
        let bin = format!("0b{n:b}");
        rows.push(row(&format!("= {bin}"), copy_hint, "\u{E943}", &format!("copy:{bin}")));
    }
    Some(rows)
}

/// `#RRGGBB` or `#RGB` → `rgb(r, g, b)` and `hsl(h, s%, l%)`.
fn color_rows(q: &str) -> Option<Vec<String>> {
    let h = q.trim().strip_prefix('#')?;
    let (r, g, b) = match h.len() {
        3 => {
            let d = |i| u8::from_str_radix(&h[i..=i], 16).ok().map(|v| v * 17);
            (d(0)?, d(1)?, d(2)?)
        }
        6 => (
            u8::from_str_radix(&h[0..2], 16).ok()?,
            u8::from_str_radix(&h[2..4], 16).ok()?,
            u8::from_str_radix(&h[4..6], 16).ok()?,
        ),
        _ => return None,
    };
    let rgb = format!("rgb({r}, {g}, {b})");
    let (rf, gf, bf) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) / 2.0;
    let d = max - min;
    let (hue, sat) = if d == 0.0 {
        (0.0, 0.0)
    } else {
        let s = d / (1.0 - (2.0 * l - 1.0).abs());
        let raw_h = if max == rf {
            ((gf - bf) / d).rem_euclid(6.0)
        } else if max == gf {
            (bf - rf) / d + 2.0
        } else {
            (rf - gf) / d + 4.0
        };
        (raw_h * 60.0, s)
    };
    let hsl = format!("hsl({}, {}%, {}%)", hue.round() as i32, (sat * 100.0).round() as i32, (l * 100.0).round() as i32);
    let hint = t!("Цвет  ·  ↵ копировать", "Color  ·  ↵ copy", ja: "カラー  ·  ↵ コピー", pt: "Cor  ·  ↵ copiar", zh: "颜色转换  ·  ↵ 复制");
    Some(vec![
        row(&rgb, hint, "\u{E790}", &format!("copy:{rgb}")),
        row(&hsl, hint, "\u{E790}", &format!("copy:{hsl}")),
    ])
}

/// Unit conversion: e.g. `16gb to mb`, `100km -> mi`, `32c in f`, `2.5 kg to lb`.
fn convert_unit(ql: &str) -> Option<(String, String)> {
    let (lhs, dst) = ql
        .split_once(" to ")
        .or_else(|| ql.split_once(" in "))
        .or_else(|| ql.split_once("->"))?;
    let (lhs, dst) = (lhs.trim(), dst.trim());
    if lhs.is_empty() || dst.is_empty() {
        return None;
    }
    let split_at = lhs.find(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ',' | '-' | '+' | ' '))?;
    let val: f64 = lhs[..split_at].trim().replace(',', ".").parse().ok()?;
    let src = lhs[split_at..].trim();
    if src.is_empty() || src == dst {
        return None;
    }
    let factor = |u: &str| -> Option<(&'static str, f64)> {
        Some(match u {
            "b" | "byte" | "bytes" => ("data", 1.0),
            "kb" | "kib" => ("data", 1024.0),
            "mb" | "mib" => ("data", 1024.0_f64.powi(2)),
            "gb" | "gib" => ("data", 1024.0_f64.powi(3)),
            "tb" | "tib" => ("data", 1024.0_f64.powi(4)),
            "mm" => ("len", 0.001),
            "cm" => ("len", 0.01),
            "m" => ("len", 1.0),
            "km" => ("len", 1000.0),
            "in" | "inch" => ("len", 0.0254),
            "ft" | "foot" => ("len", 0.3048),
            "mi" | "mile" => ("len", 1609.344),
            "g" => ("mass", 1.0),
            "kg" => ("mass", 1000.0),
            "oz" => ("mass", 28.349523125),
            "lb" | "lbs" => ("mass", 453.59237),
            _ => return None,
        })
    };
    let out = if let (Some((k1, f1)), Some((k2, f2))) = (factor(src), factor(dst)) {
        if k1 != k2 {
            return None;
        }
        val * f1 / f2
    } else {
        // Temperature: c / f / k
        let to_c = match src {
            "c" | "°c" => val,
            "f" | "°f" => (val - 32.0) * 5.0 / 9.0,
            "k" => val - 273.15,
            _ => return None,
        };
        match dst {
            "c" | "°c" => to_c,
            "f" | "°f" => to_c * 9.0 / 5.0 + 32.0,
            "k" => to_c + 273.15,
            _ => return None,
        }
    };
    if !out.is_finite() {
        return None;
    }
    let formatted = format!("{} {}", num(out), dst.to_uppercase());
    Some((formatted, format!("{} {} → {}", num(val), src.to_uppercase(), dst.to_uppercase())))
}

/// Converts Unix seconds (UTC) into `YYYY-MM-DD HH:MM:SS UTC` using Howard Hinnant's civil-from-days formula.
fn format_unix_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + (m <= 2) as i64;
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02} UTC")
}

/// Generates a random RFC 4122 v4 UUID using Windows `BCryptGenRandom`.
fn gen_uuid_v4() -> String {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(alg: *mut std::ffi::c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
    }
    let mut b = [0u8; 16];
    let ok = unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), 16, 2 /* BCRYPT_USE_SYSTEM_PREFERRED_RNG */) == 0 };
    if !ok {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        b = t.to_le_bytes();
    }
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn local_ip() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    Some(sock.local_addr().ok()?.ip().to_string())
}

/// Instant developer utilities: `ts` / `ts <unix>`, `uuid`, `ip`.
fn utility_rows(ql: &str) -> Option<Vec<String>> {
    if ql == "uuid" || ql == "guid" {
        let u = gen_uuid_v4();
        return Some(vec![row(&u, t!("UUID v4  ·  ↵ копировать", "UUID v4  ·  ↵ copy", ja: "UUID v4  ·  ↵ コピー", pt: "UUID v4  ·  ↵ copiar", zh: "UUID v4  ·  ↵ 复制"), "\u{E8AC}", &format!("copy:{u}"))]);
    }
    if ql == "ip" || ql == "myip" {
        if let Some(ip) = local_ip() {
            return Some(vec![row(&ip, t!("Локальный IP  ·  ↵ копировать", "Local IP  ·  ↵ copy", ja: "ローカル IP  ·  ↵ コピー", pt: "IP local  ·  ↵ copiar", zh: "本机局域网 IP  ·  ↵ 复制"), "\u{E701}", &format!("copy:{ip}"))]);
        }
        return None;
    }
    if ql == "ts" || ql == "timestamp" {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let iso = format_unix_utc(now);
        return Some(vec![
            row(&now.to_string(), t!("Unix-время (сек)  ·  ↵ копировать", "Unix timestamp (s)  ·  ↵ copy", ja: "Unix タイムスタンプ (秒)  ·  ↵ コピー", pt: "Timestamp Unix (s)  ·  ↵ copiar", zh: "Unix 时间戳（秒）  ·  ↵ 复制"), "\u{E823}", &format!("copy:{now}")),
            row(&iso, t!("UTC-время  ·  ↵ копировать", "UTC time  ·  ↵ copy", ja: "UTC 時刻  ·  ↵ コピー", pt: "Hora UTC  ·  ↵ copiar", zh: "UTC 时间  ·  ↵ 复制"), "\u{E823}", &format!("copy:{iso}")),
        ]);
    }
    if let Some(rest) = ql.strip_prefix("ts ").or_else(|| ql.strip_prefix("timestamp ")).map(str::trim) {
        let raw: i64 = rest.parse().ok()?;
        let secs = if raw.abs() >= 1_000_000_000_000 { raw / 1000 } else { raw };
        let iso = format_unix_utc(secs);
        return Some(vec![row(&iso, t!("Unix → UTC  ·  ↵ копировать", "Unix → UTC  ·  ↵ copy", ja: "Unix → UTC  ·  ↵ コピー", pt: "Unix → UTC  ·  ↵ copiar", zh: "时间戳转换  ·  ↵ 复制"), "\u{E823}", &format!("copy:{iso}"))]);
    }
    None
}

/// Enumerates visible titled top-level windows for the `w <query>` switcher.
fn list_windows() -> Vec<(usize, String)> {
    use windows_sys::Win32::{Foundation::*, Graphics::Dwm::DwmGetWindowAttribute, UI::WindowsAndMessaging::*};
    unsafe extern "system" fn cb(hw: HWND, lp: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hw) == 0 || !GetWindow(hw, GW_OWNER).is_null() {
                return 1;
            }
            let ex = GetWindowLongW(hw, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW != 0 {
                return 1;
            }
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(hw, 14 /* DWMWA_CLOAKED */, &mut cloaked as *mut _ as *mut _, 4);
            if cloaked != 0 {
                return 1;
            }
            let len = GetWindowTextLengthW(hw);
            if len <= 0 {
                return 1;
            }
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hw, buf.as_mut_ptr(), buf.len() as i32);
            if n > 0 {
                let title = String::from_utf16_lossy(&buf[..n as usize]);
                if !title.trim().is_empty() {
                    (*(lp as *mut Vec<(usize, String)>)).push((hw as usize, title));
                }
            }
            1
        }
    }
    let mut out: Vec<(usize, String)> = vec![];
    unsafe { EnumWindows(Some(cb), &mut out as *mut _ as LPARAM) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculates() {
        assert_eq!(calc("2+2*2"), Some(6.0));
        assert_eq!(calc("(1+2)^2^1"), Some(9.0));
        assert_eq!(calc("10 / 4"), Some(2.5));
        assert_eq!(calc("1,5*2"), Some(3.0));
        assert_eq!(calc("-3+1"), Some(-2.0));
        assert_eq!(calc("2024"), None, "a plain number is a search, not a sum");
        assert_eq!(calc("report-2024"), None);
        assert_eq!(calc("1/0"), None);
        assert_eq!(calc("(1+2"), Some(3.0));
        assert_eq!(calc("１００×２＋（１０＋１０"), Some(220.0));
        assert_eq!(calc("（8－２）÷1。５"), Some(4.0));
        assert_eq!(expression("1＋（（２"), Some(("1+((2))".into(), 2)));
        assert_eq!(calc("1+2)"), None);
        assert_eq!(calc("1+(2+"), None);
        assert_eq!(num(0.1 + 0.2), "0.3");
        assert_eq!(num(-0.0), "0");
        for (s, v) in [("1/100000000000", "1*10^-11"), ("0.1^11", "1*10^-11"), ("2^53+1", "9.00719925474099*10^15"), ("2^53-1", "9007199254740991"), ("1/3", "0.3333333333"),
            ("-2^2", "-4"), ("2^-1", "0.5"), ("2^3^2", "512"), ("(-2)^2", "4"), ("200+10%", "220"), ("200-10%-20", "160"), ("(100+5%)*2", "210"), ("50%*200", "100"), ("7%3", "1"), ("1,234,567*1", "1234567")] {
            assert_eq!(calc(s).map(num).as_deref(), Some(v), "{s}");
        }
        assert_eq!(calc("100%"), None);
    }

    #[test]
    fn rows() {
        let r = answers("2+2", &[], Vec::new);
        assert_eq!(split(&r[0]).map(|x| x.3), Some("copy:4"));
        let k = answers("kill note", &[], || vec![(10, "notepad.exe".into()), (11, "chrome.exe".into())]);
        assert_eq!(k.len(), 1);
        assert_eq!(split(&k[0]).map(|x| x.3), Some("kill:10"));
        let m = answers("wifi", &[Mod::Command { name: "Restart Wi-Fi".into(), cmd: "x".into() }], Vec::new);
        assert!(m.is_empty(), "\"wifi\" is not in \"restart wi-fi\"");
        let m = answers("wi-fi", &[Mod::Command { name: "Restart Wi-Fi".into(), cmd: "x".into() }], Vec::new);
        assert_eq!(split(&m[0]).map(|x| x.3), Some("run:x"));
        assert!(answers("редактор реестра", &[], Vec::new).iter().any(|r| split(r).is_some_and(|x| x.3 == "run:regedit")));
        assert_eq!(split(r"C:\a.txt"), None);
    }

    #[test]
    fn base_color_unit_utility_and_window_commands() {
        // Base conversion
        let hex = answers("0xff", &[], Vec::new);
        assert_eq!(split(&hex[0]).map(|x| x.3), Some("copy:255"));
        assert_eq!(split(&hex[1]).map(|x| x.3), Some("copy:0b11111111"));
        let to_hex = answers("hex 255", &[], Vec::new);
        assert_eq!(split(&to_hex[0]).map(|x| x.3), Some("copy:0xFF"));

        // Color conversion
        let col = answers("#1e90ff", &[], Vec::new);
        assert_eq!(split(&col[0]).map(|x| x.3), Some("copy:rgb(30, 144, 255)"));
        assert_eq!(split(&col[1]).map(|x| x.3), Some("copy:hsl(210, 100%, 56%)"));

        // Unit conversion
        assert_eq!(convert_unit("16gb to mb").map(|x| x.0), Some("16384 MB".into()));
        assert_eq!(convert_unit("0c to f").map(|x| x.0), Some("32 F".into()));
        assert_eq!(convert_unit("100c -> k").map(|x| x.0), Some("373.15 K".into()));

        // Timestamp & UUID
        assert_eq!(format_unix_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(format_unix_utc(1_700_000_000), "2023-11-14 22:13:20 UTC");
        let ts = answers("ts 1700000000000", &[], Vec::new);
        assert_eq!(split(&ts[0]).map(|x| x.3), Some("copy:2023-11-14 22:13:20 UTC"));
        let u = answers("uuid", &[], Vec::new);
        let u_val = split(&u[0]).unwrap().3.strip_prefix("copy:").unwrap();
        assert_eq!(u_val.len(), 36);
        assert_eq!(u_val.chars().nth(14), Some('4'));

        // Window switcher
        let w = answers_with("w code", &[], Vec::new, || vec![(101, "VS Code".into()), (202, "Notepad".into())]);
        assert_eq!(w.len(), 1);
        assert_eq!(split(&w[0]).map(|x| x.3), Some("focus:101"));
    }

    #[test]
    fn a_mod_cannot_forge_the_action() {
        let r = row("Calc\u{1}x\u{1}y\u{1}run:evil", "s\u{1}", "g", "copy:a\nb\u{1}");
        assert_eq!(split(&r), Some(("Calcxyrun:evil", "s", "g", "copy:a\nb")));
    }

    #[test]
    fn two_ideograph_localized_tool_queries() {
        use winrust_common::Lang;
        let simplified = "\u{7ec8}\u{7aef}";
        let traditional = "\u{7d42}\u{7aef}";
        let actions = |q: &str, lang| {
            answers_for_language(q, &[], Vec::new, lang, Vec::new).into_iter()
                .filter_map(|r| split(&r).map(|(title, _, _, action)| (title.to_owned(), action.to_owned())))
                .collect::<Vec<_>>()
        };
        assert!(actions(simplified, Lang::Zh).contains(&(format!("Windows {simplified}"), "run:wt".into())));
        assert!(actions(traditional, Lang::ZhTw).contains(&(format!("Windows {traditional}\u{6a5f}"), "run:wt".into())));
        let assert_top = |q: &str, lang, title: &str, action: &str| {
            assert_eq!(actions(q, lang).first(), Some(&(title.to_owned(), action.to_owned())), "query {q:?}");
        };
        assert_top("设置", Lang::Zh, "Windows 设置", "run:ms-settings:");
        assert_top("設定", Lang::ZhTw, "Windows 設定", "run:ms-settings:");
        assert_top("语言", Lang::Zh, "语言和区域", "run:ms-settings:regionlanguage");
        assert_top("語言", Lang::ZhTw, "語言與地區", "run:ms-settings:regionlanguage");
        assert_top("时区", Lang::Zh, "日期和时间、时区", "run:ms-settings:dateandtime");
        assert_top("時區", Lang::ZhTw, "日期與時間、時區", "run:ms-settings:dateandtime");
        assert_top("服务", Lang::Zh, "服务", "run:services.msc");
        assert_top("言語", Lang::Ja, "言語と地域", "run:ms-settings:regionlanguage");
        assert_top("電卓", Lang::Ja, "電卓", "run:calc");
        assert_top("time zone", Lang::En, "Date and time, time zone", "run:ms-settings:dateandtime");
        assert!(actions(simplified, Lang::En).is_empty(), "match labels in the active locale only");
        assert!(actions("시각", Lang::En).is_empty(), "this is not a general short-query expansion");
        assert!(actions("Ter", Lang::Zh).iter().any(|(_, action)| action == "run:wt"));
        assert!(actions("te", Lang::En).is_empty(), "do not expand short Latin queries");
        assert!(actions("\u{7ec8}", Lang::Zh).is_empty(), "ignore one-character prefixes");
        assert!(actions("\u{7ec8}a", Lang::Zh).is_empty(), "do not expand mixed short queries");
        let cmd = Mod::Command { name: simplified.into(), cmd: "sample-mod".into() };
        assert!(!answers_for_language(simplified, &[cmd], Vec::new, Lang::Zh, Vec::new).iter()
            .any(|r| split(r).is_some_and(|(_, _, _, action)| action == "run:sample-mod")));
    }

    #[test]
    fn store() {
        let acts = |q: &str| answers(q, &[], Vec::new).iter().filter_map(|r| split(r).map(|x| x.3.to_string())).collect::<Vec<_>>();
        assert_eq!(acts("mods")[0], "store");
        assert_eq!(acts("магазин")[0], "store");
        assert!(!acts("modem").contains(&"store".to_string()), "only the whole word opens the store");
        assert_eq!(store_act("moddel:v:a.rhai"), Some((false, true, "a.rhai")));
        assert_eq!(store_act("run:x"), None);
    }

    #[test]
    fn wrong_layout_matches_store_kill_and_tools() {
        let acts = |q: &str| answers_for_language(q, &[], || vec![(42, "firefox.exe".into())], winrust_common::Lang::En, Vec::new)
            .into_iter()
            .filter_map(|r| split(&r).map(|x| x.3.to_string()))
            .collect::<Vec<_>>();
        assert_eq!(acts("ьщвы").first().map(String::as_str), Some("store"));
        assert_eq!(acts("лшдд ашкуа"), vec!["kill:42".to_string()]);
        assert!(acts("сфдс").contains(&"run:calc".to_string()));
    }
}
