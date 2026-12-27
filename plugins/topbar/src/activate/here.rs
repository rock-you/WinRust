//! topbar: an app opened from a bar comes up on that bar's monitor (`Opt::OpenHere`). Windows and most apps pick the
//! monitor themselves, usually the last one the app was on, and take no wish about it: its window is moved once it shows.

use super::*;
use windows_sys::Win32::Foundation::FILETIME;

const PRESS_MS: u64 = 1500; // a launch this soon after a press on a bar or a panel comes from it
const WAIT_MS: u64 = 15_000; // an app may take this long to show its window
const SETTLE_MS: u64 = 700; // an app that puts its window back where it was does so at once
const TICK_MS: u32 = 100;

/// An app on its way to a monitor.
struct Wait {
    to: [i32; 4],
    until: u64,
    since: u64,           // when it was asked for, as a FILETIME: processes begun later are its own
    exe: String,          // the program asked for (lower case, no folder), which may be running already; "" = not known
    seen: Vec<isize>,     // the windows there were before
    moved: Vec<(isize, u64)>, // the ones it brought, and when each was first seen
}

thread_local! {
    static PRESSED: Cell<(isize, u64)> = const { Cell::new((0, 0)) };
    static WAIT: RefCell<Option<Wait>> = const { RefCell::new(None) };
    static TIMER: Cell<usize> = const { Cell::new(0) };
}

/// A mouse button went down (or up) on `w`: a bar or one of its panels.
pub(crate) unsafe fn pressed(w: HWND) {
    PRESSED.set((w as isize, now_ms()));
}

unsafe fn monitor_of(w: HWND) -> Option<[i32; 4]> {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let r = &mut mi;
    (GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), r) != 0).then_some([r.rcMonitor.left, r.rcMonitor.top, r.rcMonitor.right, r.rcMonitor.bottom])
}

/// The monitor of the bar or panel pressed just now, or of the panel that is open (Enter in Start).
unsafe fn target() -> Option<[i32; 4]> {
    let (w, at) = PRESSED.get();
    let w = if w != 0 && now_ms().saturating_sub(at) <= PRESS_MS { w as HWND } else { fly::open_window()? };
    // not from its window: an auto-hidden bar waits past the edge, which may be on another monitor
    if w == BAR.load(Relaxed) as HWND { return Some(crate::barmon::rect()); }
    second::bars().into_iter().find(|b| b.0 == w).map(|b| b.1).or_else(|| monitor_of(w))
}

/// The windows on the taskbar now.
unsafe fn windows() -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    EnumWindows(Some(collect), &mut v as *mut _ as LPARAM);
    v
}

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

/// When the process of `w` began (0: not to be asked).
unsafe fn born(w: HWND) -> u64 {
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    let mut pid = 0u32;
    GetWindowThreadProcessId(w, &mut pid);
    let p = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if p.is_null() {
        return 0;
    }
    let mut t: [FILETIME; 4] = zeroed();
    let ok = GetProcessTimes(p, &mut t[0], &mut t[1], &mut t[2], &mut t[3]);
    CloseHandle(p);
    if ok == 0 { 0 } else { ticks(t[0]) }
}

fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase()
}

/// Whether a window that was not there before belongs to the app asked for: its process is new, or it is that program
/// running already (a browser's one process opens every window), or the host that shows Store apps.
pub(super) fn is_its_window(exe: &str, born: u64, wanted: &str, since: u64) -> bool {
    born >= since || (!wanted.is_empty() && exe == wanted) || exe == "applicationframehost.exe"
}

/// `program` (a path, or a shortcut to one) is about to start: its window goes to the monitor it was asked for on.
pub(crate) unsafe fn expect(program: &str) {
    if opt(Opt::OpenHere) == 0 || GetSystemMetrics(SM_CMONITORS) < 2 {
        return;
    }
    let Some(to) = target() else { return };
    let exe = if program.to_lowercase().ends_with(".lnk") { lnk_target(&wide(program)) } else { program.to_string() };
    // a folder is opened by the file manager
    let exe = file_manager::replacement().filter(|_| !exe.to_lowercase().ends_with(".exe")).map_or(exe, |f| f.to_string_lossy().into_owned());
    let mut now: FILETIME = zeroed();
    windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut now);
    WAIT.set(Some(Wait { to, until: now_ms() + WAIT_MS, since: ticks(now), exe: file_name(&exe), seen: windows().iter().map(|&w| w as isize).collect(), moved: Vec::new() }));
    if TIMER.get() == 0 {
        TIMER.set(SetTimer(null_mut(), 0, TICK_MS, Some(look)));
    }
}

