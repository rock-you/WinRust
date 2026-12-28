//! Coalesced background Core Audio writer for per-app volume drags and mute toggles.
//!
//! Keeps COM endpoint enumeration and `ISimpleAudioVolume` calls off the flyout UI thread,
//! coalesces pending writes per app id without dropping other apps' updates, and caches
//! `ISimpleAudioVolume` handles only during active drags.

use std::ptr::null;
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering::{Acquire, Release}},
};
use windows::Win32::{
    Media::Audio::ISimpleAudioVolume,
    System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingAppOp {
    id: u64,
    pids: Vec<u32>,
    vol: Option<i32>,
    muted: Option<bool>,
    keep_cache: bool,
}

#[derive(Default)]
struct WriteQueue {
    ops: Vec<PendingAppOp>,
    clear_cache: bool,
    active: bool,
}

impl WriteQueue {
    fn push_volume(&mut self, id: u64, pids: Vec<u32>, vol: i32, muted: bool, keep_cache: bool) {
        let vol = vol.clamp(0, 100);
        if let Some(entry) = self.ops.iter_mut().find(|o| o.id == id) {
            entry.pids = pids;
            entry.vol = Some(vol);
            entry.muted = Some(muted);
            entry.keep_cache = keep_cache;
        } else {
            self.ops.push(PendingAppOp { id, pids, vol: Some(vol), muted: Some(muted), keep_cache });
        }
        if keep_cache {
            self.clear_cache = false;
        }
    }

    fn push_mute(&mut self, id: u64, pids: Vec<u32>, muted: bool) {
        if let Some(entry) = self.ops.iter_mut().find(|o| o.id == id) {
            entry.pids = pids;
            entry.muted = Some(muted);
            entry.keep_cache = false;
        } else {
            self.ops.push(PendingAppOp { id, pids, vol: None, muted: Some(muted), keep_cache: false });
        }
    }

    fn request_clear(&mut self) {
        self.clear_cache = true;
    }

    fn is_busy(&self) -> bool {
        self.active || !self.ops.is_empty()
    }

    fn take(&mut self) -> Option<(Option<PendingAppOp>, bool)> {
        if !self.ops.is_empty() {
            self.active = true;
            return Some((Some(self.ops.remove(0)), false));
        }
        if self.clear_cache {
            self.clear_cache = false;
            return Some((None, true));
        }
        None
    }

    /// Marks the active op finished; returns `true` only when no more writes remain queued.
    fn finish_op(&mut self) -> bool {
        self.active = false;
        !self.is_busy()
    }
}

struct CachedHandles {
    id: u64,
    pids: Vec<u32>,
    vols: Vec<ISimpleAudioVolume>,
    last_mute: Option<bool>,
}

type SharedQueue = Arc<(Mutex<WriteQueue>, Condvar)>;
static WRITER: Mutex<Option<SharedQueue>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);

/// True while a volume or mute write is queued or executing on the background COM worker.
pub(super) fn busy() -> bool {
    BUSY.load(Acquire)
}

fn worker() -> Option<SharedQueue> {
    let mut slot = WRITER.lock().unwrap();
    if let Some(pair) = slot.as_ref() {
        return Some(Arc::clone(pair));
    }
    let pair = Arc::new((Mutex::new(WriteQueue::default()), Condvar::new()));
    let bg = Arc::clone(&pair);
    let started = crate::shared::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let (lock, cvar) = &*bg;
        let mut cache: Option<CachedHandles> = None;
        loop {
            let (op, clear) = {
                let mut q = lock.lock().unwrap();
                loop {
                    if let Some(work) = q.take() {
                        break work;
                    }
                    q = cvar.wait(q).unwrap();
                }
            };
            if let Some(op) = op {
                apply_op(&mut cache, op);
                let drained = {
                    let mut q = lock.lock().unwrap();
                    let idle = q.finish_op();
                    if idle {
                        BUSY.store(false, Release);
                    }
                    idle
                };
                if drained {
                    crate::fly::wake_reads(crate::fly::READS_READY);
                }
            }
            if clear {
                cache = None;
            }
        }
    });
    if !started {
        return None;
    }
    *slot = Some(Arc::clone(&pair));
    Some(pair)
}

