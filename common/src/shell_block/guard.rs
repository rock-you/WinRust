//! Background WinEvent hook, IFEO registry watcher, and named-mutex coordination for `shell_block::guard_loop`.
use super::{
    IFEO_SUBKEY, active_guard_mask, backoff, matches_guard_slot, should_check_window, transition,
};
use std::{
    cell::{Cell, RefCell},
    mem::zeroed,
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HANDLE, HWND, WAIT_ABANDONED, WAIT_FAILED, WAIT_OBJECT_0},
    System::{
        Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW},
        Threading::{CreateEventW, CreateMutexW, INFINITE, ReleaseMutex, WaitForSingleObject},
    },
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{
            DispatchMessageW, EVENT_OBJECT_CREATE, GetWindowThreadProcessId, KillTimer, MSG, MsgWaitForMultipleObjects,
            PM_REMOVE, PeekMessageW, QS_ALLINPUT, SetTimer, TranslateMessage, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
            WM_QUIT, WM_TIMER,
        },
    },
};

const GUARD_MUTEX: &str = r"Local\WinRustShellBlockGuard";
const SWEEP_MS: u32 = 30_000;
const FOLLOWUP_MS: u32 = 3_000;

thread_local! {
    static ACTIVE_MASK: Cell<u8> = const { Cell::new(0) };
    static LAST_PID: Cell<u32> = const { Cell::new(0) };
    static BACKOFF: RefCell<backoff::BackoffTracker> = const { RefCell::new(backoff::BackoffTracker::new()) };
}

fn kill_matching_guarded(build: u32, mask: u8, now: Instant) -> usize {
    if mask == 0 {
        return 0;
    }
    let me = std::process::id();
    let mut allowed = [None; backoff::SLOT_COUNT];
    let mut killed = 0;
    for (pid, name) in crate::proc::list() {
        if pid == me {
            continue;
        }
        let Some(slot) = matches_guard_slot(build, mask, &name) else { continue };
        let ok = *allowed[slot].get_or_insert_with(|| BACKOFF.with(|b| b.borrow_mut().allow_kill(slot, now)));
        if ok {
            crate::proc::kill(pid);
            killed += 1;
        }
    }
    killed
}

unsafe extern "system" fn on_create(_: HWINEVENTHOOK, _: u32, w: HWND, id: i32, child: i32, _: u32, _: u32) {
    let mask = ACTIVE_MASK.with(Cell::get);
    if mask == 0 || id != 0 || child != 0 || w.is_null() {
        return;
    }
    let mut pid = 0u32;
    if unsafe { GetWindowThreadProcessId(w, &mut pid) } == 0 || pid == 0 {
        return;
    }
    let prev = LAST_PID.with(|c| c.replace(pid));
    if !should_check_window(mask, id, child, pid, prev) {
        return;
    }
    let build = crate::windows_build();
    if let Some(slot) = crate::proc::exe_name(pid).and_then(|n| matches_guard_slot(build, mask, &n)) {
        if BACKOFF.with(|b| b.borrow_mut().allow_kill(slot, Instant::now())) {
            crate::proc::kill(pid);
        }
    }
}

/// Ensures only one process in the session runs the WinEvent hook + periodic sweep.
/// If an elevated process (e.g. `topbar`) holds the mutex, an unelevated `rs-launcher` sees `ERROR_ACCESS_DENIED`
/// and sleeps passively until the elevated owner exits and the kernel frees the name.
struct GuardLock(HANDLE);

impl GuardLock {
    fn acquire() -> Self {
        let name: Vec<u16> = GUARD_MUTEX.encode_utf16().chain([0]).collect();
        loop {
            let h = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
            if h.is_null() {
                let wait = if unsafe { GetLastError() } == ERROR_ACCESS_DENIED { 5 } else { 1 };
                thread::sleep(Duration::from_secs(wait));
                continue;
            }
            let r = unsafe { WaitForSingleObject(h, INFINITE) };
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                return Self(h);
            }
            unsafe { CloseHandle(h) };
            thread::sleep(Duration::from_secs(1));
        }
    }
}

impl Drop for GuardLock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

pub(super) struct IfeoWatch {
    key: HKEY,
    event: HANDLE,
}

impl IfeoWatch {
    pub(super) fn open() -> Option<Self> {
        let sub: Vec<u16> = IFEO_SUBKEY.encode_utf16().chain([0]).collect();
        let mut key: HKEY = null_mut();
        if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_NOTIFY, &mut key) } != 0 {
            return None;
        }
        let event = unsafe { CreateEventW(null(), 0, 0, null()) };
        if event.is_null() {
            unsafe { RegCloseKey(key) };
            return None;
        }
        let watch = Self { key, event };
        watch.arm().then_some(watch)
    }

    fn arm(&self) -> bool {
        unsafe { RegNotifyChangeKeyValue(self.key, 1, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, self.event, 1) == 0 }
    }
}

