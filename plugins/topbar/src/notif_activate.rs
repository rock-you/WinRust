//! Documented, verified app-notification activation with fallback for minimized, tray-hidden, and closed apps.
//! Uses exact AUMID matching first, then OS-registered executable paths and unambiguous stem equality; never spawns
//! a stale `LocalServer32` copy when a matching process is already running, and never fakes success.

use super::*;
use crate::notify_ui::app_icon::exact_stem_matches;
use std::collections::HashSet;
use std::time::{Duration, Instant};

pub(crate) const ACTIVATE_DONE: u32 = WM_APP + 46;
pub(crate) const ACT_OK: isize = 0;
pub(crate) const ACT_NOT_FOUND: isize = 1;
pub(crate) const ACT_BLOCKED: isize = 2;
pub(crate) const ACT_LAUNCH_FAILED: isize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MatchTier { UniqueStem = 1, RegisteredExe = 2, ExactAumid = 3 }

#[derive(Clone, Debug)]
pub(crate) struct WinCand {
    pub(crate) hwnd: isize, pub(crate) pid: u32, pub(crate) aumid: String, pub(crate) exe: String,
    pub(crate) cls: String, pub(crate) visible: bool, pub(crate) iconic: bool, pub(crate) app_style: bool,
    pub(crate) w: i32, pub(crate) h: i32, pub(crate) z_order: usize,
}

fn is_shell_or_sink_class(cls: &str) -> bool {
    crate::fullscreen::is_desktop_class(cls)
        || matches!(cls, "tray_icon_app" | "Chrome_WidgetWin_0" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow")
        || cls.starts_with("topbar")
}

pub(crate) fn norm_exe(path: &str) -> String { path.trim().trim_matches('"').replace('/', "\\").to_ascii_lowercase() }

/// Strips quotes and arguments from a `LocalServer32` or command-line string to extract the executable path.
pub(crate) fn parse_cmd_exe(cmd: &str) -> Option<String> {
    let s = cmd.trim();
    if s.is_empty() { return None; }
    let exe = if let Some(rest) = s.strip_prefix('"') { rest.split('"').next()? }
        else if let Some(i) = s.to_ascii_lowercase().find(".exe") { &s[..i + 4] }
        else { s.split_whitespace().next()? };
    let n = norm_exe(exe);
    n.ends_with(".exe").then_some(n)
}

/// Pure identity tier check. Windows declaring a conflicting explicit AUMID are never matched by exe or stem fallback.
pub(crate) fn match_tier(c: &WinCand, aumid: &str, app: &str, reg_exes: &[String]) -> Option<MatchTier> {
    if is_shell_or_sink_class(&c.cls) { return None; }
    if !c.visible && !c.iconic && !c.app_style && (c.w < 120 || c.h < 80) { return None; }
    let al = aumid.trim().to_ascii_lowercase();
    if !al.is_empty() && !c.aumid.is_empty() { return c.aumid.eq_ignore_ascii_case(&al).then_some(MatchTier::ExactAumid); }
    let exe_n = norm_exe(&c.exe);
    if !exe_n.is_empty() && reg_exes.iter().any(|r| r == &exe_n) { return Some(MatchTier::RegisteredExe); }
    if c.aumid.is_empty() && !exe_n.is_empty() && (exact_stem_matches(&exe_n, aumid) || exact_stem_matches(&exe_n, app)) {
        return Some(MatchTier::UniqueStem);
    }
    None
}

/// Pure ranking across matching windows: prefers highest tier, visible non-iconic, iconic, app frame, then Z-order.
/// Refuses ambiguous `UniqueStem`-only matches spanning different executable paths.
pub(crate) fn pick_best_window(cands: &[WinCand], aumid: &str, app: &str, reg_exes: &[String]) -> Option<WinCand> {
    let mut matched: Vec<(MatchTier, &WinCand)> = cands.iter().filter_map(|c| Some((match_tier(c, aumid, app, reg_exes)?, c))).collect();
    let best_tier = matched.iter().map(|(t, _)| *t).max()?;
    matched.retain(|(t, _)| *t == best_tier);
    if best_tier == MatchTier::UniqueStem && matched.iter().map(|(_, c)| norm_exe(&c.exe)).collect::<HashSet<_>>().len() > 1 { return None; }
    matched.into_iter().max_by_key(|(_, c)| (c.visible && !c.iconic, c.visible && c.iconic, c.app_style, std::cmp::Reverse(c.z_order))).map(|(_, c)| c.clone())
}

/// Pure decision helper: never spawn a registered `LocalServer32`/shortcut while a matching window already exists.
pub(crate) fn should_try_launch(has_any_window: bool, has_tray_match: bool) -> bool { !has_any_window && !has_tray_match }

#[derive(Clone)]
struct TraySnap { hwnd: usize, uid: u32, cb: u32, ver: u32, pid: u32, key: String, tip: String }

fn find_reg_exes(aumid: &str) -> Vec<String> {
    let (mut out, a) = (Vec::new(), aumid.trim());
    if a.is_empty() { return out; }
    for root in ["HKCU", "HKLM"] {
        if let Some(clsid) = winrust_common::reg::get_text(&format!(r"{root}\Software\Classes\AppUserModelId\{a}"), "CustomActivator")
            && let Some(cmd) = winrust_common::reg::get_text(&format!(r"{root}\Software\Classes\CLSID\{clsid}\LocalServer32"), "")
            && let Some(exe) = parse_cmd_exe(&cmd) && !out.contains(&exe) { out.push(exe); }
    }
    if let Some((_, target)) = find_start_lnk(a) {
        let n = norm_exe(&target);
        if n.ends_with(".exe") && !out.contains(&n) { out.push(n); }
    }
    out
}

fn find_start_lnk(aumid: &str) -> Option<(PathBuf, String)> {
    let target_a = aumid.trim();
    if target_a.is_empty() { return None; }
    let mut stack = Vec::new();
    for var in ["APPDATA", "PROGRAMDATA"] {
        if let Some(v) = std::env::var_os(var) { stack.push(PathBuf::from(v).join(r"Microsoft\Windows\Start Menu\Programs")); }
    }
    let mut visited = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for ent in rd.flatten() {
            let path = ent.path();
            if path.is_dir() { stack.push(path); continue; }
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) { continue; }
            visited += 1;
            if visited > 400 { return None; }
            let wpath = wide(&path.to_string_lossy());
            unsafe {
                if apps::lnk_aumid(&wpath).eq_ignore_ascii_case(target_a) {
                    let target = file_manager::link_path(&wpath).unwrap_or_default();
                    return Some((path, target));
                }
            }
        }
    }
    None
}

