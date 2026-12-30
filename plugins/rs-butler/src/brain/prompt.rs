//! What the model is told, and how its answer is read. Pure: the text is built from values, and the answer is parsed from a
//! string, so both are tested without a server.
use crate::{detect::Finding, evtlog::Event, report::Day, sample::Volume};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SYSTEM: &str = "You are the butler of a Windows PC: a careful system administrator who reports to the machine's owner. \
You get the machine's vitals between [brackets], as plain text, and a request. \
Answer with ONE JSON object and nothing else, no markdown, no code fence, in this shape: \
{\"severity\":\"info|warn|crit\",\"diagnosis\":\"what is happening, one sentence\",\"cause\":\"the most likely cause, one sentence\",\
\"advice\":\"what the owner should do, at most two sentences, concrete\",\"actions\":[{\"tool\":\"clean\",\"args\":{\"drive\":\"C\"},\"reason\":\"why\"}]} \
Write every text in the language named at the end of the request. Be brief and specific; numbers from the vitals beat guesses. \
If nothing is wrong, say so with severity \"info\" and no actions. \
Tools you may propose: clean (the disk cleaner's safe items on a drive: temp files and caches, never anything of the owner's) and purge (empty the cleaner's 30-day quarantine). \
Propose a tool only when it clearly helps. Never propose deleting user files, registry edits, commands or scripts: those belong in advice, as words.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Diagnose,
    Review,
    Check,
}

impl Ask {
    /// The request after the vitals.
    pub fn question(self) -> &'static str {
        match self {
            Ask::Diagnose => "The butler raised the alert in [alert]. What is happening, what is the most likely cause, and what should be done?",
            Ask::Review => "This is the daily review. Summarize the day: what stands out, whether anything needs the owner's attention in the next days, and what to keep an eye on.",
            Ask::Check => "A scheduled check. Is anything wrong on this machine right now, or about to be?",
        }
    }
}

/// The machine as text, one bracketed line per subject.
#[derive(Clone, Default)]
pub struct Vitals {
    lines: Vec<String>,
}

fn pct_list(v: &[(String, f32)]) -> String {
    v.iter().map(|(n, p)| format!("{n} {p:.0}%")).collect::<Vec<_>>().join(", ")
}

fn mb_list(v: &[(String, u32)]) -> String {
    v.iter().map(|(n, m)| format!("{n} {m} MB")).collect::<Vec<_>>().join(", ")
}

impl Vitals {
    pub fn now(local_date: &str, up_hours: u64) -> Self {
        Self { lines: vec![format!("[now] {local_date}; up {up_hours} h")] }
    }

    pub fn cpu(mut self, pct: u8, mean_10m: u8, usual_p95: Option<u8>, top: &[(String, f32)]) -> Self {
        let usual = usual_p95.map_or("no baseline yet".to_string(), |u| format!("{u}% is this hour's usual top (p95)"));
        self.lines.push(format!("[cpu] {pct}% now, {mean_10m}% over ten minutes; {usual}; busiest: {}", pct_list(top)));
        self
    }

    pub fn memory(mut self, pct: u8, commit: u8, avail_mb: u32, top: &[(String, u32)]) -> Self {
        self.lines.push(format!("[memory] {pct}% in use, {avail_mb} MB available; commit charge {commit}%; largest: {}", mb_list(top)));
        self
    }

    pub fn drives(mut self, vols: &BTreeMap<char, Volume>, to_full: &BTreeMap<char, f64>) -> Self {
        let line: Vec<String> = vols
            .iter()
            .map(|(l, v)| {
                let trend = to_full.get(l).map_or(String::new(), |h| format!(", full in about {h:.0} h at this rate"));
                format!("{l}: {:.1} GB free of {:.0} GB ({}%){trend}", v.free as f64 / 1073741824.0, v.total as f64 / 1073741824.0, v.pct_free())
            })
            .collect();
        if !line.is_empty() {
            self.lines.push(format!("[drives] {}", line.join("; ")));
        }
        self
    }