impl Drop for IfeoWatch {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.event);
            RegCloseKey(self.key);
        }
    }
}

struct GuardRuntime {
    build: u32,
    mask: u8,
    hook: HWINEVENTHOOK,
    sweep_timer: usize,
    followup_timer: usize,
}

impl GuardRuntime {
    fn new(build: u32) -> Self {
        Self { build, mask: 0, hook: null_mut(), sweep_timer: 0, followup_timer: 0 }
    }

    fn disarm(&mut self) {
        unsafe {
            if !self.hook.is_null() {
                UnhookWinEvent(self.hook);
                self.hook = null_mut();
            }
            if self.sweep_timer != 0 {
                KillTimer(null_mut(), self.sweep_timer);
                self.sweep_timer = 0;
            }
            if self.followup_timer != 0 {
                KillTimer(null_mut(), self.followup_timer);
                self.followup_timer = 0;
            }
        }
    }

    fn apply(&mut self, next: u8) {
        let diff = transition(self.mask, next);
        if self.mask != next {
            BACKOFF.with(|b| b.borrow_mut().reset_cleared(self.mask, next));
            self.mask = next;
            ACTIVE_MASK.with(|c| c.set(next));
            LAST_PID.with(|c| c.set(0));
        }
        match diff.hook {
            Some(true) => unsafe {
                self.hook = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_CREATE, null_mut(), Some(on_create), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
                self.sweep_timer = SetTimer(null_mut(), 0, SWEEP_MS, None);
            },
            Some(false) => self.disarm(),
            None => {}
        }
        if diff.sweep != 0 {
            kill_matching_guarded(self.build, diff.sweep, Instant::now());
            unsafe {
                if self.followup_timer != 0 {
                    KillTimer(null_mut(), self.followup_timer);
                }
                // Packaged apps like StartMenuExperienceHost respawn ~2.2 s after termination; catch a headless respawn early.
                self.followup_timer = SetTimer(null_mut(), 0, FOLLOWUP_MS, None);
            }
        }
    }

    fn on_timer(&mut self, id: usize, poll_registry: bool) {
        if id == self.followup_timer && self.followup_timer != 0 {
            unsafe { KillTimer(null_mut(), self.followup_timer) };
            self.followup_timer = 0;
            kill_matching_guarded(self.build, self.mask, Instant::now());
        } else if id == self.sweep_timer && self.sweep_timer != 0 {
            if poll_registry {
                self.apply(active_guard_mask());
            }
            kill_matching_guarded(self.build, self.mask, Instant::now());
        }
    }
}

impl Drop for GuardRuntime {
    fn drop(&mut self) {
        ACTIVE_MASK.with(|c| c.set(0));
        LAST_PID.with(|c| c.set(0));
        self.disarm();
    }
}

/// Endless background guard shared by `topbar` and `rs-launcher`: keeps blocked shell and Search host processes ended
/// while their IFEO entries are set. Only one process per session acquires the guard lock at a time.
pub fn guard_loop() {
    let _lock = GuardLock::acquire();
    let mut watch = IfeoWatch::open();
    let mut rt = GuardRuntime::new(crate::windows_build());
    rt.apply(active_guard_mask());

    loop {
        if rt.mask == 0 {
            if let Some(ref w) = watch {
                if unsafe { WaitForSingleObject(w.event, INFINITE) } == WAIT_OBJECT_0 {
                    if !w.arm() { watch = None; }
                    rt.apply(active_guard_mask());
                } else {
                    thread::sleep(Duration::from_millis(100));
                }
            } else {
                thread::sleep(Duration::from_millis(SWEEP_MS as u64));
                rt.apply(active_guard_mask());
            }
            continue;
        }

        let mut msg: MSG = unsafe { zeroed() };
        while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if msg.message == WM_QUIT { return; }
            if msg.message == WM_TIMER { rt.on_timer(msg.wParam, watch.is_none()); }
            unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
        if rt.mask == 0 { continue; }

        if let Some(ref w) = watch {
            let r = unsafe { MsgWaitForMultipleObjects(1, &w.event, 0, INFINITE, QS_ALLINPUT) };
            if r == WAIT_OBJECT_0 {
                if !w.arm() { watch = None; }
                rt.apply(active_guard_mask());
            } else if r == WAIT_FAILED {
                thread::sleep(Duration::from_millis(100));
            }
        } else {
            if !crate::msg::next(&mut msg) { return; }
            if msg.message == WM_TIMER { rt.on_timer(msg.wParam, true); }
            unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
    }
}
