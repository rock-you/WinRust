//! Windows previews field 40 while field 70 is true. A thread timer outlives a
//! closing flyout and keeps short clicks and keyboard steps visible for 50 ms.
use super::*;
use std::{cell::RefCell, ptr::{null, null_mut}, time::{Duration, Instant}};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, WAIT_ABANDONED, WAIT_OBJECT_0},
    System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

pub struct Lock(HANDLE);

pub fn lock() -> Option<Lock> {
    unsafe {
        let name = if cfg!(test) { windows_sys::w!("Local\\WinRust-NightLightTest") } else { windows_sys::w!("Local\\WinRust-NightLightEdit") };
        let h = CreateMutexW(null(), 0, name);
        if h.is_null() { return None; }
        if !matches!(WaitForSingleObject(h, 0), WAIT_OBJECT_0 | WAIT_ABANDONED) {
            CloseHandle(h);
            return None;
        }
        Some(Lock(h))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe { ReleaseMutex(self.0); CloseHandle(self.0); }
    }
}

const MIN: Duration = Duration::from_millis(50);
thread_local! {
    static ACTIVE: RefCell<Option<Preview>> = const { RefCell::new(None) };
}

struct Preview {
    _lock: Lock,
    timer: usize,
    last: Vec<u8>,
    missed_reads: u8,
    since: Instant,
    dragging: bool,
}

impl Drop for Preview {
    fn drop(&mut self) {
        unsafe { KillTimer(null_mut(), self.timer); }
    }
}

// A failed write keeps both ownership and the timer. A different record, even
// with the same Kelvin and a newer timestamp, belongs to someone else.
fn finish(slot: &mut Option<Preview>) {
    let Some(p) = slot else { return };
    p.dragging = false;
    let Some(current) = record(SETTINGS) else {
        // Tolerate a transient read failure, but release the lock if Data was removed.
        p.missed_reads += 1;
        if p.missed_reads >= 5 { *slot = None; }
        return;
    };
    p.missed_reads = 0;
    if current == p.last {
        let Some(k) = strength::read(&current) else { return };
        let mut end = current.clone();
        if strength::edit(&mut end, k, false, settings_time()) != Some(true)
            || !write(SETTINGS, &current, &end)
        {
            return;
        }
    }
    *slot = None;
}

unsafe extern "system" fn tick(_: HWND, _: u32, timer: usize, _: u32) {
    ACTIVE.with_borrow_mut(|slot| {
        let Some(p) = slot.as_ref().filter(|p| p.timer == timer) else { return };
        if (!p.dragging && p.since.elapsed() >= MIN) || windows_on() != Some(true)
            || record(SETTINGS).is_some_and(|d| d != p.last)
        {
            finish(slot);
        }
    });
}

pub fn end_drag() {
    ACTIVE.with_borrow_mut(|slot| {
        if let Some(p) = slot {
            p.dragging = false;
            if p.since.elapsed() >= MIN { finish(slot); }
        }
    });
}

/// Called on the message-loop thread before it exits.
pub fn shutdown() {
    ACTIVE.with_borrow_mut(|slot| {
        for _ in 0..3 {
            finish(slot);
            if slot.is_none() { break; }
        }
    });
}

// Windows and the gamma helper must use the same strength across scheduled
// changes and shell restarts. Only Windows' steady, off state is editable here.
fn save_legacy(k: u32) -> bool {
    if supported() && windows_on() == Some(false) {
        let Some(before) = record(SETTINGS) else { return false };
        if strength::previewing(&before) != Some(false) { return false; }
        let mut d = before.clone();
        if strength::edit(&mut d, k, false, settings_time()) == Some(true)
            && (windows_on() != Some(false) || !write(SETTINGS, &before, &d)) { return false; }
    }
    reg::set_dword(KEY, "LastKelvin", k)
}

pub fn set_level(value: u32, dragging: bool) -> bool {
    if value > 100 { return false; }
    let Some(lock) = lock() else { return false };
    let k = strength::kelvin(value);
    if !native() { return save_legacy(k) && (filter() == 0 || reg::set_dword(KEY, "Kelvin", k)); }
    if !supported() { return false; }
    ACTIVE.with_borrow_mut(|slot| {
        let Some(on) = windows_on() else { return false };
        let Some(before) = record(SETTINGS) else { return false };
        if !can_edit(&before, slot.as_ref().map(|p| p.last.as_slice())) {
            *slot = None;
            return false;
        }
        let mut d = before.clone();
        let Some(changed) = strength::edit(&mut d, k, on, settings_time()) else { return false };
        if on && filter() != 0 && !stop_filter() { return false; }
        if on && slot.is_none() {
            let timer = unsafe { SetTimer(null_mut(), 0, 50, Some(tick)) };
            if timer == 0 { return false; }
            *slot = Some(Preview { _lock: lock, timer, last: Vec::new(), missed_reads: 0, since: Instant::now(), dragging });
        }
        if changed && (windows_on() != Some(on) || !write(SETTINGS, &before, &d)) {
            finish(slot);
            return false;
        }
        if let Some(p) = slot {
            if !on {
                *slot = None;
            } else {
                if !dragging || !p.dragging || p.last.is_empty() { p.since = Instant::now(); }
                p.dragging = dragging;
                p.last = d;
            }
        }
        // The Explorer-less fallback reads this even if Windows was off during the edit.
        reg::set_dword(KEY, "LastKelvin", k)
    })
}

fn can_edit(current: &[u8], owned: Option<&[u8]>) -> bool {
    match owned {
        Some(last) => current == last,
        None => strength::previewing(current) == Some(false),
    }
}
