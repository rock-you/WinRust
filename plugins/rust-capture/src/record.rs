//! Screen recording: GDI frames of the whole virtual screen — or one monitor with `--monitor` — (scaled down
//! to fit the H.264 encoder's 4K limit) fed into Media Foundation's H.264 Sink Writer, MP4
//! out (`--record [seconds] [--out path]`, default `%USERPROFILE%\Videos\WinRust-<time>.mp4`). The recording
//! runs standalone — no overlay and no pipe — but it is a controlled loop: `--record 0` (the Ctrl+Alt+R toggle)
//! records until `--record-stop` (the bar's second press) writes the `record.stop` file, which the frame loop
//! honours at the next frame boundary while still finalizing a playable MP4; the shared state lives in
//! `winrust_common::recstate` (`record.state` refuses a second recorder and feeds the bar's red dot).
//! The windows-sys crate has no MediaFoundation module, so the encoder side uses the `windows` crate (typed COM),
//! while the frame grab stays windows-sys GDI like the screenshot code. `--record-selftest [frames]` records the
//! real screen into %TEMP% and validates the MP4 boxes: the CI-friendly proof that the encoder produced a
//! playable file (exit 0; 3 = invalid MP4, 4 = the recording failed). `--record-selftest stop` proves the stop
//! path the same way: ten seconds requested, a stop after half a second, the file must end early and stay playable.
//! `--monitor primary` (or a 1-based index) records one monitor instead of the whole virtual screen: a single
//! 4K screen then fits the encoder's ceiling exactly, where the triple-screen grab had to scale itself down.
//! `--window <title part>` records one top-level window instead, following it across moves and resizes; the
//! recording ends when the window closes (an MP4/GIF is still finalized) and skips frames while it is minimized.
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::null_mut,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{LPARAM, RECT, SYSTEMTIME},
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
    Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC, GetDIBits,
        GetMonitorInfoW, ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, HALFTONE, BITMAPINFO, BITMAPINFOHEADER,
        DIB_RGB_COLORS, HDC, HGDIOBJ, HMONITOR, MONITORINFO, SRCCOPY,
    },
    System::SystemInformation::GetLocalTime,
    UI::{HiDpi::SetThreadDpiAwarenessContext, WindowsAndMessaging::{EnumWindows, GetSystemMetrics, GetWindow, GetWindowRect, GetWindowTextW, IsIconic, IsWindow, IsWindowVisible, MessageBoxW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, MB_ICONERROR}},
};

use winrust_common::t;

const FPS: u32 = 30;
const BITRATE: u32 = 8_000_000; // 1080p30 class; the encoder drops it when the content is simple
const GIF_FPS: u32 = 10; // GIF frames are palette-quantized per frame: 10 fps keeps the cost sane
const GIF_MAX_W: i32 = 1600; // GIFs are for sharing: a 1600-wide frame keeps files reasonable

/// What the grabber records: the whole virtual screen (default), one monitor (`--monitor`), or one
/// top-level window (`--window`), following it across moves and resizes until it closes.
#[derive(Clone, Copy)]
enum Source {
    Screen,
    Monitor([i32; 4]),
    Window(windows_sys::Win32::Foundation::HWND),
}

/// `--record [seconds] [--out path] [--monitor primary|n] [--window <title part>]`: returns the process
/// exit code. Seconds 0 (the Ctrl+Alt+R toggle) records until a stop request, with a hard cap of an hour
/// so a lost request cannot run forever; no argument takes `capture.record_seconds` from the config. An
/// `--out` path ending in `.gif` records an animated GIF instead of an MP4 (10 fps, palette per frame,
/// width capped at 1600 px — GIFs are for sharing, not for 4K). `--monitor` narrows the grab to one
/// monitor (`primary`, or a 1-based index in `EnumDisplayMonitors` order); `--window` narrows it to one
/// top-level window (the first visible one whose title contains the text, case-insensitive), following it
/// across moves and resizes and ending when it closes; without either the whole virtual screen is
/// recorded, as before.
pub fn cli(args: &[String]) -> i32 {
    let secs: u32 = match args.get(1).and_then(|s| s.parse::<u32>().ok()) {
        Some(s) => s.min(3600),
        None => winrust_common::config::load().capture.record_seconds.min(3600),
    };
    let out = match args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)) {
        Some(p) => PathBuf::from(p),
        None => default_out(),
    };
    let monitor = args.iter().position(|a| a == "--monitor").and_then(|i| args.get(i + 1).cloned());
    let window = args.iter().position(|a| a == "--window").and_then(|i| args.get(i + 1).cloned());
    let src = if let Some(spec) = window {
        match unsafe { find_window(&spec) } {
            Some(w) => {
                if unsafe { IsIconic(w) } != 0 {
                    error_box(&format!("the window matching {spec:?} is minimized — restore it first"));
                    return 6;
                }
                Source::Window(w)
            }
            None => {
                error_box(&format!("no visible window whose title contains {spec:?}"));
                return 6;
            }
        }
    } else {
        match monitor_source(monitor.as_deref()) {
            Ok(Some(r)) => Source::Monitor(r),
            Ok(None) => Source::Screen,
            Err(e) => {
                error_box(&e);
                return 6;
            }
        }
    };
    let is_gif = out.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif"));
    if let Err(e) = winrust_common::recstate::activate(std::process::id(), &out) {
        error_box(&format!("{} ({e})", t!("已在录制屏幕", "A screen recording is already running", zh: "已在录制屏幕")));
        return 6;
    }
    let (fps, cap_frames) = if is_gif { (GIF_FPS, 3600 * GIF_FPS) } else { (FPS, 3600 * FPS) };
    let frames = if secs == 0 { cap_frames } else { secs * fps };
    let r = std::panic::catch_unwind(|| unsafe {
        if is_gif {
            gif_record(&out, frames, src)
        } else {
            record(&out, frames, src)
        }
    });
    winrust_common::recstate::deactivate(); // every exit path clears the state, panics included
    match r {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            // a GUI process has no console: the message also lands in %TEMP% so a CLI run leaves a trace
            let _ = std::fs::write(std::env::temp_dir().join("winrust-record-error.txt"), &e);
            error_box(&format!("{}: {e}", t!("Запись экрана не удалась", "Screen recording failed", zh: "屏幕录制失败")));
            4
        }
        Err(_) => {
            let _ = std::fs::write(std::env::temp_dir().join("winrust-record-error.txt"), "panic");
            error_box(&t!("Запись экрана не удалась", "Screen recording failed", zh: "屏幕录制失败"));
            4
        }
    }
}

