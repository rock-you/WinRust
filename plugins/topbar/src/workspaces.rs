//! Workspaces capture/restore + Always-on-Top, Focus Highlight, and Wheel Opacity (#ProductivitySuite).
#![allow(unsafe_op_in_unsafe_fn)]
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    ptr::null_mut,
    sync::atomic::{AtomicIsize, Ordering::Relaxed},
};
use windows::{
    Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile},
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{Interface, PCWSTR},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Dwm::DwmSetWindowAttribute,
    UI::WindowsAndMessaging::*,
};
use winrust_common::config::{WorkspaceSnapshot, WorkspaceWindow};

const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_COLOR_DEFAULT: u32 = 0xFFFF_FFFF;

static LAST_FOCUS_HL: AtomicIsize = AtomicIsize::new(0);

/// Captures currently visible top-level windows into `Config.window_kit.workspaces` under `name`.
pub unsafe fn capture_current(name: &str) -> Result<WorkspaceSnapshot, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("workspace name is empty".into());
    }
    let mut wins: Vec<HWND> = Vec::new();
    EnumWindows(Some(super::collect), &mut wins as *mut _ as LPARAM);

    let mut captured = Vec::new();
    for &w in &wins {
        let exe = super::exe_of(w);
        if exe.is_empty() {
            continue;
        }
        // Skip our own bar or settings windows
        let low = exe.to_ascii_lowercase();
        if low.ends_with("\\topbar.exe") || low.ends_with("\\rust-settings.exe") {
            continue;
        }
        let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
        wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(w, &mut wp) == 0 {
            continue;
        }
        let r = super::frame(w);
        let maximized = IsZoomed(w) != 0 || wp.showCmd as i32 == SW_SHOWMAXIMIZED;
        let rect = if maximized {
            [wp.rcNormalPosition.left, wp.rcNormalPosition.top, wp.rcNormalPosition.right, wp.rcNormalPosition.bottom]
        } else {
            [r.left, r.top, r.right, r.bottom]
        };
        let workdir = std::path::Path::new(&exe)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        captured.push(WorkspaceWindow {
            exe,
            args: String::new(),
            workdir,
            rect,
            maximized,
        });
    }

    let snap = WorkspaceSnapshot {
        name: name.to_string(),
        windows: captured,
    };
    let mut cfg = winrust_common::config::load();
    if let Some(pos) = cfg.window_kit.workspaces.iter().position(|ws| ws.name.eq_ignore_ascii_case(name)) {
        cfg.window_kit.workspaces[pos] = snap.clone();
    } else {
        cfg.window_kit.workspaces.push(snap.clone());
    }
    winrust_common::config::save(&cfg)?;
    Ok(snap)
}

/// Places `w` cleanly into snapshot `ws_win`.
unsafe fn place_window(w: HWND, ws_win: &WorkspaceWindow) {
    if IsIconic(w) != 0 {
        ShowWindow(w, SW_RESTORE);
    }
    if ws_win.maximized {
        ShowWindow(w, SW_MAXIMIZE);
        return;
    }
    let target = RECT {
        left: ws_win.rect[0],
        top: ws_win.rect[1],
        right: ws_win.rect[2],
        bottom: ws_win.rect[3],
    };
    if target.right <= target.left + 40 || target.bottom <= target.top + 40 {
        return;
    }
    if IsZoomed(w) != 0 {
        ShowWindow(w, SW_RESTORE);
    }
    let vis = super::frame(w);
    let mut raw: RECT = std::mem::zeroed();
    let dst = if GetWindowRect(w, &mut raw) != 0 {
        super::snap::compensate_frame(target, raw, vis)
    } else {
        target
    };
    SetWindowPos(w, null_mut(), dst.left, dst.top, dst.right - dst.left, dst.bottom - dst.top, SWP_NOZORDER | SWP_NOACTIVATE);
}

