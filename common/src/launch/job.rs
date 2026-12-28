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
/// exit and leave the work to the new copy. False outside such a job, and for an elevated process while UAC is on (the
/// copy would lose its admin rights). When UAC is off (`EnableLUA = 0`), the session's `sihost.exe` / `explorer.exe`
/// share the same elevated token, so an elevated caller can relaunch outside the job without losing rights (#3662).
pub fn leave_job() -> bool {
    let caller_elevated = elevated();
    if !can_leave_job(caller_elevated, uac_disabled(), closed()) {
        return false;
    }
    let line = unsafe {
        let p = GetCommandLineW();
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    };
    session_donors().into_iter().any(|pid| start_outside(pid, &line, false, None, caller_elevated))
}

/// True when UAC is explicitly disabled (`EnableLUA = 0`). Missing or unreadable values stay false (fail-closed).
pub(super) fn uac_disabled() -> bool {
    crate::reg::get_dword(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System", "EnableLUA") == Some(0)
}

pub(super) fn can_leave_job(caller_elevated: bool, uac_off: bool, in_closed_job: bool) -> bool {
    in_closed_job && (!caller_elevated || uac_off)
}

/// Ensures `start_outside` never drops an elevated caller's rights or escalates an unelevated caller.
pub(super) fn can_spawn_under(want_elevated: bool, donor_elevated: Option<bool>) -> bool {
    donor_elevated == Some(want_elevated)
}

/// Checks whether `donor` may be used as a `PROC_THREAD_ATTRIBUTE_PARENT_PROCESS` parent: when `require_outside_job`
/// is true, the donor must be confirmed outside every job; otherwise any job membership is allowed as long as elevation
/// matches `want_elevated`.
pub(super) fn can_spawn_with_parent(
    require_outside_job: bool,
    donor_in_job: Option<bool>,
    want_elevated: bool,
    donor_elevated: Option<bool>,
) -> bool {
    (!require_outside_job || donor_in_job == Some(false)) && can_spawn_under(want_elevated, donor_elevated)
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
/// without a console window. False when nothing was started, when `host` is in a job itself (unless `require_outside_job`
/// is false), or when `host`'s token elevation does not match `want_elevated`.
pub(super) fn start_under_parent(
    host: u32,
    line: &str,
    app: bool,
    cwd: Option<&std::path::Path>,
    want_elevated: bool,
    require_outside_job: bool,
) -> bool {
    unsafe {
        let parent = OpenProcess(PROCESS_CREATE_PROCESS | PROCESS_QUERY_LIMITED_INFORMATION | READ_CONTROL, 0, host);
        if parent.is_null() {
            return false;
        }
        let mut inside = 0;
        let donor_in_job = (IsProcessInJob(parent, null_mut(), &mut inside) != 0).then_some(inside != 0);
        let mut tok: HANDLE = null_mut();
        let donor_elev = (OpenProcessToken(parent, TOKEN_QUERY, &mut tok) != 0).then(|| {
            let e = super::session::token_elevation(tok);
            CloseHandle(tok);
            e
        }).flatten();
        let started = if can_spawn_with_parent(require_outside_job, donor_in_job, want_elevated, donor_elev) {
            create_under(parent, line, app, cwd)
        } else {
            None
        };
        CloseHandle(parent);
        if let Some(pi) = &started {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        started.is_some()
    }
}

/// Starts `line` as a child of `host`, requiring `host` to be outside any job object.
pub(super) fn start_outside(host: u32, line: &str, app: bool, cwd: Option<&std::path::Path>, want_elevated: bool) -> bool {
    start_under_parent(host, line, app, cwd, want_elevated, true)
}

/// Gives the new program the access rules `parent` has. A process created under another parent or token gets that one's token,
/// but can keep the rules (integrity label, DACL) of its elevated creator: below an elevated bar it could not open itself or
/// change its own token, breaking Firefox-based sandboxes (#3373) and apps like Steam (#3966). A rule that cannot be copied
/// stays as it was: the program still starts.
pub(super) unsafe fn share_access(parent: HANDLE, pi: &PROCESS_INFORMATION) {
    unsafe {
        let copy = |from: HANDLE, to: HANDLE| {
            let what = DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
            let mut size = 0;
            GetKernelObjectSecurity(from, what, null_mut(), 0, &mut size);
            if size == 0 {
                return;
            }
            let mut rules = vec![0usize; (size as usize).div_ceil(size_of::<usize>())]; // usize: a descriptor wants alignment
            if GetKernelObjectSecurity(from, what, rules.as_mut_ptr().cast(), size, &mut size) != 0
                && SetKernelObjectSecurity(to, what, rules.as_mut_ptr().cast()) == 0
            {
                // Apply DACL and label separately so a denied WRITE_OWNER does not drop the DACL.
                SetKernelObjectSecurity(to, DACL_SECURITY_INFORMATION, rules.as_mut_ptr().cast());
                SetKernelObjectSecurity(to, LABEL_SECURITY_INFORMATION, rules.as_mut_ptr().cast());
            }
        };
        copy(parent, pi.hProcess);
        copy(parent, pi.hThread);
        let (mut from, mut to): (HANDLE, HANDLE) = (null_mut(), null_mut());
        if OpenProcessToken(parent, READ_CONTROL, &mut from) != 0 {
            if OpenProcessToken(pi.hProcess, WRITE_DAC | WRITE_OWNER, &mut to) != 0
                || OpenProcessToken(pi.hProcess, WRITE_DAC, &mut to) != 0
            {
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

            let mut results = Vec::new();
            for (label, app) in [
                ("create_under", create_under(host.hProcess, "rundll32.exe", true, None)),
                ("spawn_with_token", super::super::session::spawn_with_token(host.hProcess, low, "rundll32.exe", None)),
            ] {
                let (mut process, mut thread, mut token): (HANDLE, HANDLE, HANDLE) = (null_mut(), null_mut(), null_mut());
                if let Some(app) = &app {
                    assert_ne!(ImpersonateLoggedOnUser(low), 0);
                    process = OpenProcess(PROCESS_ALL_ACCESS, 0, app.dwProcessId);
                    thread = OpenThread(THREAD_ALL_ACCESS, 0, app.dwThreadId);
                    OpenProcessToken(process, TOKEN_ALL_ACCESS, &mut token);
                    RevertToSelf();
                    TerminateProcess(app.hProcess, 0);
                }
                let opened = [process, thread, token].map(|h| !h.is_null());
                for h in [process, thread, token].into_iter().chain(app.iter().flat_map(|a| [a.hProcess, a.hThread])) {
                    if !h.is_null() {
                        CloseHandle(h);
                    }
                }
                results.push((label, app.is_some(), opened));
            }
            TerminateProcess(host.hProcess, 0);
            for h in [host.hProcess, host.hThread, low, mine] {
                CloseHandle(h);
            }
            for (label, started, opened) in results {
                assert!(started, "{label}");
                assert_eq!(opened, [true; 3], "{label}: process, thread, token");
            }
        }
    }

    #[test]
    fn leave_job_policy_allows_elevated_relaunch_only_when_uac_is_off_and_donor_matches() {
        // Not in a closed job: never relaunch regardless of elevation or UAC setting.
        for caller_elev in [false, true] {
            for uac_off in [false, true] {
                assert!(!can_leave_job(caller_elev, uac_off, false));
            }
        }
        // In a closed job: unelevated callers always escape; elevated callers only when UAC is disabled.
        assert!(can_leave_job(false, false, true));
        assert!(can_leave_job(false, true, true));
        assert!(!can_leave_job(true, false, true));
        assert!(can_leave_job(true, true, true));

        // Donor elevation must match exactly (fail-closed on None or mismatch).
        assert!(can_spawn_under(false, Some(false)));
        assert!(!can_spawn_under(false, Some(true)));
        assert!(!can_spawn_under(false, None));
        assert!(can_spawn_under(true, Some(true)));
        assert!(!can_spawn_under(true, Some(false)));
        assert!(!can_spawn_under(true, None));

        // Requiring outside-job enforces donor_in_job == Some(false); fallback outside a closed job allows any job state.
        assert!(can_spawn_with_parent(true, Some(false), false, Some(false)));
        assert!(!can_spawn_with_parent(true, Some(true), false, Some(false)));
        assert!(!can_spawn_with_parent(true, None, false, Some(false)));
        assert!(can_spawn_with_parent(false, Some(true), false, Some(false)));
        assert!(can_spawn_with_parent(false, None, false, Some(false)));
        assert!(!can_spawn_with_parent(false, Some(true), false, Some(true)));
        assert!(!can_spawn_with_parent(false, Some(false), false, None));
    }
}
