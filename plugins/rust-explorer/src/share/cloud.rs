//! The share window of the program that syncs the files (OneDrive, …): the program registers a handler for it. OneDrive's takes no folders.
use std::{ffi::c_void, path::{Path, PathBuf}, sync::OnceLock};
use windows::{
    Win32::{
        Foundation::HWND as WinHwnd,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::{Shell::{IExplorerCommand, IShellItemArray, SHCreateShellItemArrayFromDataObject}, WindowsAndMessaging::SetForegroundWindow},
    },
    core::GUID,
};
use windows_sys::{Win32::{Foundation::HWND, System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW}}, w};
use winrust_common::reg;
use crate::sh;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cloud {
    pub name: String,
    handler: u128,
}

/// The program that syncs all of `paths`, if it can share and is running. The disk is only asked about registered folders.
pub(super) fn detect(paths: &[PathBuf]) -> Option<Cloud> {
    const KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager";
    let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_lowercase()).collect();
    reg::subkeys(KEY).iter().find_map(|id| {
        let roots = reg::values(&format!(r"{KEY}\{id}\UserSyncRoots"));
        let root = roots.iter().filter_map(|(_, ty, v)| reg::text(*ty, v)).find(|r| inside(r, &paths))?;
        let handler = clsid(&reg::get_text(&format!(r"{KEY}\{id}"), "ShareHandler")?)?;
        Some(Cloud { name: running(Path::new(&root))?, handler })
    })
}

/// Whether all of `paths` (in lower case) are in the folder `root`; the folder itself cannot be shared.
fn inside(root: &str, paths: &[String]) -> bool {
    let root = format!(r"{}\", root.trim_end_matches('\\').to_lowercase());
    !paths.is_empty() && paths.iter().all(|p| p.len() > root.len() && p.starts_with(&root))
}

fn clsid(text: &str) -> Option<u128> {
    let hex = text.trim().strip_prefix('{')?.strip_suffix('}')?.replace('-', "");
    (hex.len() == 32).then(|| u128::from_str_radix(&hex, 16).ok())?
}

/// The name of the program that syncs `root`, while it runs: a closed one has no window to show.
fn running(root: &Path) -> Option<String> {
    type Info = unsafe extern "system" fn(*const u16, i32, *mut c_void, u32, *mut u32) -> i32; // CfGetSyncRootInfoByPath
    static INFO: OnceLock<Option<Info>> = OnceLock::new();
    let info = (*INFO.get_or_init(|| unsafe {
        let dll = LoadLibraryExW(w!("cldapi.dll"), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32); // not in every Windows 10
        if dll.is_null() { return None; }
        GetProcAddress(dll, c"CfGetSyncRootInfoByPath".as_ptr().cast()).map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Info>(f))
    }))?;
    let mut provider = [0u32; 257]; // CF_SYNC_ROOT_PROVIDER_INFO: the status, then its name and version, 256 characters each
    let ok = unsafe { info(crate::w(&root.to_string_lossy()).as_ptr(), 2 /* CF_SYNC_ROOT_INFO_PROVIDER */, provider.as_mut_ptr().cast(), size_of_val(&provider) as u32, &mut 0) } >= 0;
    if ok { parse(&provider) } else { None }
}

/// None when the program was closed (0) or killed (0xC0000001).
fn parse(provider: &[u32; 257]) -> Option<String> {
    if matches!(provider[0], 0 | 0xC000_0001) { return None; }
    let name: Vec<u16> = provider[1..129].iter().flat_map(|v| [*v as u16, (*v >> 16) as u16]).take_while(|c| *c != 0).collect();
    (!name.is_empty()).then(|| String::from_utf16_lossy(&name))
}

pub(super) fn show(h: HWND, cloud: &Cloud, paths: &[PathBuf]) -> Result<(), String> {
    let open = || unsafe {
        let items: IShellItemArray = SHCreateShellItemArrayFromDataObject(&sh::data_object_for(h, paths)?)?;
        let command: IExplorerCommand = CoCreateInstance(&GUID::from_u128(cloud.handler), None, CLSCTX_INPROC_SERVER)?;
        let _ = SetForegroundWindow(WinHwnd(h));
        command.Invoke(&items, None)
    };
    open().map_err(|e: windows::core::Error| e.message())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_inside_one_synced_folder_can_be_shared() {
        let inside = |root: &str, paths: &[&str]| inside(root, &paths.iter().map(|p| p.to_lowercase()).collect::<Vec<_>>());
        assert!(inside(r"C:\Users\Me\OneDrive", &[r"c:\users\me\onedrive\a.txt", r"C:\Users\Me\OneDrive\b\c"]));
        assert!(inside(r"D:\Dropbox\", &[r"D:\Dropbox\a"]));
        assert!(!inside(r"C:\Users\Me\OneDrive", &[r"C:\Users\Me\OneDrive\a.txt", r"C:\a.txt"]));
        for p in [r"C:\Users\Me\OneDrive", r"C:\Users\Me\OneDrive\", r"C:\Users\Me\OneDrive - Work\a.txt"] { assert!(!inside(r"C:\Users\Me\OneDrive", &[p]), "{p}"); }
        assert!(!inside(r"C:\Users\Me\OneDrive", &[]));
    }

    #[test]
    fn reads_the_registered_handler() {
        assert_eq!(clsid("{20894375-46AE-46E2-BAFD-CB38975CDCE6}"), Some(0x20894375_46AE_46E2_BAFD_CB38975CDCE6));
        for bad in ["", "{}", "20894375-46AE-46E2-BAFD-CB38975CDCE6", "{20894375-46AE-46E2-BAFD-CB38975CDCEX}"] { assert_eq!(clsid(bad), None, "{bad}"); }
    }

    #[test]
    fn offers_the_program_only_while_it_runs() {
        let mut provider = [0u32; 257];
        for (i, c) in "Cloud".encode_utf16().enumerate() { provider[1 + i / 2] |= u32::from(c) << (16 * (i % 2)); }
        for status in [0, 0xC000_0001] { provider[0] = status; assert_eq!(parse(&provider), None); }
        provider[0] = 1;
        assert_eq!(parse(&provider).as_deref(), Some("Cloud"));
        assert_eq!(running(&std::env::temp_dir()), None);
    }
}
