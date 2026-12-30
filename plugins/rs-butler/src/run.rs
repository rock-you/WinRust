//! The resident butler: the vitals every ten seconds, the verdicts, the processes and the logs every minute, the history and
//! the rules every five. Slow work (the model, the cleaner) runs on threads (`exec`). One process per session.
use crate::{
    boots,
    brain::{Brain, prompt::Vitals},
    detect::{Change, Detector, Kind, Thresholds},
    evtlog::{self, Event},
    exec::{Exec, now},
    history::{Acc, Point, Series, VolPoint},
    ledger::Ledger,
    paths, procs, quant, report,
    rules::{self, ParseErr, Rule, Step, Trigger},
    sample::{self, Sampler, Volume},
    sched, state, text, trend,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, HANDLE},
    System::Threading::{
        CreateMutexW, GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
    },
};

pub const TICK: u64 = 10;
const POINTS: usize = 7 * 1440;
const DRIVE_POINTS: usize = 14 * 1440;
/// The daily review, unless the rules file schedules one of its own.
pub const REVIEW_AT: (u8, u8) = (3, 30);
/// How long a drive waits between two cleanups the butler starts by itself.
const CLEAN_EVERY: u64 = 24 * 3600;
const WEEK: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

pub fn thresholds(cfg: &winrust_common::config::ButlerConfig) -> Thresholds {
    Thresholds { disk_warn_pct: cfg.disk_warn_pct, disk_crit_pct: cfg.disk_crit_pct, disk_min_free_mb: cfg.disk_min_free_mb, mem_warn_pct: cfg.mem_warn_pct, cpu_warn_pct: cfg.cpu_warn_pct }
}

/// One copy per session: the mutex is held until the process ends. None when another copy holds it.
pub(crate) fn take_instance() -> Option<HANDLE> {
    take_mutex("Local\\WinRust.Butler")
}

fn take_mutex(name: &str) -> Option<HANDLE> {
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if h.is_null() || unsafe { windows_sys::Win32::Foundation::GetLastError() } == ERROR_ALREADY_EXISTS {
        if !h.is_null() {
            unsafe { CloseHandle(h) };
        }
        return None;
    }
    Some(h)
}

/// Background work: the scheduler may run it on the efficient cores.
fn run_calmly() {
    let s = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED, StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED };
    unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&s as *const PROCESS_POWER_THROTTLING_STATE).cast(), size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32) };
}

struct App {
    exec: Exec,
    sampler: Sampler,
    acc: Acc,
    hist: Series<Point>,
    vols: Series<VolPoint>,
    q_cpu: quant::Quant,
    q_net: quant::Quant,
    det: Detector,
    tail: evtlog::Tail,
    offset: i32,
    boot: u64,
    last_snap: Option<procs::Snapshot>,
    recent: VecDeque<Event>,
    day: report::Day,
    cpu_today: HashMap<String, f32>,
    mem_peak: HashMap<String, u32>,
    rules: Vec<Rule>,
    rule_errors: Vec<ParseErr>,
    rules_stamp: Option<SystemTime>,
    timers: Vec<Option<sched::Timer>>,
    last_clean: BTreeMap<char, u64>,
    /// The boots the state file remembered and the marks added since.
    boots: Vec<boots::Boot>,
    /// 1 once at start, 2 after the minute's second look.
    boot_checks: u8,
}

