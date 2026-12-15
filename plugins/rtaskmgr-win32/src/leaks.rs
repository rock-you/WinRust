//! Resource leak heuristics computed solely from live process snapshots (zero extra syscalls).
use std::collections::{HashMap, HashSet, VecDeque};

const RECORD_INTERVAL_SECS: u64 = 30;
const RETAIN_SECS: u64 = 3600;
const MIN_SPAN_SECS: u64 = 600;
const MIN_SAMPLES: usize = 10;
const HIGH_HANDLES_THRESHOLD: u32 = 10_000;
const HANDLE_GROWTH_DELTA: u32 = 500;
const CHILD_GROWTH_DELTA: usize = 8;
const CHILD_MIN_COUNT: usize = 10;
const CHILD_HIGH_COUNT: usize = 40;
const MIN_ORPHANS: usize = 5;

pub struct LeakProc<'a> {
    pub pid: u32,
    pub ppid: u32,
    pub start: u64,
    pub name: &'a str,
    pub cpu: f32,
    pub handles: u32,
    pub has_window: bool,
    pub is_system: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LeakKind {
    HandleGrowth,
    HighHandles,
    SurvivingChildren,
    IdleOrphans,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeakAlert {
    pub kind: LeakKind,
    pub pid: u32,
    pub name: String,
    pub text: String,
}

#[derive(Clone, Copy)]
struct Sample {
    t: u64,
    handles: u32,
    children: usize,
}

struct InstanceHistory {
    name: String,
    is_system: bool,
    samples: VecDeque<Sample>,
}

struct OrphanState {
    name: String,
    idle_since: Option<u64>,
    last_t: u64,
}

#[derive(Default)]
pub struct LeakTracker {
    last_record: Option<u64>,
    instances: HashMap<(u32, u64), InstanceHistory>,
    orphans: HashMap<(u32, u64), OrphanState>,
}

fn browser_parent(name_lc: &str) -> bool {
    matches!(
        name_lc,
        "chrome.exe" | "msedge.exe" | "firefox.exe" | "brave.exe" | "opera.exe" | "vivaldi.exe" | "arc.exe"
    )
}

impl LeakTracker {
    pub fn record_at(&mut self, now_secs: u64, procs: &[LeakProc<'_>]) {
        if let Some(prev) = self.last_record
            && now_secs.saturating_sub(prev) < RECORD_INTERVAL_SECS
        {
            return;
        }
        self.last_record = Some(now_secs);

        let mut live_pids: HashSet<u32> = HashSet::with_capacity(procs.len());
        let mut child_counts: HashMap<u32, usize> = HashMap::new();
        for p in procs {
            live_pids.insert(p.pid);
            if p.ppid != 0 && p.ppid != p.pid {
                *child_counts.entry(p.ppid).or_insert(0) += 1;
            }
        }

        let mut live_keys: HashSet<(u32, u64)> = HashSet::with_capacity(procs.len());
        for p in procs {
            if p.pid <= 4 {
                continue;
            }
            let key = (p.pid, p.start);
            live_keys.insert(key);

            let children = child_counts.get(&p.pid).copied().unwrap_or(0);
            let hist = self.instances.entry(key).or_insert_with(|| InstanceHistory {
                name: p.name.to_string(),
                is_system: p.is_system,
                samples: VecDeque::new(),
            });
            hist.name = p.name.to_string();
            hist.is_system = p.is_system;
            hist.samples.push_back(Sample { t: now_secs, handles: p.handles, children });
            while let Some(front) = hist.samples.front() {
                if now_secs.saturating_sub(front.t) > RETAIN_SECS {
                    hist.samples.pop_front();
                } else {
                    break;
                }
            }

            let is_orphan = !p.is_system && p.ppid > 4 && !live_pids.contains(&p.ppid) && !p.has_window;
            if is_orphan && p.cpu < 0.1 {
                let st = self.orphans.entry(key).or_insert_with(|| OrphanState {
                    name: p.name.to_string(),
                    idle_since: Some(now_secs),
                    last_t: now_secs,
                });
                if st.idle_since.is_none() {
                    st.idle_since = Some(now_secs);
                }
                st.last_t = now_secs;
            } else {
                self.orphans.remove(&key);
            }
        }

        self.instances.retain(|k, _| live_keys.contains(k));
        self.orphans.retain(|k, _| live_keys.contains(k));
    }

    pub fn alerts(&self) -> Vec<LeakAlert> {
        let mut out = Vec::new();
        for (&(pid, _), hist) in &self.instances {
            if hist.is_system {
                continue;
            }
            let Some(last) = hist.samples.back() else { continue };
            let first = hist.samples.front().unwrap();
            let span = last.t.saturating_sub(first.t);

            if last.handles >= HIGH_HANDLES_THRESHOLD {
                out.push(LeakAlert {
                    kind: LeakKind::HighHandles,
                    pid,
                    name: hist.name.clone(),
                    text: tf!(
                        "Высокое число дескрипторов: «{}» (PID {}) держит {} дескрипторов.",
                        "High handle count: '{}' (PID {}) holds {} handles.",
                        zh: "句柄数过高：「{}」（PID {}）持有 {} 个句柄。",
                        tw: "控制代碼數量過高：「{}」（PID {}）持有 {} 個控制代碼。",
                        hist.name,
                        pid,
                        last.handles
                    ),
                });
            } else if hist.samples.len() >= MIN_SAMPLES
                && span >= MIN_SPAN_SECS
                && first.handles > 0
                && last.handles >= first.handles + HANDLE_GROWTH_DELTA
                && last.handles * 2 >= first.handles * 3
            {
                let mut non_dec = 0usize;
                let total_steps = hist.samples.len() - 1;
                for i in 1..hist.samples.len() {
                    if hist.samples[i].handles >= hist.samples[i - 1].handles {
                        non_dec += 1;
                    }
                }
                if non_dec * 10 >= total_steps * 7 {
                    out.push(LeakAlert {
                        kind: LeakKind::HandleGrowth,
                        pid,
                        name: hist.name.clone(),
                        text: tf!(
                            "Возможная утечка дескрипторов: «{}» (PID {}) вырос с {} до {} за {} мин.",
                            "Possible handle leak: '{}' (PID {}) grew from {} to {} handles over {} min.",
                            zh: "疑似句柄泄漏：「{}」（PID {}）在 {} 分钟内从 {} 增长到 {} 个句柄。",
                            tw: "疑似控制代碼洩漏：「{}」（PID {}）在 {} 分鐘內從 {} 增加至 {} 個控制代碼。",
                            hist.name,
                            pid,
                            span / 60,
                            first.handles,
                            last.handles
                        ),
                    });
                }
            }

            let lc = hist.name.to_lowercase();
            if !browser_parent(&lc) {
                let min_children = hist.samples.iter().map(|s| s.children).min().unwrap_or(0);
                let growing_children = hist.samples.len() >= MIN_SAMPLES
                    && span >= MIN_SPAN_SECS
                    && last.children >= CHILD_MIN_COUNT
                    && last.children >= min_children + CHILD_GROWTH_DELTA;
                if last.children >= CHILD_HIGH_COUNT || growing_children {
                    out.push(LeakAlert {
                        kind: LeakKind::SurvivingChildren,
                        pid,
                        name: hist.name.clone(),
                        text: tf!(
                            "Накопление дочерних процессов: «{}» (PID {}) удерживает {} активных потомков.",
                            "Surviving child processes: '{}' (PID {}) has {} live child processes.",
                            zh: "子进程堆积：「{}」（PID {}）当前挂载了 {} 个存活子进程。",
                            tw: "子處理程序堆積：「{}」（PID {}）目前有 {} 個作用中子處理程序。",
                            hist.name,
                            pid,
                            last.children
                        ),
                    });
                }
            }
        }

        let mut orphan_groups: HashMap<String, (String, u32, usize)> = HashMap::new();
        for (&(pid, _), st) in &self.orphans {
            if let Some(since) = st.idle_since
                && st.last_t.saturating_sub(since) >= MIN_SPAN_SECS
            {
                let e = orphan_groups.entry(st.name.to_lowercase()).or_insert_with(|| (st.name.clone(), pid, 0));
                e.2 += 1;
            }
        }
        for (_, (disp, pid, count)) in orphan_groups {
            if count >= MIN_ORPHANS {
                out.push(LeakAlert {
                    kind: LeakKind::IdleOrphans,
                    pid,
                    name: disp.clone(),
                    text: tf!(
                        "Осиротевшие фоновые процессы: {} простаивающих копий «{}» без родителя.",
                        "Idle orphan group: {} idle '{}' processes with exited parent.",
                        zh: "空闲孤儿进程组：共有 {} 个「{}」空闲进程（父进程已退出）。",
                        tw: "閒置孤立處理程序群組：共有 {} 個「{}」閒置處理程序（父處理程序已結束）。",
                        count,
                        disp
                    ),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(pid: u32, ppid: u32, name: &str, handles: u32) -> LeakProc<'_> {
        LeakProc { pid, ppid, start: 100, name, cpu: 0.0, handles, has_window: false, is_system: false }
    }

    #[test]
    fn high_handles_detected() {
        let mut tr = LeakTracker::default();
        tr.record_at(30, &[mk(100, 10, "leaky.exe", 12_500)]);
        let alerts = tr.alerts();
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].kind, LeakKind::HighHandles);
    }

    #[test]
    fn monotonic_handle_growth_detected() {
        let mut tr = LeakTracker::default();
        for step in 0..=20 {
            let t = 30 + step * 30;
            let handles = 400 + (step as u32) * 50;
            tr.record_at(t, &[mk(200, 10, "worker.exe", handles)]);
        }
        let alerts = tr.alerts();
        assert!(alerts.iter().any(|a| a.kind == LeakKind::HandleGrowth && a.pid == 200));
    }

    #[test]
    fn surviving_children_detected() {
        let mut tr = LeakTracker::default();
        for step in 0..=20 {
            let t = 30 + step * 30;
            let n_kids = if step == 0 { 1 } else { 1 + (step / 2) };
            let mut procs = vec![mk(300, 10, "runner.exe", 120)];
            for k in 0..n_kids {
                procs.push(mk(1000 + k as u32, 300, "sub.exe", 40));
            }
            tr.record_at(t, &procs);
        }
        let alerts = tr.alerts();
        assert!(alerts.iter().any(|a| a.kind == LeakKind::SurvivingChildren && a.pid == 300));
    }

    #[test]
    fn idle_orphans_detected() {
        let mut tr = LeakTracker::default();
        let procs: Vec<LeakProc<'_>> = (0..6).map(|i| mk(400 + i, 9999, "orphan.exe", 50)).collect();
        tr.record_at(30, &procs);
        tr.record_at(630, &procs);
        let alerts = tr.alerts();
        assert!(alerts.iter().any(|a| a.kind == LeakKind::IdleOrphans && a.name == "orphan.exe"));
    }

    #[test]
    fn steady_process_produces_no_alerts() {
        let mut tr = LeakTracker::default();
        for step in 0..=20 {
            let t = 30 + step * 30;
            tr.record_at(t, &[LeakProc { pid: 500, ppid: 1, start: 100, name: "steady.exe", cpu: 0.5, handles: 250, has_window: true, is_system: false }]);
        }
        assert!(tr.alerts().is_empty());
    }
}
