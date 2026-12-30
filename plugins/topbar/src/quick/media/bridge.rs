//! Unelevated SMTC helper bridge for an elevated bar (#4711).
//!
//! When elevated `topbar.exe` cannot see medium-integrity WinRT SMTC sessions (e.g. Windows 10 22H2),
//! it spawns a short-lived unelevated copy (`--media-read` / `--media-cmd`) with the desktop user's
//! session token and reads the result from a one-shot, DACL-restricted, same-binary-verified named pipe.

use super::Media;
use std::io::Write;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::sync::{OnceLock, atomic::{AtomicU64, Ordering::Relaxed}};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0},
    Security::{Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW}, GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser},
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FlushFileBuffers, PIPE_ACCESS_INBOUND, ReadFile, SECURITY_IDENTIFICATION},
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE},
        RemoteDesktop::ProcessIdToSessionId,
        SystemInformation::GetTickCount64,
        Threading::{CreateEventW, GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, ResetEvent, WaitForSingleObject},
    },
};

const PIPE_PREFIX: &str = r"\\.\pipe\winrust-topbar-media-";
const MAX_REPLY: usize = 16 * 1024;
const TIMEOUT_MS: u32 = 1500;
const BRIDGE_COOLDOWN_MS: u64 = 2000;
const BROKER_FAIL_COOLDOWN_MS: u64 = 5000;
static SEQ: AtomicU64 = AtomicU64::new(1);

struct HandleGuard(HANDLE);
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CliAction<'a> { Read(&'a str), Cmd(u8, &'a str), Invalid }

fn is_valid_pipe_name(name: &str) -> bool {
    name.strip_prefix(PIPE_PREFIX).is_some_and(|s| !s.is_empty() && s.len() <= 96 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

fn parse_cli(argv: &[String]) -> Option<CliAction<'_>> {
    for (i, arg) in argv.iter().enumerate().skip(1) {
        if arg == "--media-read" {
            return Some(match argv.get(i + 1).map(String::as_str) {
                Some(pipe) if is_valid_pipe_name(pipe) => CliAction::Read(pipe),
                _ => CliAction::Invalid,
            });
        }
        if arg == "--media-cmd" {
            let cmd = argv.get(i + 1).and_then(|s| s.parse::<u8>().ok()).filter(|&c| c <= 5);
            let pipe = argv.get(i + 2).map(String::as_str).filter(|p| is_valid_pipe_name(p));
            return Some(match (cmd, pipe) {
                (Some(c), Some(p)) => CliAction::Cmd(c, p),
                _ => CliAction::Invalid,
            });
        }
    }
    None
}

/// Handles `topbar --media-read <pipe>` and `topbar --media-cmd <cmd> <pipe>` without starting the bar.
pub(crate) fn command_line(argv: &[String]) -> bool {
    let Some(action) = parse_cli(argv) else { return false };
    match action {
        CliAction::Read(pipe) => write_reply(pipe, encode_media(super::read_media_direct().as_ref()).as_bytes()),
        CliAction::Cmd(cmd, pipe) => write_reply(pipe, if super::exec_media_direct(cmd) { b"1\n" } else { b"0\n" }),
        CliAction::Invalid => {}
    }
    true
}

/// Whether an elevated bar should spawn the unelevated SMTC helper after a direct query returned nothing.
pub(super) fn should_query(elevated: bool, has_donor: bool, force: bool, bridge_active: bool, manager_failed: bool, has_active_audio: bool, elapsed_ms: u64) -> bool {
    if !elevated || !has_donor { return false; }
    if force { return true; }
    if elapsed_ms < BRIDGE_COOLDOWN_MS { return false; }
    if bridge_active || has_active_audio { return true; }
    manager_failed && elapsed_ms >= BROKER_FAIL_COOLDOWN_MS
}

pub(super) fn query_media() -> Option<Option<Media>> {
    decode_media(&run_helper(&["--media-read"])?)
}

pub(super) fn run_media_cmd(cmd: u8) -> Option<bool> {
    if cmd > 5 { return None; }
    let code = cmd.to_string();
    decode_cmd_result(&run_helper(&["--media-cmd", &code])?)
}

fn encode_media(media: Option<&Media>) -> String {
    match media {
        None => "null\n".to_string(),
        Some(m) => serde_json::json!({ "title": m.title, "artist": m.artist, "playing": m.playing, "app_id": m.app_id, "pos": m.pos, "len": m.len, "at": m.at }).to_string() + "\n",
    }
}

fn decode_media(raw: &str) -> Option<Option<Media>> {
    let val: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    if val.is_null() { return Some(None); }
    let o = val.as_object()?;
    Some(Some(Media {
        title: o.get("title")?.as_str()?.to_string(),
        artist: o.get("artist")?.as_str()?.to_string(),
        playing: o.get("playing")?.as_bool()?,
        app_id: o.get("app_id")?.as_str()?.to_string(),
        pos: o.get("pos")?.as_i64()?,
        len: o.get("len")?.as_i64()?,
        at: o.get("at")?.as_u64()?,
    }))
}

fn decode_cmd_result(raw: &str) -> Option<bool> {
    match raw.trim() { "1" => Some(true), "0" => Some(false), _ => None }
}

fn next_pipe_name() -> String {
    let (mut session, pid) = (0u32, unsafe { GetCurrentProcessId() });
    unsafe { ProcessIdToSessionId(pid, &mut session) };
    format!("{PIPE_PREFIX}{session}-{pid}-{}-{}", SEQ.fetch_add(1, Relaxed), unsafe { GetTickCount64() })
}

fn same_binary(pid: u32) -> bool {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() { return false; }
        let (mut path, mut len) = ([0u16; 1024], 1024u32);
        let ok = QueryFullProcessImageNameW(p, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(p);
        let ours = std::env::current_exe().map(|e| e.to_string_lossy().to_lowercase());
        ok != 0 && ours.is_ok_and(|o| o == String::from_utf16_lossy(&path[..len as usize]).to_lowercase())
    }
}

fn served_by_us(pipe: HANDLE) -> bool {
    let mut pid = 0u32;
    unsafe { GetNamedPipeServerProcessId(pipe, &mut pid) != 0 && same_binary(pid) }
}

fn client_is_us(pipe: HANDLE) -> bool {
    let mut pid = 0u32;
    unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) != 0 && same_binary(pid) }
}

