//! What the vitals mean: thresholds with hysteresis, a drive's trend, the hour-of-week baselines, the logs and the processes,
//! turned into findings and recoveries. Pure (the readings come in as values): every rule runs on paper times in its tests.
use crate::{evtlog::Event, known, procs::Rate, quant::Quant, rules};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    #[default]
    Ok,
    Info,
    Warn,
    Crit,
}

impl Level {
    pub fn tag(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Crit => "crit",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    DiskFree,
    DiskTrend,
    Mem,
    Cpu,
    Anomaly,
    Event,
    Burst,
    Crash,
    Runaway,
    Leak,
    /// A boot that took much longer than the usual of its kind.
    Boot,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::DiskFree => "disk_free",
            Kind::DiskTrend => "disk_trend",
            Kind::Mem => "mem",
            Kind::Cpu => "cpu",
            Kind::Anomaly => "anomaly",
            Kind::Event => "event",
            Kind::Burst => "burst",
            Kind::Crash => "crash",
            Kind::Runaway => "runaway",
            Kind::Leak => "leak",
            Kind::Boot => "boot",
        }
    }

    /// A state of the machine that can recover (a drive that was low, a program that was busy); the others are moments.
    fn is_state(self) -> bool {
        matches!(self, Kind::DiskFree | Kind::DiskTrend | Kind::Mem | Kind::Cpu | Kind::Anomaly | Kind::Runaway | Kind::Leak)
    }

    /// How long one key waits before it may say the same thing again. A rise in level never waits.
    fn cooldown(self, level: Level) -> u64 {
        match (self, level) {
            (Kind::Crash, _) => 3600,
            (_, Level::Crit) => 6 * 3600,
            (_, Level::Warn) if self.is_state() => 24 * 3600,
            (_, Level::Warn) => 6 * 3600,
            _ => 3600,
        }
    }
}

/// Something worth a line in the ledger.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub kind: Kind,
    /// What it is about: `disk_free:C`, `runaway:chrome.exe`, `event:disk:153`. One key is one story: it recovers once.
    pub key: String,
    pub level: Level,
    /// What happened, for the ledger and the model (English; the numbers are in `detail`, the toast is translated from both).
    pub what: String,
    pub detail: Vec<(String, String)>,
    /// Said before, within its cooldown: a line for the ledger, no toast and no question to the model.
    pub quiet: bool,
}

impl Finding {
    pub fn detail(&self, name: &str) -> Option<&str> {
        self.detail.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// Which `on` events of the rules file it sets off.
    pub fn triggers(&self) -> Vec<rules::Event> {
        let mut v = match self.level {
            Level::Crit => vec![rules::Event::Crit],
            Level::Warn => vec![rules::Event::Warn],
            _ => vec![],
        };
        v.extend(match self.kind {
            Kind::DiskFree => Some(rules::Event::DiskLow),
            Kind::DiskTrend => Some(rules::Event::DiskTrend),
            Kind::Mem => Some(rules::Event::MemHigh),
            Kind::Cpu => Some(rules::Event::CpuHigh),
            Kind::Anomaly if self.key.starts_with("anomaly:cpu") => Some(rules::Event::CpuHigh),
            Kind::Anomaly => Some(rules::Event::NetHigh),
            Kind::Event | Kind::Burst => Some(rules::Event::Logged),
            Kind::Crash => Some(rules::Event::Crash),
            Kind::Runaway => Some(rules::Event::Runaway),
            Kind::Leak => Some(rules::Event::Leak),
            Kind::Boot => Some(rules::Event::SlowBoot),
        });
        v
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Raised(Finding),
    Recovered { key: String, kind: Kind, was: Level },
}

#[derive(Default)]
pub struct Thresholds {
    pub disk_warn_pct: u8,
    pub disk_crit_pct: u8,
    pub disk_min_free_mb: u32,
    pub mem_warn_pct: u8,
    pub cpu_warn_pct: u8,
}

/// Under this many free megabytes a drive is critical whatever its size.
pub const CRIT_MB: u32 = 3_072;
/// A recovery is only believed after the reading held for this long (no flapping).
const FALL: u64 = 120;
/// The share of the machine (all cores) one program's processes together must hold to be a runaway.
pub const RUNAWAY_PCT: f32 = 70.0;
const RUNAWAY_AFTER: u64 = 600;
/// A process whose lowest reading of every five minutes kept rising, never giving anything back and still growing,
/// leaks. Three windows, from the shortest: the floor rose this much within it. One that swells and shrinks again (a
/// model loaded and unloaded, a cache trimmed) has a flat floor and is left alone: the first hours of the trial had
/// python.exe and kline.exe "leaking" for growing 340-570 MB in ten minutes and recovering soon after.
const LEAK_TIERS: [(usize, f32); 3] = [(3, 2_000.0), (6, 1_000.0), (12, 500.0)];
const LEAK_BUCKET: u64 = 300;
/// The floor of every five minutes must rise at least this much: a process that stopped growing is no leak.
const LEAK_JITTER: f32 = 32.0;
const LEAK_KEEP: u64 = 12 * LEAK_BUCKET + 60;
const BURST: usize = 5;
const BURST_WINDOW: u64 = 900;

/// One measured value and its level: a rise counts after `dwell` seconds, a fall after `FALL`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gauge {
    pub level: Level,
    raw: Level,
    raw_since: u64,
}

impl Gauge {
    /// Some(level) when the effective level changed.
    pub fn update(&mut self, raw: Level, t: u64, dwell: u64) -> Option<Level> {
        if raw != self.raw {
            self.raw = raw;
            self.raw_since = t;
        }
        let held = t.saturating_sub(self.raw_since);
        let changed = if raw > self.level { held >= dwell } else { raw < self.level && held >= FALL };
        changed.then(|| {
            self.level = raw;
            raw
        })
    }
}

/// When a key last spoke, and at what level.
#[derive(Default)]
pub struct Cooldown {
    last: HashMap<String, (u64, Level)>,
}

impl Cooldown {
    pub fn seen_before(&self, key: &str) -> bool {
        self.last.contains_key(key)
    }