impl App {
    fn open(cfg: winrust_common::config::ButlerConfig) -> Result<App, String> {
        std::fs::create_dir_all(paths::dir()).map_err(|e| e.to_string())?;
        let ledger = Arc::new(Mutex::new(Ledger::open(&paths::ledger()).map_err(|e| e.to_string())?));
        let exec = Exec { ledger, brain: Arc::new(Brain::new(cfg.clone())), toast: cfg.toast, ask: cfg.ask_ai.clone() };
        let hist = Series::open(&paths::history(), POINTS, b"BTLH", Point::encode, Point::decode, Point::minute, Point::lane).map_err(|e| e.to_string())?;
        let vols = Series::open(&paths::volumes(), DRIVE_POINTS, b"BTLV", VolPoint::encode, VolPoint::decode, VolPoint::minute, VolPoint::lane).map_err(|e| e.to_string())?;
        let (offset, mut q_cpu, mut q_net) = (sched::offset_secs(), quant::Quant::new(), quant::Quant::new());
        for p in &hist.items {
            let b = quant::bucket(sched::local_minutes(p.minute as u64 * 60, offset));
            q_cpu.push(b, p.cpu as u16);
            q_net.push(b, (p.net_in_kb + p.net_out_kb).min(u16::MAX as u32) as u16);
        }
        let boot = now().saturating_sub(unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000);
        let mut app = App {
            exec,
            sampler: Sampler::new(),
            acc: Acc::default(),
            hist,
            vols,
            q_cpu,
            q_net,
            det: Detector::new(thresholds(&cfg)),
            tail: evtlog::Tail::from_now(),
            offset,
            boot,
            last_snap: None,
            recent: VecDeque::new(),
            day: report::Day::default(),
            cpu_today: HashMap::new(),
            mem_peak: HashMap::new(),
            rules: Vec::new(),
            rule_errors: Vec::new(),
            rules_stamp: None,
            timers: Vec::new(),
            last_clean: BTreeMap::new(),
            boots: Vec::new(),
            boot_checks: 0,
        };
        app.boots = state::read(&paths::state()).and_then(|s| serde_json::from_value::<Vec<boots::Boot>>(s["boots"].clone()).ok()).unwrap_or_default();
        app.load_rules(now());
        app.check_boot();
        Ok(app)
    }

    /// The rules file, written from its template when there is none yet; the review is scheduled when nobody did.
    fn load_rules(&mut self, t: u64) {
        let path = paths::rules();
        let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if stamp.is_some() && stamp == self.rules_stamp {
            return;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => {
                let _ = std::fs::write(&path, rules::TEMPLATE);
                rules::TEMPLATE.to_string()
            }
        };
        let (mut rules, errs) = rules::parse(&text);
        if !rules.iter().any(|r| r.steps.iter().any(crate::exec::is_review)) {
            rules.push(Rule { line: 0, trigger: Trigger::At(REVIEW_AT.0, REVIEW_AT.1), steps: vec![Step::Review] });
        }
        for e in &errs {
            self.exec.record(json!({"t": t, "k": "rule_error", "line": e.line, "message": text::rule_error(e)}));
        }
        self.timers = rules.iter().map(|r| sched::Timer::new(r.trigger, t)).collect();
        // what the state remembers of the clocks: a restart the same day keeps an `at` rule done
        let days = state::read(&paths::state()).and_then(|s| s["last_days"].as_object().cloned()).unwrap_or_default();
        for (r, tm) in rules.iter().zip(self.timers.iter_mut()) {
            if let Some(timer) = tm.as_mut().filter(|timer| timer.day().is_some()) {
                if let Some(d) = days.get(&r.line.to_string()).and_then(serde_json::Value::as_u64) {
                    timer.set_day(d as u32);
                }
            }
        }
        self.rules_stamp = stamp.or_else(|| std::fs::metadata(&path).and_then(|m| m.modified()).ok());
        self.rule_errors = errs;
        self.rules = rules;
    }

    fn tick(&mut self, t: u64) {
        let s = self.sampler.read(t);
        self.acc.push(&s);
    }

    fn slow(&mut self, t: u64) {
        if let Err(e) = self.hist.flush(b"BTLH") {
            self.exec.record(json!({"t": t, "k": "error", "what": "history", "line": e.to_string()}));
        }
        if let Err(e) = self.vols.flush(b"BTLV") {
            self.exec.record(json!({"t": t, "k": "error", "what": "drives", "line": e.to_string()}));
        }
        self.offset = sched::offset_secs();
        self.load_rules(t);
    }

