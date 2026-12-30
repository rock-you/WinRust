//! What the butler does with a finding, a recovery, and a step of a rule. Every action is one line in the ledger first; a
//! toast and a question to the model follow on their own thread (they are slow, the loop must not wait); the model's
//! proposals are written down and never run.
use crate::{act, brain::{Brain, prompt::{self, Ask, Diag}}, detect::{Change, Finding, Level}, rules::Step, text};
use serde_json::{Value, json};
use std::{sync::{Arc, Mutex}, time::Instant};

pub const REVIEW_NOTE: &str = "the review needs the day's numbers: the minute loop runs it";

#[derive(Clone)]
pub struct Exec {
    pub ledger: Arc<Mutex<crate::ledger::Ledger>>,
    pub brain: Arc<Brain>,
    pub toast: bool,
    /// `off`, `warn`, `all`: what is worth a question to the model.
    pub ask: String,
}

pub fn finding_json(f: &Finding, id: &str, t: u64) -> Value {
    json!({
        "t": t,
        "k": "finding",
        "id": id,
        "key": f.key,
        "kind": f.kind.name(),
        "level": f.level.tag(),
        "quiet": f.quiet,
        "what": f.what,
        "detail": f.detail.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect::<serde_json::Map<String, Value>>(),
    })
}

impl Exec {
    pub fn record(&self, v: Value) {
        if let Ok(mut l) = self.ledger.lock() {
            l.log(&v);
        }
    }

    fn wants_ai(&self, level: Level) -> bool {
        match self.ask.as_str() {
            "off" => false,
            "all" => true,
            _ => level >= Level::Warn,
        }
    }

    /// A finding: the ledger always; a toast and the model when it is not a repeat.
    pub fn raised(&self, f: &Finding, t: u64, vitals: &prompt::Vitals, quiet_hours: bool) {
        self.record(finding_json(f, "raised", t));
        if f.quiet {
            return;
        }
        if self.toast && !quiet_hours {
            let r = act::notify::toast(&text::toast_title(f), &text::detail(f));
            if let Err(e) = r {
                self.record(json!({"t": t, "k": "toast", "ok": false, "error": e}));
            }
        }
        if self.wants_ai(f.level) && self.brain.ready(t) && !vitals.is_empty() {
            self.spawn_ask(t, f.key.clone(), vitals.clone().finding(f).message(Ask::Diagnose, winrust_common::lang().name()));
        }
    }

    pub fn recovered(&self, key: &str, kind: crate::detect::Kind, was: Level, t: u64) {
        self.record(json!({"t": t, "k": "finding", "id": "recovered", "key": key, "kind": kind.name(), "was": was.tag()}));
    }

    /// The daily review: the model reads the day and answers on a thread.
    pub fn review(&self, t: u64, day: &crate::report::Day, active: &[Finding], vitals: &prompt::Vitals) {
        if !self.brain.ready(t) {
            return;
        }
        let message = vitals.clone().day(day).open(active).message(Ask::Review, winrust_common::lang().name());
        self.spawn_ask(t, "review".into(), message);
    }

    fn spawn_ask(&self, t: u64, about: String, message: String) {
        let (brain, exec) = (self.brain.clone(), self.clone());
        std::thread::spawn(move || {
            let started = Instant::now();
            let r = brain.ask(t, prompt::SYSTEM, &message);
            exec.record(answer_json(about.clone(), r.clone(), started.elapsed().as_millis() as u64));
            // The review is the one answer worth a toast of its own: the owner reads it without opening anything.
            if about == "review" && exec.toast {
                if let Ok(d) = &r {
                    let _ = act::notify::toast(text::review_title(), &d.diagnosis);
                }
            }
        });
    }