/// Cached SDDL security descriptor allowing SYSTEM, Administrators, and this user (lives for process lifetime).
fn pipe_security() -> Option<SECURITY_ATTRIBUTES> {
    static SD: OnceLock<Option<usize>> = OnceLock::new();
    let ptr = (*SD.get_or_init(|| unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { return None; }
        let (mut buf, mut need) = ([0u64; 32], 0u32);
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut need);
        CloseHandle(token);
        let mut sid = std::ptr::null_mut();
        if ok == 0 || ConvertSidToStringSidW((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid, &mut sid) == 0 { return None; }
        let len = (0..).take_while(|&i| *sid.add(i) != 0).count();
        let user = String::from_utf16_lossy(std::slice::from_raw_parts(sid, len));
        LocalFree(sid.cast());
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;{user})").encode_utf16().chain([0]).collect();
        let mut sd = std::ptr::null_mut();
        (ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, std::ptr::null_mut()) != 0).then_some(sd as usize)
    }))?;
    Some(SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: ptr as *mut _, bInheritHandle: 0 })
}

fn run_helper(prefix_args: &[&str]) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let sa = pipe_security()?;
    let pipe_name = next_pipe_name();
    let wide: Vec<u16> = pipe_name.encode_utf16().chain([0]).collect();
    let pipe = HandleGuard(unsafe {
        CreateNamedPipeW(wide.as_ptr(), PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS, 1, 0, MAX_REPLY as u32, 0, &sa)
    });
    if pipe.0 == INVALID_HANDLE_VALUE { return None; }
    let event = HandleGuard(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) });
    if event.0.is_null() { return None; }
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = event.0;
    let pending = unsafe {
        if ConnectNamedPipe(pipe.0, &mut ov) != 0 { false } else {
            match GetLastError() { ERROR_PIPE_CONNECTED => false, ERROR_IO_PENDING => true, _ => return None }
        }
    };
    let mut args: Vec<&str> = Vec::with_capacity(prefix_args.len() + 1);
    args.extend_from_slice(prefix_args);
    args.push(&pipe_name);
    if !winrust_common::launch::session_user_args(&exe, &args) {
        if pending { cancel_overlapped(pipe.0, &mut ov); }
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(TIMEOUT_MS as u64);
    if pending && wait_overlapped(pipe.0, event.0, &mut ov, deadline).is_none() { return None; }
    if !client_is_us(pipe.0) { return None; }
    read_overlapped(pipe.0, event.0, deadline)
}

fn cancel_overlapped(pipe: HANDLE, ov: &mut OVERLAPPED) {
    let mut transferred = 0u32;
    unsafe { let _ = CancelIoEx(pipe, ov); let _ = GetOverlappedResult(pipe, ov, &mut transferred, 1); }
}