    /// The machine in words, for the model and the state.
    fn vitals(&self, p: &Point, mean_10m: u8, drives: &BTreeMap<char, Volume>, to_full: &BTreeMap<char, f64>, top_cpu: &[(String, f32)], top_mem: &[(String, u32)], bucket: usize) -> Vitals {
        let t = now();
        let (day, minute) = sched::local(t, self.offset);
        let (y, m, d) = report::civil(day as u64);
        let local_date = format!("{y:04}-{m:02}-{d:02} {:02}:{:02} {}", minute / 60, minute % 60, WEEK[(report::weekday(day as u64) - 1) as usize]);
        let up_h = t.saturating_sub(self.boot) / 3600;
        Vitals::now(&local_date, up_h)
            .cpu(p.cpu, mean_10m, self.q_cpu.p95(bucket).map(|q| q as u8), top_cpu)
            .memory(p.mem, p.commit, self.acc.avail_mb, top_mem)
            .drives(drives, to_full)
            .net(p.net_in_kb + p.net_out_kb, self.q_net.p95(bucket).map(|q| q as u32))
            .events(&self.recent.iter().rev().take(8).rev().cloned().collect::<Vec<_>>(), 8)
            .boot(self.boots.last(), self.boots.last().and_then(|b| boots::usual(&self.boots, b.kind, b.t)), self.boots.len())
    }

    /// The boot's marks once at start and once a minute later (the logon may be logged after the first look): a new boot
    /// goes into the state, and a slow one to the ledger, a toast and the model.
    fn check_boot(&mut self) {
        self.boot_checks += 1;
        let fresh = boots::assemble(&evtlog::boot_marks());
        let Some(changed) = boots::update(&mut self.boots, &fresh) else { return };
        let t = now();
        self.exec.record(json!({"t": t, "k": "boot", "at": changed.0.t, "kind": changed.0.kind.name(), "secs": changed.0.secs, "usual": changed.1}));
        let Some((secs, usual)) = boots::slow(&changed) else { return };
        let finding = crate::detect::Finding {
            kind: Kind::Boot,
            key: "boot".into(),
            level: crate::detect::Level::Warn,
            what: format!("the last boot ({} at {}) took {secs} s to reach the first logon; usually {usual}", changed.0.kind.name(), changed.0.t),
            detail: vec![("secs".into(), secs.to_string()), ("usual".into(), usual.to_string()), ("kind".into(), changed.0.kind.name().into())],
            quiet: false,
        };
        let (day, _) = sched::local(t, self.offset);
        let (y, m, d) = report::civil(day as u64);
        let up_h = t.saturating_sub(self.boot) / 3600;
        let vitals = Vitals::now(&format!("{y:04}-{m:02}-{d:02}"), up_h).boot(Some(&changed.0), changed.1, self.boots.len()).finding(&finding);
        self.exec.raised(&finding, t, &vitals, winrust_common::quiet::on());
    }