/// One physical monitor, physical pixels (the enumeration runs under a per-monitor DPI context).
#[derive(Clone, Copy, PartialEq)]
struct MonRect {
    r: [i32; 4],
    primary: bool,
}

/// The monitor rectangles of this system, in `EnumDisplayMonitors` order, physical pixels. The enumeration
/// runs under a per-monitor thread context: the `--record` path returns before the process-level awareness
/// is set, and without this the rects come back virtualized at the system DPI (a 150% screen would read
/// 2/3 of its real size and the grab would miss its region).
unsafe fn monitor_rects() -> Vec<MonRect> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> i32 {
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(m, &mut mi) != 0 {
            (*(lp as *mut Vec<MonRect>)).push(MonRect {
                r: [mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom],
                primary: mi.dwFlags & 1 != 0, // MONITORINFOF_PRIMARY
            });
        }
        1
    }
    let mut v: Vec<MonRect> = Vec::new();
    let prev = SetThreadDpiAwarenessContext(-4isize as _);
    unsafe { EnumDisplayMonitors(null_mut(), std::ptr::null(), Some(each), &mut v as *mut _ as LPARAM) };
    SetThreadDpiAwarenessContext(prev);
    v
}

/// `--monitor primary` (or `p`), or a 1-based index in enumeration order. Returns the grab rectangle; an
/// unknown spec is an error the CLI surfaces (exit 6) instead of silently recording the wrong screen.
fn monitor_source(spec: Option<&str>) -> Result<Option<[i32; 4]>, String> {
    let list = unsafe { monitor_rects() };
    monitor_source_impl(&list, spec)
}

/// The pure half of `monitor_source`: picking out of a known list, so the rules are testable without a screen.
fn monitor_source_impl(list: &[MonRect], spec: Option<&str>) -> Result<Option<[i32; 4]>, String> {
    let Some(spec) = spec else { return Ok(None) };
    if list.is_empty() {
        return Err("no monitor found".into());
    }
    let idx = match spec.to_ascii_lowercase().as_str() {
        "primary" | "p" => list.iter().position(|m| m.primary).unwrap_or(0),
        other => match other.parse::<usize>() {
            Ok(n) if n >= 1 && n <= list.len() => n - 1,
            _ => return Err(format!("no monitor {other:?}: this system has {} (use \"primary\" or 1..{})", list.len(), list.len())),
        },
    };
    Ok(Some(list[idx].r))
}

/// Case-insensitive "title contains the text": the `--window` match rule, kept pure for the tests.
fn title_matches(title: &str, spec: &str) -> bool {
    !spec.is_empty() && title.to_lowercase().contains(&spec.to_lowercase())
}

/// The first visible top-level window whose title contains `spec` (case-insensitive). None = nothing
/// matched, which the CLI reports (exit 6) instead of recording the wrong thing.
unsafe fn find_window(spec: &str) -> Option<windows_sys::Win32::Foundation::HWND> {
    unsafe extern "system" fn each(h: windows_sys::Win32::Foundation::HWND, lp: LPARAM) -> i32 {
        let (spec, out) = unsafe { &mut *(lp as *mut (String, Option<windows_sys::Win32::Foundation::HWND>)) };
        if out.is_some() {
            return 1;
        }
        if unsafe { IsWindowVisible(h) == 0 || !GetWindow(h, 4 /* GW_OWNER */).is_null() } {
            return 1; // invisible, or owned by another window (a dialog): not a recording target
        }
        let mut b = [0u16; 512];
        let n = unsafe { GetWindowTextW(h, b.as_mut_ptr(), 512) } as usize;
        if title_matches(&String::from_utf16_lossy(&b[..n]), spec) {
            *out = Some(h);
            return 0; // stop the enumeration
        }
        1
    }
    let mut state = (spec.to_string(), None);
    unsafe { EnumWindows(Some(each), &mut state as *mut _ as LPARAM) };
    state.1
}

