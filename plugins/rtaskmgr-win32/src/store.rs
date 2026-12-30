//! Настройки, правила и история в %APPDATA%\rtaskmgr (обычные текстовые файлы).
use winrust_common::user_fs;
use std::{collections::HashMap, fs, io::Write, path::PathBuf};

/// Версия раскладки боковой панели, записанная в settings.ini как `nav=`. Файл без `nav=`
/// написан раскладкой 1, где «Подключения» стояли последними — при чтении номер открытой
/// страницы переводится на новую раскладку (см. `parse`).
pub const NAV_VER: u32 = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RuleAct {
    Lower,        // понизить приоритет
    Notify,       // только уведомить
    SetPrio(u32), // постоянный приоритет при запуске
    Efficiency,   // постоянный режим эффективности при запуске
    AffinityHalf, // постоянная привязка к половине ядер при запуске
}

impl RuleAct {
    pub fn is_persistent(self) -> bool {
        matches!(self, RuleAct::SetPrio(_) | RuleAct::Efficiency | RuleAct::AffinityHalf)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Rule {
    pub proc: String, // имя процесса в нижнем регистре
    pub cpu: f32,     // порог, % от всех ядер
    pub secs: u32,    // сколько секунд подряд выше порога
    pub act: RuleAct,
    pub hits: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub view: usize,
    pub sort: usize,
    pub desc: bool,
    pub pos: (i32, i32),
    pub size: (u32, u32),
    pub to_tray: bool,
    pub tray_asked: bool, // the first close asked "tray or quit?"; until then closing quits, like the stock one
    pub theme: u8, // 0 светлая, 1 тёмная, 2 как в системе
    pub etw: bool, // сеть по процессам (нужен администратор), по умолчанию включено
    pub gpu_temp_always: bool, // читать температуру GPU и вне страницы GPU (может будить видеокарту ноутбука)
    pub hide_system: bool,
    pub details_panel: bool,
    pub tree_view: bool,
    /// Страница «Производительность», ЦП: 0 — общая загрузка, 1 — логические процессоры, 2 — узлы NUMA.
    pub cpu_graph: u8,
    pub kernel_times: bool, // показывать время ядра тёмным слоем под графиком
    pub summary: bool,      // сводка графиков: только графики, без списка слева и чисел
    /// Частота обновления: 0 — высокая (0,5 с), 1 — обычная (1 с), 2 — низкая (4 с), 3 — приостановлено.
    pub speed: u8,
    /// Ширины колонок, заданные перетаскиванием: номер страницы → ширины по колонкам (логические px).
    /// Нет записи или 0 — ширина по умолчанию из `columns()`.
    pub colw: HashMap<usize, Vec<f64>>,
    /// GPU adapter names hidden from the Performance page (exact case-insensitive match).
    #[allow(dead_code)]
    pub hide_gpu: Vec<String>,
    /// Hide known virtual/indirect display adapters automatically from the Performance page.
    #[allow(dead_code)]
    pub hide_virtual_gpu: bool,
    pub rules: Vec<Rule>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { view: 0, sort: 2, desc: true, pos: (150, 60), size: (1000, 740), to_tray: false, tray_asked: false, theme: 2, etw: false, gpu_temp_always: false, hide_system: false, details_panel: true, tree_view: false, cpu_graph: 0, kernel_times: false, summary: false, speed: 1, colw: HashMap::new(), hide_gpu: vec![], hide_virtual_gpu: false, rules: vec![] }
    }
}

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("rtaskmgr")
}

