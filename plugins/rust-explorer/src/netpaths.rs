//! UNC addresses. A bare `\\server` is not a folder on disk: its rows are the disk shares the server offers
//! (NetShareEnum after a logon to its IPC$, which brings up the Windows login box when the server wants one),
//! like Explorer's network computer. A `\\server\share` that is not open yet connects first (WNetAddConnection3W),
//! and both wait on a worker: the server's answer and the login box never hold the window. Which paths are a
//! server, a share root or a share is pure and tested.
use super::*;

/// True for UNC (`\\server\...`) and mapped network drives (`DRIVE_REMOTE`) so UI code avoids blocking `is_dir()` calls.
pub fn is_remote_path(p: &Path) -> bool {
    let s = p.to_string_lossy();
    if s.starts_with(r"\\") { return true; }
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let root: Vec<u16> = format!("{}:\\", b[0] as char).encode_utf16().chain([0]).collect();
        return unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) } == 4 /* DRIVE_REMOTE */;
    }
    false
}

/// Server of a bare `\\server` (or `\\server\`) UNC path: no share part. Such a path lists the server's shares.
pub fn unc_server(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let rest = s.strip_prefix(r"\\")?;
    if rest.starts_with('?') || rest.starts_with('.') { return None; }
    let rest = rest.trim_end_matches('\\');
    if rest.is_empty() || rest.contains(['\\', '/']) { return None; }
    Some(rest.to_string())
}

/// Server of a `\\server\share` root (not a folder inside the share): the parent of such a root is `\\server`.
pub fn unc_root_server(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let rest = s.trim_end_matches('\\').strip_prefix(r"\\")?;
    if rest.starts_with('?') || rest.starts_with('.') { return None; }
    let (server, share) = rest.split_once('\\')?;
    if server.is_empty() || share.is_empty() || share.contains(['\\', '/']) { return None; }
    Some(server.to_string())
}

/// `\\server\share` of a UNC path (no `\\?\` or `\\.\` forms): the part Windows connects to.
pub fn unc_share(p: &Path) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    match p.components().next()? {
        Component::Prefix(pf) => match pf.kind() {
            Prefix::UNC(server, share) => {
                let share = share.to_string_lossy();
                let share = share.trim_end_matches('\\');
                if share.is_empty() { None } else { Some(PathBuf::from(format!(r"\\{}\{}", server.to_string_lossy(), share))) }
            }
            _ => None,
        },
        _ => None,
    }
}

/// Shares of `server` as rows of `\\server` (hidden and admin shares left out). None = the server did not answer.
pub fn shares_of(server: &str) -> Option<Vec<String>> {
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    use windows_sys::Win32::NetworkManagement::NetManagement::{MAX_PREFERRED_LENGTH, NetApiBufferFree};
    use windows_sys::Win32::Storage::FileSystem::{NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK, STYPE_SPECIAL};
    let name = w(&format!(r"\\{server}"));
    let mut out = Vec::new();
    let mut resume = 0u32;
    loop {
        let mut buf: *mut u8 = ptr::null_mut();
        let (mut read, mut total) = (0u32, 0u32);
        let rc = unsafe { NetShareEnum(name.as_ptr(), 1, &mut buf, MAX_PREFERRED_LENGTH, &mut read, &mut total, &mut resume) };
        if !buf.is_null() {
            if rc == 0 || rc == ERROR_MORE_DATA {
                let items = unsafe { std::slice::from_raw_parts(buf as *const SHARE_INFO_1, read as usize) };
                for it in items {
                    let ty = it.shi1_type;
                    if ty & STYPE_MASK != STYPE_DISKTREE || ty & STYPE_SPECIAL != 0 || it.shi1_netname.is_null() { continue; }
                    let n = wstr(it.shi1_netname);
                    if !n.is_empty() && !n.ends_with('$') { out.push(n); }
                }
            }
            unsafe { NetApiBufferFree(buf as _); }
        }
        if rc == 0 { break; }
        if rc != ERROR_MORE_DATA { return None; }
    }
    out.sort_by_key(|a| a.to_lowercase());
    Some(out)
}

/// Last share list seen for a server: `\\server` is listed again on reload and when going up from a share root.
static SHARES: std::sync::Mutex<Option<(String, Vec<String>)>> = std::sync::Mutex::new(None);

