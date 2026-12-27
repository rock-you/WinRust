//! `rust-capture`: on-demand WinRust screen capture, vector markup, `F3` desktop pins,
//! offline OCR, scrolling capture, and opt-in 1:1 translation. Exits to 0 RAM when idle.
#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
mod capture;
mod markup;
mod ocr;
mod pin;
mod record;
mod scroll;
mod translate;

use std::{
    io::{Read, Write},
    os::windows::io::FromRawHandle,
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::GdiPlus::{GdiplusShutdown, GdiplusStartup, GdiplusStartupInput},
    Storage::FileSystem::*,
    System::{Pipes::*, Threading::GetCurrentThreadId},
    UI::WindowsAndMessaging::*,
};

const WM_CMD_LINE: u32 = WM_APP + 10;
static MAIN_TID: AtomicU32 = AtomicU32::new(0);

fn pipe_name() -> String {
    let sid = unsafe {
        let mut id = 0u32;
        windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut id);
        id
    };
    format!(r"\\.\pipe\WinRust.Capture.{sid}")
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn try_send_existing(cmd: &str) -> bool {
    let wn = wide(&pipe_name());
    unsafe {
        let h = CreateFileW(wn.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return false;
        }
        let mut f = std::fs::File::from_raw_handle(h);
        let ok = f.write_all(cmd.as_bytes()).is_ok();
        let _ = f.flush();
        ok
    }
}

fn spawn_pipe_server() {
    std::thread::spawn(|| {
        let wn = wide(&pipe_name());
        // other local users could read the pipe's answers (recognized screen text): DACL = SYSTEM + admins + us
        let sa = winrust_common::pipesec::for_current_user();
        let mut first = true;
        loop {
            unsafe {
                let flags = PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
                let p = CreateNamedPipeW(
                    wn.as_ptr(),
                    PIPE_ACCESS_DUPLEX,
                    flags,
                    1,
                    4096,
                    4096,
                    0,
                    sa.as_ref().map_or(null(), |s| s as *const windows_sys::Win32::Security::SECURITY_ATTRIBUTES),
                );
                if p == INVALID_HANDLE_VALUE || p.is_null() {
                    break;
                }
                first = false;
                if ConnectNamedPipe(p, null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED {
                    let f = std::fs::File::from_raw_handle(p);
                    let mut raw = Vec::new();
                    let _ = f.take(4096).read_to_end(&mut raw);
                    let buf = String::from_utf8_lossy(&raw).into_owned();
                    let tid = MAIN_TID.load(Relaxed);
                    if tid != 0 && !buf.trim().is_empty() {
                        let boxed = Box::into_raw(Box::new(buf));
                        if PostThreadMessageW(tid, WM_CMD_LINE, 0, boxed as isize) == 0 {
                            drop(Box::from_raw(boxed));
                        }
                    }
                } else {
                    CloseHandle(p);
                }
            }
        }
    });
}

unsafe fn dispatch_command(cmd_line: &str) {
    let mut parts = cmd_line.splitn(2, '\n');
    let cmd = parts.next().unwrap_or("--region").trim();
    let arg = parts.next().unwrap_or("").trim();
    match cmd {
        "--repeat" => capture::start_region(true),
        "--pin-clipboard" => pin::pin_from_clipboard(),
        "--ocr-file" if !arg.is_empty() => {
            if let Ok((bgra, w, h)) = ocr::load_file_bgra(std::path::Path::new(arg)) {
                if let Ok(out) = ocr::recognize_best(&bgra, w, h) {
                    ocr::show_ocr_result_window("WinRust OCR", &out.full_text());
                }
            }
            if !capture::CAPTURE_OPEN.load(Relaxed) && pin::ACTIVE_PINS.load(Relaxed) == 0 {
                PostQuitMessage(0);
            }
        }
        _ => capture::start_region(false),
    }
}

fn main() {
    winrust_common::crash::install("rust-capture");
    let args: Vec<String> = winrust_common::launch::args().skip(1).collect();
    // recording runs standalone: no overlay, no pipe, exit when done — an open pin window does not matter
    match args.first().map(String::as_str) {
        Some("--record") => std::process::exit(record::cli(&args)),
        Some("--record-stop") => std::process::exit(record::stop_cli()),
        Some("--record-selftest") => std::process::exit(record::selftest_cli(&args)),
        _ => {}
    }
    let payload = if args.is_empty() {
        "--region".to_string()
    } else if args[0] == "--ocr-file" && args.len() >= 2 {
        format!("--ocr-file\n{}", args[1])
    } else {
        args[0].clone()
    };

    if try_send_existing(&payload) {
        return;
    }

    unsafe {
        let _ = windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(-4isize as _);
        let mut gtok = 0usize;
        let mut gin: GdiplusStartupInput = std::mem::zeroed();
        gin.GdiplusVersion = 1;
        GdiplusStartup(&mut gtok, &gin, null_mut());

        MAIN_TID.store(GetCurrentThreadId(), Relaxed);
        *pin::ON_ZERO_PINS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(|| {
            if !capture::CAPTURE_OPEN.load(Relaxed) {
                let tid = MAIN_TID.load(Relaxed);
                if tid != 0 {
                    PostThreadMessageW(tid, WM_QUIT, 0, 0);
                }
            }
        }));

        spawn_pipe_server();
        dispatch_command(&payload);

        let mut m: MSG = std::mem::zeroed();
        while winrust_common::msg::next(&mut m) {
            if m.message == WM_CMD_LINE && m.lParam != 0 {
                let s = Box::from_raw(m.lParam as *mut String);
                dispatch_command(&s);
                continue;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        GdiplusShutdown(gtok);
    }
}