pub fn render(s: &Settings) -> String {
    let mut t = format!(
        "nav={}\nview={}\npsort={}\ndesc={}\nx={}\ny={}\nw={}\nh={}\nto_tray={}\ntray_asked={}\ntheme={}\nnetproc={}\ngputemp={}\nhidesys={}\npanel={}\ntree={}\ncpugraph={}\nkerneltimes={}\nsummary={}\nspeed={}\nhide_virtual_gpu={}\n",
        NAV_VER, s.view, s.sort, s.desc as u8, s.pos.0, s.pos.1, s.size.0, s.size.1, s.to_tray as u8, s.tray_asked as u8, s.theme, s.etw as u8, s.gpu_temp_always as u8, s.hide_system as u8, s.details_panel as u8, s.tree_view as u8, s.cpu_graph, s.kernel_times as u8, s.summary as u8, s.speed, s.hide_virtual_gpu as u8
    );
    for name in &s.hide_gpu {
        let clean = name.trim().replace(['\r', '\n'], "");
        if !clean.is_empty() {
            t += &format!("hide_gpu={clean}\n");
        }
    }
    for r in &s.rules {
        let act = match r.act {
            RuleAct::Lower => "lower".to_string(),
            RuleAct::Notify => "notify".to_string(),
            RuleAct::SetPrio(c) => format!("prio:{c}"),
            RuleAct::Efficiency => "eco".to_string(),
            RuleAct::AffinityHalf => "half".to_string(),
        };
        t += &format!("rule={}|{}|{}|{}|{}\n", r.proc, r.cpu, r.secs, act, r.hits);
    }
    let mut pages: Vec<usize> = s.colw.keys().copied().collect();
    pages.sort_unstable();
    for p in pages {
        let ws: Vec<String> = s.colw[&p].iter().map(|w| format!("{w:.0}")).collect();
        t += &format!("colw={p}:{}\n", ws.join(","));
    }
    t
}

pub fn parse(text: &str) -> Settings {
    let mut s = Settings::default();
    let mut nav = 1u32; // файл без `nav=` написан старой раскладкой
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            "nav" => nav = v.parse().unwrap_or(1),
            "view" => s.view = v.parse().unwrap_or(s.view),
            "psort" => s.sort = v.parse().unwrap_or(s.sort), // «sort» из версии v1 имел другой смысл — не читаем
            "desc" => s.desc = v == "1",
            "x" => s.pos.0 = v.parse().unwrap_or(s.pos.0),
            "y" => s.pos.1 = v.parse().unwrap_or(s.pos.1),
            "w" => s.size.0 = v.parse().unwrap_or(s.size.0),
            "h" => s.size.1 = v.parse().unwrap_or(s.size.1),
            "to_tray" => s.to_tray = v == "1",
            "tray_asked" => s.tray_asked = v == "1",
            "theme" => s.theme = v.parse().unwrap_or(2).min(2),
            "netproc" => s.etw = v == "1",
            "gputemp" => s.gpu_temp_always = v == "1",
            "hidesys" => s.hide_system = v == "1",
            "panel" => s.details_panel = v == "1",
            "tree" => s.tree_view = v == "1",
            "cpugraph" => s.cpu_graph = v.parse().unwrap_or(0).min(2),
            "kerneltimes" => s.kernel_times = v == "1",
            "summary" => s.summary = v == "1",
            "speed" => s.speed = v.parse().unwrap_or(1).min(3),
            "hide_virtual_gpu" => s.hide_virtual_gpu = v == "1",
            "hide_gpu" => {
                for name in crate::gpu::filter::parse_hide_gpu_value(v) {
                    crate::gpu::filter::add_hidden_name(&mut s.hide_gpu, &name);
                }
            }
            "colw" => {
                // «страница:ширина,ширина,...»
                if let Some((p, ws)) = v.split_once(':') {
                    if let Ok(p) = p.parse::<usize>() {
                        let w: Vec<f64> = ws.split(',').map(|x| x.parse().ok().filter(|w| (0.0..=10_000.0).contains(w)).unwrap_or(0.0)).collect();
                        if w.iter().any(|w| *w > 0.0) {
                            s.colw.insert(p, w);
                        }
                    }
                }
            }
            "rule" => {
                let p: Vec<&str> = v.split('|').collect();
                // the fork's rule format (no trailing enable flag): upstream's "disable a rule" switch is not ported
                if let [name, cpu, secs, act, hits] = p[..]
                    && let (Ok(cpu), Ok(secs)) = (cpu.parse::<f32>(), secs.parse()) {
                    if !cpu.is_finite() || cpu < 0.0 || name.trim().is_empty() {
                        continue; // a rule that never holds, or always: ignored, as upstream does
                    }
                        let parsed_act = match act {
                            "lower" => Some(RuleAct::Lower),
                            "notify" => Some(RuleAct::Notify),
                            "eco" => Some(RuleAct::Efficiency),
                            "half" => Some(RuleAct::AffinityHalf),
                            _ => act
                                .strip_prefix("prio:")
                                .and_then(|c| c.parse::<u32>().ok())
                                .filter(|c| matches!(c, 0x40 | 0x4000 | 0x20 | 0x8000 | 0x80))
                                .map(RuleAct::SetPrio),
                        };
                        if let Some(act) = parsed_act {
                            s.rules.push(Rule {
                                proc: name.to_string(),
                                cpu,
                                secs,
                                act,
                                hits: hits.parse().unwrap_or(0),
                            });
                        }
                    }
            }
            _ => {}
        }
    }
    // раскладка 1 держала «Подключения» последними (номер 11); теперь они сразу после «Подробностей» (номер 6),
    // а Services…Boost съехали на один вниз. `colw` ключуется номером страницы-enum и переезда не заметил.
    if nav < 2 {
        s.view = match s.view {
            11 => 6,
            6..=10 => s.view + 1,
            _ => s.view,
        };
    }
    // защита от мусора в файле: окно не должно быть крошечным или улетать за экран
    s.size = (s.size.0.clamp(640, 4000), s.size.1.clamp(480, 3000));
    s.pos = (s.pos.0.clamp(-16000, 16000), s.pos.1.clamp(-16000, 16000));
    s
}

