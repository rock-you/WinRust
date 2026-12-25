use crate::autostart::{
    autostart, autostart_handled, expected_autostart,
    fallback_allowed, fallback_commands, last_start, launch, mark_autostart_done,
    mark_session_value, may_end_explorer, missing_autostart, record_running, start_night_light,
    startup_run,
};
use crate::restarts::{PAUSE, Restarts};
use crate::schedule;
use crate::shell::{bar_up, dir, find_exe, find_explorer_exe, hotkey_loop, log, watch_stray_windows, wide};
use crate::{NO_WINDOW, quiet};
use std::{
    os::windows::process::CommandExt,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetShellWindow};
use winrust_common::reg;

/// `rs-shell --overlay`: runs next to explorer.exe, which stays the real shell (Win+D / Win+E / wallpaper / Run keys are
/// its job). Starts topbar and the rust-explorer desktop on top of it and keeps the bar alive. Started from the user's
/// Run key, so it can live in a folder the user owns (Windows stopped starting our own shell at logon).
/// The rust-explorer plugin's "replace Explorer" switch (HKCU\Software\rs-shell\ReplaceExplorer = 1).
pub(crate) fn replace_on() -> bool {
    winrust_common::reg::get_dword(r"HKCU\Software\rs-shell", "ReplaceExplorer") == Some(1)
}

/// Wallpaper/desktop organisers need Explorer's actual shell, not a second Progman
/// painted over it. NativeDesktop overrides replacement AND suppresses our desktop.
/// Keeping Explorer alive alone would still leave two competing desktop surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DesktopPolicy {
    pub(crate) replace: bool,
    pub(crate) custom_desktop: bool,
}

impl DesktopPolicy {
    pub(crate) fn new(replace: bool, native: bool) -> Self {
        Self { replace: replace && !native, custom_desktop: !native }
    }
}

/// Ends the Explorer that runs as the shell (started without arguments). Folder windows (started with a path) and the COM
/// host (`/factory ... -Embedding`) are other explorer.exe processes and keep running.
fn kill_shell_explorer() -> bool {
    let n = winrust_common::proc::kill_shell_explorers();
    log(&format!("explorer shell stopped: {n}"));
    n > 0
}


/// Store apps (Calculator) need the immersive shell services Explorer hosted: without them activation fails with "Class not
/// registered" or a hidden window (#242). ShellAppRuntime provides them without an Explorer shell.
pub(crate) fn start_app_runtime() {
    if winrust_common::settings::explorer_shell() { return; } // any other shell window (the topbar's, our desktop's) hosts no Store apps
    let Some(root) = std::env::var_os("SystemRoot") else { return };
    let runtime = PathBuf::from(root).join(r"System32\ShellAppRuntime.exe");
    if !runtime.exists() || winrust_common::proc::list().iter().any(|(_, n)| n.eq_ignore_ascii_case("ShellAppRuntime.exe")) { return; }
    mark_autostart_done(); // whoever calls this has run the autostart
    log(&format!("ShellAppRuntime spawn -> {:?}", quiet(runtime).spawn().map(|p| p.id())));
}

/// Gives the user Explorer back (with a normal, not elevated, token: the shell must never run elevated).
pub(crate) fn start_shell_explorer() {
    let r = winrust_common::proc::start_shell_explorer();
    log(&format!("explorer shell started -> {:?}", r.map(|_| ())));
}

/// Use the same desktop-session launcher as other WinRust programs: inheriting
/// an elevated overlay's token can break packaged shell experiences.
fn start_native_explorer() {
    let started = winrust_common::launch::program(r"C:\Windows\explorer.exe");
    log(&format!("native explorer start requested: {started}"));
}