    /// Whether the key may speak: after its cooldown, or at once at a higher level. A yes is remembered.
    pub fn due(&mut self, key: &str, level: Level, secs: u64, t: u64) -> bool {
        let e = self.last.entry(key.to_string()).or_insert((0, Level::Ok));
        if level > e.1 || t.saturating_sub(e.0) >= secs {
            *e = (t, level);
            true
        } else {
            false
        }
    }
}

#[derive(Default)]
pub struct Detector {
    pub th: Thresholds,
    gauges: HashMap<String, Gauge>,
    cool: Cooldown,
    /// Errors seen lately, by provider and id: the times of the last quarter of an hour.
    bursts: HashMap<String, Vec<u64>>,
    /// Per program name: since when its processes together held the CPU.
    hot: HashMap<String, u64>,
    /// Per process: its private memory over the last hour, a reading a minute.
    grow: HashMap<(u32, u64), Vec<(u64, f32)>>,
    /// Raised and not recovered.
    active: BTreeMap<String, Finding>,
}

impl Detector {
    pub fn new(th: Thresholds) -> Self {
        Self { th, ..Default::default() }
    }

    pub fn level(&self, key: &str) -> Level {
        self.gauges.get(key).map_or(Level::Ok, |g| g.level)
    }

    pub fn active(&self) -> Vec<&Finding> {
        self.active.values().collect()
    }

    fn gauge(&mut self, key: &str, raw: Level, t: u64, dwell: u64) -> Option<Level> {
        self.gauges.entry(key.to_string()).or_default().update(raw, t, dwell)
    }

    /// A state is said whenever it changes (quietly when its key spoke lately); a moment (an event, a crash) only when its key
    /// may speak again, or never spoke. The same level still active is not repeated.
    fn announce(&mut self, f: Finding, t: u64) -> Vec<Change> {
        if self.active.get(&f.key).is_some_and(|a| a.level >= f.level) {
            return Vec::new();
        }
        let fresh = !self.cool.seen_before(&f.key);
        let due = self.cool.due(&f.key, f.level, f.kind.cooldown(f.level), t);
        if f.kind.is_state() {
            self.active.insert(f.key.clone(), f.clone());
        }
        if due || fresh || f.kind.is_state() {
            vec![Change::Raised(Finding { quiet: !due, ..f })]
        } else {
            Vec::new()
        }
    }

    fn recover(&mut self, key: &str, kind: Kind) -> Option<Change> {
        self.active.remove(key).map(|f| Change::Recovered { key: key.to_string(), kind, was: f.level })
    }

    /// A state read through a gauge: raised when its level changes, recovered when it is back to normal.
    fn state(&mut self, key: &str, kind: Kind, raw: Level, t: u64, dwell: u64, say: impl Fn(Level) -> Finding) -> Vec<Change> {
        match self.gauge(key, raw, t, dwell) {
            Some(Level::Ok) => self.recover(key, kind).into_iter().collect(),
            Some(l) => self.announce(say(l), t),
            None => Vec::new(),
        }
    }

    pub fn drive_level(&self, free_mb: u32, pct: u8) -> Level {
        if pct < self.th.disk_crit_pct || free_mb < CRIT_MB {
            Level::Crit
        } else if pct < self.th.disk_warn_pct || free_mb < self.th.disk_min_free_mb {
            Level::Warn
        } else {
            Level::Ok
        }
    }