pub fn load() -> Settings {
    fs::read_to_string(dir().join("settings.ini")).map(|t| parse(&t)).unwrap_or_default()
}

pub fn save(s: &Settings) {
    let _ = fs::create_dir_all(dir());
    let _ = user_fs::write_atomic(dir().join("settings.ini"), render(s));
}

// ---------- история: одна строка в минуту, поля через ';' ----------
fn hist_path() -> PathBuf {
    dir().join("history.csv")
}

pub fn append_history(line: &str) {
    let _ = user_fs::create_dir_all(dir());
    if let Ok(mut f) = user_fs::append(hist_path()) {
        let _ = writeln!(f, "{line}");
    }
}

/// Writes a history line on a single background worker so the UI thread never blocks on `%APPDATA%` I/O.
#[allow(dead_code)]
pub fn append_history_async(line: String) {
    use std::sync::{OnceLock, mpsc};
    static TX: OnceLock<mpsc::Sender<String>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<String>();
        let _ = std::thread::Builder::new().name("rtaskmgr-history".into()).spawn(move || {
            for entry in rx {
                append_history(&entry);
            }
        });
        tx
    });
    let _ = tx.send(line);
}

/// Оставляет в файле последние `max` строк (≈ 7 суток при max = 10080).
pub fn trim_history(max: usize) {
    let Ok(t) = fs::read_to_string(hist_path()) else { return };
    let lines: Vec<&str> = t.lines().collect();
    if lines.len() > max {
        let _ = fs::write(hist_path(), lines[lines.len() - max..].join("\n") + "\n");
    }
}