    /// The last boot as the System log timed it, against the usual of its kind.
    pub fn boot(mut self, latest: Option<&crate::boots::Boot>, usual: Option<u32>, remembered: usize) -> Self {
        let line = match latest {
            Some(b) => {
                let secs = b.secs.map_or_else(|| "no logon time recorded".to_string(), |s| format!("{s} s to the first logon"));
                let usual = usual.map_or_else(|| "no usual yet".to_string(), |u| format!("{u} s is the usual"));
                format!("[boot] the last start was a {}; {secs}; {usual}; {remembered} boots remembered", b.kind.name())
            }
            None => "[boot] no boot measured yet".to_string(),
        };
        self.lines.push(line);
        self
    }

    pub fn net(mut self, kb_per_min: u32, usual_p95: Option<u32>) -> Self {
        let usual = usual_p95.map_or("no baseline yet".to_string(), |u| format!("{u} KB/min is this hour's usual top"));
        self.lines.push(format!("[network] {kb_per_min} KB over the last minute; {usual}"));
        self
    }

    /// The newest errors and critical events, newest last.
    pub fn events(mut self, events: &[Event], max: usize) -> Self {
        let shown: Vec<String> = events.iter().rev().take(max).map(|e| format!("{} {} (id {}): {}", e.log, e.provider, e.id, e.message.chars().take(140).collect::<String>())).collect();
        if !shown.is_empty() {
            self.lines.push(format!("[event log, newest last] {}", shown.join(" | ")));
        }
        self
    }

    pub fn finding(mut self, f: &Finding) -> Self {
        self.lines.push(format!("[alert] {} {} ({level}): {what}; {}", f.kind.name(), f.key, f.detail.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", "), level = f.level.tag(), what = f.what));
        self
    }

    pub fn open(mut self, active: &[Finding]) -> Self {
        if !active.is_empty() {
            self.lines.push(format!("[still active] {}", active.iter().map(|f| f.key.clone()).collect::<Vec<_>>().join(", ")));
        }
        self
    }

    pub fn day(mut self, d: &Day) -> Self {
        for line in d.text().lines() {
            self.lines.push(line.to_string());
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The user message: the vitals, the request, the owner's language.
    pub fn message(&self, ask: Ask, language: &str) -> String {
        format!("{}\n{}\nLanguage: {language}.", self.lines.join("\n"), ask.question())
    }
}

/// A tool the model proposes; the butler writes it down and, in this version, does nothing with it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Proposal {
    Tool {
        #[serde(default)]
        tool: String,
        #[serde(default)]
        args: serde_json::Value,
        #[serde(default)]
        reason: String,
    },
    /// Only words: advice the model put in the wrong place. Shown as written, never run.
    Words(String),
}

/// Read leniently: a string where an object was asked for is advice in words, not an error that loses the answer.
impl<'de> Deserialize<'de> for Proposal {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        let field = |k: &str| v.get(k).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
        match v {
            serde_json::Value::String(w) => Ok(Proposal::Words(w)),
            _ => Ok(Proposal::Tool { tool: field("tool"), args: v.get("args").cloned().unwrap_or(serde_json::Value::Null), reason: field("reason") }),
        }
    }
}