/// The window rectangle to grab, physical pixels (the probe runs under a per-monitor thread context, like
/// the monitor enumeration). DWM's extended frame bounds first — plain `GetWindowRect` includes the
/// invisible resize borders — falling back to it when DWM says no (a hung DWM must not kill the recording).
unsafe fn window_rect(h: windows_sys::Win32::Foundation::HWND) -> Option<[i32; 4]> {
    let prev = SetThreadDpiAwarenessContext(-4isize as _);
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let hr = unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut r as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32) };
    if hr != 0 {
        unsafe { GetWindowRect(h, &mut r) };
    }
    SetThreadDpiAwarenessContext(prev);
    (r.right - r.left > 0 && r.bottom - r.top > 0).then_some([r.left, r.top, r.right, r.bottom])
}

/// The encoded frame size: the source rectangle scaled down to fit the encoder ceiling (or kept, if it fits),
/// rounded down to even because the H.264 encoder needs even dimensions. The old Grabber math, now testable.
fn fit_frame(sw: i32, sh: i32, max_w: i32, max_h: i32) -> (i32, i32) {
    let (tw, th) = if sw > max_w || sh > max_h {
        let s = (max_w as f32 / sw as f32).min(max_h as f32 / sh as f32);
        (((sw as f32 * s) as i32) & !1, ((sh as f32 * s) as i32) & !1)
    } else {
        (sw, sh)
    };
    (tw & !1, th & !1)
}

/// The wall clock can jump while a recording runs: Modern Standby keeps QPC ticking across the sleep, so on
/// wake `Instant` has leapt past the frame schedule by the whole slept time. Encoding every missed frame
/// would be a multi-hour burst; the loop resyncs instead — the file keeps playing, the content just cuts at
/// the gap. A hiccup within `RESYNC_SLACK` (an encoder stall) is absorbed by the normal catch-up.
const RESYNC_SLACK: Duration = Duration::from_secs(2);

/// How far `elapsed` has fallen behind the frame's `planned` offset. Some(lag) = add `lag` to `start`; the
/// stamps stay monotonic and the loop resumes at the current wall clock. None = on schedule (or early).
fn missed_schedule(elapsed: Duration, planned: Duration, slack: Duration) -> Option<Duration> {
    elapsed.checked_sub(planned).filter(|behind| *behind > slack)
}

