//! Work in the signed-in user's own folders, done with that user's rights.
use super::session::{session_donors, token_elevation, token_profile_dir};
use std::{path::PathBuf, sync::OnceLock};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Security::{ImpersonateLoggedOnUser, RevertToSelf, TOKEN_DUPLICATE, TOKEN_QUERY},
    System::{
        RemoteDesktop::{WTSGetActiveConsoleSessionId, WTSQueryUserToken},
        Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

struct Token(HANDLE);

// SAFETY: a handle is the process's, any thread may use it
unsafe impl Send for Token {}
unsafe impl Sync for Token {}

impl Drop for Token {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// The desktop's token of this session, one that is not elevated first. The update task (SYSTEM) has no desktop: there it is
/// the user at the console.
fn user_token() -> Option<Token> {
    let open = |pid| unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let mut tok = std::ptr::null_mut();
        let got = OpenProcessToken(p, TOKEN_DUPLICATE | TOKEN_QUERY, &mut tok) != 0;
        CloseHandle(p);
        got.then_some(Token(tok))
    };
    let mut elevated = None; // UAC is off: the desktop is elevated as well
    for tok in session_donors().into_iter().filter_map(open) {
        if token_elevation(tok.0) == Some(false) {
            return Some(tok);
        }
        elevated = elevated.or(Some(tok));
    }
    elevated.or_else(|| unsafe {
        let mut tok = std::ptr::null_mut();
        (WTSQueryUserToken(WTSGetActiveConsoleSessionId(), &mut tok) != 0).then_some(Token(tok))
    })
}

/// The profile folder of the user `as_user` works for. None: nobody is signed in.
pub fn user_profile() -> Option<PathBuf> {
    let dir = token_profile_dir(user_token()?.0)?;
    Some(PathBuf::from(String::from_utf16_lossy(&dir[..dir.len() - 1])))
}

/// Runs `f` on this thread with the rights of the signed-in user, for files in their profile. They can put a junction there that
/// leads to a system folder: done with the installer's rights, the write or the delete would go through it. `f` starts no
/// threads (they would have the full rights again). None: nobody is signed in, `f` was not run.
pub fn as_user<T>(f: impl FnOnce() -> T) -> Option<T> {
    with_token(&user_token()?, f)
}

fn with_token<T>(tok: &Token, f: impl FnOnce() -> T) -> Option<T> {
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            if unsafe { RevertToSelf() } == 0 {
                std::process::abort(); // Windows' advice: do not go on under the wrong account
            }
        }
    }
    if unsafe { ImpersonateLoggedOnUser(tok.0) } == 0 {
        return None;
    }
    let _back = Back;
    Some(f())
}

/// `as_user` for a program that may also run with normal rights: those are the user's already. None: elevated and nobody is
/// signed in, `f` was not run. Files only, no COM in `f`: under the user's token COM may take a class from their HKCU, and
/// that DLL would be loaded into the elevated process.
pub fn with_user_rights<T>(f: impl FnOnce() -> T) -> Option<T> {
    if super::elevated() { with_kept_token(f) } else { Some(f()) }
}

/// Looking for the token takes milliseconds, and the bar may write a hundred files in a row: a normal one is kept for good
/// (the program ends with the session). An elevated one is not: the real desktop may still be starting.
fn with_kept_token<T>(f: impl FnOnce() -> T) -> Option<T> {
    static KEPT: OnceLock<Token> = OnceLock::new();
    if let Some(tok) = KEPT.get() {
        return with_token(tok, f);
    }
    let tok = user_token()?;
    if token_elevation(tok.0) == Some(false) { with_token(KEPT.get_or_init(|| tok), f) } else { with_token(&tok, f) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

    fn impersonating() -> bool {
        let mut tok = std::ptr::null_mut();
        let yes = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut tok) } != 0;
        if yes {
            unsafe { CloseHandle(tok) };
        }
        yes
    }

    #[test]
    fn an_elevated_program_drops_its_rights_and_a_normal_one_just_runs() {
        let elevated = super::super::elevated();
        match with_user_rights(impersonating) {
            Some(borrowed) => assert_eq!(borrowed, elevated),
            None => assert!(elevated, "only an elevated program without a desktop may refuse"),
        }
        assert!(!impersonating());
    }

    #[test]
    fn the_users_rights_last_only_for_the_call() {
        // a build server may have no desktop: then nothing runs
        if let Some(profile) = user_profile() {
            assert!(profile.is_dir());
            assert_eq!(as_user(|| (impersonating(), profile.read_dir().is_ok())), Some((true, true)));
        }
        assert!(!impersonating());
        for _ in 0..2 {
            assert_ne!(with_kept_token(impersonating), Some(false), "the kept token works again");
            assert!(!impersonating());
        }
        let _ = std::panic::catch_unwind(|| as_user(|| panic!("in the middle")));
        assert!(!impersonating(), "after a panic too");
    }
}