pub(crate) fn overlay() {
    unsafe { windows_sys::Win32::System::Console::FreeConsole() };
    let policy = DesktopPolicy::new(replace_on(), reg::get_dword(r"HKCU\Software\rs-shell", "NativeDesktop") == Some(1));
    let replace = policy.replace;
    log(&format!("overlay start (replace explorer: {replace}, native desktop: {})", !policy.custom_desktop));
    if !policy.custom_desktop && winrust_common::proc::shell_explorers().is_empty() {
        start_native_explorer();
    }
    // Explorer kept as the shell: it must be up before the bar and our desktop (each waits for it too), or it never becomes the
    // shell; and the watch below must not count the waiting bar as one that keeps dying
    if !replace {
        let t = Instant::now();
        let ok = winrust_common::settings::wait_for_explorer(Duration::from_secs(45));
        log(&format!("explorer shell {} after {} s", if ok { "up" } else { "not up" }, t.elapsed().as_secs()));
    }
    if replace { watch_stray_windows(); } // Explorer is ended below: keep its dialogs on screen (#191)
    let wp = thread::spawn(|| winrust_common::wallpaper::bmp(false)); // the BMP the desktop window paints; the system wallpaper stays Explorer's
    start_night_light();
    schedule::apply(); // the Night Light schedule saved in rust-settings (#1831), also at logon
    if !bar_up() { log(&format!("topbar spawn -> {:?}", quiet(find_exe("topbar.exe")).spawn().map(|_| ()))); }
    // Win+I / Win+E / Win+D live in reshell: its Run entry may be missing (another account's HKCU), and without it Explorer's own Win+I
    // fails once the shell is gone. A second copy exits at once (one hook per session).
    let hk = find_exe("reshell.exe");
    if hk.exists() { log(&format!("reshell spawn -> {:?}", quiet(&hk).spawn().map(|_| ()))); }
    let _ = wp.join(); // the BMP conversion (only on a fresh install or a new wallpaper) finishes before the desktop paints it
    let desktop = find_explorer_exe().unwrap_or_else(|| dir().join("rust-explorer.exe"));
    let up = || unsafe { !FindWindowW(wide("Progman").as_ptr(), wide("rs-desktop").as_ptr()).is_null() };
    if policy.custom_desktop && desktop.exists() && !up() { log(&format!("desktop spawn -> {:?}", quiet(&desktop).arg("--desktop").spawn().map(|_| ()))); }
    if replace {
        // Explorer is being replaced: this thread watches, the main one owns Win+D / Win+E
        thread::spawn(move || overlay_watch(policy, desktop, up));
        hotkey_loop();
    } else {
        overlay_watch(policy, desktop, up);
    }
}