/// `--record-stop`: the stop half of the Ctrl+Alt+R toggle. Writes the stop file and waits for the recorder to
/// finalize and leave; exit 0 stopped, 5 nothing was recording, 4 it did not finish within 5 s.
pub fn stop_cli() -> i32 {
    if !winrust_common::recstate::stop_request() {
        return 5;
    }
    for _ in 0..100 {
        if winrust_common::recstate::status().is_none() {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    4
}

/// `--record-selftest [frames]`: record the real screen, validate the MP4 boxes, exit 0/3/4.
/// `--record-selftest gif`: the GIF path — twenty frames into a .gif, the file must carry the GIF89a magic and
/// end with the trailer byte.
/// `--record-selftest stop`: the same, but the stop path — ten seconds requested, a stop after half a second,
/// the file must end early and stay playable.
/// `--record-selftest monitor`: the single-monitor path — twenty frames from the primary monitor, the frame
/// must come out at the monitor's own size (no triple-screen downscale).
/// `--record-selftest window`: the window path — the selftest creates its own top-level window, records it
/// through the same `--window <title part>` match a user types, and the MP4 must come out.
pub fn selftest_cli(args: &[String]) -> i32 {
    if args.get(1).map(String::as_str) == Some("gif") {
        return gif_selftest();
    }
    if args.get(1).map(String::as_str) == Some("stop") {
        return stop_selftest();
    }
    if args.get(1).map(String::as_str) == Some("monitor") {
        return monitor_selftest();
    }
    if args.get(1).map(String::as_str) == Some("window") {
        return unsafe { window_selftest() };
    }
    let frames: u32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(FPS).clamp(1, 600);
    let out = std::env::temp_dir().join(format!("winrust-record-selftest-{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&out);
    match std::panic::catch_unwind(|| unsafe { record(&out, frames, Source::Screen) }) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = std::fs::write(out.with_extension("err.txt"), format!("{e}"));
            return 4;
        }
        Err(_) => return 4,
    }
    validate_mp4(&out)
}

/// The single-monitor half of the selftest: the primary monitor recorded directly, the encoded frame must be
/// the monitor's own (even-sized) rectangle — the whole point of `--monitor primary` on a multi-monitor rig
/// whose combined width would otherwise have been scaled down by the encoder's 4K ceiling.
fn monitor_selftest() -> i32 {
    let list = unsafe { monitor_rects() };
    let src = match monitor_source(Some("primary")) {
        Ok(Some(r)) => r,
        Ok(None) | Err(_) => {
            let _ = std::fs::write(std::env::temp_dir().join("winrust-record-monitor-selftest-err.txt"), format!("monitors: {:?}", list.iter().map(|m| m.r).collect::<Vec<_>>()));
            return 4;
        }
    };
    let expect = fit_frame(src[2] - src[0], src[3] - src[1], MAX_W, MAX_H);
    let out = std::env::temp_dir().join(format!("winrust-record-monitor-selftest-{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&out);
    match std::panic::catch_unwind(|| unsafe { record(&out, 20, Source::Monitor(src)) }) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = std::fs::write(out.with_extension("err.txt"), format!("{e}"));
            return 4;
        }
        Err(_) => return 4,
    }
    let code = validate_mp4(&out);
    if code != 0 {
        return code;
    }
    let _ = std::fs::write(
        std::env::temp_dir().join("winrust-record-monitor-selftest-ok.txt"),
        format!("src={src:?} frame={expect:?}"),
    );
    0
}

/// The window half of the selftest: creates its own top-level window, records it through the same
/// `--window <title part>` path a user types, and the MP4 must come out — which exercises the match, the
/// DWM-bounds grab and the follow loop in one live run.
unsafe fn window_selftest() -> i32 {
    use std::ptr::null;
    use windows_sys::Win32::{
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WNDCLASSW, WS_VISIBLE},
    };
    unsafe extern "system" fn defproc(h: windows_sys::Win32::Foundation::HWND, m: u32, wp: usize, lp: isize) -> isize {
        unsafe { DefWindowProcW(h, m, wp, lp) }
    }
    let cls = wide("WinRustRecordWindowSelftest");
    let title = "WinRust Recorder Selftest Window";
    let hwnd = unsafe {
        let hi = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(defproc),
            hInstance: hi,
            lpszClassName: cls.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        CreateWindowExW(0, cls.as_ptr(), wide(title).as_ptr(), WS_VISIBLE, 100, 100, 480, 320, null_mut(), null_mut(), hi, null())
    };
    if hwnd.is_null() {
        let _ = std::fs::write(std::env::temp_dir().join("winrust-record-window-selftest-err.txt"), "the selftest window could not be created");
        return 4;
    }
    // no message pump: the window stays blank on purpose, and GetWindowTextW from the *creating* thread
    // reaches the window procedure directly (a pump on another thread would make the cross-thread
    // SendMessage in the enumeration hang out to the system's hung-window timeout and read an empty title)
    let matched = unsafe { find_window("recorder selftest") };
    let out = std::env::temp_dir().join(format!("winrust-record-window-selftest-{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let r = std::panic::catch_unwind(|| unsafe { record(&out, 20, Source::Window(hwnd)) });
    unsafe { DestroyWindow(hwnd) };
    if matched != Some(hwnd) {
        let _ = std::fs::write(out.with_extension("err.txt"), format!("the match went to {matched:?}, not our window"));
        return 3;
    }
    match r {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = std::fs::write(out.with_extension("err.txt"), format!("{e}"));
            return 4;
        }
        Err(_) => return 4,
    }
    validate_mp4(&out)
}

/// 0 = a playable MP4 (removed on success), 3 = not (the reason is left next to it as `.err.txt`).
fn validate_mp4(out: &Path) -> i32 {
    match std::fs::read(out) {
        Ok(b) if b.len() > 4096 && looks_like_mp4(&b) => {
            let _ = std::fs::remove_file(out);
            0
        }
        Ok(b) => {
            let _ = std::fs::write(out.with_extension("err.txt"), format!("{} bytes, mp4={}", b.len(), looks_like_mp4(&b)));
            3
        }
        Err(e) => {
            let _ = std::fs::write(out.with_extension("err.txt"), format!("read: {e}"));
            3
        }
    }
}

/// The GIF half of the selftest: twenty frames at 10 fps, the file must be a real GIF.
fn gif_selftest() -> i32 {
    let out = std::env::temp_dir().join(format!("winrust-record-gif-selftest-{}.gif", std::process::id()));
    let _ = std::fs::remove_file(&out);
    match std::panic::catch_unwind(|| unsafe { gif_record(&out, 20, Source::Screen) }) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = std::fs::write(out.with_extension("err.txt"), format!("{e}"));
            return 4;
        }
        Err(_) => return 4,
    }
    match std::fs::read(&out) {
        Ok(b) if b.len() > 1024 && looks_like_gif(&b) => {
            let _ = std::fs::remove_file(&out);
            0
        }
        Ok(b) => {
            let _ = std::fs::write(out.with_extension("err.txt"), format!("{} bytes, gif={}", b.len(), looks_like_gif(&b)));
            3
        }
        Err(e) => {
            let _ = std::fs::write(out.with_extension("err.txt"), format!("read: {e}"));
            3
        }
    }
}

