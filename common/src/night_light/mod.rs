//! Shared controls for Settings, Topbar and the shell schedule.
mod preview;
mod state;
mod strength;
#[cfg(test)]
mod tests;

pub use preview::{end_drag, lock as try_edit, set_level, shutdown};
pub use strength::fraction;
#[cfg(not(test))]
use crate::{install::settings_installed, reg, settings::explorer_shell, windows_build};
#[cfg(test)]
use tests::{explorer_shell, reg, settings_installed, windows_build};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use windows_sys::Win32::System::Registry::REG_BINARY;

pub const KEY: &str = r"HKCU\Software\WinRust\NightLight";
const STATE: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";
const SETTINGS: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.settings\windows.data.bluelightreduction.settings";

fn record(key: &str) -> Option<Vec<u8>> {
    let (ty, bytes) = reg::raw(key, Some("Data"))?;
    (ty == REG_BINARY).then_some(bytes)
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn supported() -> bool {
    matches!(windows_build(), 19045 | 22621 | 22631 | 26100 | 26200 | 26300)
}

// An existing WinRust timer must not select a different slider or filter.
pub fn native() -> bool {
    let forced = reg::get_dword(KEY, "UseWindows") == Some(1);
    if !reg::exists(STATE, Some("Data")) && !reg::exists(SETTINGS, Some("Data")) { return forced; }
    // Keep an existing gamma session and the Explorer-less fallback (#225),
    // but never run gamma over an active or unrecognised Windows effect.
    if windows_on() != Some(false) || record(SETTINGS).as_deref().and_then(strength::previewing) != Some(false) {
        return true;
    }
    filter() == 0 && (forced || (supported() && (explorer_shell() || !settings_installed())))
}

/// Do not revive hours suspended by the old Windows option, or compete
/// with a schedule already managed by Windows.
pub fn winrust_schedule() -> bool {
    if reg::get_dword(KEY, "UseWindows") == Some(1) { return false; }
    !reg::exists(SETTINGS, Some("Data")) || record(SETTINGS).as_deref().and_then(strength::scheduled) == Some(false)
}

fn filter() -> u32 {
    reg::get_dword(KEY, "Kelvin").unwrap_or(0)
}

fn saved() -> u32 {
    reg::get_dword(KEY, "LastKelvin").filter(|k| *k > 0).unwrap_or(4800)
}

pub fn windows_on() -> Option<bool> {
    state::decode(&record(STATE)?)
}

pub fn on() -> Option<bool> {
    if filter() > 0 { Some(true) } else if native() { windows_on() } else { Some(false) }
}

pub fn stop_filter() -> bool {
    let k = filter();
    if k > 0 { reg::set_dword(KEY, "LastKelvin", k); }
    reg::set_dword(KEY, "Kelvin", 0)
        && reg::delete_value(&format!(r"HKCU\{}", crate::startup::RUN_KEY), "WinRustNightLight")
}

// Windows can rewind a CloudStore record after a drag. Retain each record's
// high-water mark so subsequent writes still advance past the last one applied.
static LAST_STATE: AtomicU64 = AtomicU64::new(0);
static LAST_SETTINGS: AtomicU64 = AtomicU64::new(0);

fn write(key: &str, before: &[u8], after: &[u8]) -> bool {
    if record(key).as_deref() != Some(before) || reg::set_value(key, "Data", REG_BINARY, after).is_err() {
        return false;
    }
    let last = if key == SETTINGS { &LAST_SETTINGS } else { &LAST_STATE };
    last.fetch_max(state::modified(after), Relaxed);
    true
}

fn settings_time() -> u64 {
    now().max(LAST_SETTINGS.load(Relaxed) + 2)
}

fn set_windows(on: bool) -> bool {
    let Some(original) = record(STATE) else { return false };
    let mut d = original.clone();
    if state::decode(&d) == Some(on) { return true; }
    supported() && state::switch(&mut d, on, now(), LAST_STATE.load(Relaxed) + 2).is_some()
        && write(STATE, &original, &d) && windows_on() == Some(on)
}

/// Stop the old gamma helper even when the Windows state cannot be read.
pub fn set_native(on: bool) -> bool {
    let Some(_lock) = preview::lock() else { return false };
    switch_native(on)
}

fn switch_native(on: bool) -> bool {
    let legacy = filter() != 0;
    if legacy && !stop_filter() { return false; }
    match windows_on() {
        Some(true) if !on => {
            let k = temperature();
            if !set_windows(false) { return false; }
            if let Some(k) = k { reg::set_dword(KEY, "LastKelvin", k); }
            true
        }
        Some(active) => active == on || set_windows(on),
        None => legacy && !on,
    }
}

pub fn toggle(set_filter: impl FnOnce(u32) -> bool) -> bool {
    let Some(_lock) = preview::lock() else { return false };
    let Some(active) = on() else { return false };
    if native() { return switch_native(!active); }
    if active { stop_filter() } else { set_filter(saved()) }
}

/// Return the actual stored value, including temperatures between slider steps.
pub fn temperature() -> Option<u32> {
    if !native() {
        let k = filter();
        return Some(if k > 0 { k } else { saved() });
    }
    if !supported() { return None; }
    strength::read(&record(SETTINGS)?)
}

pub fn level() -> Option<f32> {
    temperature().map(fraction)
}

/// The tray writes from an elevated process. Notify Settings directly, without
/// broadcasting a desktop-wide message on every mouse move.
pub const SETTINGS_CHANGED: u32 = 0x8000 + 0x4e4;

pub fn notify_settings() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};
    unsafe {
        let h = FindWindowW(windows_sys::w!("WinRustSettings"), std::ptr::null());
        if !h.is_null() { PostMessageW(h, SETTINGS_CHANGED, 0, 0); }
    }
}
