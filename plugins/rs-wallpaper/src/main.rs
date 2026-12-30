//! rs-wallpaper: video wallpapers behind the desktop icons, one window per display inside the desktop's "WorkerW" on
//! Win10/23H2 and `rust-explorer --desktop`, or as layered children of `Progman` below `SHELLDLL_DefView` on Win11
//! 24H2/25H2 Raised Desktop (see `host.rs`). rust-settings writes what to play; the player follows the file and exits
//! once nothing is chosen.
#![windows_subsystem = "windows"]

use std::{ptr::null, ptr::null_mut, time::SystemTime};
use windows::Win32::{Media::MediaFoundation::*, System::Com::*};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND},
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::{CreateMutexW, GetCurrentThreadId}},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
mod covering;
mod host;
mod player;
use covering::{covering, resting};
use host::{Host, WM_ZORDER, ZOrderGuard};
use player::{Fallback, Gpu, Key, Surface};
use winrust_common::live_wallpaper::{self, Display, Live, displays};

/// The video's size is known: the crop can be set.
const WM_LOADED: u32 = WM_APP + 1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn modified() -> Option<SystemTime> {
    std::fs::metadata(live_wallpaper::file()?).and_then(|m| m.modified()).ok()
}

fn restack_all(active_host: &mut Option<Host>, surfaces: &[Surface]) {
    if let Some(h) = active_host.as_mut() {
        let hwnds: Vec<HWND> = surfaces.iter().map(|s| s.hwnd).collect();
        host::restack(h, &hwnds);
    }
}

/// Makes the windows match the settings and the displays. true = something was made or removed.
/// `fallback`: the players to make with a device of their own.
fn sync(
    surfaces: &mut Vec<Surface>,
    active_host: &mut Option<Host>,
    guard: &mut ZOrderGuard,
    live: &Live,
    dxgi: Option<&IMFDXGIDeviceManager>,
    fallback: &mut Fallback<Key>,
) -> bool {
    let want: Vec<(Display, String)> = displays().into_iter().filter_map(|d| live.video_for(&d.key).map(|v| (d.clone(), v.to_string()))).collect();
    let before = surfaces.len();
    surfaces.retain(|s| unsafe { IsWindow(s.hwnd) != 0 } && want.iter().any(|(d, v)| *d == s.display && *v == s.video));
    let mut changed = surfaces.len() != before;
    let missing: Vec<_> = want.into_iter().filter(|(d, _)| !surfaces.iter().any(|s| s.display == *d)).collect();
    if missing.is_empty() {
        if surfaces.is_empty() {
            *active_host = None;
            guard.sync(None);
        } else if active_host.is_some_and(|h| h.is_raised() && h.defview().is_none()) {
            restack_all(active_host, surfaces);
        }
        return changed;
    }
    let Some(host) = host::detect() else { return changed };
    *active_host = Some(host);
    guard.sync(*active_host);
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
    if changed {
        restack_all(active_host, surfaces);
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
        let (mut active_host, mut guard) = (None, ZOrderGuard::new());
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
                    if sync(&mut surfaces, &mut active_host, &mut guard, &live, gpu.as_ref().map(|g| &g.manager), &mut fallback) || edited {
                        apply_all(&surfaces, &live);
                        restack_all(&mut active_host, &surfaces);
                    }
                    let rests = resting(live.pause, winrust_common::eco::game_on, covering);
                    for s in &surfaces {
                        s.pause(rests(s.display.rect));
                    }
                    for (s, sound) in surfaces.iter().zip(heard(&surfaces)) {
                        let _ = s.engine.SetMuted(!sound || live.volume == 0); // a covered display hands the sound on
                    }
                }
                WM_LOADED if m.hwnd.is_null() => {
                    apply_all(&surfaces, &live);
                    restack_all(&mut active_host, &surfaces);
                }
                WM_ZORDER if m.hwnd.is_null() => {
                    host::clear_pending();
                    restack_all(&mut active_host, &surfaces);
                }
                _ => {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
        drop(guard);
        drop(surfaces);
        drop(gpu); // Media Foundation's objects go before it shuts down
        MFShutdown()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::covering::{covers, resting};

    #[test]
    fn windows_and_the_game_profile_are_looked_at_only_when_they_count() {
        let (left, right) = ((0, 0, 1920, 1080), (1920, 0, 3840, 1080));
        let off = resting(false, || panic!("profile read"), || panic!("windows listed"));
        assert!(!off(left) && !off(right));
        let game = resting(true, || true, || panic!("windows listed"));
        assert!(game(left) && game(right));
        let covered = resting(true, || false, || vec![left]);
        assert!(covered(left) && !covered(right));
    }

    #[test]
    fn only_a_window_over_the_whole_display_pauses_it() {
        let screen = (0, 0, 1920, 1080);
        assert!(covers((0, 0, 1920, 1080), screen));
        assert!(covers((-8, -8, 1928, 1088), screen));
        assert!(!covers((0, 0, 1920, 1032), screen)); // short of the screen: maximized windows count by their screen (see covering)
        assert!(!covers((1920, 0, 3840, 1080), screen));
    }
}
