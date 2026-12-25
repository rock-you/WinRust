//! То, что опрос читает не каждый такт или может ждать другую программу, диск или драйвер: службы, заголовки окон,
//! зависшие окна, объём диска, файлы процессов, температура GPU. Идёт в потоке опроса (`gather`), не в окне.
use crate::{gpu, hw, suspect, sys};
use std::collections::{HashMap, HashSet};
use sysinfo::System;

type Luid = (u32, i32);

/// Что помнит опрос между тактами.
#[derive(Default)]
pub struct Slow {
    /// Видеоадаптеры (LUID, производитель), чью температуру читать; пусто — не читать.
    pub(super) temps_of: Vec<(Luid, u32)>,
    ticks: u32,
    secs: f64,
    prev: f64,
    nvml: Option<hw::Nvml>,
    nvml_tried: bool,
    /// По PID: сколько проверок подряд файла нет, и секунда следующей проверки.
    files: HashMap<u32, (u8, f64)>,
}

/// `None` — на этом такте не читалось, остаётся прежнее.
#[derive(Default)]
pub(super) struct SlowSample {
    pub svcs: Option<Vec<sys::Svc>>,
    pub titles: Option<HashMap<u32, String>>,
    pub disk_total: Option<u64>,
    pub hung: Vec<(u32, String)>,
    pub temps: HashMap<Luid, f32>,
    /// Процессы, файла которых нет.
    pub gone: HashSet<u32>,
}

impl Slow {
    pub(super) fn read(&mut self, dt: f64, sys: &System) -> SlowSample {
        self.pass(dt);
        SlowSample {
            svcs: self.every(5.0).then(sys::services),
            titles: self.every(2.0).then(sys::window_titles),
            disk_total: self.every(30.0).then(disk_capacity),
            hung: sys::hung_windows(),
            temps: self.temps(),
            gone: self.gone(sys.processes().values().map(|p| (p.pid().as_u32(), p.exe().map(|e| e.display().to_string()).unwrap_or_default()))),
        }
    }

    fn pass(&mut self, dt: f64) {
        self.ticks += 1;
        self.prev = self.secs;
        self.secs += dt;
    }

    /// Как `Data::every`: на первом такте, и когда счёт секунд перешёл кратное `period`.
    fn every(&self, period: f64) -> bool {
        self.ticks == 1 || (self.prev / period).floor() != (self.secs / period).floor()
    }

    fn temps(&mut self) -> HashMap<Luid, f32> {
        let mut out = HashMap::new();
        for &(luid, vendor) in &self.temps_of {
            let mut t = gpu::temperature(luid);
            if t.is_none() && vendor == 0x10DE {
                // запасной путь для NVIDIA, если драйвер не отдаёт температуру через D3DKMT
                if !self.nvml_tried {
                    self.nvml_tried = true;
                    self.nvml = hw::Nvml::new();
                }
                t = self.nvml.as_ref().and_then(|n| n.temp()).map(|t| t as f32);
            }
            out.extend(t.map(|t| (luid, t)));
        }
        out
    }

    /// «Файла нет» подтверждаем двумя проверками подряд (через 3 с), иначе проверяем раз в минуту.
    fn gone(&mut self, procs: impl Iterator<Item = (u32, String)>) -> HashSet<u32> {
        let mut was = std::mem::take(&mut self.files); // завершившиеся процессы не переходят в новый список
        let mut gone = HashSet::new();
        for (pid, exe) in procs {
            let (mut missing, mut next) = was.remove(&pid).unwrap_or((0, 0.0));
            if self.secs >= next {
                missing = if suspect::file_missing(&exe) { missing.saturating_add(1) } else { 0 };
                next = self.secs + if missing == 1 { 3.0 } else { 60.0 };
            }
            if missing >= 2 {
                gone.insert(pid);
            }
            self.files.insert(pid, (missing, next));
        }
        gone
    }
}

fn disk_capacity() -> u64 {
    use sysinfo::Disks;
    Disks::new_with_refreshed_list()
        .map(|d| (&d).into_iter().find(|x| x.mount_point().to_string_lossy().to_uppercase().starts_with("C:")).map_or(0, |x| x.total_space()))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_count_seconds_not_ticks() {
        let mut s = Slow::default();
        s.pass(0.5);
        assert!(s.every(2.0), "the first tick reads everything");
        let read: Vec<bool> = (0..6).map(|_| { s.pass(0.5); s.every(2.0) }).collect();
        assert_eq!(read, [false, false, true, false, false, false]);
    }

    #[test]
    fn a_missing_file_takes_two_looks() {
        let procs = || [(7, r"C:\no\such\file.exe".to_string()), (8, String::new())].into_iter();
        let mut s = Slow::default();
        s.pass(1.0);
        assert!(s.gone(procs()).is_empty());
        s.pass(1.0);
        assert!(s.gone(procs()).is_empty(), "not looked again yet");
        s.pass(3.0);
        assert_eq!(s.gone(procs()), HashSet::from([7]));
        s.gone(std::iter::empty());
        assert!(s.files.is_empty());
    }
}
