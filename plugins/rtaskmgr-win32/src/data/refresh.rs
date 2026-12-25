use crate::{hw, net, perf, store, suspect, sys};
use std::collections::{HashMap, VecDeque};
use super::{Data, DiskState, EMA_SECS, Gathered, HistAcc, NicState, Proc, gather, push, timestamp};

impl Data {
    /// Вносит готовый опрос. Возвращает сообщения от правил (их показывает интерфейс).
    pub fn apply(&mut self, Gathered { dt, sample, slow }: Gathered) -> Vec<String> {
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
        self.cpu_count = src.sys.cpus().len();
        if self.cpu_brand.is_empty() {
            self.cpu_brand = src.sys.cpus().first().map_or(String::new(), |c| c.brand().trim().to_string());
        }
        self.mem_pct = (100.0 * used as f64 / total as f64) as f32;
        let cores = src.sys.cpus().len().max(1) as f32;
        let cur: HashMap<u32, f32> = src.sys.processes().values().map(|p| (p.pid().as_u32(), p.cpu_usage() / cores)).collect();
        self.ema.retain(|k, _| cur.contains_key(k));
        let ema = (1.0 - (-dt / EMA_SECS).exp()) as f32;
        for (k, v) in &cur {
            let e = self.ema.entry(*k).or_insert(*v);
            *e += ema * (*v - *e);
        }
        if self.etw.is_some() {
            self.net = net::drain().into_iter().map(|(pid, (rx, tx))| (pid, (rx + tx) as f64 / dt)).collect();
        }
        self.sample = sample;
        self.meminfo = perf::mem_info();
        // один запрос к ядру на такт: из него и доля драйверов, и загрузка каждого процессора с временем ядра
        // общая загрузка берётся из тех же счётчиков, что и по процессорам и время ядра: иначе общий график и плитки
        // расходились бы; sysinfo остаётся запасным путём, если ядро не ответило
        let now = sys::cpu_times_each(&mut self.cpu_now).then(|| sys::fold_cpu_times(&self.cpu_now));
        self.cpu_total = if first { 0.0 } else { src.sys.global_cpu_usage() };
        self.core_load.clear();
        if let (Some(fa), Some(fb)) = (self.cpu_prev_fold, now) {
            (self.dpc_pct, self.intr_pct) = sys::dpc_share(sys::totals(&fa), sys::totals(&fb));
            (self.cpu_total, self.cpu_kernel) = sys::core_load(&fa, &fb);
            self.core_load.extend(self.cpu_prev.iter().zip(&self.cpu_now).map(|(x, y)| sys::core_load(x, y)));
        }
        self.cpu_prev_fold = now;
        std::mem::swap(&mut self.cpu_prev, &mut self.cpu_now);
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
        let mut titles = process_titles(slow.titles, self.procs.drain(..).map(|p| (p.pid, p.title)));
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
            let d = p.disk_usage();
            self.procs.push(Proc {
                pid,
                ppid: p.parent().map_or(0, |x| x.as_u32()),
                name,
                exe,
                cpu: cur.get(&pid).copied().unwrap_or(0.0),
                avg: self.ema.get(&pid).copied().unwrap_or(0.0),
                mem: p.memory(),
                commit: p.virtual_memory(), // sysinfo reads PrivateUsage there on Windows
                disk: if first { 0.0 } else { (d.read_bytes + d.written_bytes) as f64 / dt },
                net: self.net.get(&pid).copied().unwrap_or(0.0),
                gpu: self.sample.gpu_by_pid.get(&pid).copied().unwrap_or(0.0),
                reasons,
                user: self.user_cache.entry(pid).or_insert_with(|| sys::process_user(pid).unwrap_or_else(|| t!("СИСТЕМА", "SYSTEM", ja: "SYSTEM", pt: "SYSTEM", zh: "SYSTEM", es: "SYSTEM", tw: "SYSTEM", uk: "СИСТЕМА").into())).clone(),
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
                (r.0 as f64 / dt, r.1 as f64 / dt)
            },
            |n| (n.rx, n.tx),
        );
        // счётчики ядра точнее и дают время в режиме ядра; без них остаётся sysinfo, но тогда и слоя ядра нет
        let per_core: Vec<f32> = if self.core_load.is_empty() { src.sys.cpus().iter().map(|c| c.usage()).collect() } else { self.core_load.iter().map(|c| c.0).collect() };
        let per_core_kernel: Vec<f32> = self.core_load.iter().map(|c| c.1).collect();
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
            let _ = &s;
            s.cores.resize_with(per_core.len(), VecDeque::new);
            for (q, v) in s.cores.iter_mut().zip(per_core) {
                push(q, v);
            }
            s.core_kernel.resize_with(per_core_kernel.len(), VecDeque::new);
            for (q, v) in s.core_kernel.iter_mut().zip(per_core_kernel) {
                push(q, v);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keep_previous_titles_between_snapshots() {
        let old = || [(2, None), (7, Some(String::from("editor")))].into_iter();
        assert_eq!(process_titles(None, old()), HashMap::from([(7, String::from("editor"))]));
        assert!(process_titles(Some(HashMap::new()), old()).is_empty());
    }
}