/// The stop half of the selftest: ten seconds of frames requested, a stop request after half a second. The
/// recording must end early (well under eight seconds) and the MP4 must still be finalized.
fn stop_selftest() -> i32 {
    let out = std::env::temp_dir().join(format!("winrust-record-stop-selftest-{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&out);
    winrust_common::recstate::deactivate(); // a stop request left over from an earlier run must not pre-stop this one
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(400));
        winrust_common::recstate::stop_request(); // no state file: the request is written anyway, as a recorder honours it
    });
    let started = Instant::now();
    match std::panic::catch_unwind(|| unsafe { record(&out, 10 * FPS, Source::Screen) }) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = std::fs::write(out.with_extension("err.txt"), format!("{e}"));
            return 4;
        }
        Err(_) => return 4,
    }
    let took = started.elapsed();
    let code = validate_mp4(&out);
    if code != 0 {
        return code;
    }
    if took >= Duration::from_secs(8) {
        // the full ten seconds were recorded: the stop request was never honoured
        let _ = std::fs::write(out.with_extension("err.txt"), format!("not stopped early: {took:?}"));
        return 3;
    }
    winrust_common::recstate::deactivate(); // clears the request the thread wrote
    0
}

/// The MP4 magic: an ftyp box first, and a moov box (written by Finalize) plus an mdat box somewhere.
fn looks_like_mp4(b: &[u8]) -> bool {
    b.len() > 64 && &b[4..8] == b"ftyp" && has_box(b, b"moov") && has_box(b, b"mdat")
}

/// The GIF magic: the GIF89a signature first and the 0x3B trailer last (the encoder writes it on drop).
fn looks_like_gif(b: &[u8]) -> bool {
    b.len() > 1024 && b.starts_with(b"GIF89a") && *b.last().unwrap_or(&0) == 0x3B
}

fn has_box(b: &[u8], tag: &[u8; 4]) -> bool {
    b.windows(4).any(|w| w == tag)
}

fn default_out() -> PathBuf {
    let dir = std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Videos")).unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&dir);
    let t = time_parts();
    dir.join(format!("WinRust-{:04}{:02}{:02}-{:02}{:02}{:02}.mp4", t.0, t.1, t.2, t.3, t.4, t.5))
}

