//! Installing with administrator rights from a window without them: Windows asks the user, then a second
//! `rust-settings.exe --wu-install` installs and sends what became of each update back through a pipe.
use super::{Found, Outcome, Results, Which};
use std::{
    io::{Read, Write},
    os::windows::{fs::OpenOptionsExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}},
    ptr::{null, null_mut},
};
use windows::core::{GUID, HRESULT};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, SECURITY_IDENTIFICATION},
    System::{
        Pipes::{CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE},
        Threading::{GetProcessId, INFINITE, WaitForSingleObject},
    },
    UI::{
        Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The name of the pipe of one install: random, so that no other program can wait for it.
fn new_token() -> Result<String, HRESULT> {
    GUID::new().map(|g| format!("{:032x}", g.to_u128())).map_err(|e| e.code())
}

fn is_token(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn pipe_path(token: &str) -> String {
    format!(r"\\.\pipe\WinRust.Settings.WU.{token}")
}

fn last_error() -> HRESULT {
    HRESULT::from_win32(unsafe { GetLastError() })
}

/// The end of the pipe that this window reads. Its buffer holds the whole answer, so the helper never waits for a reader.
fn listen(token: &str) -> Result<std::fs::File, HRESULT> {
    unsafe {
        let h = CreateNamedPipeW(wide(&pipe_path(token)).as_ptr(), PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS, 1, 0, 1 << 20, 0, null());
        if h == INVALID_HANDLE_VALUE { Err(last_error()) } else { Ok(OwnedHandle::from_raw_handle(h).into()) }
    }
}

/// Whether `process` opened the other end of the pipe.
fn opened_by(pipe: &std::fs::File, process: u32) -> bool {
    let mut id = 0;
    unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut id) != 0 && id != 0 && id == process }
}

/// What the helper wrote, once it has ended. Nothing is there if it died.
fn answer(mut pipe: std::fs::File) -> Result<Results, HRESULT> {
    let mut text = Vec::new();
    let _ = pipe.read_to_end(&mut text);
    decode(&String::from_utf8_lossy(&text)).unwrap_or(Err(HRESULT(0)))
}

/// Installs through the helper; blocks until it is done. A "No" to Windows' question comes back as its error code.
pub fn install(which: Which, optional: &[String]) -> Result<Results, HRESULT> {
    let token = new_token()?;
    let pipe = listen(&token)?;
    let me = std::env::current_exe().map_err(|_| last_error())?;
    // ids are GUIDs: nothing to quote
    let args = format!("--wu-install {token} {} {}", word(which), optional.join(" "));
    let (verb, exe, args) = (wide("runas"), wide(&me.to_string_lossy()), wide(&args));
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        (info.hwnd, info.lpVerb, info.lpFile, info.lpParameters, info.nShow) = (null_mut(), verb.as_ptr(), exe.as_ptr(), args.as_ptr(), SW_SHOWNORMAL);
        if ShellExecuteExW(&mut info) == 0 || info.hProcess.is_null() {
            return Err(last_error());
        }
        // the helper opens the pipe first of all; Windows is asked who did while it still holds it
        let helper = GetProcessId(info.hProcess);
        let ours = loop {
            let ended = WaitForSingleObject(info.hProcess, 10) != WAIT_TIMEOUT;
            let ours = opened_by(&pipe, helper);
            if ended || ours {
                break ours;
            }
        };
        WaitForSingleObject(info.hProcess, INFINITE);
        CloseHandle(info.hProcess);
        // another process in its place made its answer up: the helper then could not open the pipe and installed nothing
        if ours { answer(pipe) } else { Err(HRESULT(0)) }
    }
}

/// The end of the pipe that the helper writes to. Whoever made the pipe learns who writes, but cannot act with these rights.
#[allow(dead_code)] // upstream wires this through rust-settings.exe --wu-install; this fork does not
fn open(token: &str) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(pipe_path(token))
}

/// `rust-settings.exe --wu-install <token> <which> [ids]`: the helper. Returns the exit code.
#[allow(dead_code)] // same: upstream's CLI helper surface
pub fn run_cli(args: &[String]) -> i32 {
    let [token, which, optional @ ..] = args else { return 2 };
    let (true, Some(which)) = (is_token(token), [Which::Available, Which::Picked, Which::All].into_iter().find(|w| word(*w) == which)) else { return 2 };
    let Ok(mut pipe) = open(token) else { return 1 };
    let r = super::run(which, optional).map_err(|e| e.code());
    if pipe.write_all(encode(&r).as_bytes()).is_ok() { 0 } else { 1 }
}

fn word(w: Which) -> &'static str {
    match w {
        Which::Available => "available",
        Which::Picked => "picked",
        Which::All => "all",
    }
}