/// Every `TICK_MS` while an app is awaited: its new windows go to their monitor.
unsafe extern "system" fn look(_: HWND, _: u32, id: usize, _: u32) {
    let now = now_ms();
    let Some(mut wait) = WAIT.take().filter(|w| now < w.until) else {
        KillTimer(null_mut(), id);
        TIMER.set(0);
        return;
    };
    let held = GetAsyncKeyState(VK_LBUTTON as i32) < 0; // the user may be dragging it: theirs from now on
    for w in windows() {
        let id = w as isize;
        if wait.seen.contains(&id) {
            continue;
        }
        let first = match wait.moved.iter().find(|m| m.0 == id) {
            Some(m) => m.1,
            None if is_its_window(&file_name(&exe_of(w)), born(w), &wait.exe, wait.since) => {
                wait.moved.push((id, now));
                now
            }
            None => {
                wait.seen.push(id);
                continue;
            }
        };
        if held || now - first > SETTLE_MS {
            wait.seen.push(id);
        } else if let Some(from) = astray(w, wait.to) {
            carry(w, from, wait.to, false);
        }
    }
    WAIT.set(Some(wait));
}

/// The monitor of `w` when it is not `to` and the window can be moved: a full-screen one is left where it is.
unsafe fn astray(w: HWND, to: [i32; 4]) -> Option<[i32; 4]> {
    let from = monitor_of(w).filter(|&m| m != to)?;
    let mut r: RECT = zeroed();
    GetWindowRect(w, &mut r);
    let full = IsZoomed(w) == 0 && IsIconic(w) == 0 && r.left <= from[0] && r.top <= from[1] && r.right >= from[2] && r.bottom >= from[3];
    (!full).then_some(from)
}

/// Moves `w`, on a thread of its own: an app that is starting answers late, and the bar must not wait for it.
unsafe fn carry(w: HWND, from: [i32; 4], to: [i32; 4], front: bool) {
    static BUSY: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());
    let id = w as isize;
    let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    if busy.contains(&id) {
        return;
    }
    busy.push(id);
    drop(busy);
    let epoch = front.then(focus::new_switch);
    std::thread::spawn(move || {
        let w = id as HWND;
        unsafe {
            let max = IsIconic(w) != 0 && focus::take_maximized(w); // the bar minimized it while maximized (#268)
            send_to(w, from, to);
            if max && IsZoomed(w) == 0 {
                ShowWindow(w, SW_MAXIMIZE);
            }
            if epoch.is_some_and(focus::is_newest) {
                bring(w); // unless another window was asked for meanwhile
            }
        }
        BUSY.lock().unwrap_or_else(|e| e.into_inner()).retain(|&x| x != id);
    });
}

/// The window's button was clicked on another monitor's bar and running apps are to come too: the click calls it here,
/// it does not minimize it.
pub(crate) unsafe fn away(w: HWND) -> bool {
    opt(Opt::OpenHere) == 2 && target().is_some_and(|to| astray(w, to).is_some())
}

/// `bring` for a click on a bar: to the front, and with `Opt::OpenHere` at 2 to that bar's monitor.
pub(crate) unsafe fn bring_here(w: HWND) {
    let to = target().filter(|_| opt(Opt::OpenHere) == 2);
    match to.and_then(|to| astray(w, to).map(|from| (from, to))) {
        Some((from, to)) => carry(w, from, to, true),
        None => bring(w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_windows_of_the_app_asked_for_are_moved() {
        assert!(is_its_window("notepad.exe", 200, "notepad.exe", 100)); // a new process
        assert!(is_its_window("game.exe", 200, "launcher.exe", 100)); // what the program started
        assert!(is_its_window("firefox.exe", 50, "firefox.exe", 100)); // one more window of a running browser
        assert!(is_its_window("applicationframehost.exe", 50, "", 100)); // a Store app
        assert!(!is_its_window("mail.exe", 50, "firefox.exe", 100)); // something else that opened a window meanwhile
        assert!(!is_its_window("", 0, "", 100)); // nothing known about it
    }

    #[test]
    fn a_program_is_known_by_its_file_name() {
        assert_eq!(file_name(r"C:\Program Files\App\App.EXE"), "app.exe");
        assert_eq!(file_name("wt.exe"), "wt.exe");
        assert_eq!(file_name(""), "");
    }
}