/// Последние `limit` записей, новые сверху.
pub fn read_history(limit: usize) -> Vec<Vec<String>> {
    let t = fs::read_to_string(hist_path()).unwrap_or_default();
    t.lines().rev().take(limit).map(|l| l.split(';').map(str::to_string).collect()).filter(|r: &Vec<String>| r.len() >= 6).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip() {
        let mut s = Settings::default();
        s.view = 3;
        s.sort = 5;
        s.theme = 1;
        s.etw = false;
        s.gpu_temp_always = true;
        s.hide_system = true;
        s.details_panel = false;
        s.tree_view = true;
        s.desc = false;
        s.to_tray = true;
        s.tray_asked = true;
        s.rules.push(Rule { proc: "chrome.exe".into(), cpu: 50.0, secs: 60, act: RuleAct::Lower, hits: 2 });
        s.rules.push(Rule { proc: "code.exe".into(), cpu: 0.0, secs: 0, act: RuleAct::SetPrio(0x4000), hits: 5 });
        s.rules.push(Rule { proc: "updater.exe".into(), cpu: 0.0, secs: 0, act: RuleAct::Efficiency, hits: 1 });
        s.rules.push(Rule { proc: "build.exe".into(), cpu: 0.0, secs: 0, act: RuleAct::AffinityHalf, hits: 3 });
        s.colw.insert(0, vec![300.0, 120.0, 0.0]);
        s.colw.insert(3, vec![90.0]);
        s.hide_virtual_gpu = true;
        s.hide_gpu = vec!["GameViewer Virtual Display Adapter".into(), "Microsoft Remote Display Adapter".into()];
        assert_eq!(parse(&render(&s)), s);
    }

    #[test]
    fn hide_gpu_parses_repeated_and_delimited_entries_and_preserves_other_settings() {
        let ini = "view=2\ntheme=1\nhide_virtual_gpu=1\nhide_gpu=GameViewer Virtual Display Adapter\nhide_gpu=gameviewer virtual display adapter|Microsoft Remote Display Adapter; Parsec Virtual Display Adapter\n";
        let s = parse(ini);
        assert_eq!(s.view, 2);
        assert_eq!(s.theme, 1);
        assert!(s.hide_virtual_gpu);
        assert_eq!(
            s.hide_gpu,
            [
                "GameViewer Virtual Display Adapter",
                "Microsoft Remote Display Adapter",
                "Parsec Virtual Display Adapter",
            ]
        );
        assert_eq!(parse(&render(&s)), s);
    }

    #[test]
    fn a_position_left_of_and_above_the_main_monitor_survives() {
        let s = Settings { pos: (-1700, -900), ..Default::default() };
        assert_eq!(parse(&render(&s)), s);
    }

    #[test]
    fn garbage_is_clamped_and_ignored() {
        let s = parse("w=1\nh=99999\nx=-99999\nrule=bad\nnonsense\nview=abc");
        assert_eq!(s.size, (640, 3000));
        assert_eq!(s.pos.0, -16000);
        assert!(s.rules.is_empty());
        assert_eq!(s.view, 0);
        let s = parse("rule=a|NaN|5|lower|0\nrule=b|-1|5|lower|0\nrule=c|inf|5|lower|0\nrule=d|0|5|lower|0\ncolw=1:80,NaN,inf,-5,90");
        assert_eq!(s.rules.iter().map(|r| r.proc.as_str()).collect::<Vec<_>>(), ["d"]);
        assert_eq!(s.colw[&1], [80.0, 0.0, 0.0, 0.0, 90.0]);
    }

    #[test]
    fn nav1_view_migrates_to_nav2_layout() {
        // старая раскладка: Connections = 11, Services…Boost = 6…10
        assert_eq!(parse("view=11").view, 6, "Connections moved after Details");
        assert_eq!(parse("view=6").view, 7);
        assert_eq!(parse("view=10").view, 11);
        assert_eq!(parse("view=5").view, 5, "Everything before Details stays put");
        // новая раскладка (nav=2) читается как написано
        assert_eq!(parse("nav=2\nview=6").view, 6);
        assert_eq!(parse("nav=2\nview=11").view, 11);
        // цикл записи и чтения: ни один номер не мигрирует дважды
        for v in 0..12 {
            let s = Settings { view: v, ..Settings::default() };
            assert_eq!(parse(&render(&s)).view, v);
        }
    }
}
