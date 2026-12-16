//! SECURITY_ATTRIBUTES for our single-instance pipes: full control for SYSTEM, Administrators and the current
//! user only, on a protected DACL. Windows' default pipe DACL lets other local users read — harmless for the
//! capture pipe's command lines, not harmless for the quicklook pipe (it answers with file contents) or the OCR
//! one (recognized screen text). The search service's pipe carries its own `--allow` variant; this is the
//! everyone-else case, shared by the on-demand plugins.
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, LocalFree},
    Security::{
        Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW},
        GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

/// A protected DACL of `SYSTEM` + `Administrators` + this process's user, or None when the SID could not be
/// resolved (callers then fall back to the default DACL rather than refusing to start). The descriptor lives as
/// long as the process, like the pipe — never freed on purpose, the same contract as rs.exe's own `--allow` one.
pub fn for_current_user() -> Option<SECURITY_ATTRIBUTES> {
    let sid = current_user_sid()?;
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{sid})\0").encode_utf16().collect();
    let mut sd = std::ptr::null_mut();
    let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut sd, std::ptr::null_mut()) };
    if ok == 0 {
        return None; // a malformed SDDL never happens for a resolved SID; the default DACL beats not starting
    }
    Some(SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    })
}

/// The calling process's user SID as an SDDL string (`S-1-5-21-...-1001`), read from the process token.
fn current_user_sid() -> Option<String> {
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return None;
        }
        let mut len = 0u32;
        let _ = GetTokenInformation(tok, TokenUser, std::ptr::null_mut(), 0, &mut len);
        let out = if len == 0 {
            None
        } else {
            let mut buf = vec![0u8; len as usize];
            (GetTokenInformation(tok, TokenUser, buf.as_mut_ptr() as *mut _, len, &mut len) != 0).then(|| {
                let tu = &*(buf.as_ptr() as *const TOKEN_USER);
                let mut w: *mut u16 = std::ptr::null_mut();
                (ConvertSidToStringSidW(tu.User.Sid, &mut w) != 0).then(|| {
                    let mut n = 0usize;
                    while *w.add(n) != 0 {
                        n += 1;
                    }
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(w, n));
                    LocalFree(w as _); // ConvertSidToStringSidW allocates with LocalAlloc
                    s
                })
            })
        };
        CloseHandle(tok);
        out.flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile};
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};

    #[test]
    fn pipe_with_user_dacl_serves_one_client() {
        let sa = for_current_user().expect("the current user SID must resolve");
        let name: Vec<u16> = format!(r"\\.\pipe\winrust-pipesec-test-{}\0", std::process::id()).encode_utf16().collect();
        unsafe {
            let server = CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, &sa);
            assert!(server != std::ptr::null_mut() && server != INVALID_HANDLE_VALUE, "pipe creation with the DACL failed (error {})", GetLastError());

            let client_h = CreateFileW(name.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
            assert!(client_h != std::ptr::null_mut() && client_h != INVALID_HANDLE_VALUE, "a same-user client must connect through the DACL");

            // the DACL must not break the pipe's ordinary use: a byte travels server → client
            ConnectNamedPipe(server, std::ptr::null_mut()); // ERROR_PIPE_CONNECTED is fine, the byte still goes
            let msg = b"ok";
            let mut wrote = 0u32;
            assert_ne!(WriteFile(server, msg.as_ptr().cast(), msg.len() as u32, &mut wrote, std::ptr::null_mut()), 0);
            let mut buf = [0u8; 2];
            let mut got = 0u32;
            assert_ne!(ReadFile(client_h, buf.as_mut_ptr().cast(), buf.len() as u32, &mut got, std::ptr::null_mut()), 0);
            assert_eq!(&buf, b"ok");

            CloseHandle(client_h);
            CloseHandle(server);
        }
    }
}
