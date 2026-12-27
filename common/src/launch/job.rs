//! Leaving the scheduled task's job. The Task Scheduler puts what it starts in a job that lets nothing out, and every
//! program opened from the bar, the desktop or the launcher landed in it too: one that starts another program with
//! CREATE_BREAKAWAY_FROM_JOB (Mod Organizer 2, some game launchers) got "access denied" (#2203). No task setting avoids it,
//! and CreateProcessWithTokenW stays in the caller's job; a process created as a child of sihost.exe is in none.

#![allow(dead_code)] // upstream's job module: session's spawn paths reference it; the fork's launch flow does not call every fn yet
use super::{elevated, session::session_donors};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Security::{DACL_SECURITY_INFORMATION, GetKernelObjectSecurity, LABEL_SECURITY_INFORMATION, SetKernelObjectSecurity, TOKEN_DUPLICATE, TOKEN_QUERY},
    Storage::FileSystem::{READ_CONTROL, WRITE_DAC, WRITE_OWNER},
    System::{
        Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock, GetCommandLineW},
        JobObjects::{
            IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            QueryInformationJobObject,
        },
        Threading::{
            CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
            InitializeProcThreadAttributeList, OpenProcess, OpenProcessToken, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS, PROCESS_INFORMATION,
            PROCESS_QUERY_LIMITED_INFORMATION, ResumeThread, STARTUPINFOEXW, UpdateProcThreadAttribute,
        },
    },
};

/// Starts this program again outside the scheduled task's job, with the same command line: true when the caller has to
/// exit and leave the work to the new copy. False outside such a job, and for an elevated process: the copy would lose its
/// admin rights (what an elevated bar opens leaves the job through `as_session_user`).
pub fn leave_job() -> bool {
    if elevated() || !closed() {
        return false;
    }
    let line = unsafe {
        let p = GetCommandLineW();
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    };
    session_donors().into_iter().any(|pid| start_outside(pid, &line, false, None))
}