fn ensure_cache<'a>(cache: &'a mut Option<CachedHandles>, id: u64, pids: &[u32]) -> &'a mut CachedHandles {
    let reuse = cache.as_ref().is_some_and(|c| c.id == id && c.pids == pids && !c.vols.is_empty());
    if !reuse {
        let vols = winrust_common::audio::app_volumes(pids);
        *cache = Some(CachedHandles { id, pids: pids.to_vec(), vols, last_mute: None });
    }
    cache.as_mut().unwrap()
}

fn apply_op(cache: &mut Option<CachedHandles>, op: PendingAppOp) {
    let entry = ensure_cache(cache, op.id, &op.pids);
    let mut ok = !entry.vols.is_empty();
    let write_mute = op.muted.filter(|&m| !op.keep_cache || entry.last_mute != Some(m));
    for a in &entry.vols {
        unsafe {
            if let Some(vol) = op.vol {
                if a.SetMasterVolume(vol as f32 / 100.0, null()).is_err() {
                    ok = false;
                }
            }
            if let Some(m) = write_mute {
                if a.SetMute(m, null()).is_err() {
                    ok = false;
                }
            }
        }
    }
    if ok && op.keep_cache {
        if let Some(m) = op.muted {
            entry.last_mute = Some(m);
        }
    } else {
        *cache = None;
    }
}

pub(super) fn set_volume(id: u64, pids: Vec<u32>, vol: i32, muted: bool, keep_cache: bool) {
    let Some(pair) = worker() else { return };
    {
        let mut q = pair.0.lock().unwrap();
        q.push_volume(id, pids, vol, muted, keep_cache);
        BUSY.store(true, Release);
    }
    pair.1.notify_one();
}

pub(super) fn set_mute(id: u64, pids: Vec<u32>, muted: bool) {
    let Some(pair) = worker() else { return };
    {
        let mut q = pair.0.lock().unwrap();
        q.push_mute(id, pids, muted);
        BUSY.store(true, Release);
    }
    pair.1.notify_one();
}

pub(super) fn release_cache() {
    if let Some(pair) = WRITER.lock().unwrap().as_ref().cloned() {
        pair.0.lock().unwrap().request_clear();
        pair.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_volume_updates_coalesce_per_app_without_dropping_other_apps() {
        let mut q = WriteQueue::default();
        assert!(!q.is_busy());
        q.push_volume(10, vec![10, 11], 25, false, true);
        q.push_mute(20, vec![20], true);
        q.push_volume(10, vec![10, 11], 60, false, true);
        q.push_mute(10, vec![10, 11], true);
        assert!(q.is_busy());
        assert_eq!(
            q.take(),
            Some((Some(PendingAppOp { id: 10, pids: vec![10, 11], vol: Some(60), muted: Some(true), keep_cache: false }), false))
        );
        // Completing the coalesced first entry must NOT mark the queue idle while app 20 is still queued.
        assert!(!q.finish_op());
        assert!(q.is_busy());
        assert_eq!(
            q.take(),
            Some((Some(PendingAppOp { id: 20, pids: vec![20], vol: None, muted: Some(true), keep_cache: false }), false))
        );
        assert!(q.is_busy());
        assert!(q.finish_op());
        assert!(!q.is_busy());
        assert_eq!(q.take(), None);
    }

    #[test]
    fn clear_cache_runs_after_pending_final_write() {
        let mut q = WriteQueue::default();
        q.push_volume(7, vec![7], 42, false, true);
        q.request_clear();
        assert_eq!(
            q.take(),
            Some((Some(PendingAppOp { id: 7, pids: vec![7], vol: Some(42), muted: Some(false), keep_cache: true }), false))
        );
        assert!(q.finish_op());
        assert_eq!(q.take(), Some((None, true)));
        assert_eq!(q.take(), None);
    }
}