    /// The minute's verdicts on the vitals. `drives`: letter → (free MB, total MB, per cent free); `to_full`: hours until a
    /// drive reaches its critical line (`trend`), for the drives with a trend.
    pub fn minute(
        &mut self,
        t: u64,
        cpu: u8,
        cpu_mean: u8,
        mem: u8,
        commit: u8,
        drives: &BTreeMap<char, (u32, u64, u8)>,
        to_full: &BTreeMap<char, f64>,
        quant: &Quant,
        bucket: usize,
        top_cpu: &[(String, f32)],
        top_mem: &[(String, u32)],
    ) -> Vec<Change> {
        let mut out = Vec::new();
        for (&d, &(free_mb, total, pct)) in drives {
            let key = format!("disk_free:{d}");
            out.extend(self.state(&key, Kind::DiskFree, self.drive_level(free_mb, pct), t, 0, |l| Finding {
                kind: Kind::DiskFree,
                key: key.clone(),
                level: l,
                quiet: false,
                what: format!("drive {d}: low on space ({free_mb} MB of {total} MB free, {pct}%)"),
                detail: vec![("free_mb".into(), free_mb.to_string()), ("total_mb".into(), total.to_string()), ("pct_free".into(), pct.to_string())],
            }));
            // the trend is the early warning: once the drive is low, disk_free says it
            let hours = if self.level(&key) == Level::Ok { to_full.get(&d).copied() } else { None };
            let raw = match hours {
                Some(h) if h <= 24.0 => Level::Crit,
                Some(h) if h <= 72.0 => Level::Warn,
                _ => Level::Ok,
            };
            let tkey = format!("disk_trend:{d}");
            out.extend(self.state(&tkey, Kind::DiskTrend, raw, t, 3600, |l| {
                let h = hours.unwrap_or(0.0);
                Finding {
                    kind: Kind::DiskTrend,
                    key: tkey.clone(),
                    level: l,
                    quiet: false,
                    what: format!("drive {d} is filling up: about {h:.0} hours of space left at this rate"),
                    detail: vec![("hours_to_crit".into(), format!("{h:.0}")), ("free_mb".into(), free_mb.to_string()), ("pct_free".into(), pct.to_string())],
                }
            }));
        }
        let raw = if mem >= self.th.mem_warn_pct + 7 || commit >= 99 { Level::Crit } else if mem >= self.th.mem_warn_pct || commit >= 95 { Level::Warn } else { Level::Ok };
        out.extend(self.state("mem", Kind::Mem, raw, t, 300, |l| Finding {
            kind: Kind::Mem,
            key: "mem".into(),
            level: l,
            quiet: false,
            what: format!("memory is nearly full ({mem}% in use, {commit}% of the commit limit)"),
            detail: vec![("mem_pct".into(), mem.to_string()), ("commit_pct".into(), commit.to_string()), ("top".into(), names_mb(top_mem))],
        }));
        out.extend(self.state("cpu", Kind::Cpu, if cpu >= self.th.cpu_warn_pct { Level::Warn } else { Level::Ok }, t, 600, |l| Finding {
            kind: Kind::Cpu,
            key: "cpu".into(),
            level: l,
            quiet: false,
            what: format!("the CPU has been at {cpu_mean}% for ten minutes"),
            detail: vec![("cpu_pct".into(), cpu.to_string()), ("cpu_mean_10m".into(), cpu_mean.to_string()), ("top".into(), names_pct(top_cpu))],
        }));
        let usual = quant.p95(bucket).unwrap_or(0);
        let unusual = self.level("cpu") == Level::Ok && quant.above(bucket, cpu as u16, 15, 0.5);
        out.extend(self.state("anomaly:cpu", Kind::Anomaly, if unusual { Level::Warn } else { Level::Ok }, t, 300, |l| Finding {
            kind: Kind::Anomaly,
            key: "anomaly:cpu".into(),
            level: l,
            quiet: false,
            what: format!("the CPU is unusually busy for this hour of the week ({cpu}%, usually under {usual}%)"),
            detail: vec![("cpu_pct".into(), cpu.to_string()), ("usual_p95".into(), usual.to_string()), ("bucket".into(), bucket.to_string())],
        }));
        out
    }

    /// The network against its own baseline (`net_kb` over the minute).
    pub fn net(&mut self, t: u64, net_kb: u32, quant: &Quant, bucket: usize) -> Vec<Change> {
        let usual = quant.p95(bucket).unwrap_or(0);
        let unusual = quant.above(bucket, net_kb.min(u16::MAX as u32) as u16, 2048, 1.0);
        self.state("anomaly:net", Kind::Anomaly, if unusual { Level::Warn } else { Level::Ok }, t, 300, |l| Finding {
            kind: Kind::Anomaly,
            key: "anomaly:net".into(),
            level: l,
            quiet: false,
            what: format!("network traffic is unusually heavy for this hour of the week ({net_kb} KB over the minute, usually under {usual} KB)"),
            detail: vec![("net_kb".into(), net_kb.to_string()), ("usual_p95".into(), usual.to_string())],
        })
    }