/// This process is in a job its children cannot leave.
pub(super) fn closed() -> bool {
    unsafe {
        let mut inside = 0;
        if IsProcessInJob(GetCurrentProcess(), null_mut(), &mut inside) == 0 || inside == 0 {
            return false;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        QueryInformationJobObject(null_mut(), JobObjectExtendedLimitInformation, (&raw mut info).cast(), size, null_mut()) != 0
            && info.BasicLimitInformation.LimitFlags & (JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK) == 0
    }
}

/// Starts `line` as a child of the process `host`, with that one's token and outside our job. An `app` gets what
/// CreateProcessWithTokenW gives one (a fresh environment, the user's folder, its own console); our own copy keeps ours,
/// without a console window. False when nothing was started, also when `host` is in a job itself.
pub(super) fn start_outside(host: u32, line: &str, app: bool, cwd: Option<&std::path::Path>) -> bool {
    unsafe {
        let parent = OpenProcess(PROCESS_CREATE_PROCESS | PROCESS_QUERY_LIMITED_INFORMATION | READ_CONTROL, 0, host);
        if parent.is_null() {
            return false;
        }
        let mut inside = 0;
        let started = if IsProcessInJob(parent, null_mut(), &mut inside) != 0 && inside == 0 { create_under(parent, line, app, cwd) } else { None };
        CloseHandle(parent);
        if let Some(pi) = &started {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        started.is_some()
    }
}

/// Gives the new program the access rules `parent` has. A process created under another parent gets that one's token, but the
/// rules (integrity label, DACL) of its creator: below an elevated bar it could not open itself or change its own token, and
/// the sandbox of Firefox-based browsers failed (#3373). A rule that cannot be copied stays as it was: the program still starts.
unsafe fn share_access(parent: HANDLE, pi: &PROCESS_INFORMATION) {
    unsafe {
        let copy = |from: HANDLE, to: HANDLE| {
            let what = DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
            let mut size = 0;
            GetKernelObjectSecurity(from, what, null_mut(), 0, &mut size);
            let mut rules = vec![0usize; (size as usize).div_ceil(size_of::<usize>())]; // usize: a descriptor wants alignment
            if GetKernelObjectSecurity(from, what, rules.as_mut_ptr().cast(), size, &mut size) != 0 {
                SetKernelObjectSecurity(to, what, rules.as_mut_ptr().cast());
            }
        };
        copy(parent, pi.hProcess);
        copy(parent, pi.hThread);
        let (mut from, mut to): (HANDLE, HANDLE) = (null_mut(), null_mut());
        if OpenProcessToken(parent, READ_CONTROL, &mut from) != 0 {
            if OpenProcessToken(pi.hProcess, WRITE_DAC | WRITE_OWNER, &mut to) != 0 {
                copy(from, to);
                CloseHandle(to);
            }
            CloseHandle(from);
        }
    }
}

unsafe fn create_under(parent: HANDLE, line: &str, app: bool, cwd: Option<&std::path::Path>) -> Option<PROCESS_INFORMATION> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        let mut list = vec![0usize; size.div_ceil(size_of::<usize>())]; // usize: the list wants pointer alignment
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.lpAttributeList = list.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &mut size) == 0 {
            return None;
        }
        // the program's own folder when the caller has one (#2510), else the target user's, as CreateProcessWithTokenW would
        let mut dir = super::session::cwd_wide(cwd);
        let mut env = null_mut();
        let mut tok: HANDLE = null_mut();
        if app && OpenProcessToken(parent, TOKEN_QUERY | TOKEN_DUPLICATE, &mut tok) != 0 {
            CreateEnvironmentBlock(&mut env, tok, 0);
            if dir.is_none() {
                dir = super::session::token_profile_dir(tok);
            }
            CloseHandle(tok);
        }
        let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | if app { CREATE_NEW_CONSOLE | CREATE_SUSPENDED } else { CREATE_NO_WINDOW };
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize, (&raw const parent).cast(), size_of::<HANDLE>(), null_mut(), null()) != 0
            && CreateProcessW(null(), wide(line).as_mut_ptr(), null(), null(), 0, flags, env, dir.as_ref().map_or(null(), |d| d.as_ptr()), &si.StartupInfo, &mut pi) != 0;
        DeleteProcThreadAttributeList(si.lpAttributeList);
        if !env.is_null() {
            DestroyEnvironmentBlock(env);
        }
        if ok && app {
            share_access(parent, &pi);
            ResumeThread(pi.hThread);
        }
        ok.then_some(pi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::{
        Security::{
            CreateWellKnownSid, DuplicateTokenEx, ImpersonateLoggedOnUser, RevertToSelf, SID_AND_ATTRIBUTES, SecurityImpersonation, SetTokenInformation, TOKEN_ALL_ACCESS,
            TOKEN_MANDATORY_LABEL, TokenIntegrityLevel, TokenPrimary, WinLowLabelSid,
        },
        System::Threading::{CreateProcessAsUserW, OpenThread, PROCESS_ALL_ACCESS, STARTUPINFOW, THREAD_ALL_ACCESS, TerminateProcess},
    };

    /// A low-integrity host below this process stands for sihost.exe below an elevated bar: no admin rights needed.
    #[test]
    fn an_app_started_under_a_lower_host_can_open_itself() {
        const SE_GROUP_INTEGRITY: u32 = 0x20;
        let line = || "rundll32.exe\0".encode_utf16().collect::<Vec<u16>>(); // without arguments: no window, ends at once
        unsafe {
            let (mut mine, mut low): (HANDLE, HANDLE) = (null_mut(), null_mut());
            assert_ne!(OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut mine), 0);
            assert_ne!(DuplicateTokenEx(mine, TOKEN_ALL_ACCESS, null(), SecurityImpersonation, TokenPrimary, &mut low), 0);
            let (mut sid, mut len) = ([0u32; 17], 68);
            assert_ne!(CreateWellKnownSid(WinLowLabelSid, null_mut(), sid.as_mut_ptr().cast(), &mut len), 0);
            let label = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid.as_mut_ptr().cast(), Attributes: SE_GROUP_INTEGRITY } };
            assert_ne!(SetTokenInformation(low, TokenIntegrityLevel, (&raw const label).cast(), size_of_val(&label) as u32), 0);
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = size_of_val(&si) as u32;
            let mut host: PROCESS_INFORMATION = std::mem::zeroed();
            assert_ne!(CreateProcessAsUserW(low, null(), line().as_mut_ptr(), null(), null(), 0, CREATE_SUSPENDED, null(), null(), &si, &mut host), 0);

            let app = create_under(host.hProcess, "rundll32.exe", true, None);
            let (mut process, mut thread, mut token): (HANDLE, HANDLE, HANDLE) = (null_mut(), null_mut(), null_mut());
            if let Some(app) = &app {
                assert_ne!(ImpersonateLoggedOnUser(low), 0);
                process = OpenProcess(PROCESS_ALL_ACCESS, 0, app.dwProcessId);
                thread = OpenThread(THREAD_ALL_ACCESS, 0, app.dwThreadId);
                OpenProcessToken(process, TOKEN_ALL_ACCESS, &mut token);
                RevertToSelf();
                TerminateProcess(app.hProcess, 0);
            }
            TerminateProcess(host.hProcess, 0);
            let opened = [process, thread, token].map(|h| !h.is_null());
            for h in [process, thread, token, host.hProcess, host.hThread, low, mine].into_iter().chain(app.iter().flat_map(|a| [a.hProcess, a.hThread])) {
                CloseHandle(h);
            }
            assert!(app.is_some());
            assert_eq!(opened, [true; 3], "process, thread, token");
        }
    }
}
