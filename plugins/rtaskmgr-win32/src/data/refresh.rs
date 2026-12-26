use crate::{hw, net, perf, store, suspect, sys};
use std::collections::{HashMap, VecDeque};
use super::{Data, DiskState, EMA_SECS, Gathered, HistAcc, NicState, Proc, gather, push, timestamp};

impl Data {
    /// Вносит готовый опрос. Возвращает сообщения от правил (их показывает интерфейс).
    pub fn apply(&mut self, Gathered { dt, real, cpu, sample, slow }: Gathered) -> Vec<String> {
        let src = self.src.clone();
        let src = gather::lock(&src);
        // whole seconds this tick stands for (rules and history count seconds, not ticks); the remainder carries over, so
        // 0.5 s ticks count one second every other tick rather than one per tick
        self.sec_carry += dt;
        let step = self.sec_carry.floor() as u32;
        self.sec_carry -= step as f64;
        self.prev_secs = self.secs;
        self.secs += step;
        self.ticks += 1;
        let first = self.ticks == 1; // первый замер у sysinfo неточный — не рисуем его
        let (used, total) = (src.sys.used_memory(), src.sys.total_memory().max(1));
        (self.mem_used, self.mem_total) = (used, src.sys.total_memory());
        self.mem_pct = (100.0 * used as f64 / total as f64) as f32;
        let cur = cpu.proc_cpu;
        self.ema.retain(|k, _| cur.contains_key(k));
        let ema = (1.0 - (-dt / EMA_SECS).exp()) as f32;
        for (k, v) in &cur {
            let e = self.ema.entry(*k).or_insert(*v);
            *e += ema * (*v - *e);
        }
        if self.etw.is_some() {
            self.net = net::drain().into_iter().map(|(pid, (rx, tx))| (pid, (rx + tx) as f64 / real)).collect();
        }
        self.sample = sample;
        self.meminfo = perf::mem_info();
        (self.dpc_pct, self.intr_pct) = (cpu.dpc_pct, cpu.intr_pct);
        (self.cpu_total, self.cpu_kernel) = (cpu.total, cpu.kernel);
        self.cpu_has_prev = cpu.has_prev;
        self.hung = slow.hung;
        for g in self.gpus.iter_mut() {
            g.temp = slow.temps.get(&g.adapter.luid).copied();
        }
        if let Some(total) = slow.disk_total {
            self.disk_total = total;
        }
        if let Some(svcs) = slow.svcs {
            self.svcs = svcs;
            self.svc_pids.clear();
            for s in self.svcs.iter().filter(|s| s.pid != 0) {
                self.svc_pids.entry(s.pid).or_default().push(s.name.clone());
            }
        }
        // A fresh snapshot replaces all old titles, including those of windows that closed.
        let mut prev_cmds: HashMap<(u32, u64), String> = HashMap::with_capacity(self.procs.len());
        let mut old_titles = Vec::new();
        for p in self.procs.drain(..) {
            if !p.cmd.is_empty() {
                prev_cmds.insert((p.pid, p.start_time), p.cmd);
            }
            if slow.titles.is_none() {
                old_titles.push((p.pid, p.title));
            }
        }
        let mut titles = process_titles(slow.titles, old_titles.into_iter());
        self.procs.reserve(cur.len());

        // ---- processes and suspicious activity ----
        static WINDIR: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let windir = WINDIR.get_or_init(|| std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into()));
        let lang = lang!();
        for p in src.sys.processes().values() {
            let pid = p.pid().as_u32();
            let exe = p.exe().map(|e| e.display().to_string()).filter(|e| !e.is_empty());
            let parent = p.parent().and_then(|pp| src.sys.process(pp)).map(|x| x.name().to_string_lossy());
            let exists = !slow.gone.contains(&pid);
            let sig = match exe.as_deref() {
                Some(e) if !(e.len() >= windir.len() && e.as_bytes()[..windir.len()].eq_ignore_ascii_case(windir.as_bytes())) => self.sig.get(e),
                _ => suspect::Sig::Unknown,
            };
            let name = p.name().to_string_lossy().into_owned();
            let facts = suspect::Facts { name: &name, exe: exe.as_deref(), parent: parent.as_deref(), exists, sig, windir };
            let reasons = self.assessed.reasons(pid, &facts, lang, suspect::assess);
            let used = src.usage.get(&pid).copied().unwrap_or_default();
            let start_time = p.start_time();
            let cmd = reuse_cmd(&mut prev_cmds, pid, start_time, p.cmd());
            self.procs.push(Proc {
                pid,
                ppid: p.parent().map_or(0, |x| x.as_u32()),
                name,
                exe,
                cmd,
                start_time,
                cpu: cur.get(&pid).copied().unwrap_or(0.0),
                avg: self.ema.get(&pid).copied().unwrap_or(0.0),
                mem: used.private_ws,
                commit: used.commit,
                disk: if first { 0.0 } else { src.moved.get(&pid).copied().unwrap_or(0) as f64 / real },
                net: self.net.get(&pid).copied().unwrap_or(0.0),
                gpu: self.sample.gpu_by_pid.get(&pid).copied().unwrap_or(0.0),
                reasons,
                user: self.user_cache.entry(pid).or_insert_with(|| sys::process_user(pid).unwrap_or_else(|| t!("СИСТЕМА", "SYSTEM", ar: "SYSTEM", ja: "SYSTEM", pt: "SYSTEM", zh: "SYSTEM", es: "SYSTEM", tw: "SYSTEM", uk: "СИСТЕМА").into())).clone(),
                title: titles.remove(&pid),
            });
        }
        self.assessed.retain(|pid| cur.contains_key(&pid));
        self.user_cache.retain(|k, _| cur.contains_key(k));
        self.efficiency.retain(|p| cur.contains_key(p));
        self.suspended.retain(|p| cur.contains_key(p));