    fn minute(&mut self, t: u64) {
        if self.boot_checks == 1 {
            self.check_boot();
        }
        let cfg = winrust_common::config::load().butler;
        self.exec.toast = cfg.toast;
        self.exec.ask = cfg.ask_ai.clone();
        self.det.th = thresholds(&cfg);
        let minute = (t / 60) as u32;
        let p = self.acc.point(minute).or(self.hist.last()).unwrap_or(Point { minute, ..Default::default() });
        let bucket = quant::bucket(sched::local_minutes(t, self.offset));
        if self.acc.point(minute).is_some() && self.hist.last().is_none_or(|l| l.minute < minute) {
            self.q_cpu.push(bucket, p.cpu as u16);
            self.q_net.push(bucket, (p.net_in_kb + p.net_out_kb).min(u16::MAX as u32) as u16);
            self.hist.push(p);
        }
        let drives = sample::volumes();
        for (l, v) in &drives {
            self.vols.push(VolPoint { minute, letter: *l, free_mb: v.free_mb() });
        }
        let snap = procs::snapshot(t);
        let rates = match &self.last_snap {
            Some(old) if t.saturating_sub(old.t) >= 20 => procs::diff(old, &snap),
            _ => Vec::new(),
        };
        self.last_snap = Some(snap);
        let events = self.tail.pull();
        for e in &events {
            self.exec.record(json!({"t": e.t, "k": "event", "log": e.log, "provider": e.provider, "id": e.id, "level": e.level, "record": e.record, "message": e.message.chars().take(240).collect::<String>(), "data": e.data_line(240)}));
            *self.day.events.entry(format!("{}:{}", e.provider, e.id)).or_default() += 1;
            self.recent.push_back(e.clone());
        }
        self.recent.retain(|e| e.t.saturating_add(3600) > t);
        let mut changes: Vec<Change> = events.iter().flat_map(|e| self.det.event(t, e)).collect();
        let to_full = trend::to_full(&self.vols, &drives, self.det.th.disk_crit_pct);
        let recent: Vec<Point> = self.hist.since(10);
        let mean_10m = if recent.is_empty() { p.cpu } else { (recent.iter().map(|q| q.cpu as u32).sum::<u32>() / recent.len() as u32) as u8 };
        let (top_cpu, top_mem) = (procs::top_cpu(&rates, 4), procs::top_memory(&self.last_snap.clone().unwrap_or_default(), 4));
        let drv: BTreeMap<char, (u32, u64, u8)> = drives.iter().map(|(l, v)| (*l, (v.free_mb(), v.total >> 20, v.pct_free()))).collect();
        changes.extend(self.det.minute(t, p.cpu, mean_10m, p.mem, p.commit, &drv, &to_full, &self.q_cpu, bucket, &top_cpu, &top_mem));
        changes.extend(self.det.net(t, p.net_in_kb + p.net_out_kb, &self.q_net, bucket));
        changes.extend(self.det.rates(t, &rates));
        for r in &rates {
            *self.cpu_today.entry(r.name.clone()).or_default() += r.cpu_pct / 100.0; // processor-minutes
            self.mem_peak.entry(r.name.clone()).and_modify(|m| *m = (*m).max(r.private_mb as u32)).or_insert(r.private_mb as u32);
        }
        let vitals = self.vitals(&p, mean_10m, &drives, &to_full, &top_cpu, &top_mem, bucket);
        let quiet = winrust_common::quiet::on();
        for c in &changes {
            if let Change::Raised(f) = c {
                self.day.raised += 1;
                self.on_finding(t, f, &vitals, &cfg);
            } else if let Change::Recovered { .. } = c {
                self.day.recovered += 1;
            }
            self.exec.change(c, t, &vitals, quiet);
        }
        let (day, local_minute) = sched::local(t, self.offset);
        let due: Vec<(usize, Vec<Step>)> = self
            .timers
            .iter_mut()
            .zip(self.rules.iter())
            .filter_map(|(tm, rule)| {
                let timer = tm.as_mut()?;
                timer.due(t, day, local_minute).then(|| (rule.line, rule.steps.clone()))
            })
            .collect();
        for (line, steps) in due {
            for step in &steps {
                self.run_step(t, step, &format!("rule on line {line}"), &vitals);
            }
        }
        if cfg.auto_clean == "always" && t.saturating_sub(self.boot) > 600 && self.last_clean.get(&'*').is_none_or(|t0| t.saturating_sub(*t0) >= CLEAN_EVERY) {
            self.last_clean.insert('*', t);
            self.exec.step(t, &Step::Clean { drive: None, scope: rules::Scope::Safe }, "auto_clean: once a day", &vitals);
        }
        self.write_state(t, &p, &drives, &top_cpu, &top_mem);
    }