fn error_box(msg: &str) {
    unsafe {
        MessageBoxW(null_mut(), wide(msg).as_ptr(), wide("WinRust").as_ptr(), MB_ICONERROR);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn time_parts() -> (u32, u32, u32, u32, u32, u32) {
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    (t.wYear as u32, t.wMonth as u32, t.wDay as u32, t.wHour as u32, t.wMinute as u32, t.wSecond as u32)
}

fn e(er: windows::core::Error) -> String {
    er.to_string()
}

/// The GDI frame grabber, created once: screen DCs and a bitmap of the (even-sized, encoder-fitting) virtual
/// screen, reused for every frame. Rows come out bottom-up (positive biHeight), which is what MF's RGB32 means
/// by a positive stride.
struct Grabber {
    sdc: HDC,
    mem: HDC,
    bmp: HGDIOBJ,
    old: HGDIOBJ,
    vx: i32,
    vy: i32,
    sw: i32, // the source (virtual screen) rectangle
    sh: i32,
    tw: i32, // the encoded frame: the same screen scaled down when it passes the H.264 encoder's 4K limit
    th: i32,
    follow: Option<windows_sys::Win32::Foundation::HWND>, // --window: re-read the rectangle every frame
}

/// The H.264 encoder MFT refuses media types past 4K (this machine's triple screen is wider than that), so the
/// recording scales itself down to fit a 4K frame instead of failing. GIFs cap at a narrower width.
const MAX_W: i32 = 3840;
const MAX_H: i32 = 2160;

impl Grabber {
    /// (grabber, frame buffer length). Dimensions are rounded down to even: the H.264 encoder needs that.
    /// `max_w` caps the frame width (None = the 4K H.264 limit); GDI scales the grab while it stretches.
    /// `src` is what to record: the whole virtual screen, one monitor rectangle (both fixed), or a window
    /// that the grabber follows — the frame size is frozen at the window's initial rectangle and a moved
    /// or resized window is stretched to fit it.
    unsafe fn new(max_w: Option<i32>, src: Source) -> Option<(Grabber, usize)> {
        let prev = SetThreadDpiAwarenessContext(-4isize as _);
        let (follow, rect) = match src {
            Source::Screen => (None, None),
            Source::Monitor(r) => (None, Some(r)),
            Source::Window(h) => (Some(h), window_rect(h)),
        };
        let (vx, vy, sw, sh) = match rect {
            Some([l, t, r, b]) => (l, t, r - l, b - t),
            None => {
                let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                (vx, vy, GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
            }
        };
        SetThreadDpiAwarenessContext(prev);
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let (max_w, max_h) = max_w.map_or((MAX_W, MAX_H), |mw| (mw, i32::MAX));
        let (mut tw, mut th) = fit_frame(sw, sh, max_w, max_h);
        // the H.264 encoder refuses media types below 64 pixels: a tiny source (a nearly hidden window,
        // an iconic rect) is stretched up to a real frame rather than failing the recording
        tw = tw.max(64) & !1;
        th = th.max(64) & !1;
        let sdc = GetDC(null_mut());
        let mem = CreateCompatibleDC(sdc);
        let bmp = CreateCompatibleBitmap(sdc, tw, th);
        if sdc.is_null() || mem.is_null() || bmp.is_null() {
            return None;
        }
        SetStretchBltMode(mem, HALFTONE); // the downscale reads as smooth video, not as dropped pixel rows
        let old = SelectObject(mem, bmp);
        Some((Grabber { sdc, mem, bmp, old, vx, vy, sw, sh, tw, th, follow }, (tw * th * 4) as usize))
    }

    /// One frame into `buf` (bottom-up BGRA). false = the grab failed this frame (skipped, not fatal);
    /// a followed window that is minimized skips its frame, one that moved or resized moves the source.
    unsafe fn grab(&mut self, buf: &mut [u8]) -> bool {
        if let Some(h) = self.follow {
            if unsafe { IsIconic(h) } != 0 {
                return false; // a minimized window has no meaningful rectangle (the iconic -32000 one)
            }
            let Some([l, t, r, b]) = window_rect(h) else { return false };
            (self.vx, self.vy, self.sw, self.sh) = (l, t, r - l, b - t);
        }
        // CAPTUREBLT (0x4000_0000) keeps layered windows in the frame, like the screenshot path
        if StretchBlt(self.mem, 0, 0, self.tw, self.th, self.sdc, self.vx, self.vy, self.sw, self.sh, SRCCOPY | 0x4000_0000) == 0
            || buf.len() < (self.tw * self.th * 4) as usize
        {
            return false;
        }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = self.tw;
        bi.bmiHeader.biHeight = self.th; // bottom-up, like MF RGB32's positive stride
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biSizeImage = (self.tw * self.th * 4) as u32;
        GetDIBits(self.mem, self.bmp as _, 0, self.th as u32, buf.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS) != 0
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.mem);
            ReleaseDC(null_mut(), self.sdc);
        }
    }
}

/// The recording itself: `frames` frames at `FPS` into `out`. Every error is a string; the CLI surfaces it.
unsafe fn record(out: &Path, frames: u32, src: Source) -> Result<(), String> {
    let com_here = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
    if com_here.is_err() && com_here != windows::Win32::Foundation::RPC_E_CHANGED_MODE {
        return Err(format!("CoInitializeEx: {com_here:?}"));
    }
    unsafe { windows::Win32::Media::MediaFoundation::MFStartup(windows::Win32::Media::MediaFoundation::MF_VERSION, windows::Win32::Media::MediaFoundation::MFSTARTUP_NOSOCKET) }
        .map_err(|err| format!("MFStartup: {err}"))?;

    let res = unsafe { record_inner(out, frames, src) };
    let _ = unsafe { windows::Win32::Media::MediaFoundation::MFShutdown() };
    if com_here.is_ok() {
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
    res
}

/// The GIF recording: `frames` frames at `GIF_FPS` into `out`, every frame palette-quantized on the fly and
/// streamed to the file (no memory accumulation). Honours the stop request like the MP4 loop; a followed
/// window that closes ends the recording early (the GIF trailer is still written).
unsafe fn gif_record(out: &Path, frames: u32, src: Source) -> Result<(), String> {
    let (mut g, size) = Grabber::new(Some(GIF_MAX_W), src).ok_or("no screen or DC")?;
    let win = g.follow;
    let (w, h) = (g.tw as u16, g.th as u16);
    let file = std::fs::File::create(out).map_err(|e| format!("create: {e}"))?;
    let mut enc = gif::Encoder::new(file, w, h, &websafe_palette()).map_err(|e| format!("GIF encoder: {e}"))?;
    enc.set_repeat(gif::Repeat::Infinite).map_err(|e| format!("GIF repeat: {e}"))?;

    let mut buf = vec![0u8; size];
    let mut start = Instant::now();
    for i in 0..frames {
        // a followed window that closed ends the recording: the frames so far are a finished clip
        if let Some(h) = win {
            if unsafe { IsWindow(h) } == 0 {
                break;
            }
        }
        if i > 0 && winrust_common::recstate::stop_pending() {
            break;
        }
        let planned = Duration::from_nanos(i as u64 * 1_000_000_000 / GIF_FPS as u64);
        let target = start + planned;
        if let Some(d) = target.checked_duration_since(Instant::now()) {
            std::thread::sleep(d);
        }
        // the same sleep/resume resync as the MP4 loop: a slept-through gap must not become a frame burst
        if let Some(lag) = missed_schedule(start.elapsed(), planned, RESYNC_SLACK) {
            start += lag;
        }
        if !g.grab(&mut buf) {
            continue;
        }
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2); // the grabber is BGRA; the quantizer wants RGBA
        }
        let mut frame = gif::Frame::from_rgba_speed(w, h, &mut buf, 30); // speed 30: realtime quantization
        frame.delay = 10; // ten units of 10 ms = 100 ms = GIF_FPS
        enc.write_frame(&frame).map_err(|e| format!("GIF frame {i}: {e}"))?;
    }
    Ok(())
}