/// One line per update, or `error` and the code; `end` tells a whole answer from a cut one.
#[allow(dead_code)] // same: upstream's CLI helper surface
fn encode(r: &Result<Results, HRESULT>) -> String {
    let mut s = String::new();
    match r {
        Err(e) => s += &format!("error\t{}\n", e.0),
        Ok(list) => {
            for (f, o) in list {
                let (kind, code) = match o {
                    Outcome::Installed => ("installed", 0),
                    Outcome::Restart => ("restart", 0),
                    Outcome::NotDownloaded(c) => ("download", c.0),
                    Outcome::Failed(c) => ("failed", c.0),
                };
                s += &format!("{kind}\t{code}\t{}\t{}\t{}\t{}\n", f.id, f.optional, f.driver, f.title.replace(['\t', '\r', '\n'], " "));
            }
        }
    }
    s + "end\n"
}

fn decode(s: &str) -> Option<Result<Results, HRESULT>> {
    let mut list = Vec::new();
    for line in s.strip_suffix("end\n")?.lines() {
        let v: Vec<&str> = line.splitn(6, '\t').collect();
        let code = HRESULT(v.get(1)?.parse().ok()?);
        let outcome = match v[0] {
            "error" => return Some(Err(code)),
            "installed" => Outcome::Installed,
            "restart" => Outcome::Restart,
            "download" => Outcome::NotDownloaded(code),
            "failed" => Outcome::Failed(code),
            _ => return None,
        };
        let [_, _, id, optional, driver, title] = v[..] else { return None };
        list.push((Found { id: id.into(), title: title.into(), optional: optional == "true", driver: driver == "true" }, outcome));
    }
    Some(Ok(list))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Results {
        let u = |id: &str, title: &str, optional: bool| Found { id: id.into(), title: title.into(), optional, driver: optional };
        vec![
            (u("a", "Update\t(KB1)", false), Outcome::Installed),
            (u("b", "Обновление (KB2)", false), Outcome::Restart),
            (u("c", "Driver", true), Outcome::NotDownloaded(HRESULT(0x8024_402C_u32 as i32))),
            (u("d", "Driver 2", true), Outcome::Failed(HRESULT(0x8024_200B_u32 as i32))),
        ]
    }

    fn plain(r: Option<Result<Results, HRESULT>>) -> Vec<(String, String, bool, bool, Outcome)> {
        r.unwrap().unwrap().into_iter().map(|(f, o)| (f.id, f.title, f.optional, f.driver, o)).collect()
    }

    #[test]
    fn the_answer_of_the_helper_survives_the_trip() {
        let back = plain(decode(&encode(&Ok(sample()))));
        assert_eq!(back[0], ("a".into(), "Update (KB1)".into(), false, false, Outcome::Installed));
        assert_eq!(back[1..], plain(Some(Ok(sample())))[1..]);
        assert_eq!(decode(&encode(&Err(HRESULT(-5)))).unwrap().err(), Some(HRESULT(-5)));
        assert!(decode(&encode(&Ok(Vec::new()))).unwrap().unwrap().is_empty());
    }

    #[test]
    fn a_cut_or_foreign_answer_is_refused() {
        let s = encode(&Ok(sample()));
        assert!(decode("").is_none() && decode(&s[..s.len() - 6]).is_none() && decode("what\t1\nend\n").is_none());
    }

    #[test]
    fn the_pipe_keeps_the_answer_after_the_helper_has_gone() {
        let token = new_token().unwrap();
        let pipe = listen(&token).unwrap();
        assert!(listen(&token).is_err(), "nobody else can answer in its place");
        let sent = encode(&Ok((0..200).flat_map(|_| sample()).collect()));
        open(&token).unwrap().write_all(sent.as_bytes()).unwrap();
        assert_eq!(answer(pipe).unwrap().len(), 800);
    }

    #[test]
    fn only_the_process_that_opened_the_pipe_counts_as_the_helper() {
        let (token, me) = (new_token().unwrap(), std::process::id());
        let pipe = listen(&token).unwrap();
        assert!(!opened_by(&pipe, me), "nobody has opened it yet");
        let _end = open(&token).unwrap();
        assert!(opened_by(&pipe, me) && !opened_by(&pipe, me + 4) && !opened_by(&pipe, 0));
        assert!(open(&token).is_err(), "there is room for one");
    }

    #[test]
    fn each_install_has_its_own_pipe_and_the_helper_opens_no_other() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert!(a != b && is_token(&a) && is_token(&b));
        assert!(!is_token("") && !is_token(&a[1..]) && !is_token(&format!("..\\{}", &a[3..])));
    }
}