unsafe fn enum_candidates() -> Vec<WinCand> {
    let (mut out, mut z) = (Vec::new(), 0usize);
    struct Ctx<'a> { out: &'a mut Vec<WinCand>, z: &'a mut usize }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> i32 {
        let ctx = &mut *(lp as *mut Ctx<'_>);
        let (mut r, mut pid) = (RECT::default(), 0u32);
        GetWindowRect(h, &mut r); GetWindowThreadProcessId(h, &mut pid);
        let mut cls_b = [0u16; 64];
        let cn = GetClassNameW(h, cls_b.as_mut_ptr(), 64).max(0) as usize;
        let cls = String::from_utf16_lossy(&cls_b[..cn]);
        if !is_shell_or_sink_class(&cls) {
            let (ex, st) = (GetWindowLongW(h, GWL_EXSTYLE) as u32, GetWindowLongW(h, GWL_STYLE) as u32);
            let (visible, iconic) = (IsWindowVisible(h) != 0, IsIconic(h) != 0);
            let app_style = (st & (WS_CAPTION | WS_THICKFRAME)) != 0 || ex & WS_EX_APPWINDOW != 0;
            if visible || iconic || app_style {
                ctx.out.push(WinCand { hwnd: h as isize, pid, aumid: apps::win_aumid(h), exe: apps::exe_of(h), cls, visible, iconic, app_style, w: r.right - r.left, h: r.bottom - r.top, z_order: *ctx.z });
                *ctx.z += 1;
            }
        }
        1
    }
    let mut ctx = Ctx { out: &mut out, z: &mut z };
    EnumWindows(Some(cb), &mut ctx as *mut _ as LPARAM);
    out
}

fn pick_tray_icon(trays: &[TraySnap], pid_hint: Option<u32>, aumid: &str, app: &str) -> Option<TraySnap> {
    if let Some(pid) = pid_hint && let Some(t) = trays.iter().find(|t| t.pid == pid && t.cb != 0 && t.hwnd != 0) { return Some(t.clone()); }
    let matches: Vec<&TraySnap> = trays.iter().filter(|t| {
        t.cb != 0 && t.hwnd != 0 && (exact_stem_matches(&t.key, aumid) || exact_stem_matches(&t.key, app) || (!t.tip.is_empty() && t.tip.trim().eq_ignore_ascii_case(app.trim())))
    }).collect();
    (matches.len() == 1).then(|| matches[0].clone())
}