        // ---- ряды для графиков ----
        let (rx, tx) = self.sample.net.as_ref().map_or_else(
            || {
                let r = src.nets.iter().fold((0u64, 0u64), |a, (_, n)| (a.0 + n.received(), a.1 + n.transmitted()));
                (r.0 as f64 / real, r.1 as f64 / real)
            },
            |n| (n.rx, n.tx),
        );
        if !first {
            let s = &mut self.series;
            push(&mut s.cpu, self.cpu_total);
            push(&mut s.kernel, self.cpu_kernel);
            push(&mut s.mem, self.mem_pct);
            push(&mut s.disk, self.sample.disk_active);
            push(&mut s.rd, (self.sample.disk_read / 1_048_576.0) as f32);
            push(&mut s.wr, (self.sample.disk_write / 1_048_576.0) as f32);
            push(&mut s.rx, (rx * 8.0 / 1000.0) as f32);
            push(&mut s.tx, (tx * 8.0 / 1000.0) as f32);
            push(&mut s.gpu, self.sample.gpu_total);
            // счётчики ядра дают и общую загрузку, и время в режиме ядра; без них остаются нули
            let n = if cpu.cores.is_empty() { self.cpu_count } else { cpu.cores.len() };
            s.cores.resize_with(n, VecDeque::new);
            for (i, q) in s.cores.iter_mut().enumerate() {
                push(q, cpu.cores.get(i).map_or(0.0, |c| c.0));
            }
            s.core_kernel.resize_with(cpu.cores.len(), VecDeque::new);
            for (q, c) in s.core_kernel.iter_mut().zip(&cpu.cores) {
                push(q, c.1);
            }
        }

