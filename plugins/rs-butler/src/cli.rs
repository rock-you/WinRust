//! The one-off commands: a pass that acts on nothing (`--once`), the state and the ledger's tail (`--status`), whether the
//! setup works (`--doctor`), the config (`--set`) and the rules (`--rules`). `--json` prints the same as one object.
use crate::{
    brain::{Brain, prompt::{Ask, Vitals}},
    detect::{Change, Detector, Finding, Kind, Level, Thresholds},
    evtlog::{self, Event},
    exec::now,
    history::{Point, Series, VolPoint},
    ledger, paths, procs, quant, report,
    rules::{self, ParseErr, Rule},
    sample::{self, Sampler, Volume},
    sched, state, text, trend,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

const WEEK: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

pub fn thresholds(cfg: &winrust_common::config::ButlerConfig) -> Thresholds {
    Thresholds { disk_warn_pct: cfg.disk_warn_pct, disk_crit_pct: cfg.disk_crit_pct, disk_min_free_mb: cfg.disk_min_free_mb, mem_warn_pct: cfg.mem_warn_pct, cpu_warn_pct: cfg.cpu_warn_pct }
}

/// What is on disk, read-only: a week of points with the baselines they make.
pub struct Look {
    pub cfg: winrust_common::config::ButlerConfig,
    pub hist: Series<Point>,
    pub vols: Series<VolPoint>,
    pub q_cpu: quant::Quant,
    pub q_net: quant::Quant,
    pub offset: i32,
}

pub fn look(cfg: winrust_common::config::ButlerConfig) -> Look {
    let hist = Series::open(&paths::history(), 10_080, b"BTLH", Point::encode, Point::decode, Point::minute, Point::lane).unwrap_or_else(|_| Series::empty(&paths::history(), 10_080, Point::encode, Point::minute, Point::lane));
    let vols = Series::open(&paths::volumes(), 20_160, b"BTLV", VolPoint::encode, VolPoint::decode, VolPoint::minute, VolPoint::lane).unwrap_or_else(|_| Series::empty(&paths::volumes(), 20_160, VolPoint::encode, VolPoint::minute, VolPoint::lane));
    let offset = sched::offset_secs();
    let (mut q_cpu, mut q_net) = (quant::Quant::new(), quant::Quant::new());
    for p in &hist.items {
        let b = quant::bucket(sched::local_minutes(p.minute as u64 * 60, offset));
        q_cpu.push(b, p.cpu as u16);
        q_net.push(b, (p.net_in_kb + p.net_out_kb).min(u16::MAX as u32) as u16);
    }
    Look { cfg, hist, vols, q_cpu, q_net, offset }
}

/// The machine now, as the butler would judge it: readings over a second, the findings, the errors of the last quarter of an hour.
pub struct Pass {
    pub sample: sample::Sample,
    pub drives: BTreeMap<char, Volume>,
    pub top_cpu: Vec<(String, f32)>,
    pub top_mem: Vec<(String, u32)>,
    pub events: Vec<Event>,
    pub to_full: BTreeMap<char, f64>,
    pub changes: Vec<Change>,
    pub vitals: Vitals,
    /// The last boot as the System log timed it, and the usual of its kind.
    pub boot: Option<(crate::boots::Boot, Option<u32>)>,
}

fn per_min(bytes: u64, dt: u16) -> u64 {
    if dt == 0 {
        return 0;
    }
    ((bytes as u128 * 60) / (1024 * dt as u128)).min(u32::MAX as u128) as u64
}

pub fn pass(look: &Look) -> Pass {
    let t = now();
    let bucket = quant::bucket(sched::local_minutes(t, look.offset));
    let mut sampler = Sampler::new();
    sampler.read(t);
    let snap1 = procs::snapshot(t);
    std::thread::sleep(Duration::from_millis(1100));
    let s = sampler.read(t + 2);
    let snap = procs::snapshot(t + 2);
    let rates = procs::diff(&snap1, &snap);
    let drives = sample::volumes();
    let mut vols = look.vols.clone();
    for (l, v) in &drives {
        vols.push(VolPoint { minute: (t / 60) as u32, letter: *l, free_mb: v.free_mb() });
    }
    let to_full = trend::to_full(&vols, &drives, look.cfg.disk_crit_pct);
    let events: Vec<Event> = evtlog::Tail::from_start().pull().into_iter().filter(|e| e.t.saturating_add(900) >= t).collect();
    let mut det = Detector::new(thresholds(&look.cfg));
    // the last quarter of an hour again, so every gauge's dwell has run on real readings
    for p in look.hist.since(900) {
        let (pt, b) = (p.minute as u64 * 60, quant::bucket(sched::local_minutes(p.minute as u64 * 60, look.offset)));
        det.minute(pt, p.cpu, p.cpu, p.mem, p.commit, &BTreeMap::new(), &BTreeMap::new(), &look.q_cpu, b, &[], &[]);
        det.net(pt, p.net_in_kb + p.net_out_kb, &look.q_net, b);
    }
    let (top_cpu, top_mem) = (procs::top_cpu(&rates, 4), procs::top_memory(&snap, 4));
    let boots = crate::boots::assemble(&evtlog::boot_marks());
    let boot = boots.last().map(|b| (b.clone(), crate::boots::usual(&boots, b.kind, b.t)));
    let p = Point { minute: (t / 60) as u32, cpu: s.cpu, mem: s.mem, commit: s.commit, net_in_kb: per_min(s.net_in, s.dt) as u32, net_out_kb: per_min(s.net_out, s.dt) as u32 };
    let drv: BTreeMap<char, (u32, u64, u8)> = drives.iter().map(|(l, v)| (*l, (v.free_mb(), v.total >> 20, v.pct_free()))).collect();
    let mut changes = det.minute(t, p.cpu, p.cpu, p.mem, p.commit, &drv, &to_full, &look.q_cpu, bucket, &top_cpu, &top_mem);
    changes.extend(det.net(t, p.net_in_kb + p.net_out_kb, &look.q_net, bucket));
    changes.extend(det.rates(t, &rates));
    changes.extend(events.iter().flat_map(|e| det.event(t, e)));
    let (day, minute) = sched::local(t, look.offset);
    let (y, m, d) = report::civil(day as u64);
    let vitals = Vitals::now(&format!("{y:04}-{m:02}-{d:02} {:02}:{:02} {}", minute / 60, minute % 60, WEEK[(report::weekday(day as u64) - 1) as usize]), 0)
        .cpu(p.cpu, p.cpu, look.q_cpu.p95(bucket).map(|q| q as u8), &top_cpu)
        .memory(p.mem, p.commit, s.mem_avail_mb, &top_mem)
        .drives(&drives, &to_full)
        .net(p.net_in_kb + p.net_out_kb, look.q_net.p95(bucket).map(|q| q as u32))
        .events(&events, 8)
        .boot(boot.as_ref().map(|(b, _)| b), boot.as_ref().and_then(|(_, u)| *u), boots.len());
    Pass { sample: s, drives, top_cpu, top_mem, events, to_full, changes, vitals, boot }
}

impl Pass {
    pub fn json(&self) -> Value {
        let s = &self.sample;
        json!({
            "t": s.t, "cpu": s.cpu, "mem": s.mem, "commit": s.commit, "mem_avail_mb": s.mem_avail_mb,
            "net_in_kb_per_min": per_min(s.net_in, s.dt), "net_out_kb_per_min": per_min(s.net_out, s.dt),
            "drives": self.drives.iter().map(|(l, v)| (l.to_string(), json!({"free_mb": v.free_mb(), "total_mb": v.total >> 20, "pct_free": v.pct_free(), "hours_to_crit": self.to_full.get(l)}))).collect::<BTreeMap<String, Value>>(),
            "top_cpu": self.top_cpu, "top_mem": self.top_mem,
            "events": self.events.iter().map(|e| json!({"t": e.t, "log": e.log, "provider": e.provider, "id": e.id, "level": e.level, "message": e.message, "data": e.data_line(200)})).collect::<Vec<_>>(),
            "findings": self.changes.iter().filter_map(|c| match c { Change::Raised(f) => Some(crate::exec::finding_json(f, "raised", s.t)), Change::Recovered { .. } => None }).collect::<Vec<_>>(),
            "boot": self.boot.as_ref().map(|(b, u)| json!({"at": b.t, "kind": b.kind.name(), "secs": b.secs, "usual": u})),
            "vitals": self.vitals.message(Ask::Diagnose, "English"),
        })
    }
}

fn gb(b: u64) -> String {
    format!("{:.1}", b as f64 / 1073741824.0)
}

fn list_pct(v: &[(String, f32)]) -> String {
    v.iter().map(|(n, p)| format!("{n} {p:.0}%")).collect::<Vec<_>>().join(", ")
}

fn list_mb(v: &[(String, u32)]) -> String {
    v.iter().map(|(n, m)| format!("{n} {m} MB")).collect::<Vec<_>>().join(", ")
}

pub fn once(json_out: bool, ask: bool) -> i32 {
    let cfg = winrust_common::config::load().butler;
    let pass = pass(&look(cfg.clone()));
    // `--ask`: what the model thinks of the machine now (a scheduled check's question)
    let answer = ask.then(|| Brain::new(cfg).ask(now(), crate::brain::prompt::SYSTEM, &pass.vitals.message(Ask::Check, winrust_common::lang().name())).map(|mut d| {
        d.tidy();
        d
    }));
    if json_out {
        let mut v = pass.json();
        if let Some(a) = &answer {
            v["ai"] = match a {
                Ok(d) => json!({"ok": true, "answer": d}),
                Err(e) => json!({"ok": false, "error": e}),
            };
        }
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
        return 0;
    }
    let s = &pass.sample;
    println!("{} · {t}  cpu {cpu}%  ram {mem}% (commit {commit}%)  net ↓{down} ↑{up} KB/min", text::title(), t = s.t, cpu = s.cpu, mem = s.mem, commit = s.commit, down = per_min(s.net_in, s.dt), up = per_min(s.net_out, s.dt));
    for (l, v) in &pass.drives {
        let trend = pass.to_full.get(l).map_or(String::new(), |h| format!("  — full in ~{h:.0} h"));
        println!("  {l}: {} / {} GB free ({}%){trend}", gb(v.free), gb(v.total), v.pct_free());
    }
    println!("  cpu: {}  |  mem: {}", list_pct(&pass.top_cpu), list_mb(&pass.top_mem));
    if let Some((b, usual)) = &pass.boot {
        let secs = b.secs.map_or_else(|| "?".to_string(), |s| s.to_string());
        let usual = usual.map_or_else(|| "?".to_string(), |u| u.to_string());
        println!("  {} ({}): {} s, {} {}", text::boot_label(), b.kind.name(), secs, text::usual_label(), usual);
    }
    let raised: Vec<&Finding> = pass.changes.iter().filter_map(|c| match c { Change::Raised(f) => Some(f), Change::Recovered { .. } => None }).collect();
    if raised.is_empty() && pass.events.is_empty() {
        println!("{}", text::nothing_to_report());
    }
    for f in raised {
        println!("  [{}] {} — {}", f.level.tag(), text::headline(f), text::detail(f));
    }
    for e in &pass.events {
        println!("  [{}] {} {} ({}): {}", text::event_label(), e.provider, e.id, e.level, e.message.chars().take(120).collect::<String>());
    }
    if let Some(a) = answer {
        print_answer(&a);
    }
    0
}

fn print_answer(a: &Result<crate::brain::prompt::Diag, String>) {
    match a {
        Ok(d) => {
            println!("AI [{}]: {}", d.severity, d.diagnosis);
            if !d.cause.is_empty() {
                println!("  {}", text::ai_cause(&d.cause));
            }
            if !d.advice.is_empty() {
                println!("  {}", text::ai_advice(&d.advice));
            }
            for p in &d.actions {
                println!("  {}", text::ai_proposes(&p.text()));
            }
        }
        Err(e) => println!("AI: {}", text::ai_failed(e)),
    }
}

/// A finding as the ledger wrote it.
pub fn finding_from(v: &Value) -> Option<Finding> {
    let kind = |k: &str| match k {
        "disk_free" => Some(Kind::DiskFree),
        "disk_trend" => Some(Kind::DiskTrend),
        "mem" => Some(Kind::Mem),
        "cpu" => Some(Kind::Cpu),
        "anomaly" => Some(Kind::Anomaly),
        "event" => Some(Kind::Event),
        "burst" => Some(Kind::Burst),
        "crash" => Some(Kind::Crash),
        "runaway" => Some(Kind::Runaway),
        "leak" => Some(Kind::Leak),
        "boot" => Some(Kind::Boot),
        _ => None,
    };
    let level = |l: &str| match l {
        "crit" => Level::Crit,
        "warn" => Level::Warn,
        "info" => Level::Info,
        _ => Level::Ok,
    };
    Some(Finding {
        kind: kind(v["kind"].as_str()?)?,
        key: v["key"].as_str()?.to_string(),
        level: level(v["level"].as_str()?),
        what: v["what"].as_str().unwrap_or("").to_string(),
        detail: v["detail"].as_object().map(|m| m.iter().map(|(k, x)| (k.clone(), x.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default(),
        quiet: v["quiet"].as_bool().unwrap_or(false),
    })
}

fn ai_line(ai: &Value) -> String {
    if ai["endpoint"].as_str().is_none_or(str::is_empty) {
        return text::ai_off().into();
    }
    let model = ai["model"].as_str().filter(|m| !m.is_empty()).unwrap_or("?");
    if ai["last_ok"].as_u64().is_some_and(|t| t > 0) {
        return format!("{} ({model})", text::ai_reachable());
    }
    format!("{}: {}", text::ai_unavailable(), ai["last_error"].as_str().unwrap_or("?"))
}

/// One ledger record in words.
pub fn record_line(v: &Value) -> String {
    match v["k"].as_str().unwrap_or("") {
        "finding" if v["id"] == "raised" => finding_from(v).map_or_else(|| v["what"].as_str().unwrap_or("").to_string(), |f| format!("[{}] {}", f.level.tag(), text::headline(&f))),
        "finding" => format!("{} ({})", text::back_to_normal(), v["key"].as_str().unwrap_or("")),
        "ai" if v["ok"].as_bool() == Some(true) => format!("AI [{}]: {} — {}", v["severity"].as_str().unwrap_or(""), v["diagnosis"].as_str().unwrap_or(""), v["advice"].as_str().unwrap_or("")),
        "ai" => format!("AI {}: {}", text::ai_unavailable(), v["error"].as_str().unwrap_or("")),
        "act" => format!("{} {} {}", text::did(), v["step"].as_str().unwrap_or(""), v["why"].as_str().unwrap_or("")),
        "event" => format!("{} {} {} — {}", text::event_label(), v["provider"].as_str().unwrap_or(""), v["id"], v["message"].as_str().unwrap_or("")),
        "boot" => format!("{} {}: {} s, {} {}", text::boot_label(), v["kind"].as_str().unwrap_or(""), v["secs"], text::usual_label(), v["usual"]),
        other => other.to_string(),
    }
}

pub fn status(n: usize, json_out: bool) -> i32 {
    let s = state::read(&paths::state()).unwrap_or(Value::Null);
    let tail = ledger::tail(&paths::ledger(), n);
    if json_out {
        println!("{}", serde_json::to_string_pretty(&json!({"state": s, "ledger": tail})).unwrap_or_default());
        return 0;
    }
    if s.is_null() {
        println!("{}", text::no_state());
    } else {
        let age = now().saturating_sub(s["t"].as_u64().unwrap_or(0));
        println!("{} · {}", text::title(), text::snapshot_age(age));
        let drives = s["drives"].as_object().map(|d| d.iter().map(|(l, v)| format!("{l}: {} MB ({}%)", v["free_mb"], v["pct_free"])).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        println!("  cpu {}%  ram {}%  commit {}%  {}", s["cpu"], s["mem"], s["commit"], drives);
        println!("  AI: {}", ai_line(&s["ai"]));
        let hot = s["levels"].as_object().map(|m| m.iter().filter(|(_, v)| v.as_str() != Some("ok")).map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        println!("  {}: {}", text::levels(), if hot.is_empty() { "ok".to_string() } else { hot });
    }
    for v in tail {
        println!("{}", record_line(&v));
    }
    0
}

pub fn doctor() -> i32 {
    let cfg = winrust_common::config::load().butler;
    let mut bad = 0;
    let say = |ok: Option<bool>, what: &str, detail: &str| println!("{}  {what}: {detail}", match ok { Some(true) => "ok  ", Some(false) => "FAIL", None => "off " });
    say(Some(cfg.enabled), "enabled", if cfg.enabled { "on" } else { "off" });
    let url = winrust_common::http::parse_url(&cfg.endpoint);
    say(Some(url.is_some()), "endpoint", &cfg.endpoint);
    bad += url.is_none() as i32;
    let brain = Brain::new(cfg.clone());
    let key = brain.key();
    let key_note = if !cfg.api_key.trim().is_empty() {
        " (key in the config)"
    } else if !cfg.api_key_file.trim().is_empty() {
        if key.is_empty() { " (key file unreadable)" } else { " (key from the file)" }
    } else {
        ""
    };
    match brain.model(now()) {
        Ok(m) if cfg.model.trim().is_empty() => say(Some(true), "model", &format!("{m}, the first the server lists{key_note}")),
        Ok(m) => say(Some(true), "model", &format!("{m}{key_note}")),
        Err(e) => say(None, "model", &format!("server not answering: {e}{key_note}")),
    }
    say(Some(true), "ask_ai", &cfg.ask_ai);
    say(Some(true), "auto_clean", &cfg.auto_clean);
    let system = evtlog::query("System", "*", 1);
    say(Some(system.len() == 1), "event log", if system.is_empty() { "the System channel cannot be read" } else { "System and Application, errors and critical" });
    let marks = evtlog::boot_marks();
    say(Some(!marks.is_empty()), "boot marks", if marks.is_empty() { "no Kernel-General 12, Kernel-Boot 27 or Winlogon 7001 in the System channel" } else { "boot times are read from the System channel (the Diagnostics-Performance log needs an administrator)" });
    let probe = paths::dir().join("doctor.tmp");
    let writable = std::fs::create_dir_all(paths::dir()).and_then(|_| std::fs::write(&probe, b"")).and_then(|_| std::fs::remove_file(&probe));
    say(Some(writable.is_ok()), "data folder", &paths::dir().display().to_string());
    bad += writable.is_err() as i32;
    let cleaner = crate::act::clean::cleaner();
    let note = match (&cleaner, winrust_common::proc::elevated()) {
        (Some(p), true) => format!("{} (usable: this process is elevated)", p.display()),
        (Some(p), false) => format!("{} (needs an elevated butler; %TEMP% is cleaned directly otherwise)", p.display()),
        (None, _) => "rs-du.exe not found: the butler cleans %TEMP% itself".to_string(),
    };
    say(cleaner.as_ref().map(|_| true), "disk cleaner", &note);
    let (rules, errs) = std::fs::read_to_string(paths::rules()).map(|t| rules::parse(&t)).unwrap_or_default();
    say(Some(true), "rules", &format!("{} rule(s){}", rules.len(), if errs.is_empty() { String::new() } else { format!(", {} with a mistake", errs.len()) }));
    for e in &errs {
        println!("      {}: {}", e.line, text::rule_error(e));
    }
    let running = crate::run::take_instance().is_none();
    say(Some(true), "resident", if running { "running" } else { "not running (its logon task starts it)" });
    if bad > 0 { 1 } else { 0 }
}

/// The keys of the `butler` section of config.json, and their values.
fn parsed<T: std::str::FromStr>(v: &str, to: &mut T) -> bool {
    v.trim().parse().map(|x| *to = x).is_ok()
}

fn set_one(b: &mut winrust_common::config::ButlerConfig, k: &str, v: &str) -> bool {
    let one_of = |list: &[&str]| list.contains(&v);
    match k {
        "enabled" => parsed(v, &mut b.enabled),
        "toast" => parsed(v, &mut b.toast),
        "endpoint" => {
            if winrust_common::http::parse_url(v).is_none() {
                return false;
            }
            b.endpoint = v.to_string();
            true
        }
        "model" => {
            b.model = v.to_string();
            true
        }
        "api_key" => {
            b.api_key = v.to_string();
            true
        }
        "api_key_file" => {
            b.api_key_file = v.to_string();
            true
        }
        "ask_ai" if one_of(&["off", "warn", "all"]) => {
            b.ask_ai = v.to_string();
            true
        }
        "auto_clean" if one_of(&["off", "lowdisk", "always"]) => {
            b.auto_clean = v.to_string();
            true
        }
        "disk_warn_pct" => parsed(v, &mut b.disk_warn_pct),
        "disk_crit_pct" => parsed(v, &mut b.disk_crit_pct),
        "disk_min_free_mb" => parsed(v, &mut b.disk_min_free_mb),
        "mem_warn_pct" => parsed(v, &mut b.mem_warn_pct),
        "cpu_warn_pct" => parsed(v, &mut b.cpu_warn_pct),
        _ => false,
    }
}

pub fn set(pairs: &[String]) -> i32 {
    let mut cfg = winrust_common::config::load();
    let mut bad = 0;
    for pair in pairs {
        let Some((k, v)) = pair.split_once('=') else {
            eprintln!("{} {pair}", text::set_usage());
            bad += 1;
            continue;
        };
        if !set_one(&mut cfg.butler, k.trim(), v.trim()) {
            eprintln!("{} {k}", text::set_unknown());
            bad += 1;
        }
    }
    if bad > 0 {
        return 2;
    }
    match winrust_common::config::save(&cfg) {
        Ok(()) => {
            println!("{}", serde_json::to_string_pretty(&cfg.butler).unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("config.json: {e}");
            1
        }
    }
}

pub fn show_rules(check_only: bool) -> i32 {
    let path = paths::rules();
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("{}  ({})", text::no_rules(), path.display());
        return 0;
    };
    let (rules, errs): (Vec<Rule>, Vec<ParseErr>) = rules::parse(&text);
    if check_only {
        for e in &errs {
            println!("{}: {}", e.line, text::rule_error(e));
        }
        return if errs.is_empty() { 0 } else { 1 };
    }
    for r in &rules {
        println!("{:>4}  {}", r.line, r.describe());
    }
    for e in &errs {
        println!("{:>4}  ? {}", e.line, text::rule_error(e));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_keys_are_checked() {
        let mut b = winrust_common::config::ButlerConfig::default();
        assert!(set_one(&mut b, "endpoint", "http://127.0.0.1:8080/v1/chat/completions"));
        assert!(!set_one(&mut b, "endpoint", "nope"));
        assert!(set_one(&mut b, "ask_ai", "all") && !set_one(&mut b, "ask_ai", "maybe"));
        assert!(set_one(&mut b, "disk_warn_pct", "15") && !set_one(&mut b, "disk_warn_pct", "300"));
        assert!(set_one(&mut b, "toast", "false") && !b.toast);
        assert!(!set_one(&mut b, "colour", "red"));
        assert_eq!((b.ask_ai.as_str(), b.disk_warn_pct), ("all", 15));
    }

    #[test]
    fn a_ledger_record_is_worded() {
        let v = json!({"k": "finding", "id": "raised", "kind": "disk_free", "key": "disk_free:C", "level": "warn", "what": "x", "detail": {"free_mb": "9000", "total_mb": "100000", "pct_free": "9"}});
        assert_eq!(record_line(&v), "[warn] Диск C: заканчивается место");
        assert_eq!(record_line(&json!({"k": "ai", "ok": true, "severity": "warn", "diagnosis": "a", "advice": "b"})), "AI [warn]: a — b");
        assert_eq!(record_line(&json!({"k": "finding", "id": "recovered", "key": "mem"})), "Снова в порядке (mem)");
        assert!(finding_from(&v).is_some());
    }

    #[test]
    fn the_rates_are_per_minute() {
        assert_eq!((per_min(1 << 20, 60), per_min(1 << 20, 10), per_min(1 << 20, 0)), (1024, 6144, 0));
    }
}
