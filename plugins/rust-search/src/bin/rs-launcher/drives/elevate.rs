//! Start only the installed indexer. Never take the program, account or command line from a result.
use super::*;
use windows_sys::Win32::{
    Security::{Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
    System::Threading::{GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject},
    UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
};

/// Capture the launcher user's SID before UAC. The helper also checks it against the installed tasks.
fn user_sid() -> Option<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { return None; }
        let mut bytes = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut bytes);
        let mut buf = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), bytes, &mut bytes);
        CloseHandle(token);
        if ok == 0 || (bytes as usize) < size_of::<TOKEN_USER>() { return None; }
        let mut text = null_mut();
        if ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) == 0 { return None; }
        let sid = windows::core::PWSTR(text).to_string().ok();
        LocalFree(text.cast());
        sid.filter(|s| winrust_common::reg::valid_sid(s))
    }
}

// None is a cancelled UAC prompt. Waiting here never blocks typing or file results.
pub(super) fn request(h: HWND, drive: char) -> Option<bool> {
    let Some(sid) = user_sid() else { return Some(false) };
    let path = std::path::PathBuf::from(winrust_common::launch::program_files_dir()).join(r"rs-search\rs.exe");
    if !drive.is_ascii_uppercase() || !path.is_file() { return Some(false); }
    let Ok(_com) = coverage::com() else { return Some(false) };
    let (verb, exe, args) = (wide("runas"), wide(&path.to_string_lossy()), wide(&format!("--add-index {drive} {sid}")));
    unsafe {
        let mut info: SHELLEXECUTEINFOW = zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.hwnd = h;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            return (GetLastError() != ERROR_CANCELLED).then_some(false);
        }
        if info.hProcess.is_null() { return Some(false); }
        let mut code = 1;
        let ok = WaitForSingleObject(info.hProcess, 60_000) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut code) != 0 && code == 0;
        CloseHandle(info.hProcess);
        Some(ok)
    }
}

#[test]
fn reads_the_launcher_account_from_its_token() {
    assert!(user_sid().is_some_and(|sid| winrust_common::reg::valid_sid(&sid)));
}
