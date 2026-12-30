use std::{cell::RefCell, ffi::c_void, path::{Path, PathBuf}};
use windows::{core::*, Win32::{Foundation::*, System::Com::*, UI::{Shell::{Common::ITEMIDLIST, *}, WindowsAndMessaging::SW_SHOWNORMAL}}};

// ---------- phones, cameras and other portable (MTP) devices ----------
// They are not drives: Windows shows them under This PC through the shell. Their folders get readable paths here
// ("Portable devices\Nothing Phone\Internal storage\DCIM"), mapped to the shell's own items. Their parsing names do not survive
// SHCreateItemFromParsingName on some phones: the storage folder then never opened (#319).

pub const PORTABLE: &str = "Portable devices";

/// A connected portable (MTP/WPD) device shown in the Devices sidebar section and This PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableDevice {
    pub name: String,
    pub path: PathBuf,
    pub icon: i32,
}

thread_local! {
    pub(super) static ITEMS: RefCell<std::collections::HashMap<PathBuf, IShellItem>> = RefCell::new(std::collections::HashMap::new());
}

pub fn is_portable(p: &PathBuf) -> bool { p.starts_with(PORTABLE) }

/// Resolve Paste after the menu closes. A portable item is a Shell object, not a directory on disk.
pub fn paste_target<'a>(dir: &'a Path, paths: &'a [PathBuf]) -> Result<&'a Path> {
    use windows::Win32::System::SystemServices::SFGAO_FOLDER;
    let [p] = paths else { return Ok(dir) };
    let folder = if is_portable(p) {
        // The cache is keyed by display path. Two sibling rows can share it; neither can safely be picked by name.
        let name = p.strip_prefix(dir).ok();
        let count = crate::ST.with_borrow(|st| if st.dir != dir { 0 } else {
            st.rows.iter().filter(|r| !r.hdr && Some(Path::new(&r.name)) == name).take(2).count()
        });
        if count != 1 { return Err((if count == 0 { ERROR_NOT_FOUND } else { ERROR_DUP_NAME }).to_hresult().into()); }
        let it = ITEMS.with_borrow(|m| m.get(p).cloned()).ok_or_else(|| Error::from(ERROR_NOT_FOUND.to_hresult()))?;
        unsafe { it.GetAttributes(SFGAO_FOLDER)? }.0 & SFGAO_FOLDER.0 != 0
    } else { p.is_dir() };
    Ok(if folder { p } else { dir })
}

#[test]
fn portable_paste_uses_the_shell_item_at_selection() {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    unsafe { OleInitialize(None).unwrap() };
    let dir = PathBuf::from(PORTABLE).join("Synthetic paste target");
    let exe = std::env::current_exe().unwrap();
    crate::ST.with_borrow_mut(|st| {
        st.dir = dir.clone();
        st.rows = ["folder", "file"].map(|name| crate::row(name.into(), None)).into();
    });
    for (name, real, folder) in [("folder", exe.parent().unwrap(), true), ("file", exe.as_path(), false)] {
        let key = dir.join(name);
        let object = super::fileop::item(&real.to_owned()).unwrap();
        ITEMS.with_borrow_mut(|m| assert!(m.insert(key.clone(), object).is_none()));
        let target = paste_target(&dir, std::slice::from_ref(&key));
        if folder {
            crate::ST.with_borrow_mut(|st| st.rows.push(crate::row(name.into(), None)));
            assert_eq!(paste_target(&dir, std::slice::from_ref(&key)).unwrap_err().code(), ERROR_DUP_NAME.to_hresult());
            drop(crate::ST.with_borrow_mut(|st| st.rows.pop()));
        }
        drop(ITEMS.with_borrow_mut(|m| m.remove(&key)));
        assert_eq!(target.unwrap(), if folder { &key } else { &dir });
        assert_eq!(paste_target(&dir, std::slice::from_ref(&key)).unwrap_err().code(), ERROR_NOT_FOUND.to_hresult());
    }
    crate::ST.with_borrow_mut(|st| { st.rows.clear(); st.dir.clear(); });
    unsafe { OleUninitialize() };
}