pub fn clear_shares() {
    if let Ok(mut g) = SHARES.lock() { *g = None; }
}

/// Cached `shares_of`: the worker has just enumerated the server when the folder is loaded.
pub fn shares_of_cached(server: &str) -> Option<Vec<String>> {
    if let Ok(g) = SHARES.lock() {
        if let Some((s, v)) = g.as_ref() {
            if s.eq_ignore_ascii_case(server) { return Some(v.clone()); }
        }
    }
    let v = shares_of(server)?;
    if let Ok(mut g) = SHARES.lock() { *g = Some((server.to_string(), v.clone())); }
    Some(v)
}

/// Connects to `\\server` (IPC$, which asks for a login when the server wants one) and lists its shares.
/// Blocks while the server answers and the login box is open: call it on a thread of its own.
pub fn net_list_shares(h: HWND, server: &str) -> Option<Vec<String>> {
    use windows_sys::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_ANY, WNetAddConnection3W};
    let mut name = w(&format!(r"\\{server}\IPC$"));
    let mut rn: NETRESOURCEW = unsafe { std::mem::zeroed() };
    rn.dwType = RESOURCETYPE_ANY;
    rn.lpRemoteName = name.as_mut_ptr();
    let rc = unsafe { WNetAddConnection3W(h as _, &rn, ptr::null(), ptr::null(), CONNECT_INTERACTIVE | CONNECT_TEMPORARY) };
    if rc != 0 && rc != ERROR_SESSION_CREDENTIAL_CONFLICT { return None; } // an older login to the server may still work
    let v = shares_of(server)?;
    if let Ok(mut g) = SHARES.lock() { *g = Some((server.to_string(), v.clone())); }
    Some(v)
}

/// Opens the share of `unc` (`\\server\share`), asking for a login when needed. Blocks while the server answers and
/// the login box is open: call it on a thread of its own. True when `unc` is a folder afterwards.
pub fn net_connect(h: HWND, unc: &Path) -> bool {
    use windows_sys::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_DISK, WNetAddConnection3W};
    let Some(share) = unc_share(unc) else { return false };
    let mut name = w(&share.to_string_lossy());
    let mut rn: NETRESOURCEW = unsafe { std::mem::zeroed() };
    rn.dwType = RESOURCETYPE_DISK;
    rn.lpRemoteName = name.as_mut_ptr();
    // deviceless connection (no drive letter): the folder opens by its UNC path
    unsafe { WNetAddConnection3W(h as _, &rn, ptr::null(), ptr::null(), CONNECT_INTERACTIVE | CONNECT_TEMPORARY); }
    unc.is_dir()
}

/// A network address: a bare server (its shares are the rows) or anything on a share.
pub fn is_unc(p: &Path) -> bool { unc_server(p).is_some() || unc_share(p).is_some() }

/// How a folder opens in the focused pane, beyond the plain load.
#[derive(Default)]
pub struct How {
    pub reselect: Vec<PathBuf>, // full paths of its files, selected once its rows are there
    pub restore: Option<(Vec<String>, i32)>, // a tab's remembered selection and top row
    pub trail: bool, // Back / Forward asked for it: the folder is not recorded on the trail again
}

/// What the worker brings back over WM_NET.
pub struct Reached {
    pub pane: usize,
    pub seq: u32, // the pane's load_gen when it asked: an answer for a pane that went elsewhere since is dropped
    pub path: PathBuf,
    pub ok: bool, // the shares were listed, or the folder is open
    pub how: How,
}

/// Opens `p` in the focused pane from the address bar, the left pane, a crumb of the address pill, Up or a row: a
/// network path connects on a worker (the server and the login box can wait) and comes back over WM_NET; everything
/// else loads right away.
pub fn open_path(h: HWND, p: PathBuf) {
    if !is_unc(&p) { load(h, p); return; }
    open_with(h, p, How::default());
}

