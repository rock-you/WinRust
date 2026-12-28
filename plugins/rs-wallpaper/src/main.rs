//! rs-wallpaper: video wallpapers behind the desktop icons, one window per display inside the desktop's "WorkerW" (the
//! place Wallpaper Engine uses; rust-explorer's desktop has it too). rust-settings writes what to play; the player follows
//! the file and exits once nothing is chosen.
#![windows_subsystem = "windows"]

use std::{ptr::null, ptr::null_mut, time::SystemTime};
use windows::Win32::{Media::MediaFoundation::*, System::Com::*};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM},
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::{CreateMutexW, GetCurrentThreadId}},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
mod covering;
mod player;
use covering::{covering, covers};
use player::{Fallback, Gpu, Key, Surface};
use winrust_common::live_wallpaper::{self, Display, Live, displays};

/// The video's size is known: the crop can be set.
const WM_LOADED: u32 = WM_APP + 1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The window behind the desktop icons, asking the desktop to make it first.
fn host() -> Option<HWND> {
    unsafe {
        let (progman, worker) = (wide("Progman"), wide("WorkerW"));
        let p = FindWindowW(progman.as_ptr(), null());
        if p.is_null() {
            return None;
        }
        SendMessageTimeoutW(p, 0x052C, 0xD, 1, SMTO_ABORTIFHUNG, 1000, null_mut());
        // rust-explorer's desktop and Windows 11 24H2: a child of Progman
        // shortcut: only tried on rust-explorer's desktop; Explorer's layered Progman may need a layered window here
        let child = FindWindowExW(p, null_mut(), worker.as_ptr(), null());
        if !child.is_null() {
            return Some(child);
        }
        // older Explorer: the top-level WorkerW after the one that holds the icons
        unsafe extern "system" fn find(w: HWND, out: LPARAM) -> i32 {
            unsafe {
                let view = wide("SHELLDLL_DefView");
                if FindWindowExW(w, null_mut(), view.as_ptr(), null()).is_null() {
                    return 1;
                }
                *(out as *mut HWND) = FindWindowExW(null_mut(), w, wide("WorkerW").as_ptr(), null());
                0
            }
        }
        let mut found: HWND = null_mut();
        EnumWindows(Some(find), &mut found as *mut _ as LPARAM);
        Some(found).filter(|h| !h.is_null())
    }
}


fn modified() -> Option<SystemTime> {
    std::fs::metadata(live_wallpaper::file()?).and_then(|m| m.modified()).ok()
}

/// Makes the windows match the settings and the displays. true = something was made or removed.
/// `fallback`: the players to make with a device of their own.
fn sync(surfaces: &mut Vec<Surface>, live: &Live, dxgi: Option<&IMFDXGIDeviceManager>, fallback: &mut Fallback<Key>) -> bool {
    let want: Vec<(Display, String)> = displays().into_iter().filter_map(|d| live.video_for(&d.key).map(|v| (d.clone(), v.to_string()))).collect();
    let before = surfaces.len();
    surfaces.retain(|s| unsafe { IsWindow(s.hwnd) != 0 } && want.iter().any(|(d, v)| *d == s.display && *v == s.video));
    let mut changed = surfaces.len() != before;
    let missing: Vec<_> = want.into_iter().filter(|(d, _)| !surfaces.iter().any(|s| s.display == *d)).collect();
    if missing.is_empty() {
        return changed;
    }
    let Some(host) = host() else { return changed };
    for (d, v) in missing {
        let key = (d.clone(), v.clone());
        let dxgi = dxgi.filter(|_| !fallback.own(&key));
        match Surface::new(host, d, v, dxgi) {
            Ok(s) => {
                if dxgi.is_some() && !s.shared {
                    fallback.fell_back(&key); // refused the shared device: not again for a while
                }
                surfaces.push(s);
                changed = true;
            }
            Err(e) => eprintln!("player: {e}"),
        }
    }
    changed
}

fn apply_all(surfaces: &[Surface], live: &Live) {
    for (s, sound) in surfaces.iter().zip(heard(surfaces)) {
        s.apply(live, sound);
    }
}

/// Which surfaces are heard: of those that play the same video the first one that is not paused.
fn heard(surfaces: &[Surface]) -> Vec<bool> {
    let plays = |s: &Surface| !s.paused.get();
    surfaces.iter().enumerate().map(|(i, s)| plays(s) && !surfaces[..i].iter().any(|o| plays(o) && o.video == s.video)).collect()
}

fn main() -> windows_core::Result<()> {
    unsafe {
        let name = wide(r"Local\WinRustWallpaper");
        CreateMutexW(null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(()); // the running one follows the settings file
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let class = wide("WinRustWallpaper");
        let wc = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: GetModuleHandleW(null()), lpszClassName: class.as_ptr(), hbrBackground: GetStockObject(BLACK_BRUSH) as _, ..std::mem::zeroed() };
        RegisterClassW(&wc);

        let mut gpu = Gpu::new().inspect_err(|e| eprintln!("d3d11: {e}")).ok(); // without one the engine makes its own
        let (mut surfaces, mut fallback) = (vec![], Fallback::new());
        let (mut live, mut stamp) = (Live::load(), modified());
        let mut ticks = 0u32;
        SetTimer(null_mut(), 0, 500, None);
        let mut m: MSG = std::mem::zeroed();
        // one pass before the first tick
        PostThreadMessageW(GetCurrentThreadId(), WM_TIMER, 0, 0);
        while winrust_common::msg::next(&mut m) {
            match m.message {
                WM_TIMER if m.hwnd.is_null() => {
                    let now = modified();
                    let edited = now != stamp;
                    if edited {
                        (live, stamp) = (Live::load(), now);
                    }
                    if !live.active() {
                        break;
                    }
                    ticks = ticks.wrapping_add(1);
                    if ticks.is_multiple_of(60) {
                        player::retry(&mut surfaces, &mut gpu, &mut fallback);
                    }
                    if sync(&mut surfaces, &live, gpu.as_ref().map(|g| &g.manager), &mut fallback) || edited {
                        apply_all(&surfaces, &live);
                    }
                    let front = covering();
                    let game = winrust_common::eco::game_on();
                    for s in &surfaces {
                        s.pause(live.pause && (game || front.iter().any(|&w| covers(w, s.display.rect))));
                    }
                    for (s, sound) in surfaces.iter().zip(heard(&surfaces)) {
                        let _ = s.engine.SetMuted(!sound || live.volume == 0); // a covered display hands the sound on
                    }
                }
                WM_LOADED if m.hwnd.is_null() => apply_all(&surfaces, &live),
                _ => {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
        drop(surfaces);
        drop(gpu); // Media Foundation's objects go before it shuts down
        MFShutdown()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_window_over_the_whole_display_pauses_it() {
        let screen = (0, 0, 1920, 1080);
        assert!(super::covers((0, 0, 1920, 1080), screen));
        assert!(super::covers((-8, -8, 1928, 1088), screen));
        assert!(!super::covers((0, 0, 1920, 1032), screen)); // short of the screen: maximized windows count by their screen (see covering)
        assert!(!super::covers((1920, 0, 3840, 1080), screen));
    }
}