/// Keeps topbar and the desktop alive. With `replace` it also ends the shell Explorer once both are up, and gives it back
/// (so the user is never left without a shell) if the bar will not stay up.
fn overlay_watch(policy: DesktopPolicy, desktop: PathBuf, up: impl Fn() -> bool) {
    let replace = policy.replace;
    let mut native_retry = Instant::now();
    let (mut misses, mut dmiss, mut stable, mut killed) = (0, 0, 0, false);
    let mut runtime_check: Option<Instant> = None;
    let began = Instant::now();
    let (mut bar, mut desk, mut desk_rest) = (Restarts::new(began), Restarts::new(began), began); // desk_rest: no desktop is started before
    // newer builds write no markers: watch for the autostart programs themselves instead of always waiting the full grace
    let (list, expected, untracked) = if replace {
        let list = autostart();
        let (expected, untracked) = expected_autostart(&list);
        (list, expected, untracked)
    } else {
        (Vec::new(), Vec::new(), 0)
    };
    let handled = replace && autostart_handled();
    let markers_at_start = replace && startup_run();
    if replace { log(&format!("autostart to wait for: {} exe(s) {:?}, {} other entr(ies)", expected.len(), expected, untracked)); }
    // what the shell Explorer has started so far, and when it last started something (Startup folder shortcuts and Store
    // apps' startup tasks are its children too, even though we cannot name them in advance)
    let (mut kids, mut last) = (vec![], began);
    let mut seen_procs = std::collections::HashSet::new();
    loop {
        thread::sleep(Duration::from_secs(3));
        schedule::apply(); // turns Night Light on and off at the user's times while the session runs
        if !policy.custom_desktop && native_retry.elapsed() >= Duration::from_secs(15) {
            native_retry = Instant::now();
            if winrust_common::proc::shell_explorers().is_empty() { start_native_explorer(); }
        }
        if replace && !killed {
            // both our surfaces must be on screen before the system's one goes away
            stable = if bar_up() && up() { stable + 1 } else { 0 };
            record_running(&mut seen_procs, &winrust_common::proc::list());
            let missing = missing_autostart(&expected, &seen_procs);
            last = last_start(&mut kids, winrust_common::proc::children(&winrust_common::proc::shell_explorers()), last, Instant::now());
            if stable >= 3 && may_end_explorer(began.elapsed(), missing.is_empty(), untracked, last.elapsed()) {
                log(&format!("autostart done (markers: {}, after {} s, last start {} s ago, not running: {:?})", startup_run(), began.elapsed().as_secs(), last.elapsed().as_secs(), missing));
                let ended = kill_shell_explorer();
                killed = true;
                // Explorer wrote its markers before the pass and may have been stopped in the middle of it: start what
                // it never reached ourselves. Only once per session, and never when it had finished before we started.
                if ended {
                    let relaunch = fallback_allowed(handled, markers_at_start, last != began);
                    record_running(&mut seen_procs, &winrust_common::proc::list());
                    for c in fallback_commands(&list, &seen_procs, relaunch) {
                        log(&format!("autostart fallback: {c}"));
                        launch(&c);
                    }
                    mark_session_value("WinRustAutostartDone");
                }
            }
        }
        // The runtime can exit later, leaving Snipping Tool's clipboard formats without image data.
        // Once Explorer has ended, a shell window does not mean the runtime is up: the topbar can own it, and then no Store app opens.
        if replace && runtime_check.is_none_or(|last| last.elapsed() >= Duration::from_secs(30))
            && (unsafe { GetShellWindow().is_null() } || (killed && !winrust_common::settings::explorer_lent()))
        {
            start_app_runtime();
            runtime_check = Some(Instant::now());
        }
        // after we ended Explorer, a shell Explorer is back only because Settings needs it (common/src/settings.rs ends our
        // desktop for that and brings it back when Settings closes): a desktop raised under it leaves Store apps cloaked
        // asked only when the desktop is missing: a process snapshot plus a PEB read per explorer.exe every 3 s was for nothing
        // the marker first: Settings sets it before it ends our desktop, so the gap until Explorer shows up is covered too
        let lent = || winrust_common::settings::explorer_lent() || (replace && killed && !winrust_common::proc::shell_explorers().is_empty());
        dmiss = if policy.custom_desktop && desktop.exists() && !up() && !lent() { dmiss + 1 } else { 0 };
        if dmiss >= 2 && Instant::now() >= desk_rest && !desk.allow(Instant::now()) {
            log("overlay: the desktop keeps dying, left alone for 5 minutes");
            (desk_rest, dmiss) = (Instant::now() + PAUSE, 0);
        }
        if dmiss >= 2 && Instant::now() >= desk_rest { log(&format!("desktop respawn -> {:?}", quiet(&desktop).arg("--desktop").spawn().map(|_| ()))); dmiss = 0; }
        // After we ended the shell Explorer, a stray one may come back (Settings, an app, or a restart). End it again,
        // unless it is only lent by Settings. Kill promptly (no long cooldown) so a stray never stays visible for more
        // than one 3 s poll tick; the tick itself bounds how often we act.
        if replace && killed && !winrust_common::settings::explorer_lent() {
            let explorers = winrust_common::proc::shell_explorers();
            if !explorers.is_empty() {
                log(&format!("stray shell explorer detected: {}", explorers.len()));
                kill_shell_explorer();
            }
        }
        if bar_up() { misses = 0; continue; }
        misses += 1;
        if misses < 2 { continue; }
        if !bar.allow(Instant::now()) {
            // the bar will not stay up: give the system's taskbar (and, if we ended it, Explorer) back and stop
            let _ = quiet(find_exe("topbar.exe")).arg("--restore").creation_flags(NO_WINDOW).status();
            if replace { start_shell_explorer(); }
            log("overlay: topbar keeps dying, system shell restored");
            return;
        }
        log(&format!("topbar respawn -> {:?}", quiet(find_exe("topbar.exe")).spawn().map(|_| ()))); // a failed start counts as one of the tries
        misses = 0;
    }
}

/// Windows will not start a shell from a folder the user can write to (a boot from %LOCALAPPDATA% fell back to explorer),
/// so the copy in Program Files is only a loader: it runs the real rs-shell from %LOCALAPPDATA%\plugin-launcher\bin, which
/// can be updated without admin. true = the user-folder shell took over (the loader must not run the shell logic as well).
/// A missing copy or one that dies within 3 s (it started nothing yet) leaves false: the loader then does the job itself.
pub(crate) fn bootstrap() -> bool {
    let Ok(base) = std::env::var("LOCALAPPDATA") else { return false };
    let real = PathBuf::from(base).join(r"plugin-launcher\bin\rs-shell.exe");
    let me = std::env::current_exe().and_then(|p| p.canonicalize()).ok();
    let age = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).ok();
    // an older user copy is a leftover (nothing writes there any more): the installed shell runs itself
    if !real.exists() || real.canonicalize().ok() == me || age(&real) < std::env::current_exe().ok().as_ref().and_then(age) {
        return false;
    }
    let t = Instant::now();
    match quiet(&real).spawn() {
        Ok(mut child) => {
            log(&format!("loader: started {}", real.display()));
            let _ = child.wait();
            t.elapsed() > Duration::from_secs(3)
        }
        Err(e) => {
            log(&format!("loader: cannot start {}: {e}", real.display()));
            false
        }
    }
}