pub(super) unsafe fn name_of(it: &IShellItem, sigdn: SIGDN) -> Option<String> {
    unsafe {
        let p = it.GetDisplayName(sigdn).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

/// None when the folder cannot be opened (the device is gone).
unsafe fn children(parent: &IShellItem) -> Option<Vec<IShellItem>> { unsafe {
    collect_children(|| parent.BindToHandler(None, &BHID_EnumItems).ok(),
                     |en: &mut IEnumShellItems, buf, n| en.Next(buf, Some(n)).is_ok())
} }

fn collect_children<E, T>(mut open: impl FnMut() -> Option<E>, mut next: impl FnMut(&mut E, &mut [Option<T>], &mut u32) -> bool) -> Option<Vec<T>> {
    let mut en = open()?;
    let mut out = vec![];
    let mut width = 32;
    loop {
        let mut buf = [const { None }; 32];
        let mut n = 0;
        if !next(&mut en, &mut buf[..width], &mut n) {
            if width == 1 { break; }
            let Some(fresh) = open() else { break };
            // A failed batch can advance the cursor: retry single items from the beginning, never splice two listings.
            en = fresh; width = 1; out.clear(); continue;
        }
        if n == 0 { break; }
        out.extend(buf.into_iter().take(n as usize).flatten()); // include the final partial batch (S_FALSE)
    }
    Some(out)
}

#[test]
fn shell_enumeration_keeps_partial_batches_and_restarts_on_failure() {
    for fail_at in [None, Some(1), Some(2)] {
        let mut calls = 0;
        let out = collect_children(|| Some(0..65), |input, buf, n| {
            calls += 1;
            if Some(calls) == fail_at { input.next(); return false; } // the failing batch consumed an item
            for (slot, item) in buf.iter_mut().zip(input) { *slot = Some(item); *n += 1; }
            true
        }).unwrap();
        assert_eq!(out, (0..65).collect::<Vec<_>>());
        assert_eq!(calls, fail_at.map_or(4, |failed| failed + 66));
    }
}

unsafe fn item_icon(it: &IShellItem) -> i32 {
    let Ok(pidl) = (unsafe { SHGetIDListFromObject(it) }) else { return -1; };
    let mut fi: windows_sys::Win32::UI::Shell::SHFILEINFOW = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        windows_sys::Win32::UI::Shell::SHGetFileInfoW(
            pidl as *const u16, 0, &mut fi, size_of::<windows_sys::Win32::UI::Shell::SHFILEINFOW>() as u32,
            windows_sys::Win32::UI::Shell::SHGFI_PIDL
                | windows_sys::Win32::UI::Shell::SHGFI_SYSICONINDEX
                | windows_sys::Win32::UI::Shell::SHGFI_SMALLICON,
        )
    };
    unsafe { CoTaskMemFree(Some(pidl as *const c_void)) };
    if ok != 0 { fi.iIcon } else { -1 }
}

/// Connected portable (MTP/WPD) devices under This PC, returned with their marshaled PIDLs.
/// Does not touch thread-local `ITEMS`, so it is safe on any STA thread.
unsafe fn enumerate_portable_devices() -> (Vec<PortableDevice>, Vec<(PathBuf, PortablePidl)>) {
    unsafe {
        let Ok(pc) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, None) else {
            return (vec![], vec![]);
        };
        let mut devices = Vec::new();
        let mut pidls = Vec::new();
        for it in children(&pc).unwrap_or_default() {
            use windows::Win32::System::SystemServices::{SFGAO_FILESYSANCESTOR, SFGAO_FILESYSTEM, SFGAO_FOLDER};
            let Ok(a) = it.GetAttributes(SFGAO_FOLDER | SFGAO_FILESYSTEM | SFGAO_FILESYSANCESTOR) else { continue };
            // drives and known folders carry a file-system path or contain one; a device has neither
            if a.0 & SFGAO_FOLDER.0 == 0 || a.0 & (SFGAO_FILESYSTEM.0 | SFGAO_FILESYSANCESTOR.0) != 0 { continue; }
            let Some(parse) = name_of(&it, SIGDN_DESKTOPABSOLUTEPARSING) else { continue };
            if !parse.contains(r"\\?\") { continue; } // device paths (\\?\usb#..., \\?\swd#wpdbusenum#...), not shell folders like Network
            let Some(shown) = name_of(&it, SIGDN_NORMALDISPLAY) else { continue };
            let path = PathBuf::from(PORTABLE).join(&shown);
            let icon = item_icon(&it);
            if let Ok(pidl) = SHGetIDListFromObject(&it) {
                pidls.push((path.clone(), PortablePidl(pidl)));
            }
            devices.push(PortableDevice { name: shown, path, icon });
        }
        (devices, pidls)
    }
}

/// Result of a background portable-device scan: connected devices and their marshaled PIDLs.
pub type PortableScan = (Vec<PortableDevice>, Vec<(PathBuf, PortablePidl)>);

/// Connected portable (MTP/WPD) devices under This PC with their display names, virtual paths and Shell icon indices.
fn portable_device_list() -> Vec<PortableDevice> {
    let (devices, pidls) = unsafe { enumerate_portable_devices() };
    hydrate_portable_items(pidls, Some(&devices));
    devices
}

/// Enumerates connected portable devices on a background STA worker thread and delivers the result to `send`
/// while OLE is still initialized so any unposted PIDLs drop before `OleUninitialize`.
pub fn fetch_portable_devices(send: impl FnOnce(Option<PortableScan>)) {
    let Ok(_ole) = StaOleGuard::init() else {
        send(None);
        return;
    };
    send(Some(unsafe { enumerate_portable_devices() }));
}


/// The devices under This PC that are not drives (no file-system path): phones, cameras, media players.
pub fn portable_devices() -> Vec<String> {
    portable_device_list().into_iter().map(|d| d.name).collect()
}

const PKEY_SIZE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac), pid: 12 }; // System.Size