    /// A finding's own consequences: the cleaner on a drive that runs low (`auto_clean`), and the `on` rules it sets off.
    fn on_finding(&mut self, t: u64, f: &crate::detect::Finding, vitals: &Vitals, cfg: &winrust_common::config::ButlerConfig) {
        if f.kind == Kind::DiskFree && f.level >= crate::detect::Level::Warn && cfg.auto_clean == "lowdisk" {
            if let Some(d) = f.key.rsplit(':').next().and_then(|d| d.chars().next()) {
                if self.last_clean.get(&d).is_none_or(|t0| t.saturating_sub(*t0) >= CLEAN_EVERY) {
                    self.last_clean.insert(d, t);
                    self.exec.step(t, &Step::Clean { drive: Some(d), scope: rules::Scope::Safe }, "auto_clean: the drive runs low", vitals);
                }
            }
        }
        let events = f.triggers();
        let steps: Vec<(usize, Vec<Step>)> = self
            .rules
            .iter()
            .filter(|r| matches!(&r.trigger, Trigger::On(e) if events.contains(e)))
            .map(|r| (r.line, r.steps.clone()))
            .collect();
        for (line, steps) in steps {
            for step in &steps {
                self.run_step(t, step, &format!("rule on line {line} (on {})", f.key), vitals);
            }
        }
    }

    fn run_step(&mut self, t: u64, step: &Step, why: &str, vitals: &Vitals) {
        if crate::exec::is_review(step) {
            let mut day = report::Day::from(&self.hist.since(1440), &self.drive_series());
            (day.cpu_hogs, day.memory_hogs, day.events, day.raised, day.recovered) = (top(&self.cpu_today, 8), top(&self.mem_peak, 5), std::mem::take(&mut self.day.events), self.day.raised, self.day.recovered);
            let active: Vec<crate::detect::Finding> = self.det.active().into_iter().cloned().collect();
            self.exec.review(t, &day, &active, vitals);
            self.exec.record(json!({"t": t, "k": "act", "step": "review", "why": why, "ok": true, "minutes": day.minutes}));
            self.day = report::Day::default();
            (self.cpu_today, self.mem_peak) = (HashMap::new(), HashMap::new());
        } else {
            self.exec.step(t, step, why, vitals);
        }
    }

    /// The drives' series as `Day::from` reads them.
    fn drive_series(&self) -> BTreeMap<char, Vec<VolPoint>> {
        let mut out: BTreeMap<char, Vec<VolPoint>> = BTreeMap::new();
        for v in self.vols.since(1440) {
            out.entry(v.letter).or_default().push(v);
        }
        out
    }

    fn write_state(&self, t: u64, p: &Point, drives: &BTreeMap<char, Volume>, top_cpu: &[(String, f32)], top_mem: &[(String, u32)]) {
        let keys = ["cpu", "mem", "anomaly:cpu", "anomaly:net"].into_iter().map(String::from).chain(drives.keys().flat_map(|l| [format!("disk_free:{l}"), format!("disk_trend:{l}")]));
        let levels: serde_json::Map<String, serde_json::Value> = keys.map(|k| (k.to_string(), json!(self.det.level(&k).tag()))).collect();
        let state = json!({
            "t": t,
            "up_s": t.saturating_sub(self.boot),
            "cpu": p.cpu, "mem": p.mem, "commit": p.commit, "mem_avail_mb": self.acc.avail_mb, "net_kb_per_min": p.net_in_kb + p.net_out_kb,
            "drives": drives.iter().map(|(l, v)| (l.to_string(), json!({"free_mb": v.free_mb(), "total_mb": v.total >> 20, "pct_free": v.pct_free()}))).collect::<BTreeMap<String, serde_json::Value>>(),
            "levels": levels,
            "active": self.det.active().iter().map(|f| json!({"key": f.key, "kind": f.kind.name(), "level": f.level.tag(), "what": f.what})).collect::<Vec<_>>(),
            "ai": self.exec.brain.status(),
            "rules": self.rules.len(), "rule_errors": self.rule_errors.len(),
            "day": {"raised": self.day.raised, "recovered": self.day.recovered},
            "top_cpu": top_cpu.iter().map(|(n, c)| format!("{n} {c:.0}%")).collect::<Vec<_>>(),
            "top_mem": top_mem.iter().map(|(n, m)| format!("{n} {m} MB")).collect::<Vec<_>>(),
            "minutes_of_history": self.hist.len(),
            "boots": self.boots,
            "last_days": self.rules.iter().zip(&self.timers).filter_map(|(r, tm)| Some((r.line.to_string(), json!(tm.as_ref()?.day()?)))).collect::<serde_json::Map<String, serde_json::Value>>(),
        });
        if let Err(e) = state::write(&paths::state(), &state) {
            self.exec.record(json!({"t": t, "k": "error", "what": "state", "line": e}));
        }
    }
}