/// Balances a successful `CoInitializeEx` (`S_OK` / `S_FALSE`) with `CoUninitialize`; skips `RPC_E_CHANGED_MODE`.
pub(crate) struct ComGuard(bool);
impl Drop for ComGuard {
    fn drop(&mut self) { if self.0 { unsafe { windows::Win32::System::Com::CoUninitialize() }; } }
}
pub(crate) fn com_guard(flags: windows::Win32::System::Com::COINIT) -> ComGuard {
    ComGuard(unsafe { windows::Win32::System::Com::CoInitializeEx(None, flags).is_ok() })
}

/// Pure foreground check: confirms the target window (or another window of its PID) actually holds focus.
pub(crate) fn is_foreground_match(target_hwnd: isize, target_pid: u32, fg_hwnd: isize, fg_pid: u32) -> bool {
    fg_hwnd != 0 && (fg_hwnd == target_hwnd || (target_pid != 0 && fg_pid == target_pid))
}

unsafe fn has_foreground(target_hwnd: HWND, target_pid: u32) -> bool {
    let fg = GetForegroundWindow();
    let mut fg_pid = 0u32;
    if !fg.is_null() { GetWindowThreadProcessId(fg, &mut fg_pid); }
    is_foreground_match(target_hwnd as isize, target_pid, fg as isize, fg_pid)
}

unsafe fn wait_foreground(aumid: &str, app: &str, reg_exes: &[String], timeout_ms: u64) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if let Some(w) = pick_best_window(&enum_candidates(), aumid, app, reg_exes)
            && has_foreground(w.hwnd as HWND, w.pid) { return true; }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

/// Runs app activation off the UI thread so fallback waits and launch checks never stall the notification host.
pub(crate) unsafe fn activate_async(uid: u64, notif_id: u32, aumid: String, app: String) {
    let trays: Vec<TraySnap> = TAPPS.with_borrow(|list| {
        list.iter().map(|t| TraySnap { hwnd: t.hwnd as usize, uid: t.uid, cb: t.cb, ver: t.ver, pid: t.pid, key: t.key.clone(), tip: t.tip.clone() }).collect()
    });
    let live = notif::LIST.lock().ok().and_then(|g| g.as_ref()?.iter().find(|n| n.id == notif_id).map(|n| (n.aumid.clone(), n.app.clone())));
    let aumid = if aumid.is_empty() { live.as_ref().map(|x| x.0.clone()).unwrap_or_default() } else { aumid };
    let app = if app.is_empty() { live.as_ref().map(|x| x.1.clone()).unwrap_or_default() } else { app };
    if !crate::shared::spawn(move || {
        let code = run_activation(&trays, &aumid, &app);
        let bar = BAR.load(Relaxed) as HWND;
        if !bar.is_null() { PostMessageW(bar, ACTIVATE_DONE, uid as usize, code); }
    }) {
        let bar = BAR.load(Relaxed) as HWND;
        if !bar.is_null() { PostMessageW(bar, ACTIVATE_DONE, uid as usize, ACT_LAUNCH_FAILED); }
    }
}

/// Synchronous activation entry point for Calendar notification rows (`fly::actions_panel`).
pub(crate) fn activate_sync(notif_id: u32) -> bool {
    let live = notif::LIST.lock().ok().and_then(|g| g.as_ref()?.iter().find(|n| n.id == notif_id).map(|n| (n.aumid.clone(), n.app.clone())));
    let Some((aumid, app)) = live else { return false };
    let trays: Vec<TraySnap> = TAPPS.with_borrow(|list| {
        list.iter().map(|t| TraySnap { hwnd: t.hwnd as usize, uid: t.uid, cb: t.cb, ver: t.ver, pid: t.pid, key: t.key.clone(), tip: t.tip.clone() }).collect()
    });
    run_activation(&trays, &aumid, &app) == ACT_OK
}