unsafe fn item_size(it: &IShellItem) -> Option<u64> {
    let it2: IShellItem2 = it.cast().ok()?;
    unsafe { it2.GetUInt64(&PKEY_SIZE).ok() }
}

/// The rows of a portable-device folder: (name, is folder, size in bytes when reported). None when the device is gone.
pub fn portable_rows(dir: &PathBuf) -> Option<Vec<(String, bool, Option<u64>)>> {
    if dir.as_os_str() == PORTABLE {
        return Some(portable_devices().into_iter().map(|n| (n, true, None)).collect());
    }
    let it = ITEMS.with_borrow(|m| m.get(dir).cloned()).or_else(|| { portable_devices(); ITEMS.with_borrow(|m| m.get(dir).cloned()) })?;
    unsafe {
        Some(children(&it)?.iter().filter_map(|c| {
            let shown = name_of(c, SIGDN_NORMALDISPLAY)?;
            use windows::Win32::System::SystemServices::SFGAO_FOLDER;
            let folder = c.GetAttributes(SFGAO_FOLDER).is_ok_and(|a| a.0 & SFGAO_FOLDER.0 != 0);
            let size = if folder { None } else { item_size(c) };
            ITEMS.with_borrow_mut(|m| m.insert(dir.join(&shown), c.clone()));
            Some((shown, folder, size))
        }).collect())
    }
}

#[test]
fn item_size_reads_system_size_for_files() {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    unsafe { OleInitialize(None).unwrap() };
    let path = std::env::temp_dir().join(format!("winrust-portable-size-{}.bin", std::process::id()));
    std::fs::write(&path, [0u8; 345]).unwrap();
    let got = super::fileop::item(&path).ok().and_then(|it| unsafe { item_size(&it) });
    let _ = std::fs::remove_file(&path);
    unsafe { OleUninitialize() };
    assert_eq!(got, Some(345));
}