/// Matches running windows by exe (or launches missing ones) and restores placements.
/// When `sync_wait` is true (e.g. CLI `--restore-workspace`), waits up to ~3s for launched windows before returning.
pub unsafe fn restore_workspace(name: &str, sync_wait: bool) -> Result<usize, String> {
    let cfg = winrust_common::config::load();
    let Some(ws) = cfg.window_kit.workspaces.iter().find(|w| w.name.eq_ignore_ascii_case(name.trim())).cloned() else {
        return Err(format!("Workspace '{}' not found", name));
    };

    let mut open: Vec<(HWND, String)> = {
        let mut v: Vec<HWND> = Vec::new();
        EnumWindows(Some(super::collect), &mut v as *mut _ as LPARAM);
        v.into_iter().map(|h| (h, super::exe_of(h).to_ascii_lowercase())).collect()
    };

    let mut restored = 0usize;
    let mut missing: Vec<WorkspaceWindow> = Vec::new();

    for spec in &ws.windows {
        let key = spec.exe.to_ascii_lowercase();
        if let Some(pos) = open.iter().position(|(_, e)| *e == key) {
            let (hw, _) = open.remove(pos);
            place_window(hw, spec);
            restored += 1;
        } else {
            missing.push(spec.clone());
        }
    }

    if !missing.is_empty() {
        let mut used_open: Vec<usize> = open.iter().map(|(h, _)| *h as usize).collect();
        for m in &missing {
            let mut cmd = Command::new(&m.exe);
            if !m.args.trim().is_empty() {
                cmd.args(split_simple_args(&m.args));
            }
            if !m.workdir.trim().is_empty() && std::path::Path::new(&m.workdir).is_dir() {
                cmd.current_dir(&m.workdir);
            }
            let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        }
        let mut place_spawned = move || {
            for _ in 0..16 {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if missing.is_empty() {
                    break;
                }
                let mut cur: Vec<HWND> = Vec::new();
                EnumWindows(Some(super::collect), &mut cur as *mut _ as LPARAM);
                missing.retain(|m| {
                    let key = m.exe.to_ascii_lowercase();
                    if let Some(hw) = cur.iter().copied().find(|h| !used_open.contains(&(*h as usize)) && super::exe_of(*h).to_ascii_lowercase() == key) {
                        used_open.push(hw as usize);
                        place_window(hw, m);
                        false
                    } else {
                        true
                    }
                });
            }
        };
        if sync_wait {
            place_spawned();
        } else {
            std::thread::spawn(move || place_spawned());
        }
    }

    Ok(restored + ws.windows.len().saturating_sub(restored))
}

