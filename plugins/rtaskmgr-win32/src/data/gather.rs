//! Медленная часть такта: опрос процессов, сети и счётчиков PDH, 15–45 мс (замер на этом ПК). В окне она идёт в своём
//! потоке, иначе прокрутка и наведение замирали бы на каждом такте; `Data::apply` забирает готовое.
use super::{Data, slow::{Slow, SlowSample}, warm};
use crate::perf;
use std::{sync::{Arc, Mutex, MutexGuard}, time::Instant};
use sysinfo::{Networks, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Опрашиваемые источники. Замок занят, пока идёт опрос.
pub struct Sources {
    pub sys: System,
    pub(super) nets: Networks,
    pub(super) perf: Option<perf::Perf>,
    pub(super) prev: Instant,
    pub(super) slow: Slow,
}

/// Что дал опрос, кроме того, что осталось в `Sources`.
pub struct Gathered {
    pub(super) dt: f64,
    pub(super) sample: perf::Sample,
    pub(super) slow: SlowSample,
}

pub(super) fn lock(src: &Mutex<Sources>) -> MutexGuard<'_, Sources> {
    src.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn gather(src: &Mutex<Sources>) -> Gathered {
    let s = &mut *lock(src);
    let dt = s.prev.elapsed().as_secs_f64().clamp(0.3, 5.0);
    s.prev = Instant::now();
    s.sys.refresh_cpu_usage();
    s.sys.refresh_memory();
    let kind = ProcessRefreshKind::nothing()
        .with_cpu()
        .with_memory()
        .with_disk_usage()
        .with_exe(UpdateKind::OnlyIfNotSet)
        .with_cmd(UpdateKind::OnlyIfNotSet);
    s.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    s.nets.refresh(true);
    Gathered { dt, sample: s.perf.as_mut().map(|p| p.sample()).unwrap_or_default(), slow: s.slow.read(dt, &s.sys) }
}

impl Data {
    /// Источники для опроса в другом потоке.
    pub fn sources(&mut self) -> Arc<Mutex<Sources>> {
        self.take_warm();
        let temps = self.want_gpu_temp || self.cfg.gpu_temp_always;
        let of = self.gpus.iter().filter(|_| temps).map(|g| (g.adapter.luid, g.adapter.vendor)).collect();
        self.src().slow.temps_of = of;
        self.src.clone()
    }

    /// Процессы и память из последнего опроса; ждёт, если опрос как раз идёт.
    pub fn src(&self) -> MutexGuard<'_, Sources> {
        lock(&self.src)
    }

    /// Один такт целиком в этом потоке: первый такт окна (до показа ждать некого) и тесты.
    pub fn refresh(&mut self) -> Vec<String> {
        let g = gather(&self.sources());
        self.apply(g)
    }

    /// Забирает готовое из фоновой подготовки запуска (#1790): адаптеры и счётчики PDH. Не блокирует:
    /// пока поток не кончил, `gpus` пуст и `perf` нет — первый такт это переживает.
    fn take_warm(&mut self) {
        let Some(rx) = self.warm.take() else { return };
        match warm::poll(&rx) {
            warm::Ready::Pending => self.warm = Some(rx),
            warm::Ready::Done((g, p)) => {
                self.gpus = g;
                self.src().perf = p;
            }
            warm::Ready::Failed => {}
        }
    }
}