impl Proposal {
    /// One line, for a ledger or a toast.
    pub fn text(&self) -> String {
        match self {
            Proposal::Tool { tool, args, reason } if args.is_null() => format!("{tool}: {reason}"),
            Proposal::Tool { tool, args, reason } => format!("{tool} {args}: {reason}"),
            Proposal::Words(w) => w.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Diag {
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub diagnosis: String,
    #[serde(default)]
    pub cause: String,
    #[serde(default)]
    pub advice: String,
    #[serde(default)]
    pub actions: Vec<Proposal>,
}

impl Diag {
    /// Short enough for a ledger line and a toast whatever the model wrote.
    pub fn tidy(&mut self) {
        for s in [&mut self.diagnosis, &mut self.cause, &mut self.advice] {
            *s = s.trim().chars().take(600).collect();
        }
        self.severity = match self.severity.trim().to_ascii_lowercase().as_str() {
            "warn" | "warning" => "warn".into(),
            "crit" | "critical" => "crit".into(),
            _ => "info".into(),
        };
        self.actions.truncate(5);
        for a in &mut self.actions {
            match a {
                Proposal::Tool { tool, reason, .. } => {
                    *reason = reason.trim().chars().take(200).collect();
                    *tool = tool.trim().to_ascii_lowercase();
                }
                Proposal::Words(w) => *w = w.trim().chars().take(200).collect(),
            }
        }
    }
}

/// What the model said: the object when there was one, and the raw text either way. `cut`: the answer ran out of tokens
/// and only its whole fields could be read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub diag: Option<Diag>,
    pub raw: String,
    pub cut: bool,
}

/// The first JSON object in a model's answer, wherever it hid (a code fence, a sentence before it). An answer cut short
/// by the token limit is read field by field: what is whole is worth more than nothing.
pub fn parse(text: &str) -> Reply {
    let trimmed = text.trim();
    let raw: String = trimmed.chars().take(600).collect();
    let Some(a) = trimmed.find('{') else { return Reply { diag: None, raw, cut: false } };
    let whole = trimmed.rfind('}').filter(|b| *b > a).and_then(|b| serde_json::from_str::<Diag>(&trimmed[a..=b]).ok());
    let (mut d, cut) = match whole {
        Some(d) => (d, false),
        None => match salvage(trimmed) {
            Some(d) => (d, true),
            None => return Reply { diag: None, raw, cut: false },
        },
    };
    d.tidy();
    Reply { diag: Some(d), raw, cut }
}

/// The value of a complete `"key": "..."` string in a JSON text, wherever the text ends after it.
fn string_field(text: &str, key: &str) -> Option<String> {
    let at = text.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = text[at..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return serde_json::from_str::<String>(&format!("\"{}\"", &rest[..i])).ok();
        }
    }
    None
}

/// A diagnosis, its cause and advice out of an answer that stops in the middle: the fields before the cut.
fn salvage(text: &str) -> Option<Diag> {
    let diagnosis = string_field(text, "diagnosis")?;
    Some(Diag {
        severity: string_field(text, "severity").unwrap_or_default(),
        diagnosis,
        cause: string_field(text, "cause").unwrap_or_default(),
        advice: string_field(text, "advice").unwrap_or_default(),
        actions: Vec::new(), // a cut list is not trusted
    })
}

/// The `content` of the first choice of a chat completion, when the server sent one.
pub fn content(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let text = v.get("choices")?.get(0)?.get("message")?.get("content")?.as_str()?;
    Some(text.trim().to_string())
}

/// The first model's id in an OpenAI-compatible `/models` answer.
pub fn first_model(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    v.get("data")?.as_array()?.first()?.get("id")?.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drives() -> (BTreeMap<char, Volume>, BTreeMap<char, f64>) {
        (BTreeMap::from([('C', Volume { free: 9_000 << 20, total: 100_000 << 20 })]), BTreeMap::from([('C', 40.2)]))
    }

    #[test]
    fn the_vitals_are_a_few_bracketed_lines() {
        let (v, t) = drives();
        let ev = Event { log: "System", record: 1, t: 0, provider: "disk".into(), id: 153, level: 2, message: "An I/O operation was retried.".into(), data: vec![] };
        let f = Finding { kind: crate::detect::Kind::DiskFree, key: "disk_free:C".into(), level: crate::detect::Level::Warn, what: "drive C: low on space".into(), detail: vec![("free_mb".into(), "9000".into())], quiet: false };
        let text = Vitals::now("2026-12-30 09:10 Wed", 7)
            .cpu(37, 42, Some(20), &[("chrome.exe".into(), 12.0)])
            .memory(71, 78, 9000, &[("python.exe".into(), 5800)])
            .drives(&v, &t)
            .net(2048, Some(400))
            .events(&[ev], 5)
            .finding(&f)
            .open(std::slice::from_ref(&f))
            .message(Ask::Diagnose, "简体中文");
        assert!(text.starts_with("[now] 2026-12-30 09:10 Wed; up 7 h\n[cpu] 37% now, 42% over ten minutes; 20% is this hour's usual top (p95); busiest: chrome.exe 12%\n"));
        assert!(text.contains("[memory] 71% in use, 9000 MB available; commit charge 78%; largest: python.exe 5800 MB\n"));
        assert!(text.contains("[drives] C: 8.8 GB free of 98 GB (9%), full in about 40 h at this rate\n"));
        assert!(text.contains("[network] 2048 KB over the last minute; 400 KB/min is this hour's usual top\n"));
        assert!(text.contains("[event log, newest last] System disk (id 153): An I/O operation was retried.\n"));
        assert!(text.contains("[alert] disk_free disk_free:C (warn): drive C: low on space; free_mb=9000\n"));
        assert!(text.contains("[still active] disk_free:C\n"));
        assert!(text.ends_with("Language: 简体中文."));
        assert!(Vitals::default().is_empty());
        assert_eq!(Vitals::now("x", 0).cpu(1, 1, None, &[]).lines[1], "[cpu] 1% now, 1% over ten minutes; no baseline yet; busiest: ");
    }

    #[test]
    fn answers_are_found_however_the_model_dressed_them() {
        let r = parse("Here you go:\n```json\n{\"severity\":\"Critical\",\"diagnosis\":\"C: is low\",\"cause\":\"logs\",\"advice\":\"clean\",\"actions\":[{\"tool\":\"Clean\",\"args\":{\"drive\":\"C\"},\"reason\":\"space\"},{\"tool\":\"x\"}]}\n```");
        let d = r.diag.unwrap();
        assert_eq!((d.severity.as_str(), d.diagnosis.as_str(), d.actions.len()), ("crit", "C: is low", 2));
        assert!(matches!(&d.actions[0], Proposal::Tool { tool, .. } if tool == "clean"));
        assert_eq!(d.actions[1].text(), "x: ");
        assert!(r.raw.starts_with("Here you go") && !r.cut);
        let r = parse("{\"severity\":\"warning\",\"advice\":\"nothing to do\"}");
        assert_eq!(r.diag.unwrap().severity, "warn");
        assert!(parse("no json here").diag.is_none());
        assert!(parse("} {").diag.is_none());
    }

    #[test]
    fn a_cut_answer_keeps_its_whole_fields_and_words_are_not_tools() {
        let r = parse("{\"severity\":\"warn\",\"diagnosis\":\"内存吃紧：llama-server 16.9 GB 与 python 13.2 GB\",\"cause\":\"两个大模型同时跑\",\"advice\":\"先结束闲置的那个\",\"actions\":[{\"tool\":\"clean\",\"args\":{\"drive\":\"C");
        let d = r.diag.expect("the fields before the cut are read");
        assert!(r.cut);
        assert_eq!((d.severity.as_str(), d.actions.len()), ("warn", 0));
        assert_eq!(d.diagnosis, "内存吃紧：llama-server 16.9 GB 与 python 13.2 GB");
        assert_eq!(d.advice, "先结束闲置的那个");
        // words where objects were asked for, with the quotes escaped properly
        let r = parse(r#"{"severity":"crit","diagnosis":"x","actions":["tasklist /FI \"IMAGENAME eq python.exe\" /V 看看它在不在干活","另一个建议"]}"#);
        let d = r.diag.unwrap();
        assert!(!r.cut);
        assert_eq!(d.actions[0].text(), "tasklist /FI \"IMAGENAME eq python.exe\" /V 看看它在不在干活");
        assert_eq!(d.actions[1].text(), "另一个建议");
        // quotes it did not escape: the object is broken, the fields before it are still read
        let r = parse(r#"{"severity":"crit","diagnosis":"x","actions":["tasklist /FI "IMAGENAME eq python.exe" /V 看看它在不在干活","另一个建议"]}"#);
        assert!(r.cut && r.diag.unwrap().diagnosis == "x");
        assert_eq!(string_field("\"cause\": \"a\\\"b\" ,", "cause"), Some("a\"b".into()));
        assert_eq!(string_field("\"cause\":\"never ends", "cause"), None);
        let mut long = Diag::default();
        long.advice = "x".repeat(2000);
        long.tidy();
        assert_eq!(long.advice.len(), 600);
    }

    #[test]
    fn the_servers_answer_is_read() {
        assert_eq!(content(r#"{"choices":[{"message":{"role":"assistant","content":"  hi "}}]}"#), Some("hi".into()));
        assert!(content(r#"{"error":{"message":"no model"}}"#).is_none());
        assert_eq!(first_model(r#"{"object":"list","data":[{"id":"qwen4-35b"},{"id":"other"}]}"#), Some("qwen4-35b".into()));
        assert_eq!(first_model(r#"{"data":[]}"#), None);
        assert!(Ask::Review.question().contains("daily review"));
    }
}