        // ---- адаптеры, диски, сетевые интерфейсы: состояния и ряды ----
        if !first {
            for g in self.gpus.iter_mut() {
                let smp = self.sample.gpus.get(&g.adapter.luid).cloned().unwrap_or_default();
                let ty = |k: &str| smp.types.get(k).copied().unwrap_or(0.0);
                g.util = smp.total;
                g.ded_used = smp.ded;
                g.shr_used = smp.shr;
                let s = &mut g.series;
                push(&mut s.total, smp.total);
                push(&mut s.g3d, ty("3D"));
                push(&mut s.gcopy, ty("Copy"));
                push(&mut s.genc, ty("VideoEncode"));
                push(&mut s.gdec, ty("VideoDecode"));
                push(&mut s.ded, (smp.ded >> 20) as f32);
                push(&mut s.shr, (smp.shr >> 20) as f32);
            }
            for ds in &self.sample.disks {
                let i = match self.disks.iter().position(|d| d.number == ds.number) {
                    Some(i) => i,
                    None => {
                        self.disks.push(DiskState {
                            number: ds.number,
                            letters: ds.letters.clone(),
                            info: hw::disk_info_for(ds.number),
                            formatted: hw::volumes_total(&ds.letters),
                            active: 0.0,
                            rd: 0.0,
                            wr: 0.0,
                            ms: 0.0,
                            s_active: Default::default(),
                            s_rd: Default::default(),
                            s_wr: Default::default(),
                        });
                        self.disks.len() - 1
                    }
                };
                let d = &mut self.disks[i];
                (d.letters, d.active, d.rd, d.wr, d.ms) = (ds.letters.clone(), ds.active, ds.rd, ds.wr, ds.ms);
                push(&mut d.s_active, ds.active);
                push(&mut d.s_rd, (ds.rd / 1_048_576.0) as f32);
                push(&mut d.s_wr, (ds.wr / 1_048_576.0) as f32);
            }
            // an unplugged disk goes, as adapters do below: the next one can get its number, and would show its name and size
            if !self.sample.disks.is_empty() {
                self.disks.retain(|d| self.sample.disks.iter().any(|s| s.number == d.number));
            }
            self.disks.sort_by_key(|d| d.number);
            for n in &self.sample.nics {
                let i = match self.nics.iter().position(|x| x.name == n.name) {
                    Some(i) => i,
                    None => {
                        self.nics.push(NicState { name: n.name.clone(), rx: 0.0, tx: 0.0, bw: 0.0, s_rx: Default::default(), s_tx: Default::default() });
                        self.nics.len() - 1
                    }
                };
                let x = &mut self.nics[i];
                (x.rx, x.tx, x.bw) = (n.rx, n.tx, n.bw);
                push(&mut x.s_rx, (n.rx * 8.0 / 1000.0) as f32);
                push(&mut x.s_tx, (n.tx * 8.0 / 1000.0) as f32);
            }
            // адаптеры, исчезнувшие из счётчиков (отключили кабель, выключили Wi-Fi), убираем
            let alive: std::collections::HashSet<&String> = self.sample.nics.iter().map(|n| &n.name).collect();
            self.nics.retain(|n| alive.contains(&n.name));
        }

        // ---- правила ----
        let notes = self.apply_rules(step);
        self.rule_cnt.retain(|(_, pid), _| cur.contains_key(pid));

        // ---- история: одна запись в минуту ----
        if !first {
            let io = ((self.sample.disk_read + self.sample.disk_write) / 1024.0) as f32;
            let top = if self.acc.n + step >= 60 { self.top_consumer() } else { String::new() };
            let a = &mut self.acc;
            let w = step as f32; // weighted by the seconds the sample covers: the averages stay per second
            (a.n, a.cpu, a.mem, a.disk, a.net) = (a.n + step, a.cpu + self.cpu_total * w, a.mem + self.mem_pct * w, a.disk + io * w, a.net + ((rx + tx) / 1024.0) as f32 * w);
            if a.n >= 60 {
                let n = a.n as f32;
                store::append_history(&format!("{};{:.0};{:.0};{:.0};{:.0};{}", timestamp(), a.cpu / n, a.mem / n, a.disk / n, a.net / n, top));
                self.acc = HistAcc::default();
            }
        }
        notes
    }
}

/// Размер системного диска, байт.
fn process_titles(fresh: Option<HashMap<u32, String>>, old: impl Iterator<Item = (u32, Option<String>)>) -> HashMap<u32, String> {
    fresh.unwrap_or_else(|| old.filter_map(|(pid, title)| title.map(|t| (pid, t))).collect())
}

fn join_cmd(raw: &[std::ffi::OsString]) -> String {
    raw.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
}

