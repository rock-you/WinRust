//! rust-explorer: how many Shell thumbnail decodes may run at once (#4267). Workers take a decode slot
//! here BEFORE popping an ask from `thumbq`, so at most `decode_limit` full decode-and-scales run at the
//! same time however many workers were spawned, and a worker waiting for a slot holds no ask hostage:
//! when it wakes, `thumbq::next` still picks nearest-first among everything queued by then.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Concurrent Shell thumbnail decodes in flight right now (see `decode_limit`).
static ACTIVE_DECODERS: AtomicUsize = AtomicUsize::new(0);

/// How many thumbnail decodes may run at once (#4267): half the cores (2..=4) as the worker count has always
/// been, but at large sizes — where one decode-and-scale of a full-screen screenshot costs a tenth of a
/// second or more — at most two on bigger machines and only one on ≤4 logical cores, where two workers
/// (the old count on such a machine) already saturated every core and ghosted the explorer window as Not
/// Responding. A worker waiting for a slot holds no ask (it takes the slot before popping, see `sh::clip`),
/// so it cannot strand a high-priority row behind later prefetched work; the queue's in-flight accounting
/// keeps queued + in flight under its own cap meanwhile.
///
/// `inflight` in `thumbq` counts every popped ask, so this gate and the queue cap bound the same work from
/// two sides: cores busy, and asks outstanding.
pub(super) fn decode_limit(px: i32, cores: usize) -> usize {
    let half = (cores / 2).clamp(2, 4);
    if px >= 192 { if cores <= 4 { 1 } else { 2 } } else { half }
}

/// Whether the size flipped while a worker waited for its decode slot or its ask (#4267): the slot was
/// taken for `gate_px`'s concurrency category, so decoding now would pin the stale category and produce
/// bitmaps at the old edge — `install_bmp` rejects `px != thumb()` and bounces the row. The popped ask
/// goes back counted (its slot transferred) and the next iteration retakes the gate at the current size;
/// a worker spinning in `take` for the old category drops its stale slot the same way once it wakes.
pub(super) fn stale_gate(gate_px: i32) -> bool { gate_px != crate::thumb() }

/// One in-flight decode slot; taken before `picture` and released at the end of the worker iteration.
pub(super) struct DecodeSlot;

impl DecodeSlot {
    pub(super) fn take(px: i32) -> DecodeSlot {
        DecodeSlot::take_with(decode_limit(px, std::thread::available_parallelism().map_or(2, |n| n.get())))
    }

    /// Waits until fewer than `limit` slots are taken. The worker loop calls this before popping its ask,
    /// so a waiter here owns nothing the queue's nearest-first ordering cares about (#4267).
    pub(super) fn take_with(limit: usize) -> DecodeSlot {
        loop {
            if ACTIVE_DECODERS.fetch_add(1, Ordering::AcqRel) < limit { return DecodeSlot; }
            ACTIVE_DECODERS.fetch_sub(1, Ordering::AcqRel);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for DecodeSlot {
    fn drop(&mut self) { ACTIVE_DECODERS.fetch_sub(1, Ordering::AcqRel); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumbq::{Ask, THUMBS};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn large_pictures_decode_once_on_small_machines_and_twice_on_big_ones() {
        assert_eq!(decode_limit(256, 1), 1);
        assert_eq!(decode_limit(256, 2), 1);
        assert_eq!(decode_limit(256, 4), 1, "below the old two-worker floor that saturated a 4-core machine");
        assert_eq!(decode_limit(192, 4), 1);
        assert_eq!(decode_limit(256, 5), 2);
        assert_eq!(decode_limit(256, 8), 2);
        assert_eq!(decode_limit(256, 16), 2);
    }

    #[test]
    fn a_worker_waiting_for_the_gate_holds_no_ask_and_pops_visible_first() {
        // The worker loop order under test (sh::clip): take the decode slot, THEN pop from the queue.
        // A pop-first worker would take the prefetch ask queued below, sleep for the gate holding it,
        // and strand the visible ask behind it until the queue drained.
        let _lock = crate::wm::LISTING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let era = crate::wm::LISTING.bump();
        THUMBS.prune_era(era);
        THUMBS.look_at(5, 5, true); // row 5 is the screen; near = false so both asks below are eligible
        let holder = DecodeSlot::take_with(1); // the one decode slot is busy
        let at_gate = Arc::new(AtomicBool::new(false));
        let worker = {
            let at_gate = at_gate.clone();
            std::thread::spawn(move || {
                at_gate.store(true, Ordering::Relaxed);
                let _slot = DecodeSlot::take_with(1);
                THUMBS.next(|| crate::wm::LISTING.current())
            })
        };
        while !at_gate.load(Ordering::Relaxed) { std::thread::sleep(Duration::from_millis(1)); }
        std::thread::sleep(Duration::from_millis(50)); // the worker is inside the gate wait now
        let mk = |row: usize| Ask { era, cgen: 1, row, path: PathBuf::new(), make: false, time: 0, size: 0 };
        assert!(THUMBS.push_admitted(mk(99), || era), "prefetch queued first");
        assert!(THUMBS.push_admitted(mk(5), || era), "visible queued second");
        drop(holder);
        let got = worker.join().unwrap();
        assert_eq!(got.row, 5, "the woken worker pops the visible ask, not the earlier prefetch it never held");
        THUMBS.release();
        THUMBS.prune_era(crate::wm::LISTING.bump());
    }

    #[test]
    fn smaller_pictures_keep_the_half_the_cores_concurrency() {
        assert_eq!(decode_limit(191, 4), 2);
        assert_eq!(decode_limit(128, 8), 4);
        assert_eq!(decode_limit(128, 16), 4);
        assert_eq!(decode_limit(128, 2), 2);
        assert_eq!(decode_limit(96, 1), 2);
    }
}
