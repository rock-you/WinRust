//! WLAN notifications for the window: registration runs on a background thread, and the callback posts `WM_WIFI`.

use super::{utf16, WM_WIFI};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{Foundation::HWND, NetworkManagement::WiFi::*, UI::WindowsAndMessaging::PostMessageW};

unsafe extern "system" fn on_event(d: *mut L2_NOTIFICATION_DATA, ctx: *mut core::ffi::c_void) {
    let d = unsafe { &*d };
    if d.NotificationSource != WLAN_NOTIFICATION_SOURCE_ACM {
        return;
    }
    let code = d.NotificationCode as i32;
    let lp = if code == wlan_notification_acm_connection_complete && !d.pData.is_null() && d.dwDataSize as usize >= size_of::<WLAN_CONNECTION_NOTIFICATION_DATA>() {
        let c = unsafe { &*(d.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA) };
        Box::into_raw(Box::new((c.wlanReasonCode, utf16(&c.strProfileName)))) as isize
    } else if [wlan_notification_acm_scan_complete, wlan_notification_acm_scan_fail, wlan_notification_acm_disconnected, wlan_notification_acm_interface_arrival, wlan_notification_acm_interface_removal].contains(&code) {
        0
    } else {
        return;
    };
    if unsafe { PostMessageW(ctx as HWND, WM_WIFI, code as usize, lp) } == 0 && lp != 0 {
        drop(unsafe { Box::from_raw(lp as *mut (u32, String)) }); // the window is gone
    }
}

/// After a successful registration asks the window to refresh once: an event that arrived while registration was being
/// set up is not replayed. A failed registration posts nothing.
fn refresh_after_register(registered: u32, ctx: isize, post: impl FnOnce(isize, u32, usize, isize) -> bool) -> bool {
    if registered != 0 {
        return false;
    }
    post(ctx, WM_WIFI, wlan_notification_acm_scan_complete as usize, 0)
}

fn register_watch(ctx: isize) {
    let (mut ver, mut h) = (0u32, null_mut());
    if winrust_common::wlan_api() && unsafe { WlanOpenHandle(WLAN_API_VERSION_2_0, null(), &mut ver, &mut h) } == 0 {
        // the handle stays open for the life of the process (on purpose)
        let ok = unsafe { WlanRegisterNotification(h, WLAN_NOTIFICATION_SOURCE_ACM, 1, Some(on_event), ctx as _, null(), null_mut()) };
        refresh_after_register(ok, ctx, |ctx, msg, wp, lp| unsafe { PostMessageW(ctx as HWND, msg, wp, lp) != 0 });
    }
}

/// Runs the WLAN watch on its own thread: `WlanOpenHandle` and `WlanRegisterNotification` wait for the WLAN service
/// (seconds on a cold start or while it scans), and the window must paint and answer messages meanwhile (#4271).
fn try_start_watch_with(
    ctx: isize,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> bool,
    register: impl FnOnce(isize) + Send + 'static,
) -> bool {
    spawn(Box::new(move || register(ctx)))
}

fn try_start_watch(ctx: isize) -> bool {
    try_start_watch_with(ctx, |job| std::thread::Builder::new().name("wifi-watch".into()).spawn(job).is_ok(), register_watch)
}

/// Sends the window WLAN events for as long as the process lives (the handle is kept open on purpose).
pub fn watch(hwnd: HWND) {
    let _ = try_start_watch(hwnd as isize);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc, atomic::{AtomicBool, Ordering}};
    use std::time::{Duration, Instant};

    #[test]
    fn the_wlan_watch_schedules_registration_off_the_calling_thread() {
        let caller = std::thread::current().id();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let t = Instant::now();
        assert!(try_start_watch_with(7, |job| std::thread::Builder::new().name("wifi-watch-test".into()).spawn(job).is_ok(), move |ctx| {
            started_tx.send((ctx, std::thread::current().id())).unwrap();
            let _ = release_rx.recv_timeout(Duration::from_secs(2)); // a WLAN call stalled for a while
        }));
        assert!(t.elapsed() < Duration::from_millis(500), "watch must not wait on the WLAN service");
        let (ctx, worker) = started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(ctx, 7);
        assert_ne!(worker, caller);
        release_tx.send(()).unwrap();
    }

    #[test]
    fn a_failed_spawn_reports_it_and_runs_nothing() {
        let ran = Arc::new(AtomicBool::new(false));
        let ran_bg = ran.clone();
        assert!(!try_start_watch_with(7, |_| false, move |_| ran_bg.store(true, Ordering::SeqCst)));
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[test]
    fn a_successful_registration_asks_the_window_to_refresh_once() {
        let mut calls: Vec<(isize, u32, usize, isize)> = Vec::new();
        assert!(refresh_after_register(0, 42, |ctx, msg, wp, lp| {
            calls.push((ctx, msg, wp, lp));
            true
        }));
        assert_eq!(calls, [(42, WM_WIFI, wlan_notification_acm_scan_complete as usize, 0)]);
        calls.clear();
        assert!(!refresh_after_register(5, 42, |ctx, msg, wp, lp| {
            calls.push((ctx, msg, wp, lp));
            true
        }));
        assert!(calls.is_empty(), "a failed registration posts nothing");
    }
}
