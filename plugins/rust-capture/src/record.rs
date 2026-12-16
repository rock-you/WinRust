//! Screen recording: GDI frames of the whole virtual screen (scaled down to fit the H.264 encoder's 4K limit)
//! fed into Media Foundation's H.264 Sink Writer, MP4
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
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::null_mut,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::SYSTEMTIME,
    Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
        SelectObject, SetStretchBltMode, StretchBlt, HALFTONE, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC,
        HGDIOBJ, SRCCOPY,
    },
    System::SystemInformation::GetLocalTime,
    UI::{HiDpi::SetThreadDpiAwarenessContext, WindowsAndMessaging::{GetSystemMetrics, MessageBoxW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, MB_ICONERROR}},
};

use winrust_common::t;

const FPS: u32 = 30;
const BITRATE: u32 = 8_000_000; // 1080p30 class; the encoder drops it when the content is simple

/// `--record [seconds] [--out path]`: returns the process exit code. Seconds 0 (the Ctrl+Alt+R toggle) records
/// until a stop request, with a hard cap of an hour so a lost request cannot run forever; no argument takes
/// `capture.record_seconds` from the config.
pub fn cli(args: &[String]) -> i32 {
    let secs: u32 = match args.get(1).and_then(|s| s.parse::<u32>().ok()) {
        Some(s) => s.min(3600),
        None => winrust_common::config::load().capture.record_seconds.min(3600),
    };
    let out = match args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)) {
        Some(p) => PathBuf::from(p),
        None => default_out(),
    };
    if let Err(e) = winrust_common::recstate::activate(std::process::id(), &out) {
        error_box(&format!("{} ({e})", t!("已在录制屏幕", "A screen recording is already running", zh: "已在录制屏幕")));
        return 6;
    }
    let frames = if secs == 0 { 3600 * FPS } else { secs * FPS };
    let r = std::panic::catch_unwind(|| unsafe { record(&out, frames) });
    winrust_common::recstate::deactivate(); // every exit path clears the state, panics included
    match r {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            error_box(&format!("{}: {e}", t!("Запись экрана не удалась", "Screen recording failed", zh: "屏幕录制失败")));
            4
        }
        Err(_) => {
            error_box(&t!("Запись экрана не удалась", "Screen recording failed", zh: "屏幕录制失败"));
            4
        }
    }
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
/// `--record-selftest stop`: the same, but the stop path — ten seconds requested, a stop after half a second,
/// the file must end early and stay playable.
pub fn selftest_cli(args: &[String]) -> i32 {
    if args.get(1).map(String::as_str) == Some("stop") {
        return stop_selftest();
    }
    let frames: u32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(FPS).clamp(1, 600);
    let out = std::env::temp_dir().join(format!("winrust-record-selftest-{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&out);
    match std::panic::catch_unwind(|| unsafe { record(&out, frames) }) {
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
    match std::panic::catch_unwind(|| unsafe { record(&out, 10 * FPS) }) {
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
}

/// The H.264 encoder MFT refuses media types past 4K (this machine's triple screen is wider than that), so the
/// recording scales itself down to fit a 4K frame instead of failing.
const MAX_W: i32 = 3840;
const MAX_H: i32 = 2160;

impl Grabber {
    /// (grabber, frame buffer length). Dimensions are rounded down to even: the H.264 encoder needs that.
    unsafe fn new() -> Option<(Grabber, usize)> {
        let prev = SetThreadDpiAwarenessContext(-4isize as _);
        let (vx, vy) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (sw, sh) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        SetThreadDpiAwarenessContext(prev);
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let (tw, th) = if sw > MAX_W || sh > MAX_H {
            let s = (MAX_W as f32 / sw as f32).min(MAX_H as f32 / sh as f32);
            (((sw as f32 * s) as i32) & !1, ((sh as f32 * s) as i32) & !1)
        } else {
            (sw & !1, sh & !1)
        };
        let sdc = GetDC(null_mut());
        let mem = CreateCompatibleDC(sdc);
        let bmp = CreateCompatibleBitmap(sdc, tw, th);
        if sdc.is_null() || mem.is_null() || bmp.is_null() {
            return None;
        }
        SetStretchBltMode(mem, HALFTONE); // the downscale reads as smooth video, not as dropped pixel rows
        let old = SelectObject(mem, bmp);
        Some((Grabber { sdc, mem, bmp, old, vx, vy, sw, sh, tw, th }, (tw * th * 4) as usize))
    }

    /// One frame into `buf` (bottom-up BGRA). false = the grab failed this frame (skipped, not fatal).
    unsafe fn grab(&self, buf: &mut [u8]) -> bool {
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
unsafe fn record(out: &Path, frames: u32) -> Result<(), String> {
    let com_here = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
    if com_here.is_err() && com_here != windows::Win32::Foundation::RPC_E_CHANGED_MODE {
        return Err(format!("CoInitializeEx: {com_here:?}"));
    }
    unsafe { windows::Win32::Media::MediaFoundation::MFStartup(windows::Win32::Media::MediaFoundation::MF_VERSION, windows::Win32::Media::MediaFoundation::MFSTARTUP_NOSOCKET) }
        .map_err(|err| format!("MFStartup: {err}"))?;

    let res = unsafe { record_inner(out, frames) };
    let _ = unsafe { windows::Win32::Media::MediaFoundation::MFShutdown() };
    if com_here.is_ok() {
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
    res
}

/// The SinkWriter session, between MFStartup and MFShutdown: media types, then one WriteSample per frame.
unsafe fn record_inner(out: &Path, frames: u32) -> Result<(), String> {
    use windows::Win32::Media::MediaFoundation::*;
    let (g, size) = Grabber::new().ok_or("no screen or DC")?;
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
    let start = Instant::now();
    for i in 0..frames {
        // the stop request: leave the loop early, the MP4 is still finalized below. Not before the first frame:
        // a request that arrives while the encoder is still starting must not leave the sink zero samples
        // (Finalize fails on that, 0xC00D4A44).
        if i > 0 && winrust_common::recstate::stop_pending() {
            break;
        }
        // pace to FPS: drift-free because each tick is an absolute offset from the start
        let target = start + Duration::from_nanos(i as u64 * 1_000_000_000 / FPS as u64);
        if let Some(d) = target.checked_duration_since(Instant::now()) {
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
}
