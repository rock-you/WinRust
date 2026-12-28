//! topbar: which windows have been on screen, so a pin's click never brings up a helper window its app keeps hidden.
use super::*;

/// Windows `collect` has listed, with the process each belonged to (a closed window's handle is used again).
static SHOWN: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());

unsafe fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    pid
}

/// `h` is a visible app window now.
pub(super) unsafe fn note(h: HWND) {
    let key = (h as usize, pid_of(h));
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if !shown.contains(&key) {
        shown.retain(|&(w, pid)| pid_of(w as HWND) == pid); // closed windows never leave on their own
        shown.push(key);
    }
}

/// When a process started, in FILETIME units. None: it is gone or may not be asked.
unsafe fn started(pid: u32) -> Option<u64> {
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    let p = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if p.is_null() {
        return None;
    }
    let mut t: [FILETIME; 4] = std::mem::zeroed();
    let [created, exit, kernel, user] = &mut t;
    let ok = GetProcessTimes(p, created, exit, kernel, user) != 0;
    CloseHandle(p);
    ok.then(|| (t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64)
}

/// Whether the hidden window `h` was the app's window on screen before. A form that was never shown is the app's own helper
/// (AIMP's "Addonfrm" while the player starts or closes): showing it leaves a stray window that cannot be closed. For an app
/// older than the bar this is not known, so its window counts as shown.
pub(super) unsafe fn was_shown(h: HWND) -> bool {
    let pid = pid_of(h);
    if SHOWN.lock().unwrap_or_else(|e| e.into_inner()).contains(&(h as usize, pid)) {
        return true;
    }
    matches!((started(pid), started(std::process::id())), (Some(app), Some(bar)) if app < bar)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_helper_window_that_was_never_shown_does_not_stand_for_its_app() {
        unsafe {
            let (class, title) = (wide("STATIC"), wide("Addonfrm"));
            let style = WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX;
            let h = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), style, 152, 152, 343, 170, null_mut(), null_mut(), null_mut(), null());
            assert!(!h.is_null());
            let exe = exe_of(h);
            assert!(hidden_window_of(&exe).is_none_or(|(w, _)| w != h), "never on screen");
            note(h);
            assert_eq!(hidden_window_of(&exe).map(|(w, _)| w), Some(h), "it was on screen, then its app hid it");
            DestroyWindow(h);
        }
    }
}