#[test]
fn portable_worker_marshals_and_rehydrates_folder_entries() {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    unsafe { OleInitialize(None).unwrap() };
    let root = std::env::temp_dir().join(format!("winrust-portable-worker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("clip.bin"), [1u8; 42]).unwrap();

    let vdir = PathBuf::from(PORTABLE).join("TestPhone").join("Internal");
    let obj = super::fileop::item(&root).unwrap();
    ITEMS.with_borrow_mut(|m| { m.insert(vdir.clone(), obj); });

    assert!(marshal_portable_dir(&root).is_none());
    assert!(marshal_portable_dir(&PathBuf::from(PORTABLE)).is_none());
    let pidl = marshal_portable_dir(&vdir).expect("cached portable dir marshals to PIDL");

    let dir_clone = vdir.clone();
    let listing = std::thread::spawn(move || portable_rows_worker(&dir_clone, Some(pidl)))
        .join().unwrap().expect("worker enumerates folder");
    assert_eq!(listing.rows.len(), 2);
    assert!(listing.rows.iter().any(|(n, d, _)| n == "sub" && *d));
    assert!(listing.rows.iter().any(|(n, d, sz)| n == "clip.bin" && !*d && *sz == Some(42)));

    hydrate_portable_items(listing.items, None);
    assert!(ITEMS.with_borrow(|m| m.contains_key(&vdir.join("clip.bin"))));
    ITEMS.with_borrow_mut(|m| { m.retain(|k, _| !k.starts_with(&vdir)); });
    let _ = std::fs::remove_dir_all(&root);
    unsafe { OleUninitialize() };
}

/// Result of reading a portable (MTP) folder on a background STA worker.
pub struct PortableListing {
    pub rows: Vec<(String, bool, Option<u64>)>,
    pub items: Vec<(PathBuf, PortablePidl)>,
    pub devices: Option<Vec<PortableDevice>>,
}

struct StaOleGuard;
impl StaOleGuard {
    fn init() -> Result<Self> {
        unsafe { windows::Win32::System::Ole::OleInitialize(None)? };
        Ok(Self)
    }
}
impl Drop for StaOleGuard {
    fn drop(&mut self) {
        unsafe { windows::Win32::System::Ole::OleUninitialize() };
    }
}

/// Captures the UI-thread PIDL for a portable folder so a background STA worker can enumerate it.
pub fn marshal_portable_dir(dir: &PathBuf) -> Option<PortablePidl> {
    if !is_portable(dir) || dir.as_os_str() == PORTABLE { return None; }
    let it = ITEMS.with_borrow(|m| m.get(dir).cloned())?;
    unsafe { SHGetIDListFromObject(&it).ok().map(PortablePidl) }
}

/// Rehydrates PIDLs collected on a background STA worker into the calling UI thread's `ITEMS` map.
pub fn hydrate_portable_items(items: Vec<(PathBuf, PortablePidl)>, devices: Option<&[PortableDevice]>) {
    ITEMS.with_borrow_mut(|m| {
        for (path, pidl) in items {
            if let Ok(item) = unsafe { SHCreateItemFromIDList::<IShellItem>(pidl.0) } {
                m.insert(path, item);
            }
        }
        if let Some(devices) = devices {
            m.retain(|k, _| !k.starts_with(PORTABLE) || devices.iter().any(|d| k.starts_with(&d.path)));
        }
    });
}

/// Enumerates a portable (MTP) folder on a background STA worker without touching UI-thread TLS.
pub fn portable_rows_worker(dir: &PathBuf, pidl: Option<PortablePidl>) -> Option<PortableListing> {
    let _ole = StaOleGuard::init().ok()?;
    unsafe {
        if dir.as_os_str() == PORTABLE {
            drop(pidl);
            let (devices, items) = enumerate_portable_devices();
            let rows = devices.iter().map(|d| (d.name.clone(), true, None)).collect();
            return Some(PortableListing { rows, items, devices: Some(devices) });
        }
        let (target, mut items, devices) = match pidl.and_then(|p| SHCreateItemFromIDList::<IShellItem>(p.0).ok()) {
            Some(it) => (it, Vec::new(), None),
            None => {
                let (devices, mut dev_items) = enumerate_portable_devices();
                let (mut cur_path, mut cur) = dev_items.iter()
                    .find(|(p, _)| dir.starts_with(p))
                    .and_then(|(p, pidl)| SHCreateItemFromIDList::<IShellItem>(pidl.0).ok().map(|it| (p.clone(), it)))?;
                if let Ok(rel) = dir.strip_prefix(&cur_path) {
                    for comp in rel.components() {
                        let want = comp.as_os_str();
                        let next = children(&cur)?.into_iter().find(|c| {
                            name_of(c, SIGDN_NORMALDISPLAY).is_some_and(|n| std::ffi::OsStr::new(&n) == want)
                        })?;
                        cur_path = cur_path.join(want);
                        if let Ok(child_pidl) = SHGetIDListFromObject(&next) {
                            dev_items.push((cur_path.clone(), PortablePidl(child_pidl)));
                        }
                        cur = next;
                    }
                }
                (cur, dev_items, Some(devices))
            }
        };
        let mut rows = Vec::new();
        for c in children(&target)? {
            let Some(shown) = name_of(&c, SIGDN_NORMALDISPLAY) else { continue };
            use windows::Win32::System::SystemServices::SFGAO_FOLDER;
            let folder = c.GetAttributes(SFGAO_FOLDER).is_ok_and(|a| a.0 & SFGAO_FOLDER.0 != 0);
            let size = if folder { None } else { item_size(&c) };
            if let Ok(child_pidl) = SHGetIDListFromObject(&c) {
                items.push((dir.join(&shown), PortablePidl(child_pidl)));
            }
            rows.push((shown, folder, size));
        }
        Some(PortableListing { rows, items, devices })
    }
}

/// Apartment-agnostic shell item identifier for marshaling cached portable (MTP) items to a background STA worker.
pub struct PortablePidl(*mut ITEMIDLIST);
unsafe impl Send for PortablePidl {}
impl Drop for PortablePidl {
    fn drop(&mut self) {
        if !self.0.is_null() { unsafe { CoTaskMemFree(Some(self.0 as *const c_void)) }; }
    }
}

/// Captures PIDLs on the UI thread for any portable paths in `paths` or `dest` so a background STA worker can bind them.
pub fn marshal_portable(paths: &[PathBuf], dest: &PathBuf) -> Vec<(PathBuf, PortablePidl)> {
    let mut out = Vec::new();
    for p in paths.iter().chain(std::iter::once(dest)) {
        if !is_portable(p) || out.iter().any(|(seen, _)| seen == p) { continue; }
        let Some(it) = ITEMS.with_borrow(|m| m.get(p).cloned()) else { continue };
        if let Ok(pidl) = unsafe { SHGetIDListFromObject(&it) } {
            out.push((p.clone(), PortablePidl(pidl)));
        }
    }
    out
}

/// Keeps worker-thread `IShellItem` entries alive for the duration of a background transfer and drops them before `OleUninitialize`.
pub struct PortableScope(Vec<PathBuf>);
impl Drop for PortableScope {
    fn drop(&mut self) {
        ITEMS.with_borrow_mut(|m| {
            for p in &self.0 { m.remove(p); }
        });
    }
}

/// Registers marshaled portable PIDLs in the calling STA thread's `ITEMS` map.
pub fn enter_portable(pidls: Vec<(PathBuf, PortablePidl)>) -> PortableScope {
    let mut keys = Vec::with_capacity(pidls.len());
    for (path, pidl) in pidls {
        if let Ok(item) = unsafe { SHCreateItemFromIDList::<IShellItem>(pidl.0) } {
            ITEMS.with_borrow_mut(|m| { m.insert(path.clone(), item); });
            keys.push(path);
        }
    }
    PortableScope(keys)
}

/// Opens the Windows Shell Properties dialog for a portable (MTP) device or item.
pub fn portable_properties(h: *mut c_void, p: &PathBuf) -> Result<()> {
    let it = ITEMS.with_borrow(|m| m.get(p).cloned())
        .or_else(|| { portable_device_list(); ITEMS.with_borrow(|m| m.get(p).cloned()) })
        .ok_or_else(Error::empty)?;
    unsafe {
        let pidl = SHGetIDListFromObject(&it)?;
        let mut ei = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST,
            hwnd: HWND(h),
            lpVerb: w!("properties"),
            lpIDList: pidl as *mut c_void,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let r = ShellExecuteExW(&mut ei);
        CoTaskMemFree(Some(pidl as *const c_void));
        r
    }
}

/// Opens a file on a device with its default app (the shell copies it out first, as Explorer does).
pub fn open_portable(h: *mut c_void, p: &PathBuf) -> Result<()> {
    let it = ITEMS.with_borrow(|m| m.get(p).cloned()).ok_or(Error::empty())?;
    unsafe {
        let pidl = SHGetIDListFromObject(&it)?;
        let mut ei = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_IDLIST, hwnd: HWND(h), lpIDList: pidl as *mut c_void, nShow: SW_SHOWNORMAL.0, ..Default::default() };
        let r = ShellExecuteExW(&mut ei);
        CoTaskMemFree(Some(pidl as *const c_void));
        r
    }
}