    /// The processes over the last minute: a program that keeps the CPU, and one that keeps growing.
    pub fn rates(&mut self, t: u64, rates: &[Rate]) -> Vec<Change> {
        let mut out = Vec::new();
        let mut by: HashMap<&str, (f32, usize, f32)> = HashMap::new(); // cpu %, processes, largest private MB
        for r in rates {
            let e = by.entry(r.name.as_str()).or_default();
            e.0 += r.cpu_pct;
            e.1 += 1;
            e.2 = e.2.max(r.private_mb);
        }
        let hot_now: HashSet<&str> = by.iter().filter(|(_, (cpu, _, _))| *cpu >= RUNAWAY_PCT).map(|(n, _)| *n).collect();
        for name in self.hot.keys().filter(|n| !hot_now.contains(n.as_str())).cloned().collect::<Vec<_>>() {
            self.hot.remove(&name);
            out.extend(self.recover(&format!("runaway:{name}"), Kind::Runaway));
        }
        for (name, (cpu, n, private)) in by.iter().filter(|(n, _)| hot_now.contains(*n)) {
            let first = *self.hot.entry(name.to_string()).or_insert(t);
            if t.saturating_sub(first) >= RUNAWAY_AFTER {
                out.extend(self.announce(
                    Finding {
                        kind: Kind::Runaway,
                        key: format!("runaway:{name}"),
                        level: Level::Warn,
                        quiet: false,
                        what: format!("{name} has kept {cpu:.0}% of the CPU for the last ten minutes ({n} process{})", if *n == 1 { "" } else { "es" }),
                        detail: vec![("cpu_pct".into(), format!("{cpu:.0}")), ("processes".into(), n.to_string()), ("private_mb".into(), format!("{private:.0}"))],
                    },
                    t,
                ));
            }
        }
        let alive: HashSet<(u32, u64)> = rates.iter().map(|r| (r.pid, r.born)).collect();
        self.grow.retain(|k, h| {
            let live = alive.contains(k);
            if live {
                h.retain(|(at, _)| at.saturating_add(LEAK_KEEP) > t);
            }
            live
        });
        let mut leaking_now: HashSet<String> = HashSet::new();
        for r in rates {
            let h = self.grow.entry((r.pid, r.born)).or_default();
            h.push((t, r.private_mb));
            if let Some((grew, minutes)) = leak(h, t) {
                leaking_now.insert(r.name.clone());
                out.extend(self.announce(
                    Finding {
                        kind: Kind::Leak,
                        key: format!("leak:{}", r.name),
                        level: Level::Warn,
                        quiet: false,
                        what: format!("{} (pid {}) keeps growing: {grew:.0} MB over the last {minutes} minutes, nothing given back, {:.0} MB now", r.name, r.pid, r.private_mb),
                        detail: vec![("pid".into(), r.pid.to_string()), ("private_mb".into(), format!("{:.0}", r.private_mb)), ("grew_mb".into(), format!("{grew:.0}")), ("minutes".into(), minutes.to_string())],
                    },
                    t,
                ));
            }
        }
        for key in self.active.keys().filter(|k| k.starts_with("leak:") && !leaking_now.contains(&k[5..])).cloned().collect::<Vec<_>>() {
            out.extend(self.recover(&key, Kind::Leak));
        }
        out
    }