/// The same, for a folder that comes with files to select or a tab's remembered view, or as a step of the back /
/// forward trail. False when `p` is no network address: nothing was loaded then, and the caller loads it its own way.
pub fn open_with(h: HWND, p: PathBuf, how: How) -> bool {
    if !is_unc(&p) { return false; }
    let (pane, seq) = ST.with_borrow(|st| (st.focus, st.panes[st.focus].load_gen));
    if !desk() { reading_notice(h, &p); }
    let hw = h as usize; // HWND is not Send
    std::thread::spawn(move || {
        let ok = if let Some(server) = unc_server(&p) {
            net_list_shares(hw as HWND, &server).is_some()
        } else if p.is_dir() || zipx::split_zip(&p).is_some() {
            true // open already: a folder, or a .zip browsed like one
        } else {
            net_connect(hw as HWND, &p)
        };
        let b = Box::into_raw(Box::new(Reached { pane, seq, path: p, ok, how }));
        if unsafe { PostMessageW(hw as HWND, WM_NET, b as usize, 0) } == 0 { drop(unsafe { Box::from_raw(b) }); }
    });
    true
}

/// Back / Forward along the trail to `p`: the same worker for a network address, and the folder that comes back is
/// not recorded on the trail again; anything else loads right away, with the recording held back as before.
pub fn open_from_trail(h: HWND, p: PathBuf) {
    if !is_unc(&p) {
        NAV.store(true, Relaxed);
        load(h, p);
        NAV.store(false, Relaxed);
        return;
    }
    open_with(h, p, How { trail: true, ..Default::default() });
}

/// The system "Map network drive" dialog, owned by `h`. Blocks until it is closed: call it on a thread of its own.
/// The dialog is the shell's wizard, so this thread needs COM; true when a drive was connected.
pub fn map_drive_dialog(h: HWND) -> bool {
    use windows_sys::Win32::NetworkManagement::WNet::{RESOURCETYPE_DISK, WNetConnectionDialog};
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    unsafe {
        let com = CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let ok = WNetConnectionDialog(h as _, RESOURCETYPE_DISK) == 0;
        if com { CoUninitialize(); }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::{is_unc, unc_root_server, unc_server, unc_share};
    use std::path::{Path, PathBuf};

    #[test]
    fn a_network_address_is_a_bare_server_or_anything_on_a_share() {
        for unc in [r"\\nas", r"\\nas\", r"\\192.168.1.251", r"\\nas\media", r"\\nas\media\films"] {
            assert!(is_unc(Path::new(unc)), "{unc} takes the worker: the start folder, a tab, the trail and a reload all ask the server first");
        }
        // one backslash is what a shell that eats one leaves of a UNC: no server, and no folder either
        for other in [r"\nas", r"C:\Users", r"D:", r"\\?\C:\Users", r"\\.\COM1", "", "media"] {
            assert!(!is_unc(Path::new(other)), "{other}");
        }
    }

    #[test]
    fn the_share_to_connect_to_is_the_server_and_share_of_a_unc_path() {
        let share = |s: &str| unc_share(Path::new(s));
        assert_eq!(share(r"\\nas\media"), Some(PathBuf::from(r"\\nas\media")));
        assert_eq!(share(r"\\nas\media\films\2020"), Some(PathBuf::from(r"\\nas\media")), "a folder inside: the share is what is connected");
        assert_eq!(share(r"\\NAS\Media\"), Some(PathBuf::from(r"\\NAS\Media")));
        for other in [r"C:\Users", r"D:", r"\\?\C:\Users", r"\\.\COM1", r"\\nas", "", "media", r"/nas/media"] {
            assert_eq!(share(other), None, "{other}");
        }
    }

    #[test]
    fn a_bare_server_lists_its_shares_and_a_share_root_goes_up_to_the_server() {
        assert_eq!(unc_server(Path::new(r"\\nas")), Some("nas".into()));
        assert_eq!(unc_server(Path::new(r"\\192.168.31.248")), Some("192.168.31.248".into()));
        assert_eq!(unc_server(Path::new(r"\\nas\")), Some("nas".into()));
        for other in [r"\\nas\media", r"\\nas\media\films", r"C:\Users", r"\\?\UNC\nas\media", r"\\.\pipe\x", r"\\", "", r"/nas"] {
            assert_eq!(unc_server(Path::new(other)), None, "{other}");
        }
        assert_eq!(unc_root_server(Path::new(r"\\nas\media")), Some("nas".into()));
        assert_eq!(unc_root_server(Path::new(r"\\nas\media\")), Some("nas".into()));
        for other in [r"\\nas", r"\\nas\media\films", r"C:\Users", r"\\?\UNC\nas\media", ""] {
            assert_eq!(unc_root_server(Path::new(other)), None, "{other}");
        }
    }
}