fn run_activation(trays: &[TraySnap], aumid: &str, app: &str) -> isize {
    unsafe {
        let _com = com_guard(windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let reg_exes = find_reg_exes(aumid);
        let best = pick_best_window(&enum_candidates(), aumid, app, &reg_exes);
        if let Some(ref w) = best && (w.visible || w.iconic) {
            let hwnd = w.hwnd as HWND;
            if w.pid != 0 { AllowSetForegroundWindow(w.pid); }
            winrust_common::fg::force_restore(hwnd);
            return if has_foreground(hwnd, w.pid) { ACT_OK } else { ACT_BLOCKED };
        }
        let pid_hint = best.as_ref().map(|w| w.pid);
        let tray_match = pick_tray_icon(trays, pid_hint, aumid, app);
        if let Some(t) = &tray_match {
            tray::tray_click((t.hwnd as HWND, t.uid, t.cb, t.ver), true); // already calls AllowSetForegroundWindow(pid)
            if wait_foreground(aumid, app, &reg_exes, 350) { return ACT_OK; }
        }
        if should_try_launch(best.is_some(), tray_match.is_some()) {
            if crate::packaged(aumid) {
                if !crate::activate_app(aumid) { return ACT_LAUNCH_FAILED; }
                return if wait_foreground(aumid, app, &reg_exes, 800) { ACT_OK } else { ACT_BLOCKED };
            }
            if let Some((lnk, _)) = find_start_lnk(aumid) {
                crate::open(&wide(&lnk.to_string_lossy()));
                return if wait_foreground(aumid, app, &reg_exes, 800) { ACT_OK } else { ACT_BLOCKED };
            }
        }
        if let Some(w) = best {
            let hwnd = w.hwnd as HWND;
            if w.pid != 0 { AllowSetForegroundWindow(w.pid); }
            ShowWindow(hwnd, SW_SHOW);
            winrust_common::fg::force_restore(hwnd);
            return if has_foreground(hwnd, w.pid) { ACT_OK } else { ACT_BLOCKED };
        }
        if tray_match.is_some() { ACT_BLOCKED } else { ACT_NOT_FOUND }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cand(hwnd: isize, aumid: &str, exe: &str, cls: &str, vis: bool, iconic: bool, z: usize) -> WinCand {
        WinCand { hwnd, pid: hwnd as u32, aumid: aumid.into(), exe: exe.into(), cls: cls.into(), visible: vis, iconic, app_style: true, w: 1200, h: 800, z_order: z }
    }

    #[test]
    fn matches_exact_registered_exe_and_unique_stem_without_hijacking_aumids() {
        let reg = vec![norm_exe(r"C:\Tools\Code.exe")];
        let exact = cand(1, "Microsoft.VisualStudioCode", r"C:\Tools\Code.exe", "Chrome_WidgetWin_1", true, false, 0);
        let reg_w = cand(2, "", r"C:\Tools\Code.exe", "Chrome_WidgetWin_1", true, false, 1);
        let other = cand(3, "Other.App!Id", r"C:\Tools\Code.exe", "Chrome_WidgetWin_1", true, false, 0);
        let dbc = cand(4, "", r"C:\Program Files\DiscordBotClient\DiscordBotClient.exe", "Chrome_WidgetWin_1", true, true, 2);
        let sink = cand(5, "", r"C:\App\Discord.exe", "tray_icon_app", false, false, 0);
        assert_eq!(match_tier(&exact, "Microsoft.VisualStudioCode", "Visual Studio Code", &reg), Some(MatchTier::ExactAumid));
        assert_eq!(match_tier(&reg_w, "Microsoft.VisualStudioCode", "Visual Studio Code", &reg), Some(MatchTier::RegisteredExe));
        assert_eq!(match_tier(&other, "Microsoft.VisualStudioCode", "Visual Studio Code", &reg), None);
        assert_eq!(match_tier(&dbc, "DiscordBotClient", "DiscordBotClient", &[]), Some(MatchTier::UniqueStem));
        assert_eq!(match_tier(&sink, "com.discord.libdiscord", "Discord", &[]), None);
    }

    #[test]
    fn ranking_prefers_visible_over_iconic_and_hidden_and_rejects_ambiguous_stems() {
        let cands = [
            cand(10, "", r"C:\Discord\Discord.exe", "Zed::Window", false, false, 0),
            cand(11, "", r"C:\Discord\Discord.exe", "Zed::Window", true, true, 1),
            cand(12, "", r"C:\Discord\Discord.exe", "Zed::Window", true, false, 2),
        ];
        assert_eq!(pick_best_window(&cands, "com.discord.libdiscord", "Discord", &[]).map(|w| w.hwnd), Some(12));
        let ambig = [cand(20, "", r"C:\A\App.exe", "Main", true, false, 0), cand(21, "", r"C:\B\App.exe", "Main", true, false, 1)];
        assert!(pick_best_window(&ambig, "", "App", &[]).is_none());
        assert_eq!(parse_cmd_exe(r#""C:\Users\x\Discord.exe" -ToastActivated"#).as_deref(), Some(r"c:\users\x\discord.exe"));
        assert!(!should_try_launch(true, false) && !should_try_launch(false, true) && should_try_launch(false, false));
        assert!(is_foreground_match(10, 42, 10, 42));
        assert!(is_foreground_match(10, 42, 11, 42), "same-PID frame/child counts as focused");
        assert!(!is_foreground_match(10, 42, 99, 7), "visible background window must not report ACT_OK");
        assert!(!is_foreground_match(10, 42, 0, 0));
    }
}