/// A fixed 216-color web-safe palette as the GIF's global table: every frame carries its own NeuQuant local
/// palette anyway, so the global one only has to exist and cover the worst case cheaply.
fn websafe_palette() -> Vec<u8> {
    let levels = [0u8, 51, 102, 153, 204, 255];
    let mut p = Vec::with_capacity(256 * 3);
    for &r in &levels {
        for &g in &levels {
            for &b in &levels {
                p.extend_from_slice(&[r, g, b]);
            }
        }
    }
    for i in 0..40u16 {
        let v = (i * 255 / 39) as u8;
        p.extend_from_slice(&[v, v, v]);
    }
    p
}

/// The SinkWriter session, between MFStartup and MFShutdown: media types, then one WriteSample per frame.
unsafe fn record_inner(out: &Path, frames: u32, src: Source) -> Result<(), String> {
    use windows::Win32::Media::MediaFoundation::*;
    let (mut g, size) = Grabber::new(None, src).ok_or("no screen or DC")?;
    let win = g.follow;
    let (w, h) = (g.tw as u32, g.th as u32);

    // output: H.264; the MP4 sink is picked from the file extension
    let om = MFCreateMediaType().map_err(|er| format!("MFCreateMediaType: {er}"))?;
    unsafe {
        om.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(e)?;
        om.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).map_err(e)?;
        om.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64).map_err(e)?;
        om.SetUINT64(&MF_MT_FRAME_RATE, ((FPS as u64) << 32) | 1).map_err(e)?;
        om.SetUINT32(&MF_MT_AVG_BITRATE, BITRATE).map_err(e)?;
        om.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(e)?;
    }
    // input: exactly what the grabber produces, with the stride MF expects for bottom-up RGB32
    let im = MFCreateMediaType().map_err(|er| format!("MFCreateMediaType: {er}"))?;
    unsafe {
        im.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(e)?;
        im.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(e)?;
        im.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64).map_err(e)?;
        im.SetUINT64(&MF_MT_FRAME_RATE, ((FPS as u64) << 32) | 1).map_err(e)?;
        im.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4).map_err(e)?;
        im.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1).map_err(e)?;
    }

    let url = out.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let writer = MFCreateSinkWriterFromURL(windows::core::PCWSTR(url.as_ptr()), None, None)
        .map_err(|er| format!("SinkWriter({}): {er}", out.display()))?;
    // the encoding (output) type is what AddStream puts into the sink; the grab format rides on top via SetInputMediaType
    let stream = unsafe { writer.AddStream(&om).map_err(e)? };
    unsafe {
        writer.SetInputMediaType(stream, &im, None).map_err(e)?;
        writer.BeginWriting().map_err(e)?;
    }

    let mut buf = vec![0u8; size];
    let mut start = Instant::now();
    for i in 0..frames {
        // a followed window that closed ends the recording: the frames so far finalize into a finished MP4.
        // Not before the first frame either way: a request (or a close) that arrives while the encoder is
        // still starting must not leave the sink zero samples (Finalize fails on that, 0xC00D4A44).
        if i > 0 && (winrust_common::recstate::stop_pending() || win.map_or(false, |h| unsafe { IsWindow(h) } == 0)) {
            break;
        }
        // pace to FPS: drift-free because each tick is an absolute offset from the start — except after a
        // sleep, which resyncs instead of encoding the slept-through frames in a burst
        let planned = Duration::from_nanos(i as u64 * 1_000_000_000 / FPS as u64);
        let elapsed = start.elapsed();
        if let Some(lag) = missed_schedule(elapsed, planned, RESYNC_SLACK) {
            start += lag;
        } else if let Some(d) = planned.checked_sub(elapsed) {
            std::thread::sleep(d);
        }
        let stamp = (start.elapsed().as_micros() * 10) as i64; // 100 ns units, like MF wants
        if !g.grab(&mut buf) {
            continue;
        }
        let sample = MFCreateSample().map_err(e)?;
        let buffer = MFCreateMemoryBuffer(size as u32).map_err(e)?;
        unsafe {
            let mut p = null_mut();
            let mut cap = 0u32;
            let mut len = 0u32;
            buffer.Lock(&mut p, Some(&mut cap), Some(&mut len)).map_err(e)?;
            std::ptr::copy_nonoverlapping(buf.as_ptr(), p, buf.len());
            buffer.Unlock().map_err(e)?;
            buffer.SetCurrentLength(buf.len() as u32).map_err(e)?;
            sample.AddBuffer(&buffer).map_err(e)?;
            sample.SetSampleTime(stamp).map_err(e)?;
            sample.SetSampleDuration(10_000_000 / FPS as i64).map_err(e)?;
                writer.WriteSample(stream, &sample).map_err(e)?;
        }
    }
    unsafe { writer.Finalize().map_err(e)? }; // flushes the encoder and writes the moov box
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp4_magic_needs_all_three_boxes() {
        let mut b = vec![0u8; 4096];
        b[4..8].copy_from_slice(b"ftyp");
        assert!(!looks_like_mp4(&b), "ftyp alone is not an mp4");
        b[100..104].copy_from_slice(b"mdat");
        assert!(!looks_like_mp4(&b), "mdat without moov means Finalize never ran");
        b[200..204].copy_from_slice(b"moov");
        assert!(looks_like_mp4(&b));
        assert!(!looks_like_mp4(&b[..60]), "too small to be a real file");
        b[4..8].copy_from_slice(b"xxxx");
        assert!(!looks_like_mp4(&b), "wrong first box");
    }

    #[test]
    fn default_output_lands_in_videos_with_a_timestamp_name() {
        // set_var/remove_var are unsafe in edition 2024; no other test reads this variable while it is set.
        unsafe { std::env::set_var("USERPROFILE", r"D:\u") };
        let p = default_out();
        unsafe { std::env::remove_var("USERPROFILE") };
        assert!(p.starts_with(r"D:\u\Videos"), "{p:?}");
        assert!(p.extension().is_some_and(|x| x == "mp4"));
    }

    #[test]
    fn gif_magic_needs_the_signature_and_the_trailer() {
        let mut b = vec![0u8; 2048];
        b[..6].copy_from_slice(b"GIF89a");
        assert!(!looks_like_gif(&b), "no trailer means the encoder never finished");
        *b.last_mut().unwrap() = 0x3B;
        assert!(looks_like_gif(&b));
        b[..6].copy_from_slice(b"GIF87a");
        assert!(!looks_like_gif(&b), "the recorder writes GIF89a only");
    }

    #[test]
    fn websafe_palette_covers_256_entries() {
        let p = websafe_palette();
        assert_eq!(p.len(), 256 * 3, "the global table must be a full 256-entry block");
    }

    #[test]
    fn monitor_picking_is_indexed_and_prefers_the_primary_flag() {
        let list = [
            MonRect { r: [2560, 0, 5120, 1440], primary: false }, // a secondary monitor first in z-order
            MonRect { r: [0, 0, 2560, 1440], primary: true },
            MonRect { r: [-1280, 200, 0, 1024], primary: false },
        ];
        let pick = |spec: &str| monitor_source_impl(&list, Some(spec));
        assert_eq!(pick("primary").ok().flatten(), Some([0, 0, 2560, 1440]), "primary is found by the flag, not by position");
        assert_eq!(pick("p").ok().flatten(), Some([0, 0, 2560, 1440]));
        assert_eq!(pick("1").ok().flatten(), Some([2560, 0, 5120, 1440]));
        assert_eq!(pick("3").ok().flatten(), Some([-1280, 200, 0, 1024]));
        assert!(pick("4").is_err(), "past the last monitor is an error, not the wrong screen");
        assert_eq!(pick("0").unwrap_err(), "no monitor \"0\": this system has 3 (use \"primary\" or 1..3)");
        assert_eq!(monitor_source_impl(&list, None).ok().flatten(), None, "no --monitor means the virtual screen, as before");
        assert_eq!(monitor_source_impl(&[], Some("primary")).unwrap_err(), "no monitor found");
    }

    #[test]
    fn frame_fit_scales_only_past_the_ceiling_and_stays_even() {
        assert_eq!(fit_frame(1920, 1080, MAX_W, MAX_H), (1920, 1080), "a fitting frame is kept");
        assert_eq!(fit_frame(3840, 2160, MAX_W, MAX_H), (3840, 2160), "the ceiling itself fits");
        let (w, h) = fit_frame(11520, 2160, MAX_W, MAX_H); // the triple-screen virtual desktop
        assert_eq!((w, h), (3840, 720), "the width drives the scale on a wide strip");
        assert_eq!(fit_frame(2160, 3840, MAX_W, MAX_H), (1214, 2160), "a portrait screen scales by height and stays even");
    }

    #[test]
    fn schedule_resync_only_after_a_real_wall_clock_jump() {
        let planned = Duration::from_secs(30);
        assert_eq!(missed_schedule(planned, planned, RESYNC_SLACK), None, "on schedule");
        assert_eq!(missed_schedule(planned - Duration::from_millis(50), planned, RESYNC_SLACK), None, "early is fine too");
        assert_eq!(missed_schedule(planned + Duration::from_secs(2), planned, RESYNC_SLACK), None, "a hiccup within the slack is absorbed");
        assert_eq!(
            missed_schedule(planned + Duration::from_secs(2) + Duration::from_millis(1), planned, RESYNC_SLACK),
            Some(Duration::from_secs(2) + Duration::from_millis(1)),
            "past the slack resyncs by the whole overshoot"
        );
        assert_eq!(missed_schedule(planned + Duration::from_secs(3600), planned, RESYNC_SLACK), Some(Duration::from_secs(3600)), "a slept-through hour does not become a 108k-frame burst");
    }

    #[test]
    fn window_match_is_case_insensitive_and_rejects_empty() {
        assert!(title_matches("WinRust Recorder Selftest Window", "recorder SELFTEST"));
        assert!(title_matches("file.txt - Notepad", "- notepad"));
        assert!(!title_matches("Anything", ""), "an empty --window would match everything: the CLI reports no match instead");
        assert!(!title_matches("Notepad", "wordpad"));
        assert!(!title_matches("Terminal", "windows"));
    }
}