fn top<T: Copy + Into<f64> + std::fmt::Debug>(v: &HashMap<String, T>, n: usize) -> Vec<(String, T)> {
    let mut all: Vec<(String, T)> = v.iter().map(|(k, x)| (k.clone(), *x)).collect();
    all.sort_by(|a, b| b.1.into().partial_cmp(&a.1.into()).unwrap_or(std::cmp::Ordering::Equal));
    all.truncate(n);
    all
}

fn phase(app: &mut App, name: &str, f: impl FnOnce(&mut App)) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(app))).is_err() {
        app.exec.record(json!({"t": now(), "k": "panic", "phase": name}));
    }
}

/// Stays until the session ends. 0 when another copy is already running, or the butler is switched off.
pub fn resident() -> i32 {
    let Some(_instance) = take_instance() else {
        return 0;
    };
    run_calmly();
    let cfg = winrust_common::config::load().butler;
    if !cfg.enabled {
        return 0;
    }
    let mut app = match App::open(cfg) {
        Ok(a) => a,
        Err(e) => {
            // a windowless program's stderr is seen by nobody: the ledger gets it, and the owner
            if let Ok(mut l) = Ledger::open(&paths::ledger()) {
                l.log(&json!({"t": now(), "k": "start", "error": e}));
            }
            let _ = crate::act::notify::toast("rs-butler", &e);
            return 1;
        }
    };
    app.exec.record(json!({"t": now(), "k": "start", "version": env!("CARGO_PKG_VERSION")}));
    let t = now();
    let (mut next_tick, mut next_minute, mut next_slow) = (t + TICK, t + 60, t + 300);
    loop {
        let t = now();
        if t >= next_tick {
            phase(&mut app, "tick", |a| a.tick(t));
            next_tick = t + TICK;
        }
        if t >= next_minute {
            phase(&mut app, "minute", |a| a.minute(t));
            next_minute = t + 60;
        }
        if t >= next_slow {
            phase(&mut app, "slow", |a| a.slow(t));
            next_slow = t + 300;
        }
        std::thread::sleep(Duration::from_secs(next_tick.min(next_minute).min(next_slow).saturating_sub(t).clamp(1, TICK)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_come_from_the_config() {
        let th = thresholds(&winrust_common::config::ButlerConfig::default());
        assert_eq!((th.disk_warn_pct, th.disk_crit_pct, th.disk_min_free_mb, th.mem_warn_pct, th.cpu_warn_pct), (10, 5, 10_240, 90, 90));
    }

    #[test]
    fn one_copy_per_session() {
        // a mutex of the test's own: on a machine with the butler installed the real one is held by the resident
        let a = take_mutex("Local\\WinRust.Butler.test").unwrap();
        assert!(take_mutex("Local\\WinRust.Butler.test").is_none(), "the second copy is refused while the first holds the mutex");
        unsafe { CloseHandle(a) };
        assert!(take_mutex("Local\\WinRust.Butler.test").is_some());
    }

    #[test]
    fn the_leading_names_are_sorted() {
        let mut m = HashMap::new();
        m.insert("b".to_string(), 2.5f32);
        m.insert("a".to_string(), 7.5f32);
        m.insert("c".to_string(), 1.0f32);
        assert_eq!(top(&m, 2), vec![("a".to_string(), 7.5), ("b".to_string(), 2.5)]);
    }
}