    /// One event from the logs. The caller records every event; this says which ones are worth an alert.
    pub fn event(&mut self, t: u64, ev: &Event) -> Vec<Change> {
        let key = format!("event:{}:{}", ev.provider.to_lowercase(), ev.id);
        let line = |max: usize| ev.message.chars().take(max).collect::<String>();
        if let Some((sev, why)) = known::lookup(&ev.provider, ev.id) {
            return self.announce(
                Finding {
                    kind: Kind::Event,
                    key: key.clone(),
                    level: if sev == known::CRIT { Level::Crit } else { Level::Warn },
                    quiet: false,
                    what: why.into(),
                    detail: vec![("log".into(), ev.log.into()), ("message".into(), line(240)), ("data".into(), ev.data_line(240))],
                },
                t,
            );
        }
        if matches!((ev.provider.as_str(), ev.id), ("Application Error", 1000) | ("Application Hang", 1002)) {
            let app = ev.data.iter().find(|(k, _)| k == "AppName").map(|(_, v)| v.as_str()).or_else(|| ev.data.first().map(|(_, v)| v.as_str()));
            if let Some(app) = app.and_then(known::ours) {
                let hang = ev.id == 1002;
                return self.announce(
                    Finding {
                        kind: Kind::Crash,
                        key: format!("crash:{app}"),
                        level: Level::Warn,
                        quiet: false,
                        what: format!("{app}, a WinRust program, {}", if hang { "stopped answering and was closed" } else { "crashed" }),
                        detail: ev.data.iter().filter(|(k, _)| k != "AppName").take(4).map(|(k, v)| (k.clone(), v.chars().take(80).collect())).collect(),
                    },
                    t,
                );
            }
        }
        if ev.level == 1 {
            return self.announce(
                Finding {
                    kind: Kind::Event,
                    key: key.clone(),
                    level: Level::Crit,
                    quiet: false,
                    what: format!("a critical event from {} (id {})", ev.provider, ev.id),
                    detail: vec![("log".into(), ev.log.into()), ("message".into(), line(240)), ("data".into(), ev.data_line(240))],
                },
                t,
            );
        }
        let bkey = format!("burst:{}:{}", ev.provider.to_lowercase(), ev.id);
        let times = self.bursts.entry(bkey.clone()).or_default();
        times.retain(|at| at.saturating_add(BURST_WINDOW) > t);
        times.push(t);
        let count = times.len();
        if count >= BURST {
            return self.announce(
                Finding {
                    kind: Kind::Burst,
                    key: bkey,
                    level: Level::Warn,
                    quiet: false,
                    what: format!("{} errors from {} (id {}) in fifteen minutes", count, ev.provider, ev.id),
                    detail: vec![("log".into(), ev.log.into()), ("count".into(), count.to_string()), ("message".into(), line(240))],
                },
                t,
            );
        }
        Vec::new()
    }
}

fn names_pct(v: &[(String, f32)]) -> String {
    v.iter().map(|(n, p)| format!("{n} {p:.0}%")).collect::<Vec<_>>().join(", ")
}

fn names_mb(v: &[(String, u32)]) -> String {
    v.iter().map(|(n, m)| format!("{n} {m} MB")).collect::<Vec<_>>().join(", ")
}

/// `h` is one process's private memory, a reading a minute, oldest first. Some((grew, minutes)) when the lowest
/// reading of every five minutes rose all through one of the windows and still rises (the process never gave anything
/// back): `grew` is how much higher it is now than the window's first floor. Every bucket of the window needs a reading,
/// so a process is judged by the windows it is old enough for.
fn leak(h: &[(u64, f32)], t: u64) -> Option<(f32, u64)> {
    LEAK_TIERS.iter().find_map(|&(buckets, need)| {
        let since = t.saturating_sub(buckets as u64 * LEAK_BUCKET);
        let low = |i: usize| {
            let (a, b) = (since + i as u64 * LEAK_BUCKET, since + (i as u64 + 1) * LEAK_BUCKET);
            h.iter().filter(|(at, _)| *at > a && *at <= b).map(|(_, mb)| *mb).reduce(f32::min)
        };
        let lows = (0..buckets).map(low).collect::<Option<Vec<_>>>()?;
        let grew = h.last()?.1 - lows[0];
        (grew >= need && lows.windows(2).all(|w| w[1] - w[0] >= LEAK_JITTER)).then_some((grew, buckets as u64 * LEAK_BUCKET / 60))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn th() -> Thresholds {
        Thresholds { disk_warn_pct: 10, disk_crit_pct: 5, disk_min_free_mb: 10_240, mem_warn_pct: 90, cpu_warn_pct: 90 }
    }

    fn mem_point(d: &mut Detector, t: u64, mem: u8, commit: u8) -> Vec<Change> {
        d.minute(t, 5, 5, mem, commit, &BTreeMap::new(), &BTreeMap::new(), &Quant::new(), 0, &[], &[])
    }

    #[test]
    fn a_gauge_rises_after_its_dwell_and_falls_after_a_pause() {
        let mut g = Gauge::default();
        assert_eq!(g.update(Level::Warn, 0, 300), None);
        assert_eq!(g.update(Level::Warn, 299, 300), None);
        assert_eq!(g.update(Level::Warn, 300, 300), Some(Level::Warn));
        assert_eq!(g.update(Level::Crit, 301, 300), None, "a further rise waits again");
        assert_eq!(g.update(Level::Crit, 601, 300), Some(Level::Crit));
        assert_eq!(g.update(Level::Ok, 700, 300), None, "not believed at once");
        assert_eq!(g.update(Level::Ok, 819, 300), None);
        assert_eq!(g.update(Level::Ok, 820, 300), Some(Level::Ok));
        let mut g = Gauge::default();
        assert_eq!(g.update(Level::Warn, 0, 0), Some(Level::Warn), "no dwell: at once");
    }

    #[test]
    fn a_cooldown_lets_a_rise_through_and_remembers() {
        let mut c = Cooldown::default();
        assert!(!c.seen_before("k"));
        assert!(c.due("k", Level::Warn, 10, 100));
        assert!(c.seen_before("k"));
        assert!(!c.due("k", Level::Warn, 10, 109));
        assert!(c.due("k", Level::Crit, 100, 111), "a rise never waits");
        assert!(!c.due("k", Level::Warn, 100, 160), "and then the time counts from the rise");
        assert!(c.due("k", Level::Warn, 100, 211));
    }

    #[test]
    fn a_drive_under_its_lines_is_reported_once_and_recovers_once() {
        let mut d = Detector::new(th());
        let run = |d: &mut Detector, t: u64, drives: &BTreeMap<char, (u32, u64, u8)>| d.minute(t, 1, 1, 10, 10, drives, &BTreeMap::new(), &Quant::new(), 0, &[], &[]);
        let low = BTreeMap::from([('C', (9000, 100_000, 9)), ('D', (2000, 100_000, 2))]);
        let out = run(&mut d, 1000, &low);
        assert!(matches!(&out[..], [Change::Raised(a), Change::Raised(b)] if a.key == "disk_free:C" && a.level == Level::Warn && b.key == "disk_free:D" && b.level == Level::Crit), "{out:?}");
        assert!(run(&mut d, 1060, &low).is_empty(), "nothing new while it stays");
        let back = BTreeMap::from([('C', (50_000, 100_000, 50)), ('D', (2000, 100_000, 2))]);
        assert!(run(&mut d, 1120, &back).is_empty(), "a recovery is believed after two minutes");
        assert!(run(&mut d, 1180, &back).is_empty());
        let out = run(&mut d, 1240, &back);
        assert!(matches!(&out[..], [Change::Recovered { key, kind: Kind::DiskFree, was: Level::Warn }] if key == "disk_free:C"), "{out:?}");
        assert_eq!(d.active().len(), 1);
        let out = run(&mut d, 1300, &low);
        assert!(matches!(&out[..], [Change::Raised(f)] if f.key == "disk_free:C" && f.quiet), "dropping again the same day is a ledger line, not an alarm");
        assert_eq!(d.active().len(), 2);
    }

    #[test]
    fn a_big_drive_is_critical_by_megabytes_and_a_small_one_by_share() {
        let d = Detector::new(th());
        assert_eq!(d.drive_level(2_000, 80), Level::Crit, "3 GB or less is critical on any drive");
        assert_eq!(d.drive_level(9_000, 80), Level::Warn, "under 10 GB");
        assert_eq!(d.drive_level(50_000, 9), Level::Warn, "under 10 %");
        assert_eq!(d.drive_level(50_000, 4), Level::Crit);
        assert_eq!(d.drive_level(50_000, 50), Level::Ok);
    }

    #[test]
    fn a_filling_drive_is_early_warning_and_gives_way_to_the_real_thing() {
        let mut d = Detector::new(th());
        let drives = BTreeMap::from([('C', (50_000, 100_000, 50))]);
        let run = |d: &mut Detector, t: u64, to: &BTreeMap<char, f64>| d.minute(t, 1, 1, 10, 10, &drives, to, &Quant::new(), 0, &[], &[]);
        let full = BTreeMap::from([('C', 40.0)]);
        assert!(run(&mut d, 0, &full).is_empty(), "the trend must hold for an hour");
        let out = run(&mut d, 3600, &full);
        assert!(matches!(&out[..], [Change::Raised(f)] if f.kind == Kind::DiskTrend && f.level == Level::Warn && f.what.contains("40 hours")), "{out:?}");
        assert!(run(&mut d, 3660, &full).is_empty());
        assert!(run(&mut d, 3720, &BTreeMap::new()).is_empty());
        let out = run(&mut d, 3840, &BTreeMap::new());
        assert!(matches!(&out[..], [Change::Recovered { kind: Kind::DiskTrend, .. }]), "{out:?}");
    }

    #[test]
    fn memory_counts_after_five_minutes_and_names_its_processes() {
        let mut d = Detector::new(th());
        assert!(mem_point(&mut d, 0, 95, 50).is_empty());
        assert!(mem_point(&mut d, 299, 95, 50).is_empty());
        let out = mem_point(&mut d, 300, 95, 50);
        assert!(matches!(&out[..], [Change::Raised(f)] if f.kind == Kind::Mem && f.level == Level::Warn), "{out:?}");
        assert!(mem_point(&mut d, 360, 40, 50).is_empty());
        assert!(matches!(mem_point(&mut d, 480, 40, 50)[..], [Change::Recovered { .. }]));
        assert!(mem_point(&mut d, 10_000, 98, 50).is_empty());
        let out = d.minute(10_300, 1, 1, 98, 50, &BTreeMap::new(), &BTreeMap::new(), &Quant::new(), 0, &[], &[("python.exe".into(), 5800)]);
        assert_eq!(out[0], Change::Raised(Finding { kind: Kind::Mem, key: "mem".into(), level: Level::Crit, quiet: false, what: "memory is nearly full (98% in use, 50% of the commit limit)".into(), detail: vec![("mem_pct".into(), "98".into()), ("commit_pct".into(), "50".into()), ("top".into(), "python.exe 5800 MB".into())] }));
    }

    #[test]
    fn a_runaway_is_a_program_whose_processes_hold_the_cpu() {
        let mut d = Detector::new(th());
        let rate = |name: &str, pid: u32, cpu: f32, mb: f32| Rate { pid, born: pid as u64, name: name.into(), cpu_pct: cpu, private_mb: mb, grow_mb_per_min: 0.0 };
        let chrome = [rate("chrome.exe", 1, 40.0, 300.0), rate("chrome.exe", 2, 40.0, 200.0), rate("notepad.exe", 3, 2.0, 10.0)];
        for m in 0..10 {
            assert!(d.rates(m * 60, &chrome).is_empty(), "minute {m}");
        }
        let out = d.rates(600, &chrome);
        assert!(matches!(&out[..], [Change::Raised(f)] if f.kind == Kind::Runaway && f.key == "runaway:chrome.exe" && f.what.contains("80%")), "{out:?}");
        assert!(d.rates(660, &chrome).is_empty(), "said once");
        let out = d.rates(720, &[rate("notepad.exe", 3, 2.0, 10.0)]);
        assert!(matches!(&out[..], [Change::Recovered { key, kind: Kind::Runaway, .. }] if key == "runaway:chrome.exe"), "{out:?}");
    }

    /// The clock starts far from zero: the windows reach back before the first reading, as they do in a resident.
    const T0: u64 = 1_000_000;

    #[test]
    fn a_process_that_keeps_growing_leaks() {
        let mut d = Detector::new(th());
        // 60 MB a minute: the floor of five minutes rises 300 MB each time, a thousand in half an hour
        let grow = |m: u32| Rate { pid: 7, born: 1, name: "kline.exe".into(), cpu_pct: 1.0, private_mb: 300.0 + m as f32 * 60.0, grow_mb_per_min: 60.0 };
        let mut raised = None;
        for m in 0..30 {
            let out = d.rates(T0 + m as u64 * 60, &[grow(m)]);
            if let [Change::Raised(f)] = &out[..] {
                assert!(f.kind == Kind::Leak && f.key == "leak:kline.exe" && f.what.contains("MB over the last 30 minutes"), "{out:?}");
                raised = Some(m);
                break;
            }
            assert!(out.is_empty(), "minute {m}: {out:?}");
        }
        let at = raised.expect("a process gaining 60 MB a minute without a dip is a leak");
        assert!((23..=27).contains(&at), "named at minute {at}");
        assert!(d.rates(T0 + (at + 1) as u64 * 60, &[grow(at + 1)]).is_empty(), "said once while it keeps growing");
        // it stops growing: once the two lowest five-minute floors are level it is a load that finished, not a leak
        let steady = Rate { private_mb: 300.0 + (at + 1) as f32 * 60.0, ..grow(at + 1) };
        for m in at + 2..at + 6 {
            assert!(d.rates(T0 + m as u64 * 60, std::slice::from_ref(&steady)).is_empty(), "minute {m}: the growth is still inside the window");
        }
        let mut recovered = None;
        for m in at + 6..at + 16 {
            let out = d.rates(T0 + m as u64 * 60, std::slice::from_ref(&steady));
            if matches!(&out[..], [Change::Recovered { key, kind: Kind::Leak, .. }] if key == "leak:kline.exe") {
                recovered = Some(m);
                break;
            }
            assert!(out.is_empty(), "minute {m}: {out:?}");
        }
        recovered.expect("the floor stopped rising: a load that finished is no leak any more");
        assert!(d.rates(T0 + 45 * 60, &[]).is_empty(), "a process that is gone leaves nothing");
    }

    #[test]
    fn a_violent_leak_is_named_within_a_quarter_of_an_hour() {
        let mut d = Detector::new(th());
        // 250 MB a minute, from a process born now: only the shortest window fits it, and that one names it in ten minutes
        let grow = |m: u32| Rate { pid: 8, born: 1, name: "chrome.exe".into(), cpu_pct: 1.0, private_mb: m as f32 * 250.0, grow_mb_per_min: 250.0 };
        let mut raised = None;
        for m in 0..13 {
            let out = d.rates(T0 + m as u64 * 60, &[grow(m)]);
            if let [Change::Raised(f)] = &out[..] {
                assert!(f.key == "leak:chrome.exe" && f.what.contains("MB over the last 15 minutes"), "{out:?}");
                raised = Some(m);
                break;
            }
            assert!(out.is_empty(), "minute {m}: {out:?}");
        }
        let at = raised.expect("a process gaining 250 MB a minute is a leak");
        assert!((8..=12).contains(&at), "named at minute {at}");
    }

    #[test]
    fn a_program_that_swallows_and_shrinks_again_is_no_leak() {
        let mut d = Detector::new(th());
        // python.exe in the first hours of the trial: 600 MB up over ten minutes, the same back over the next twelve
        let wave = |m: u32| {
            let x = m % 30;
            Rate { pid: 9, born: 1, name: "python.exe".into(), cpu_pct: 1.0, private_mb: 5_200.0 + 60.0 * x.min(10) as f32 - 50.0 * x.saturating_sub(10).min(12) as f32, grow_mb_per_min: 0.0 }
        };
        for m in 0..180 {
            assert!(d.rates(T0 + m as u64 * 60, &[wave(m)]).is_empty(), "minute {m}");
        }
        assert!(leak(&(0..180).map(|m| (T0 + m as u64 * 60, wave(m).private_mb)).collect::<Vec<_>>(), T0 + 180 * 60).is_none());
    }

    fn ev(provider: &str, id: u32, level: u8, data: &[(&str, &str)]) -> Event {
        Event { log: "System", record: 1, t: 0, provider: provider.into(), id, level, message: "m".into(), data: data.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
    }

    #[test]
    fn the_logs_speak_for_known_events_our_crashes_and_bursts() {
        let mut d = Detector::new(th());
        let out = d.event(0, &ev("disk", 153, 2, &[]));
        assert!(matches!(&out[..], [Change::Raised(f)] if f.kind == Kind::Event && f.level == Level::Warn && f.key == "event:disk:153"), "{out:?}");
        assert!(d.event(1, &ev("disk", 153, 2, &[])).is_empty(), "six hours of quiet per key");
        let out = d.event(2, &ev("Application Error", 1000, 2, &[("AppName", "rtaskmgr-win32.exe"), ("ExceptionCode", "c0000005")]));
        assert!(matches!(&out[..], [Change::Raised(f)] if f.kind == Kind::Crash && f.key == "crash:rtaskmgr-win32.exe"), "{out:?}");
        assert!(d.event(3, &ev("Application Error", 1000, 2, &[("AppName", "chrome.exe")])).is_empty(), "someone else's crash is only counted");
        let out = d.event(4, &ev("Microsoft-Windows-Kernel-Power", 142, 1, &[]));
        assert!(matches!(&out[..], [Change::Raised(f)] if f.level == Level::Crit), "a critical event is an alarm even when unknown");
        for i in 0..4 {
            assert!(d.event(10 + i, &ev("Foo", 5001, 2, &[])).is_empty());
        }
        let out = d.event(20, &ev("Foo", 5001, 2, &[]));
        assert!(matches!(&out[..], [Change::Raised(f)] if f.kind == Kind::Burst && f.key == "burst:foo:5001" && f.what.starts_with("5 errors from Foo")), "{out:?}");
        assert!(d.event(1000, &ev("Foo", 5001, 2, &[])).is_empty(), "the burst aged out");
    }

    #[test]
    fn findings_light_their_own_rule_events() {
        let f = Finding { kind: Kind::DiskFree, key: "disk_free:C".into(), level: Level::Crit, quiet: false, what: String::new(), detail: vec![] };
        assert_eq!(f.triggers(), vec![rules::Event::Crit, rules::Event::DiskLow]);
        let f = Finding { kind: Kind::Cpu, key: "cpu".into(), level: Level::Warn, quiet: false, what: String::new(), detail: vec![] };
        assert_eq!(f.triggers(), vec![rules::Event::Warn, rules::Event::CpuHigh]);
        let f = Finding { kind: Kind::Anomaly, key: "anomaly:net".into(), level: Level::Warn, quiet: false, what: String::new(), detail: vec![] };
        assert_eq!(f.triggers(), vec![rules::Event::Warn, rules::Event::NetHigh]);
        assert_eq!(Kind::Crash.cooldown(Level::Warn), 3600);
        assert_eq!(Kind::Event.cooldown(Level::Warn), 6 * 3600);
        assert_eq!(Kind::Mem.cooldown(Level::Warn), 24 * 3600);
        assert_eq!(f.detail("x"), None);
    }

    #[test]
    fn an_unusually_busy_hour_is_found_without_a_fixed_threshold() {
        let mut q = Quant::new();
        for _ in 0..10 {
            q.push(10, 20);
        }
        let mut d = Detector::new(th());
        let run = |d: &mut Detector, t: u64, cpu: u8| d.minute(t, cpu, cpu, 10, 10, &BTreeMap::new(), &BTreeMap::new(), &q, 10, &[], &[]);
        assert!(run(&mut d, 0, 30).is_empty(), "30 is within 15 of the usual 20");
        for i in 1..6 {
            assert!(run(&mut d, i * 60, 40).is_empty());
        }
        let out = run(&mut d, 360, 40);
        assert!(matches!(&out[..], [Change::Raised(f)] if f.key == "anomaly:cpu" && f.what.contains("usually under 20%")), "{out:?}");
        assert!(d.net(0, 9_000, &q, 10).is_empty(), "five minutes of it");
        let out = d.net(300, 9_000, &q, 10);
        assert!(matches!(&out[..], [Change::Raised(f)] if f.key == "anomaly:net"), "{out:?}");
        assert!(d.net(360, 2_000, &q, 10).is_empty(), "traffic back to normal is not believed at once");
        assert!(matches!(d.net(480, 2_000, &q, 10)[..], [Change::Recovered { .. }]));
    }
}
