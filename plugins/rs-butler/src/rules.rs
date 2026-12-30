//! The owner's own tasks: `rules.txt`, one rule a line. `every` and `at` run on a clock, `on` when a finding sets an event off.
//! The steps are few: the disk cleaner, its quarantine, the model, a toast, the daily review, and `run`, the one step that
//! starts a program of the owner's own (and the one the model may never write). Pure: tested on its own.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The cleaner's green items: temp files, caches, error reports. What the butler runs by itself too.
    Safe,
    /// Green and yellow: what a click on "clean" in the task manager does (items that are rebuilt, never user files).
    More,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// The disk cleaner on a drive (`None`: every drive with something to clean).
    Clean { drive: Option<char>, scope: Scope },
    /// What the cleaner quarantined thirty days ago goes for good.
    PurgeOld,
    /// A command line of the owner's own.
    Run(String),
    /// What happened, to the model, for a diagnosis (the last day, for the review).
    AskAi,
    Notify(String),
    Review,
}

impl Step {
    pub fn name(&self) -> &'static str {
        match self {
            Step::Clean { .. } => "clean",
            Step::PurgeOld => "purge",
            Step::Run(_) => "run",
            Step::AskAi => "ask_ai",
            Step::Notify(_) => "notify",
            Step::Review => "review",
        }
    }

    /// As it is written in a rule.
    pub fn describe(&self) -> String {
        match self {
            Step::Clean { drive, scope } => {
                let mut s = String::from("clean");
                if *scope == Scope::More {
                    s.push_str(" more");
                }
                if let Some(d) = drive {
                    s.push_str(&format!(" {d}:"));
                }
                s
            }
            Step::PurgeOld => "purge".into(),
            Step::Run(c) if c.contains('"') => format!("run {c}"),
            Step::Run(c) => format!("run \"{c}\""),
            Step::AskAi => "ask_ai".into(),
            Step::Notify(t) => format!("notify \"{t}\""),
            Step::Review => "review".into(),
        }
    }
}

impl Rule {
    /// `every 6h: clean safe C:, ask_ai`, or `on disk_low: ...`.
    pub fn describe(&self) -> String {
        let head = match self.trigger {
            Trigger::Every(secs) => format!("every {secs}s"),
            Trigger::At(h, m) => format!("at {h:02}:{m:02}"),
            Trigger::On(e) => format!("on {}", e.name()),
        };
        format!("{head}: {}", self.steps.iter().map(Step::describe).collect::<Vec<_>>().join(", "))
    }
}

