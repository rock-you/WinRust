use std::{sync::Once, thread, time::{Duration, SystemTime, UNIX_EPOCH}};
use windows_sys::Win32::System::{
    DataExchange::{GlobalAddAtomW, GlobalDeleteAtom},
    Threading::{GetActiveProcessorGroupCount, GetCurrentProcess, GetCurrentThread, GetProcessAffinityMask, SetThreadAffinityMask},
};

const LOW: usize = 24;
const TARGET: usize = 192;
const BATCH: usize = 96;

struct Affinity(usize);

impl Affinity {
    fn pin(mask: usize) -> Option<Self> {
        let previous = unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) };
        if previous == 0 { None } else { Some(Self(previous)) }
    }
}

impl Drop for Affinity {
    fn drop(&mut self) {
        unsafe { SetThreadAffinityMask(GetCurrentThread(), self.0); }
    }
}

struct TemporaryAtoms(Vec<u16>);

impl TemporaryAtoms {
    fn allocate(names: &[Vec<u16>]) -> Self {
        let mut ids = Vec::with_capacity(names.len());
        for name in names {
            let atom = unsafe { GlobalAddAtomW(name.as_ptr()) };
            if atom == 0 { break; }
            ids.push(atom);
        }
        Self(ids)
    }

    fn release(&mut self, count: usize) {
        for id in self.0.drain(self.0.len().saturating_sub(count)..) {
            unsafe { GlobalDeleteAtom(id); }
        }
    }
}

impl Drop for TemporaryAtoms {
    fn drop(&mut self) { self.release(self.0.len()); }
}

fn transferable(allocated: usize, needed: usize) -> usize {
    allocated.saturating_sub(TARGET).min(needed).min(BATCH)
}

fn replenish(names: &[Vec<u16>], processors: &[usize], receiver: usize, available: usize) {
    let mut needed = TARGET.saturating_sub(available);
    for &donor in processors {
        if donor == receiver { continue; }
        let Some(_donor) = Affinity::pin(donor) else { continue };
        while needed > 0 {
            let mut atoms = TemporaryAtoms::allocate(&names[..TARGET + BATCH.min(needed)]);
            let count = transferable(atoms.0.len(), needed);
            if count == 0 { break; }
            {
                let Some(_receiver) = Affinity::pin(receiver) else { return };
                atoms.release(count);
            }
            needed -= count;
        }
        if needed == 0 { break; }
    }
}

fn check(names: &[Vec<u16>]) {
    let (mut process, mut system) = (0, 0);
    if unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut process, &mut system) } == 0 { return; }
    let processors: Vec<_> = (0..usize::BITS).map(|bit| 1usize << bit).filter(|mask| process & mask != 0).collect();
    if processors.len() < 2 { return; }
    for &target in &processors {
        let available = {
            let Some(_bound) = Affinity::pin(target) else { continue };
            let atoms = TemporaryAtoms::allocate(&names[..LOW]);
            atoms.0.len()
        };
        if available < LOW { replenish(names, &processors, target, available); }
    }
}

fn atom_names(count: usize) -> Vec<Vec<u16>> {
    let pid = std::process::id();
    let tick = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    (0..count).map(|i| format!("WinRust.TrayReserve.{pid}.{tick}.{i}\0").encode_utf16().collect()).collect()
}

pub(super) fn start_if_requested() {
    static START: Once = Once::new();
    if std::env::var("WINRUST_TRAY_ATOM_RESERVE").as_deref() != Ok("1") || unsafe { GetActiveProcessorGroupCount() } != 1 { return; }
    START.call_once(|| {
        let _ = thread::Builder::new().name("tray-reserve".into()).spawn(|| {
            let names = atom_names(TARGET + BATCH);
            loop {
                check(&names);
                thread::sleep(Duration::from_secs(60));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_the_donor_reserve_and_caps_each_batch() {
        assert_eq!(transferable(0, TARGET), 0);
        assert_eq!(transferable(TARGET, TARGET), 0);
        assert_eq!(transferable(TARGET + 3, TARGET), 3);
        assert_eq!(transferable(1024, 1), 1);
        assert_eq!(transferable(1024, TARGET), BATCH);
    }

    #[test]
    fn drops_only_the_temporary_references() {
        use windows_sys::Win32::System::DataExchange::GlobalFindAtomW;
        let names = atom_names(3);
        let exists = |index: usize| unsafe { GlobalFindAtomW(names[index].as_ptr()) != 0 };
        let independent = TemporaryAtoms::allocate(&names[..1]);
        assert_eq!(independent.0.len(), 1);
        {
            let mut batch = TemporaryAtoms::allocate(&names);
            assert_eq!(batch.0.len(), 3);
            batch.release(1);
            assert!(exists(0) && exists(1) && !exists(2));
        }
        assert!(exists(0) && !exists(1) && !exists(2));
        drop(independent);
        assert!(!exists(0));
    }
}
