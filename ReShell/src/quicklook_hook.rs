//! Native Windows Explorer & Desktop Spacebar QuickLook trigger (#ProductivitySuite).
//! Reuses `hotkeys.rs` WH_KEYBOARD_LL (adds 0 new hooks).
#![allow(unsafe_op_in_unsafe_fn)]
#![allow(dead_code)] // fork WIP: no caller routes this subsystem from main() yet (fork HEAD state, kept for the upcoming wiring)
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    ptr::null_mut,
};
use windows::{
    Win32::{
        Foundation::HWND as COM_HWND,
        System::{
            Com::{CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider},
            Variant::VARIANT,
        },
        UI::Shell::{IFolderView, IShellBrowser, IShellItem, IShellItemArray, IShellWindows, IWebBrowserApp, SID_STopLevelBrowser, SIGDN_FILESYSPATH, SVGIO_SELECTION, SWC_DESKTOP, ShellWindowFindWindowOptions, ShellWindows},
    },
    core::Interface,
};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Input::KeyboardAndMouse::VK_SPACE, WindowsAndMessaging::*},
};

unsafe fn class_name(hw: HWND) -> String {
    if hw.is_null() {
        return String::new();
    }
    let mut b = [0u16; 64];
    let n = GetClassNameW(hw, b.as_mut_ptr(), b.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

/// True when the focused control is a text input box (renaming, search box, address bar).
pub fn is_text_editing_class(cls: &str) -> bool {
    matches!(
        cls,
        "Edit" | "ComboBox" | "RichEdit20W" | "RichEditD2DPT" | "SearchEditBoxWrapperClass" | "Microsoft.UI.Content.DesktopChildSiteBridge"
    )
}

/// True when focus is directly on a shell file list view where Spacebar triggers QuickLook.
pub fn is_file_view_class(cls: &str) -> bool {
    matches!(cls, "DirectUIHWND" | "SysListView32" | "SHELLDLL_DefView")
}

fn find_photoview_exe() -> Option<PathBuf> {
    let installed = winrust_common::program_files().join("photoview").join("photoview.exe");
    if installed.is_file() {
        return Some(installed);
    }
    let mine = std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join(r"plugin-launcher\bin\photoview.exe"));
    if let Some(p) = mine.filter(|p| p.is_file()) {
        return Some(p);
    }
    let beside = std::env::current_exe().ok().map(|e| e.with_file_name("photoview.exe"));
    beside.filter(|p| p.is_file())
}

unsafe fn query_explorer_selected_file(target_hwnd: HWND, is_desktop: bool) -> Option<PathBuf> {
    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let _guard = ComGuard;

    let sw: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER).ok()?;
    let disp = if is_desktop {
        let loc = VARIANT::default();
        let empty = VARIANT::default();
        let mut hwnd_out = 0i32;
        sw.FindWindowSW(&loc, &empty, SWC_DESKTOP, &mut hwnd_out, ShellWindowFindWindowOptions(1)).ok()?
    } else {
        let count = sw.Count().ok()?;
        let mut found = None;
        for i in 0..count {
            let v = VARIANT::from(i);
            let Ok(item) = sw.Item(&v) else { continue };
            let Ok(wb) = item.cast::<IWebBrowserApp>() else { continue };
            let Ok(hw) = wb.HWND() else { continue };
            if hw.0 as usize == target_hwnd as usize {
                found = Some(item);
                break;
            }
        }
        found?
    };

    let sp: IServiceProvider = disp.cast().ok()?;
    let sb: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser).ok()?;
    let view = sb.QueryActiveShellView().ok()?;
    let fv: IFolderView = view.cast().ok()?;
    let arr: IShellItemArray = fv.Items(SVGIO_SELECTION).ok()?;
    if arr.GetCount().ok()? == 0 {
        return None;
    }
    let si: IShellItem = arr.GetItemAt(0).ok()?;
    let pw = si.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let s = pw.to_string().ok();
    CoTaskMemFree(Some(pw.0 as *const _));
    let _ = COM_HWND::default();
    s.map(PathBuf::from).filter(|p| p.exists())
}

/// Checks if bare `Space` should open QuickLook for active Windows Explorer / Desktop item.
pub unsafe fn handle_space(vk: u32, down: bool, modifiers_held: bool) -> bool {
    if !down || modifiers_held || vk != VK_SPACE as u32 {
        return false;
    }
    let cfg = winrust_common::config::load();
    if !cfg.quicklook.enabled || !cfg.quicklook.hook_native_explorer {
        return false;
    }
    let fg = GetForegroundWindow();
    if fg.is_null() {
        return false;
    }
    let fg_cls = class_name(fg);
    let is_desktop = fg_cls == "Progman" || fg_cls == "WorkerW";
    let is_explorer = fg_cls == "CabinetWClass";
    if !is_desktop && !is_explorer {
        return false;
    }
    let tid = GetWindowThreadProcessId(fg, null_mut());
    let mut gti: GUITHREADINFO = std::mem::zeroed();
    gti.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    let mut focus_cls = String::new();
    if GetGUIThreadInfo(tid, &mut gti) != 0 {
        focus_cls = class_name(gti.hwndFocus);
        if is_text_editing_class(&focus_cls) {
            return false;
        }
    }
    if !is_file_view_class(&focus_cls) {
        return false;
    }

    let fg_raw = fg as isize;
    std::thread::spawn(move || unsafe {
        if let Some(path) = query_explorer_selected_file(fg_raw as HWND, is_desktop) {
            if let Some(pv) = find_photoview_exe() {
                let _ = Command::new(pv)
                    .arg("--quicklook")
                    .arg(path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
            }
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_editing_classes_are_detected() {
        assert!(is_text_editing_class("Edit"));
        assert!(is_text_editing_class("SearchEditBoxWrapperClass"));
        assert!(!is_text_editing_class("DirectUIHWND"));
        assert!(!is_text_editing_class("SysListView32"));
    }
}