fn wait_overlapped(pipe: HANDLE, event: HANDLE, ov: &mut OVERLAPPED, deadline: Instant) -> Option<u32> {
    let rem = deadline.saturating_duration_since(Instant::now()).as_millis().min(TIMEOUT_MS as u128) as u32;
    if rem == 0 || unsafe { WaitForSingleObject(event, rem) } != WAIT_OBJECT_0 {
        cancel_overlapped(pipe, ov);
        return None;
    }
    let mut transferred = 0u32;
    (unsafe { GetOverlappedResult(pipe, ov, &mut transferred, 0) } != 0).then_some(transferred)
}

fn read_overlapped(pipe: HANDLE, event: HANDLE, deadline: Instant) -> Option<String> {
    let (mut out, mut chunk) = (Vec::new(), [0u8; 4096]);
    while out.len() < MAX_REPLY {
        unsafe { ResetEvent(event) };
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = event;
        let mut got = 0u32;
        let cap = chunk.len().min(MAX_REPLY - out.len()) as u32;
        let ok = unsafe { ReadFile(pipe, chunk.as_mut_ptr(), cap, &mut got, &mut ov) };
        let n = if ok != 0 { got as usize } else {
            match unsafe { GetLastError() } {
                ERROR_IO_PENDING => match wait_overlapped(pipe, event, &mut ov, deadline) {
                    Some(t) => t as usize,
                    None if unsafe { GetLastError() } == ERROR_BROKEN_PIPE => break,
                    None => return None,
                },
                ERROR_BROKEN_PIPE => break,
                _ => return None,
            }
        };
        if n == 0 { break; }
        out.extend_from_slice(&chunk[..n]);
        if out.contains(&b'\n') { break; }
    }
    String::from_utf8(out).ok()
}

fn write_reply(pipe_name: &str, payload: &[u8]) {
    let mut open = std::fs::OpenOptions::new();
    open.write(true).security_qos_flags(SECURITY_IDENTIFICATION);
    let mut tries = 0;
    let mut pipe = loop {
        match open.open(pipe_name) {
            Ok(p) => break p,
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && tries < 10 => tries += 1,
            Err(_) => return,
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    if served_by_us(pipe.as_raw_handle() as HANDLE) && pipe.write_all(payload).is_ok() {
        unsafe { FlushFileBuffers(pipe.as_raw_handle() as HANDLE) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parser_validates_flags_and_pipe_names() {
        let valid = format!("{PIPE_PREFIX}1-1234-1-999");
        assert_eq!(parse_cli(&["topbar.exe".into()]), None);
        assert_eq!(parse_cli(&["topbar.exe".into(), "--media-read".into(), valid.clone()]), Some(CliAction::Read(&valid)));
        assert_eq!(parse_cli(&["topbar.exe".into(), "--media-read".into(), r"\\.\pipe\other".into()]), Some(CliAction::Invalid));
        assert_eq!(parse_cli(&["topbar.exe".into(), "--media-read".into()]), Some(CliAction::Invalid));
        assert_eq!(parse_cli(&["topbar.exe".into(), "--media-cmd".into(), "1".into(), valid.clone()]), Some(CliAction::Cmd(1, &valid)));
        assert_eq!(parse_cli(&["topbar.exe".into(), "--media-cmd".into(), "9".into(), valid.clone()]), Some(CliAction::Invalid));
        assert!(!is_valid_pipe_name(&format!("{PIPE_PREFIX}1\\bad")));
        assert!(!is_valid_pipe_name(PIPE_PREFIX));
    }

    #[test]
    fn media_wire_roundtrip_and_rejection() {
        assert_eq!(decode_media(&encode_media(None)), Some(None));
        let m = Media { title: "Track \"A\"".into(), artist: "Artist".into(), playing: true, app_id: "Spotify.exe".into(), pos: 12_345, len: 200_000, at: 1_700_000_000_000 };
        assert_eq!(decode_media(&encode_media(Some(&m))), Some(Some(m)));
        assert!(decode_media("not json").is_none());
        assert!(decode_media("{}").is_none());
        assert_eq!(decode_cmd_result("1\n"), Some(true));
        assert_eq!(decode_cmd_result("0\n"), Some(false));
        assert_eq!(decode_cmd_result("yes"), None);
    }

    #[test]
    fn bridge_gating_avoids_idle_spawns_and_runs_when_needed() {
        assert!(!should_query(false, true, true, true, true, true, 10_000));
        assert!(!should_query(true, false, true, true, true, true, 10_000));
        assert!(should_query(true, true, true, false, false, false, 0));
        assert!(!should_query(true, true, false, false, false, false, 10_000));
        assert!(!should_query(true, true, false, true, false, false, 1_500));
        assert!(should_query(true, true, false, true, false, false, 2_000));
        assert!(should_query(true, true, false, false, false, true, 2_000));
        assert!(!should_query(true, true, false, false, true, false, 4_000));
        assert!(should_query(true, true, false, false, true, false, 5_000));
    }
}
