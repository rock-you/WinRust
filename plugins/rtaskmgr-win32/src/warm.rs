//! Разовая тяжёлая подготовка запуска в фоновом потоке: перечисление видеоадаптеров (DXGI, проба Direct3D 12
//! по каждому адаптеру), NPU, создание счётчиков PDH с их первым сбором и статические сведения о системе.
//! Вместе это сотни миллисекунд, на медленном ПК — секунды; до первого показа окна делать это на UI-потоке
//! нельзя: окно уже видно, а оно не отвечает. `Data::new` забирает готовое сразу, `Data::refresh` — когда
//! приходит позже первых тактов.
use crate::data::{GpuSeries, GpuState, NpuState};
use crate::{gpu, hw, perf};
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Готовые адаптеры, счётчики и статические сведения (`None` — PDH не поднялся).
pub type WarmInit = (Vec<GpuState>, Vec<NpuState>, Option<perf::Perf>, perf::SysInfo);

pub fn start() -> Receiver<WarmInit> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let gpus = gpu::adapters()
            .into_iter()
            .map(|a| GpuState { reg: hw::gpu_registry(&a.name), adapter: a, util: 0.0, ded_used: 0, shr_used: 0, temp: None, low_power: false, series: GpuSeries::default() })
            .collect();
        let npus = gpu::npus()
            .into_iter()
            .map(|a| NpuState { adapter: a, util: 0.0, series: VecDeque::default() })
            .collect();
        let _ = tx.send((gpus, npus, perf::Perf::new(), perf::static_info()));
    });
    rx
}

/// Что уже готово из фоновой подготовки.
pub enum Ready<T> {
    Pending,
    Done(T),
    Failed, // поток завершился, ничего не прислав (паника в DXGI/D3D12): ждать больше нечего
}

pub fn poll<T>(rx: &Receiver<T>) -> Ready<T> {
    match rx.try_recv() {
        Ok(v) => Ready::Done(v),
        Err(TryRecvError::Empty) => Ready::Pending,
        Err(TryRecvError::Disconnected) => Ready::Failed,
    }
}

impl crate::data::Data {
    /// Готовая фоновая подготовка запуска: подставляет адаптеры и счётчики, когда поток их принёс
    /// (первый такт после старта; поток погиб с паникой в DXGI/D3D12 — живём с пустыми списками).
    pub(crate) fn take_warm(&mut self) {
        let Some(rx) = self.warm.take() else { return };
        match poll(&rx) {
            Ready::Done((gpus, npus, perf, sysinfo)) => {
                self.gpus = gpus;
                self.npus = npus;
                self.perf = perf;
                self.sysinfo = sysinfo;
            }
            Ready::Pending => self.warm = Some(rx), // ждём дальше
            Ready::Failed => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_tells_pending_from_arrived_and_from_a_finished_worker() {
        let (tx, rx) = mpsc::channel::<WarmInit>();
        assert!(matches!(poll(&rx), Ready::Pending));
        tx.send((vec![], vec![], None, perf::SysInfo::default())).unwrap();
        assert!(matches!(poll(&rx), Ready::Done((gpus, npus, perf, _)) if gpus.is_empty() && npus.is_empty() && perf.is_none()));
        drop(tx);
        assert!(matches!(poll(&rx), Ready::Failed));
    }
}