    /// A step of a rule. `why` says which rule or finding asked for it.
    pub fn step(&self, t: u64, step: &Step, why: &str, vitals: &prompt::Vitals) {
        let (exec, step) = (self.clone(), step.clone());
        let (vitals, why) = (vitals.clone(), why.to_string());
        std::thread::spawn(move || match &step {
            Step::Clean { drive, scope } => {
                let out = match (winrust_common::proc::elevated(), act::clean::cleaner()) {
                    (true, Some(exe)) => act::clean::rs_du(&exe, *drive, *scope),
                    _ => match act::clean::TempCleaner::user(std::time::Duration::from_secs(act::clean::DEFAULT_DAYS * 86_400)) {
                        Some(c) => c.apply(&c.plan()),
                        None => act::clean::Outcome { tool: "temp", ok: false, files: 0, freed_mb: 0, line: "no %TEMP% of the user's".into() },
                    },
                };
                exec.record(json!({"t": t, "k": "act", "step": step.name(), "why": why, "tool": out.tool, "ok": out.ok, "files": out.files, "freed_mb": out.freed_mb, "line": out.line}));
                if exec.toast && out.ok && out.freed_mb >= 1024 {
                    let letter = drive.or_else(|| std::env::temp_dir().to_string_lossy().chars().next()).unwrap_or('C');
                    let _ = act::notify::toast(text::title(), &text::cleaned(letter, out.freed_mb));
                }
            }
            Step::PurgeOld => {
                let out = act::clean::cleaner().map_or_else(|| act::clean::Outcome { tool: "rs-du purge", ok: false, files: 0, freed_mb: 0, line: "rs-du.exe is not installed".into() }, |exe| act::clean::purge_old(&exe));
                exec.record(json!({"t": t, "k": "act", "step": step.name(), "why": why, "ok": out.ok, "line": out.line}));
            }
            Step::Run(line) => {
                let (exe, args) = act::run::command_line(line);
                let r = act::run::spawn(&exe, &args);
                exec.record(json!({"t": t, "k": "act", "step": step.name(), "why": why, "cmd": line, "ok": r.is_ok(), "line": r.err().unwrap_or_default()}));
            }
            Step::Notify(text_line) => {
                let r = act::notify::toast(text::title(), text_line);
                exec.record(json!({"t": t, "k": "act", "step": step.name(), "why": why, "ok": r.is_ok(), "line": r.err().unwrap_or_default()}));
            }
            Step::AskAi => {
                if exec.brain.ready(t) {
                    let message = vitals.message(Ask::Check, winrust_common::lang().name());
                    exec.spawn_ask(t, "check".into(), message);
                }
            }
            Step::Review => exec.record(json!({"t": t, "k": "act", "step": step.name(), "why": why, "note": REVIEW_NOTE})),
        });
    }

    pub fn change(&self, change: &Change, t: u64, vitals: &prompt::Vitals, quiet_hours: bool) {
        match change {
            Change::Raised(f) => self.raised(f, t, vitals, quiet_hours),
            Change::Recovered { key, kind, was } => self.recovered(key, *kind, *was, t),
        }
    }
}

pub fn answer_json(about: String, r: Result<Diag, String>, ms: u64) -> Value {
    match r {
        Ok(d) => json!({"t": now(), "k": "ai", "about": about, "ok": true, "ms": ms, "severity": d.severity, "diagnosis": d.diagnosis, "cause": d.cause, "advice": d.advice, "actions": d.actions}),
        Err(e) => json!({"t": now(), "k": "ai", "about": about, "ok": false, "ms": ms, "error": e}),
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The review is a `Step::Review` whose real work needs the day's numbers: the minute loop runs it.
pub fn is_review(step: &Step) -> bool {
    matches!(step, Step::Review)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finding_becomes_a_ledger_line() {
        let f = Finding { kind: crate::detect::Kind::Mem, key: "mem".into(), level: Level::Crit, what: "memory is nearly full".into(), detail: vec![("mem_pct".into(), "98".into())], quiet: false };
        let v = finding_json(&f, "raised", 5);
        assert_eq!(v["k"], "finding");
        assert_eq!(v["detail"]["mem_pct"], "98");
        assert_eq!((v["level"].as_str(), v["quiet"].as_bool()), (Some("crit"), Some(false)));
        let e = answer_json("review".into(), Err("down".into()), 3);
        assert_eq!((e["ok"].as_bool(), e["error"].as_str()), (Some(false), Some("down")));
        assert!(is_review(&Step::Review) && !is_review(&Step::AskAi));
        let mut cfg = winrust_common::config::ButlerConfig::default();
        cfg.endpoint = "http://127.0.0.1:9/x".into();
        let ledger = Arc::new(Mutex::new(crate::ledger::Ledger::open(&std::env::temp_dir().join(format!("rs-butler-exec-{}.jsonl", std::process::id()))).unwrap()));
        let e = Exec { ledger: ledger.clone(), brain: Arc::new(Brain::new(cfg)), toast: false, ask: "warn".into() };
        assert!(!e.wants_ai(Level::Info) && e.wants_ai(Level::Warn));
    }
}
