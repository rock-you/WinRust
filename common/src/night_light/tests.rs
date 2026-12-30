//! Exercise the real edit lock and thread timer without touching the user's registry.
use super::*;

use std::cell::Cell;
thread_local! {
    static EXPLORER: Cell<bool> = const { Cell::new(true) };
    static INSTALLED: Cell<bool> = const { Cell::new(true) };
}
pub(super) fn explorer_shell() -> bool { EXPLORER.get() }
pub(super) fn settings_installed() -> bool { INSTALLED.get() }
pub(super) fn windows_build() -> u32 { 26200 }

pub(super) mod reg {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        pub(super) static FAILURES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        pub(super) static FILTER: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        pub(super) static MISSING: Cell<bool> = const { Cell::new(false) };
        static SAVED: Cell<u32> = const { Cell::new(4800) };
        static DATA: RefCell<[Vec<u8>; 2]> = RefCell::new([state::OFF.to_vec(), strength::MAX.to_vec()]);
    }

    pub fn get_dword(_: &str, name: &str) -> Option<u32> {
        match name { "Kelvin" => Some(FILTER.get()), "LastKelvin" => Some(SAVED.get()), _ => None }
    }
    pub fn set_dword(_: &str, name: &str, k: u32) -> bool {
        if name == "Kelvin" { FILTER.set(k); }
        if name == "LastKelvin" { SAVED.set(k); }
        true
    }
    pub fn delete_value(_: &str, name: &str) -> bool { name == "WinRustNightLight" }
    pub fn exists(_: &str, _: Option<&str>) -> bool { true }

    pub fn raw(key: &str, _: Option<&str>) -> Option<(u32, Vec<u8>)> {
        if key == SETTINGS && MISSING.get() { return None; }
        Some((REG_BINARY, DATA.with_borrow(|d| d[usize::from(key == SETTINGS)].clone())))
    }

    pub fn set_value(key: &str, _: &str, _: u32, bytes: &[u8]) -> Result<(), u32> {
        if FAILURES.get() > 0 {
            FAILURES.set(FAILURES.get() - 1);
            return Err(5);
        }
        DATA.with_borrow_mut(|d| d[usize::from(key == SETTINGS)] = bytes.to_vec());
        Ok(())
    }
}

#[test]
fn windows_schedule_takes_priority_even_without_explorer() {
    EXPLORER.set(false);
    assert!(!native());
    assert!(winrust_schedule());
    let mut d = strength::MAX.to_vec();
    d.splice(23..23, [2, 1]);
    d[18] += 2;
    reg::set_value(SETTINGS, "Data", REG_BINARY, &d).unwrap();
    assert!(!winrust_schedule());
}

#[test]
fn preview_lifecycle() {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let preview = || strength::previewing(&record(SETTINGS).unwrap()).unwrap();
    let pump_until = |done: &dyn Fn() -> bool| {
        let until = Instant::now() + Duration::from_secs(2);
        while !done() && Instant::now() < until {
            let mut msg = MSG::default();
            unsafe {
                if PeekMessageW(&mut msg, std::ptr::null_mut(), WM_TIMER, WM_TIMER, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(done());
    };
    let pump = || pump_until(&|| !preview());
    reg::FILTER.set(2500);
    assert_eq!(temperature(), Some(2500));
    EXPLORER.set(false);
    let external = record(SETTINGS);
    assert!(toggle(|_| panic!()));
    assert_eq!(temperature(), Some(2500));
    assert_eq!(record(SETTINGS), external);
    assert!(toggle(|k| k == 2500));
    EXPLORER.set(true);
    reg::FILTER.set(2500);
    assert!(set_level(50, true));
    assert_eq!(reg::FILTER.get(), 3850);
    assert!(toggle(|_| panic!()));
    assert_eq!(temperature(), Some(3850));
    assert!(set_level(25, true));
    assert!(!preview());
    assert_eq!(on(), Some(false));
    EXPLORER.set(false);
    assert_eq!(temperature(), Some(5175));
    assert!(toggle(|k| k == 5175));
    EXPLORER.set(true);
    assert!(toggle(|_| panic!()));
    assert_eq!(temperature(), Some(5175));
    let start = Instant::now();
    assert!(set_level(25, true));
    end_drag();
    pump();
    assert!(start.elapsed() >= Duration::from_millis(50));
    assert!(set_level(25, false));
    assert!(preview());
    pump();
    for v in 0..=100 {
        assert!(set_level(v, true));
        assert_eq!(temperature(), Some(strength::kelvin(v)));
        assert!(preview());
    }
    assert!(!std::thread::spawn(|| set_level(50, false)).join().unwrap());
    reg::FAILURES.set(4);
    end_drag();
    pump();
    let high = state::modified(&record(SETTINGS).unwrap());
    reg::set_value(SETTINGS, "Data", REG_BINARY, strength::MAX).unwrap();
    assert!(set_level(100, true));
    assert!(state::modified(&record(SETTINGS).unwrap()) > high);
    shutdown();
    assert!(!preview());
    EXPLORER.set(false);
    assert!(set_native(false));
    assert_eq!(temperature(), Some(1200));
    assert!(toggle(|k| k == 1200));
    assert!(set_level(25, false));
    assert_eq!(strength::read(&record(SETTINGS).unwrap()), Some(5175));
    assert!(!preview());
    INSTALLED.set(false);
    assert!(toggle(|_| panic!("standalone Topbar must use Windows")));
    assert_eq!(windows_on(), Some(true));
    assert!(set_level(50, true));
    reg::MISSING.set(true);
    end_drag();
    let start = Instant::now();
    pump_until(&|| start.elapsed() > Duration::from_millis(400));
    assert!(std::thread::spawn(|| preview::lock().is_some()).join().unwrap());
    reg::MISSING.set(false);
    reg::set_value(SETTINGS, "Data", REG_BINARY, strength::MAX).unwrap();
    INSTALLED.set(true);
    EXPLORER.set(true);

    assert!(set_native(true));
    assert!(set_level(75, true));
    let mut external = record(SETTINGS).unwrap();
    strength::edit(&mut external, 2500, true, now()).unwrap();
    reg::set_value(SETTINGS, "Data", REG_BINARY, &external).unwrap();
    end_drag();
    shutdown();
    assert!(!set_level(0, true));
    assert_eq!(record(SETTINGS), Some(external));
    assert_eq!(temperature(), Some(2500));
}