/// Splits CLI argument string preserving double-quoted segments.
pub fn split_simple_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    for ch in s.chars() {
        match ch {
            '"' => in_q = !in_q,
            c if c.is_whitespace() && !in_q => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Creates a `.lnk` shortcut on Desktop launching `topbar.exe --restore-workspace "<name>"`.
pub unsafe fn create_desktop_shortcut(name: &str) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut desk_buf = [0u16; 520];
    let ok = windows_sys::Win32::UI::Shell::SHGetSpecialFolderPathW(null_mut(), desk_buf.as_mut_ptr(), 0x0010 /* CSIDL_DESKTOPDIRECTORY */, 0);
    let desktop = if ok != 0 {
        let len = desk_buf.iter().position(|&c| c == 0).unwrap_or(0);
        PathBuf::from(String::from_utf16_lossy(&desk_buf[..len]))
    } else {
        std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Desktop")).ok_or_else(|| "Desktop path unavailable".to_string())?
    };
    let safe_name: String = name.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let lnk_path = desktop.join(format!("{safe_name} (WinRust).lnk"));

    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
    let w_exe = super::wide(&exe.to_string_lossy());
    let w_args = super::wide(&format!("--restore-workspace \"{}\"", name.replace('"', "")));
    let w_desc = super::wide(&format!("Restore WinRust workspace {name}"));
    link.SetPath(PCWSTR(w_exe.as_ptr())).map_err(|e| e.to_string())?;
    link.SetArguments(PCWSTR(w_args.as_ptr())).map_err(|e| e.to_string())?;
    link.SetDescription(PCWSTR(w_desc.as_ptr())).map_err(|e| e.to_string())?;

    let pf: IPersistFile = link.cast().map_err(|e| e.to_string())?;
    let w_lnk = super::wide(&lnk_path.to_string_lossy());
    pf.Save(PCWSTR(w_lnk.as_ptr()), true).map_err(|e| e.to_string())?;
    Ok(lnk_path)
}

/// Toggles WS_EX_TOPMOST on `hwnd` and marks its border with accent color while pinned.
pub unsafe fn toggle_always_on_top(hwnd: HWND) -> bool {
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return false;
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let now_topmost = (ex & WS_EX_TOPMOST) == 0;
    let insert_after = if now_topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    SetWindowPos(hwnd, insert_after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    let col = if now_topmost { winrust_common::style::pal().accent } else { DWMWA_COLOR_DEFAULT };
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &col as *const u32 as _, 4);
    now_topmost
}

/// Highlights the focused window's border with `pal().accent` on Windows 11 when enabled.
pub unsafe fn update_focus_highlight(hwnd: HWND) {
    let cfg = winrust_common::config::load();
    let prev = LAST_FOCUS_HL.load(Relaxed) as HWND;
    if !cfg.window_kit.focus_border_enabled {
        if !prev.is_null() && IsWindow(prev) != 0 {
            let def_col = DWMWA_COLOR_DEFAULT;
            let _ = DwmSetWindowAttribute(prev, DWMWA_BORDER_COLOR, &def_col as *const u32 as _, 4);
            LAST_FOCUS_HL.store(0, Relaxed);
        }
        return;
    }
    if hwnd.is_null() || hwnd == prev || IsWindow(hwnd) == 0 {
        return;
    }
    if !prev.is_null() && IsWindow(prev) != 0 {
        let ex = GetWindowLongW(prev, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOPMOST == 0 {
            let def_col = DWMWA_COLOR_DEFAULT;
            let _ = DwmSetWindowAttribute(prev, DWMWA_BORDER_COLOR, &def_col as *const u32 as _, 4);
        }
    }
    let mut cls = [0u16; 32];
    let n = GetClassNameW(hwnd, cls.as_mut_ptr(), 32) as usize;
    let c = String::from_utf16_lossy(&cls[..n]);
    if c == "Progman" || c == "WorkerW" || c == "topbar" || c == "Shell_TrayWnd" {
        LAST_FOCUS_HL.store(0, Relaxed);
        return;
    }
    let accent = winrust_common::style::pal().accent;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &accent as *const u32 as _, 4);
    LAST_FOCUS_HL.store(hwnd as isize, Relaxed);
}

/// Adjusts window opacity (30%..100%) via `Ctrl+Win+Wheel`.
pub unsafe fn adjust_opacity(hwnd: HWND, delta_steps: i32) {
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return;
    }
    let mut cls = [0u16; 32];
    let n = GetClassNameW(hwnd, cls.as_mut_ptr(), 32) as usize;
    let c = String::from_utf16_lossy(&cls[..n]);
    if matches!(c.as_str(), "Progman" | "WorkerW" | "topbar" | "Shell_TrayWnd") {
        return;
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let mut alpha = 255u8;
    let mut flags = 0u32;
    if ex & WS_EX_LAYERED != 0 {
        let _ = GetLayeredWindowAttributes(hwnd, null_mut(), &mut alpha, &mut flags);
        if flags & LWA_ALPHA == 0 {
            alpha = 255;
        }
    } else {
        SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32);
    }
    let next = (alpha as i32 + delta_steps * 26).clamp(77, 255) as u8;
    SetLayeredWindowAttributes(hwnd, 0, next, LWA_ALPHA);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_simple_args_handles_quotes() {
        let parts = split_simple_args("--profile \"Work Space\" --new-window");
        assert_eq!(parts, vec!["--profile", "Work Space", "--new-window"]);
    }
}