fn reuse_cmd(prev: &mut HashMap<(u32, u64), String>, pid: u32, start_time: u64, raw: &[std::ffi::OsString]) -> String {
    prev.remove(&(pid, start_time)).unwrap_or_else(|| join_cmd(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keep_previous_titles_between_snapshots() {
        let old = || [(2, None), (7, Some(String::from("editor")))].into_iter();
        assert_eq!(process_titles(None, old()), HashMap::from([(7, String::from("editor"))]));
        assert!(process_titles(Some(HashMap::new()), old()).is_empty());
    }

    #[test]
    fn apply_updates_cpu_series_ema_and_empty_core_fallback() {
        use super::super::cpu::CpuSample;
        let mut d = Data::new(store::Settings::default());
        d.ema.insert(999, 50.0);
        let mk = |cpu| Gathered { dt: 1.0, real: 1.0, cpu, sample: Default::default(), slow: Default::default() };

        // Tick 1 is discarded from series, but seeds ema and cpu_has_prev.
        d.apply(mk(CpuSample { proc_cpu: HashMap::from([(10, 0.0)]), has_prev: true, ..Default::default() }));
        assert!(d.cpu_has_prev && d.series.cpu.is_empty() && d.series.cores.is_empty());
        assert!(d.ema.contains_key(&10) && !d.ema.contains_key(&999));

        // Tick 2 writes populated CPU and per-core series.
        d.apply(mk(CpuSample {
            proc_cpu: HashMap::from([(10, 12.5), (20, 0.0)]),
            total: 42.0,
            kernel: 15.0,
            cores: vec![(30.0, 10.0), (54.0, 20.0)],
            dpc_pct: 1.2,
            intr_pct: 0.4,
            has_prev: true,
        }));
        assert_eq!((d.cpu_total, d.cpu_kernel, d.dpc_pct, d.intr_pct, d.cpu_has_prev), (42.0, 15.0, 1.2, 0.4, true));
        assert_eq!(d.series.cpu.back().copied(), Some(42.0));
        assert_eq!(d.series.kernel.back().copied(), Some(15.0));
        assert_eq!(d.series.cores.len(), 2);
        assert_eq!(d.series.cores[0].back().copied(), Some(30.0));
        assert_eq!(d.series.cores[1].back().copied(), Some(54.0));
        assert_eq!(d.series.core_kernel.len(), 2);
        assert_eq!(d.series.core_kernel[0].back().copied(), Some(10.0));
        assert_eq!(d.series.core_kernel[1].back().copied(), Some(20.0));
        assert!(d.ema.contains_key(&10) && d.ema.contains_key(&20));

        // Tick 3 with empty cores falls back to 0.0 per logical CPU and clears core_kernel.
        d.apply(mk(CpuSample::default()));
        assert!(!d.cpu_has_prev);
        assert_eq!(d.series.cores.len(), d.cpu_count);
        assert!(d.series.cores.iter().all(|q| q.back().copied() == Some(0.0)));
        assert!(d.series.core_kernel.is_empty());
    }

    #[test]
    fn reuse_cmd_caches_by_pid_and_start_time_and_refreshes_on_reuse() {
        use std::ffi::OsString;
        let args = |xs: &[&str]| xs.iter().map(OsString::from).collect::<Vec<_>>();
        let mut prev = HashMap::new();
        assert_eq!(reuse_cmd(&mut prev, 42, 100, &args(&["app.exe", "--flag"])), "app.exe --flag");
        assert_eq!(reuse_cmd(&mut prev, 42, 100, &[]), "");
        prev.insert((42, 100), String::from("cached --arg"));
        assert_eq!(reuse_cmd(&mut prev, 42, 100, &args(&["ignored"])), "cached --arg");
        prev.insert((42, 100), String::from("stale"));
        assert_eq!(reuse_cmd(&mut prev, 42, 200, &args(&["new.exe", "/q"])), "new.exe /q");
    }

    #[test]
    fn apply_preserves_cmd_and_start_time_across_ticks() {
        let mut d = Data::new(store::Settings::default());
        let me = std::process::id();
        d.refresh();
        let cmd1 = super::super::process_cmd(&d, me);
        let st1 = d.procs.iter().find(|p| p.pid == me).unwrap().start_time;
        assert!(!cmd1.is_empty() && st1 > 0);

        // Tick 2: non-empty cmd is reused when (pid, start_time) matches.
        d.procs.iter_mut().find(|p| p.pid == me).unwrap().cmd = String::from("cached-cmd");
        d.apply(Gathered { dt: 1.0, real: 1.0, cpu: Default::default(), sample: Default::default(), slow: Default::default() });
        assert_eq!(super::super::process_cmd(&d, me), "cached-cmd");
        assert_eq!(d.procs.iter().find(|p| p.pid == me).unwrap().start_time, st1);

        // Tick 3: a different start_time (PID reuse) refreshes cmd from sysinfo.
        d.procs.iter_mut().find(|p| p.pid == me).unwrap().start_time = st1.wrapping_sub(1);
        d.apply(Gathered { dt: 1.0, real: 1.0, cpu: Default::default(), sample: Default::default(), slow: Default::default() });
        assert_eq!(super::super::process_cmd(&d, me), cmd1);
        assert_eq!(d.procs.iter().find(|p| p.pid == me).unwrap().start_time, st1);

        // Tick 4: an empty cmd is not cached, so sysinfo's cmd is read again.
        d.procs.iter_mut().find(|p| p.pid == me).unwrap().cmd.clear();
        d.apply(Gathered { dt: 1.0, real: 1.0, cpu: Default::default(), sample: Default::default(), slow: Default::default() });
        assert_eq!(super::super::process_cmd(&d, me), cmd1);
    }
}