impl Event {
    pub fn name(self) -> &'static str {
        match self {
            Event::Warn => "warn",
            Event::Crit => "crit",
            Event::DiskLow => "disk_low",
            Event::DiskTrend => "disk_trend",
            Event::MemHigh => "mem_high",
            Event::CpuHigh => "cpu_high",
            Event::NetHigh => "net_high",
            Event::Logged => "event",
            Event::Crash => "crash",
            Event::Runaway => "runaway",
            Event::Leak => "leak",
            Event::SlowBoot => "slow_boot",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Event {
    Warn,
    Crit,
    DiskLow,
    DiskTrend,
    MemHigh,
    CpuHigh,
    NetHigh,
    Logged,
    Crash,
    Runaway,
    Leak,
    SlowBoot,
}

impl Event {
    pub const ALL: &'static [Event] = &[
        Event::Warn,
        Event::Crit,
        Event::DiskLow,
        Event::DiskTrend,
        Event::MemHigh,
        Event::CpuHigh,
        Event::NetHigh,
        Event::Logged,
        Event::Crash,
        Event::Runaway,
        Event::Leak,
        Event::SlowBoot,
    ];

    pub fn parse(s: &str) -> Option<Event> {
        Event::ALL.iter().copied().find(|e| e.name() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// Every so many seconds.
    Every(u64),
    /// Once a day at a local time, (hour, minute).
    At(u8, u8),
    On(Event),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub line: usize,
    pub trigger: Trigger,
    pub steps: Vec<Step>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrKind {
    UnknownTrigger,
    BadDuration,
    BadTime,
    UnknownEvent,
    UnknownStep,
    NeedsText,
    NoSteps,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParseErr {
    pub line: usize,
    pub kind: ErrKind,
    pub token: String,
}

/// `30s`, `10m`, `6h`, `1d`, `1w`, and the mods' `30.sec`, `6.h`: seconds, and never less than a minute.
pub fn duration(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let (n, unit) = match s.find('.') {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => s.split_at(s.len() - 1),
    };
    let n: u32 = n.parse().ok()?;
    let mult = match unit {
        "s" | "sec" => 1,
        "m" | "min" => 60,
        "h" | "hour" => 3600,
        "d" | "day" => 86_400,
        "w" | "week" => 604_800,
        _ => return None,
    };
    (n > 0).then(|| (n as u64 * mult).max(60))
}

/// `09:00`, `9:00`, or `"23:30"`.
pub fn time_of_day(s: &str) -> Option<(u8, u8)> {
    let (h, m) = s.split_once(':')?;
    let (h, m): (u8, u8) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// The words of a line as `(text, was in quotes)`: `"in quotes"` is one, whatever it holds, and a comma outside quotes stands alone.
fn tokens(line: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut was = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                was = true;
            }
            ',' if !quoted => {
                if !cur.is_empty() {
                    out.push((std::mem::take(&mut cur), was));
                    was = false;
                }
                out.push((",".into(), false));
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push((std::mem::take(&mut cur), was));
                    was = false;
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push((cur, was));
    }
    out
}

/// The line without its comment: a `#` inside quotes is part of the text.
fn uncomment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

/// The steps of a rule. A bad word is reported and skipped; the steps around it still count.
fn steps(toks: &[(String, bool)], line: usize, errs: &mut Vec<ParseErr>) -> Vec<Step> {
    let mut out = Vec::new();
    let mut i = 0;
    let bad = |w: &str, kind: ErrKind| ParseErr { line, kind, token: w.to_string() };
    while i < toks.len() {
        if toks[i].0 == "," {
            i += 1; // a stray or doubled comma
            continue;
        }
        let word = toks[i].0.as_str();
        let (step, next) = match word {
            "clean" => {
                let (mut drive, mut scope) = (None, Scope::Safe);
                let mut j = i + 1;
                while j < toks.len() && toks[j].0 != "," {
                    let w = toks[j].0.as_str();
                    match w {
                        "safe" => scope = Scope::Safe,
                        "more" => scope = Scope::More,
                        w if w.len() == 2 && w.ends_with(':') && w.as_bytes()[0].is_ascii_uppercase() => drive = Some(w.chars().next().unwrap_or('C')),
                        _ => errs.push(bad(w, ErrKind::UnknownStep)),
                    }
                    j += 1;
                }
                (Step::Clean { drive, scope }, j)
            }
            "purge" => (Step::PurgeOld, i + 1),
            "review" => (Step::Review, i + 1),
            "ask_ai" => (Step::AskAi, i + 1),
            "notify" => match toks.get(i + 1).filter(|(t, _)| t != ",") {
                Some((t, _)) => (Step::Notify(t.clone()), i + 2),
                None => {
                    errs.push(bad(word, ErrKind::NeedsText));
                    i += 1;
                    continue;
                }
            },
            "run" => {
                // Everything up to the next comma is the command line, a quoted part keeping its quotes.
                let mut j = i + 1;
                let mut parts = Vec::new();
                while j < toks.len() && toks[j].0 != "," {
                    parts.push(if toks[j].1 { format!("\"{}\"", toks[j].0) } else { toks[j].0.clone() });
                    j += 1;
                }
                if parts.is_empty() {
                    errs.push(bad(word, ErrKind::NeedsText));
                    i += 1;
                    continue;
                }
                (Step::Run(parts.join(" ")), j)
            }
            _ => {
                errs.push(bad(word, ErrKind::UnknownStep));
                i += 1;
                continue;
            }
        };
        out.push(step);
        i = next;
    }
    out
}

/// Every rule it can read, and what is wrong with the lines it cannot (a bad line is skipped, the rest still run).
pub fn parse(text: &str) -> (Vec<Rule>, Vec<ParseErr>) {
    let (mut rules, mut errs) = (Vec::new(), Vec::new());
    for (n, raw) in text.lines().enumerate() {
        let line = uncomment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let toks = tokens(line);
        let Some(head) = toks.first() else { continue };
        let n = n + 1;
        let trigger = match head.0.as_str() {
            "every" => match toks.get(1).and_then(|t| duration(&t.0)) {
                Some(secs) => {
                    (Trigger::Every(secs), &toks[2..])
                }
                None => {
                    errs.push(ParseErr { line: n, kind: ErrKind::BadDuration, token: toks.get(1).map(|t| t.0.clone()).unwrap_or_default() });
                    continue;
                }
            },
            "at" => match toks.get(1).and_then(|t| time_of_day(&t.0)) {
                Some((h, m)) => (Trigger::At(h, m), &toks[2..]),
                None => {
                    errs.push(ParseErr { line: n, kind: ErrKind::BadTime, token: toks.get(1).map(|t| t.0.clone()).unwrap_or_default() });
                    continue;
                }
            },
            "on" => match toks.get(1).and_then(|t| Event::parse(&t.0)) {
                Some(e) => (Trigger::On(e), &toks[2..]),
                None => {
                    errs.push(ParseErr { line: n, kind: ErrKind::UnknownEvent, token: toks.get(1).map(|t| t.0.clone()).unwrap_or_default() });
                    continue;
                }
            },
            _ => {
                errs.push(ParseErr { line: n, kind: ErrKind::UnknownTrigger, token: head.0.clone() });
                continue;
            }
        };
        let (trigger, rest) = trigger;
        let before = errs.len();
        let steps = steps(rest, n, &mut errs);
        if steps.is_empty() && errs.len() == before {
            errs.push(ParseErr { line: n, kind: ErrKind::NoSteps, token: head.0.clone() });
        } else if !steps.is_empty() {
            rules.push(Rule { line: n, trigger, steps });
        }
    }
    (rules, errs)
}

/// Written beside the ledger when there is no rules file yet, so there is something to edit.
pub const TEMPLATE: &str = r#"# rs-butler rules: one rule a line, '#' starts a comment. Saved within a minute.
#   every <time>  <step>[, <step>...]     every 6h clean
#   at "<hh:mm>"  <step>[, <step>...]     at "09:00" review
#   on <event>    <step>[, <step>...]     on disk_low clean safe
# times: 30s, 10m, 6h, 1d, 1w.  events: warn, crit, disk_low, disk_trend, mem_high, cpu_high, net_high, event, crash, runaway, leak, slow_boot.
# steps: clean [safe|more] [X:]   the disk cleaner's safe items (rs-du; its quarantine keeps them 30 days)
#        purge                   what the quarantine has held for 30 days goes
#        run "<command line>"    a program of your own; never written by the model
#        ask_ai                  ask the model what it thinks (at "on": about what happened)
#        notify "<text>"         a toast
#        review                  the model's review of the last 24 hours
#
# The built-ins, not written here: the ledger, a toast on alarms, the model on warnings (config.json, "butler"),
# and the cleaner's safe items on a drive that runs low ("auto_clean").
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_line_parses() {
        let (r, e) = parse("every 6h clean\nat \"09:00\" review, purge\non disk_low clean safe C:, ask_ai   # free some space\n\n# just a comment\nat 23:5 notify \"disk again\"\nevery 30.min run \"C:\\Tools\\x.cmd\" -q");
        assert!(e.is_empty(), "{e:?}");
        assert_eq!(r.len(), 5);
        assert_eq!(r[0], Rule { line: 1, trigger: Trigger::Every(21_600), steps: vec![Step::Clean { drive: None, scope: Scope::Safe }] });
        assert_eq!(r[1], Rule { line: 2, trigger: Trigger::At(9, 0), steps: vec![Step::Review, Step::PurgeOld] });
        assert_eq!(r[2], Rule { line: 3, trigger: Trigger::On(Event::DiskLow), steps: vec![Step::Clean { drive: Some('C'), scope: Scope::Safe }, Step::AskAi] });
        assert_eq!(r[3], Rule { line: 6, trigger: Trigger::At(23, 5), steps: vec![Step::Notify("disk again".into())] });
        assert_eq!(r[4], Rule { line: 7, trigger: Trigger::Every(1800), steps: vec![Step::Run(r#""C:\Tools\x.cmd" -q"#.into())] }, "the whole command line, quotes kept");
    }

    #[test]
    fn durations_in_both_spellings_and_never_under_a_minute() {
        assert_eq!(duration("30s"), Some(60));
        assert_eq!(duration("90s"), Some(90));
        assert_eq!(duration("10m"), Some(600));
        assert_eq!(duration("6h"), Some(21_600));
        assert_eq!(duration("1d"), Some(86_400));
        assert_eq!(duration("1w"), Some(604_800));
        assert_eq!(duration("30.min"), Some(1800));
        assert_eq!(duration("6.h"), Some(21_600));
        assert_eq!(duration("2.day"), Some(172_800));
        for bad in ["", "h", "6x", "0h", "-1h", "6 h", "abc"] {
            assert_eq!(duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn times_are_on_the_clock() {
        assert_eq!(time_of_day("09:00"), Some((9, 0)));
        assert_eq!(time_of_day("23:30"), Some((23, 30)));
        assert_eq!(time_of_day("24:00"), None);
        assert_eq!(time_of_day("9:60"), None);
        assert_eq!(time_of_day("900"), None);
    }

    #[test]
    fn a_bad_line_is_reported_and_skipped() {
        let (r, e) = parse("dance all night\nevery soon clean\nat lunch review\non fire clean\nevery 1h fly\nat \"08:00\" run\nevery 1h\nat \"08:00\" clean more");
        assert_eq!(r.len(), 1, "the good line still runs");
        let kinds: Vec<ErrKind> = e.iter().map(|x| x.kind).collect();
        assert_eq!(kinds, vec![ErrKind::UnknownTrigger, ErrKind::BadDuration, ErrKind::BadTime, ErrKind::UnknownEvent, ErrKind::UnknownStep, ErrKind::NeedsText, ErrKind::NoSteps]);
        assert_eq!((e[0].line, e[0].token.as_str()), (1, "dance"));
        assert_eq!(e[5].token, "run");
        assert_eq!(r[0].steps, vec![Step::Clean { drive: None, scope: Scope::More }]);
    }

    #[test]
    fn quoted_text_keeps_its_spaces_and_empties_are_dropped() {
        assert_eq!(tokens("run \"a b\"  c"), vec![("run".into(), false), ("a b".into(), true), ("c".into(), false)]);
        assert_eq!(tokens("notify \"\""), vec![("notify".into(), false)]);
        assert_eq!(tokens("a, b,,c"), vec![("a".into(), false), (",".into(), false), ("b".into(), false), (",".into(), false), (",".into(), false), ("c".into(), false)], "every comma outside quotes stands alone");
        assert_eq!(Event::parse("disk_low"), Some(Event::DiskLow));
        assert_eq!(Event::parse("nope"), None);
        assert_eq!(Event::ALL.len(), 12);
        assert_eq!(Step::AskAi.name(), "ask_ai");
    }

    #[test]
    fn the_template_parses_to_nothing() {
        assert_eq!(parse(TEMPLATE), (vec![], vec![]));
    }

    #[test]
    fn rules_describe_themselves_as_written() {
        let (r, _) = parse("on disk_low clean more C:, run \"x y\"\nat \"09:00\" review\nevery 90s ask_ai");
        assert_eq!(r[0].describe(), "on disk_low: clean more C:, run \"x y\"");
        assert_eq!(r[1].describe(), "at 09:00: review");
        assert_eq!(r[2].describe(), "every 90s: ask_ai");
        assert_eq!(Step::Notify("hi".into()).describe(), "notify \"hi\"");
    }
}
