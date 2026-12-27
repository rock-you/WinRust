//! Shell integration through COM (windows crate): file operations, context menu, drag and drop.
use std::{cell::RefCell, ffi::c_void, os::windows::ffi::OsStrExt, path::{Path, PathBuf}};
use windows::{core::*, Win32::{Foundation::*, System::{Com::*, DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW}, Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock}, Ole::*, SystemServices::MODIFIERKEYS_FLAGS}, UI::{Shell::{Common::ITEMIDLIST, *}, WindowsAndMessaging::*}}};

#[derive(Clone, Copy)]
pub enum Op { Copy, Move, Delete, Erase } // Delete: into the bin. Erase: for good, the shell asks first

/// [user Desktop, public Desktop] (the user one may be redirected, e.g. to OneDrive).
pub fn desktop_dirs() -> Vec<PathBuf> {
    [&FOLDERID_Desktop, &FOLDERID_PublicDesktop].iter().filter_map(|id| unsafe {
        let p = SHGetKnownFolderPath(*id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }).collect()
}

/// A known folder where Windows says it is (it may be moved to another drive).
pub fn known_dir(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

pub fn init() { unsafe { let _ = OleInitialize(None); } }

// ---------- phones, cameras and other portable (MTP) devices ----------
// They are not drives: Windows shows them under This PC through the shell. Their folders get readable paths here
// ("Portable devices\Nothing Phone\Internal storage\DCIM"), mapped to the shell's own items. Their parsing names do not survive
// SHCreateItemFromParsingName on some phones: the storage folder then never opened (#319).

pub const PORTABLE: &str = "Portable devices";

thread_local! {
    static ITEMS: RefCell<std::collections::HashMap<PathBuf, IShellItem>> = RefCell::new(std::collections::HashMap::new());
}

pub fn is_portable(p: &PathBuf) -> bool { p.starts_with(PORTABLE) }

unsafe fn name_of(it: &IShellItem, sigdn: SIGDN) -> Option<String> {
    unsafe {
        let p = it.GetDisplayName(sigdn).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

/// None when the folder cannot be opened (the device is gone).
unsafe fn children(parent: &IShellItem) -> Option<Vec<IShellItem>> { unsafe {
    let mut out = vec![];
    let en: IEnumShellItems = parent.BindToHandler(None, &BHID_EnumItems).ok()?;
    loop {
        let mut got = [None];
        let mut n = 0;
        if en.Next(&mut got, Some(&mut n)).is_err() || n == 0 { break; }
        if let Some(it) = got[0].take() { out.push(it); }
    }
    Some(out)
} }

/// The devices under This PC that are not drives (no file-system path): phones, cameras, media players.
pub fn portable_devices() -> Vec<String> {
    unsafe {
        let Ok(pc) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, None) else { return vec![] };
        children(&pc).unwrap_or_default().iter().filter_map(|it| {
            use windows::Win32::System::SystemServices::{SFGAO_FILESYSANCESTOR, SFGAO_FILESYSTEM, SFGAO_FOLDER};
            let a = it.GetAttributes(SFGAO_FOLDER | SFGAO_FILESYSTEM | SFGAO_FILESYSANCESTOR).ok()?.0;
            // drives and known folders carry a file-system path or contain one; a device has neither
            if a & SFGAO_FOLDER.0 == 0 || a & (SFGAO_FILESYSTEM.0 | SFGAO_FILESYSANCESTOR.0) != 0 { return None; }
            let parse = name_of(it, SIGDN_DESKTOPABSOLUTEPARSING)?;
            if !parse.contains(r"\\?\") { return None; } // device paths (\\?\usb#..., \\?\swd#wpdbusenum#...), not shell folders like Network
            let shown = name_of(it, SIGDN_NORMALDISPLAY)?;
            ITEMS.with_borrow_mut(|m| m.insert(PathBuf::from(PORTABLE).join(&shown), it.clone()));
            Some(shown)
        }).collect()
    }
}

/// The rows of a portable-device folder: (name, is folder). None when the device is gone.
pub fn portable_rows(dir: &PathBuf) -> Option<Vec<(String, bool)>> {
    if dir.as_os_str() == PORTABLE {
        return Some(portable_devices().into_iter().map(|n| (n, true)).collect());
    }
    let it = ITEMS.with_borrow(|m| m.get(dir).cloned()).or_else(|| { portable_devices(); ITEMS.with_borrow(|m| m.get(dir).cloned()) })?;
    unsafe {
        Some(children(&it)?.iter().filter_map(|c| {
            let shown = name_of(c, SIGDN_NORMALDISPLAY)?;
            use windows::Win32::System::SystemServices::SFGAO_FOLDER;
            let folder = c.GetAttributes(SFGAO_FOLDER).is_ok_and(|a| a.0 & SFGAO_FOLDER.0 != 0);
            ITEMS.with_borrow_mut(|m| m.insert(dir.join(&shown), c.clone()));
            Some((shown, folder))
        }).collect())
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

fn wide(p: &PathBuf) -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() }

/// The shell item of a path: a file, or something on a phone (listed before).
fn item(p: &PathBuf) -> Result<IShellItem> {
    match ITEMS.with_borrow(|m| m.get(p).cloned()) {
        Some(it) => Ok(it),
        None => unsafe { SHCreateItemFromParsingName(PCWSTR(wide(p).as_ptr()), None) },
    }
}

/// Pastes what is on the clipboard but has no path: files copied from a phone (#160).
fn has_format(data: &IDataObject, name: PCWSTR) -> bool {
    unsafe {
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(name) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        data.QueryGetData(&fmt) == S_OK
    }
}

fn has_virtual_files(data: &IDataObject) -> bool {
    has_format(data, w!("FileGroupDescriptorW")) || has_format(data, w!("FileGroupDescriptor"))
}

/// Pastes clipboard items without filesystem paths: shell items from portable devices (#160)
/// and virtual files such as RDP clipboard transfers (`FileGroupDescriptorW` + `FileContents`, #617).
pub fn paste_items(h: *mut c_void, to: &PathBuf) -> Outcome {
    unsafe {
        let data = match OleGetClipboard() { Ok(d) => d, Err(e) => return Outcome::Failed(e.message()) };
        match paste_data_object(HWND(h), &data, to) {
            Ok(true) => Outcome::Done,
            Ok(false) => Outcome::Cancelled,
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

/// Ok(true) = done, Ok(false) = cancelled in a Shell prompt.
fn paste_data_object(h: HWND, data: &IDataObject, to: &PathBuf) -> Result<bool> {
    unsafe {
        let dest = item(to)?;
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        fo.SetOwnerWindow(h)?;
        fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?; // a taken name is asked about, like Explorer (#433)
        if fo.CopyItems(data, &dest).is_ok() {
            fo.PerformOperations()?;
            return Ok(!fo.GetAnyOperationsAborted()?.as_bool());
        }
        if has_virtual_files(data) {
            drop_onto_folder(h, data, &dest)?;
            return Ok(true);
        }
        Err(DV_E_FORMATETC.into())
    }
}

/// Delegates a virtual clipboard data object (e.g. `FileGroupDescriptorW` + `FileContents` from RDP)
/// to the destination folder's own shell `IDropTarget`, matching Explorer's Paste path.
fn drop_onto_folder(h: HWND, data: &IDataObject, dest: &IShellItem) -> Result<()> {
    unsafe {
        let folder: IShellFolder = dest.BindToHandler(None, &BHID_SFObject)?;
        let target: IDropTarget = folder.CreateViewObject(h)?;
        let mut eff = preferred_drop_effect(data)
            .map(|v| DROPEFFECT(v & (DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0)))
            .filter(|&e| e != DROPEFFECT_NONE)
            .unwrap_or(DROPEFFECT_COPY | DROPEFFECT_MOVE);
        target.DragEnter(data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut eff)?;
        if eff == DROPEFFECT_NONE {
            let _ = target.DragLeave();
            return Err(E_FAIL.into());
        }
        target.Drop(data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut eff)
    }
}

fn preferred_drop_effect(o: &IDataObject) -> Option<u32> {
    unsafe {
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut m = o.GetData(&fmt).ok()?;
        let p = GlobalLock(m.u.hGlobal) as *const u32;
        let v = (!p.is_null()).then(|| *p);
        let _ = GlobalUnlock(m.u.hGlobal);
        ReleaseStgMedium(&mut m);
        v
    }
}

/// The three outcomes a Shell file operation can have. Cancelling one of its confirmation boxes can still
/// return S_OK from PerformOperations; GetAnyOperationsAborted is the authoritative cancellation flag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome { Done, Cancelled, Failed(String) }

unsafe fn finish(fo: &IFileOperation, r: Result<()>) -> Outcome {
    match r {
        Err(e) if matches!(e.code(), COPYENGINE_E_USER_CANCELLED | COPYENGINE_E_CANCELLED | E_ABORT)
            || e.code() == ERROR_CANCELLED.to_hresult() => Outcome::Cancelled,
        Err(e) => Outcome::Failed(e.message()),
        Ok(()) => match unsafe { fo.GetAnyOperationsAborted() } {
            Ok(aborted) if aborted.as_bool() => Outcome::Cancelled,
            Ok(_) => Outcome::Done,
            Err(e) => Outcome::Failed(e.message()),
        },
    }
}

unsafe fn perform(fo: IFileOperation) -> Outcome {
    let r = unsafe { fo.PerformOperations() };
    unsafe { finish(&fo, r) }
}

/// Copy / move into `to`, or recycle. Must not be called while ST is borrowed (the shell pumps messages).
/// A name that is taken in `to` gets Explorer's own box (replace, skip, decide for each); a copy into the folder it came
/// from still becomes "name - Copy". Renaming every clash on the quiet doubled folders and left the old file under the
/// name people open (#433).
pub fn fileop(h: *mut c_void, op: Op, from: &[PathBuf], to: &PathBuf) -> Outcome {
    unsafe {
        let run = || -> Result<IFileOperation> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(match op {
                Op::Delete => FOF_ALLOWUNDO,
                Op::Erase => FILEOPERATION_FLAGS(0), // no undo and no FOF_NOCONFIRMATION: Windows' "delete permanently?" box
                _ => FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR,
            })?;
            let dest = if matches!(op, Op::Delete | Op::Erase) { None } else { Some(item(to)?) };
            for p in from {
                let it = item(p)?;
                match (op, &dest) {
                    (Op::Copy, Some(d)) => fo.CopyItem(&it, d, PCWSTR::null(), None)?,
                    (Op::Move, Some(d)) => fo.MoveItem(&it, d, PCWSTR::null(), None)?,
                    _ => fo.DeleteItem(&it, None)?,
                }
            }
            Ok(fo)
        };
        match run() {
            Ok(fo) => perform(fo),
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

/// Rename through the shell: a file in use gets its "Try again" box and a taken name is asked about (#385).
/// Like `fileop`, not while ST is borrowed.
pub fn rename(h: *mut c_void, from: &PathBuf, new: &str) -> Outcome {
    unsafe {
        let run = || -> Result<IFileOperation> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(FOF_ALLOWUNDO)?;
            fo.RenameItem(&item(from)?, PCWSTR(wide(&PathBuf::from(new)).as_ptr()), None)?;
            Ok(fo)
        };
        match run() {
            Ok(fo) => perform(fo),
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

pub struct DeleteResult {
    pub outcome: Outcome,
    pub new_paths: Vec<PathBuf>,
    pub deleted: Vec<PathBuf>,
}

#[implement(IFileOperationProgressSink)]
struct DeleteSink {
    new_items: std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>,
    deleted: std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>, // set by the dialog's Cancel button
    pause: std::sync::Arc<std::sync::atomic::AtomicBool>, // set by the dialog's Pause button
    files: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

/// A sink callback that returns an error stops the shell operation: E_ABORT when Cancel was pressed; while Pause is
/// on the callback blocks, which holds the shell operation where it is.
fn wait_abort(cancel: &std::sync::atomic::AtomicBool, pause: &std::sync::atomic::AtomicBool) -> Result<()> {
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Error::from_hresult(E_ABORT));
        }
        if !pause.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
}

impl IFileOperationProgressSink_Impl for DeleteSink_Impl {
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> { wait_abort(&self.cancel, &self.pause) }
    fn PostDeleteItem(&self, _: u32, psiitem: Ref<IShellItem>, hrdelete: HRESULT, psinewlycreated: Ref<IShellItem>) -> Result<()> {
        if hrdelete.is_ok() {
            if let Ok(it) = psiitem.ok() {
                if let Some(p) = unsafe { name_of(it, SIGDN_DESKTOPABSOLUTEPARSING) } {
                    self.deleted.lock().unwrap().push(PathBuf::from(p));
                    self.files.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
            if let Ok(it) = psinewlycreated.ok() {
                if let Some(p) = unsafe { name_of(it, SIGDN_DESKTOPABSOLUTEPARSING) } { self.new_items.lock().unwrap().push(PathBuf::from(p)); }
            }
        }
        wait_abort(&self.cancel, &self.pause)
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn UpdateProgress(&self, _total: u32, _done: u32) -> Result<()> {
        // The shell counts copy units here (two per recycled item), not items; the item count comes from
        // PostDeleteItem. Keep only the pause/cancel responsiveness.
        wait_abort(&self.cancel, &self.pause)
    }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

/// Moves one item to an exact destination path through the shell. Using the destination's name directly avoids
/// a staging move under the source's current name, which may already exist in the destination folder.
pub fn move_as(h: *mut c_void, from: &Path, to: &Path) -> Outcome {
    unsafe {
        let run = || -> Result<IFileOperation> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?;
            let dest = item(&to.parent().ok_or_else(Error::empty)?.to_path_buf())?;
            let name = to.file_name().ok_or_else(Error::empty)?;
            let name: Vec<u16> = name.encode_wide().chain([0]).collect();
            fo.MoveItem(&item(&from.to_path_buf())?, &dest, PCWSTR(name.as_ptr()), None)?;
            Ok(fo)
        };
        match run() {
            Ok(fo) => perform(fo),
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

/// Copies one item to an exact destination path through the shell (used when redoing a paste).
pub fn copy_as(h: *mut c_void, from: &Path, to: &Path) -> Outcome {
    unsafe {
        let run = || -> Result<IFileOperation> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?;
            let dest = item(&to.parent().ok_or_else(Error::empty)?.to_path_buf())?;
            let name = to.file_name().ok_or_else(Error::empty)?;
            let name: Vec<u16> = name.encode_wide().chain([0]).collect();
            fo.CopyItem(&item(&from.to_path_buf())?, &dest, PCWSTR(name.as_ptr()), None)?;
            Ok(fo)
        };
        match run() {
            Ok(fo) => perform(fo),
            Err(e) => Outcome::Failed(e.message()),
        }
    }
}

/// Delete to the Recycle Bin with a progress sink, so the undo record knows exactly which items succeeded and
/// where the shell put them without scanning every drive twice.
pub fn delete_recycle(h: *mut c_void, from: &[PathBuf], cancel: std::sync::Arc<std::sync::atomic::AtomicBool>, pause: std::sync::Arc<std::sync::atomic::AtomicBool>, files: std::sync::Arc<std::sync::atomic::AtomicU64>) -> DeleteResult {
    let new_items = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let deleted = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    unsafe {
        let run = || -> Result<Outcome> {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(FOF_ALLOWUNDO)?;
            for p in from {
                fo.DeleteItem(&item(p)?, None)?;
            }
            let sink: IFileOperationProgressSink = DeleteSink { new_items: new_items.clone(), deleted: deleted.clone(), cancel, pause, files }.into();
            let cookie = fo.Advise(&sink)?;
            let outcome = perform(fo.clone());
            let _ = fo.Unadvise(cookie);
            Ok(outcome)
        };
        let outcome = run().unwrap_or_else(|e| Outcome::Failed(e.message()));
        let new_paths = std::mem::take(&mut *new_items.lock().unwrap());
        let deleted = std::mem::take(&mut *deleted.lock().unwrap());
        DeleteResult { outcome, new_paths, deleted }
    }
}

/// One tile for the thumbnail worker: the disk cache answers a revisit in one read; a miss decodes through
/// the shell (which has its own cache for common types) and the padded 96×96 result is written back.
/// Some(HBITMAP) to delete after ImageList_Add, None = nothing this file can offer.
pub unsafe fn thumb_image(path: &PathBuf) -> Option<isize> {
    unsafe {
        use windows_sys::Win32::Graphics::Gdi::DeleteObject;
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let m = std::fs::metadata(path).ok();
        let (len, mt) = (m.as_ref().map_or(0, |m| m.len()), m.as_ref().map_or(0, |m| m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64)));
        if let Some((w, h, bgra)) = super::thumbs_cache::load(path, len, mt, super::thumb_px()) {
            return bgra_bitmap(&bgra, w, h).map(|b| b as isize);
        }
        let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(path).as_ptr()), None) else { return None };
        // never bigger than the cell: a folder asked at 96 px came back 256 px and pad() cut it off (#988)
        let Ok(bmp) = f.GetImage(SIZE { cx: super::thumb_px(), cy: super::thumb_px() }, SIIGBF_RESIZETOFIT) else { return None };
        let (padded, bits) = pad(bmp.0);
        DeleteObject(bmp.0 as _);
        if padded.is_null() { return None; }
        super::thumbs_cache::store(path, len, mt, super::thumb_px(), super::thumb_px(), &bits);
        Some(padded as isize)
    }
}

/// A raw BGRA tile from the cache as an HBITMAP the caller deletes.
unsafe fn bgra_bitmap(bgra: &[u8], w: i32, h: i32) -> Option<*mut c_void> {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
        let mut bits = std::ptr::null_mut();
        let dst = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if dst.is_null() { return None; }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        Some(dst)
    }
}

/// The item's picture, at most `size` on a side, as an HBITMAP the caller deletes. Blocks: for worker threads.
pub fn image(path: &PathBuf, size: i32) -> Option<isize> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let bmp = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(path).as_ptr()), None)
            .and_then(|f| f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT));
        CoUninitialize();
        bmp.ok().map(|b| b.0 as isize)
    }
}

/// Centers `src` (any size up to the current thumb edge, 32-bit with alpha) on a transparent edge x edge bitmap: ImageList_Add needs exact sizes.
/// Returns the bitmap and its BGRA bytes (the disk cache stores exactly this).
unsafe fn pad(src: *mut c_void) -> (*mut c_void, Vec<u8>) {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let t = super::thumb_px();
        let mut bm: BITMAP = std::mem::zeroed();
        GetObjectW(src as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: t, biHeight: -t, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
        let mut bits = std::ptr::null_mut();
        let dst = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if dst.is_null() { return (std::ptr::null_mut(), vec![]); }
        let (dc, sdc) = (CreateCompatibleDC(std::ptr::null_mut()), CreateCompatibleDC(std::ptr::null_mut()));
        let (o1, o2) = (SelectObject(dc, dst), SelectObject(sdc, src as _));
        BitBlt(dc, (t - bm.bmWidth) / 2, (t - bm.bmHeight) / 2, bm.bmWidth, bm.bmHeight, sdc, 0, 0, SRCCOPY);
        SelectObject(dc, o1); SelectObject(sdc, o2);
        DeleteDC(dc); DeleteDC(sdc);
        let bytes = std::slice::from_raw_parts(bits as *const u8, (t * t * 4) as usize).to_vec();
        (dst, bytes)
    }
}

/// Puts `paths` on the system clipboard like Explorer: the shell's own data object plus the "Preferred DropEffect"
/// marker (copy or cut), so Ctrl+V works in a real Explorer window and in other file managers.
pub fn clip_set(h: *mut c_void, paths: &[PathBuf], cut: bool) -> Result<()> {
    unsafe {
        let data: IDataObject = ui(HWND(h), paths)?;
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let hg = GlobalAlloc(GMEM_MOVEABLE, 4)?;
        *(GlobalLock(hg) as *mut u32) = if cut { DROPEFFECT_MOVE.0 } else { DROPEFFECT_COPY.0 };
        let _ = GlobalUnlock(hg);
        let med = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
        data.SetData(&fmt, &med, true)?; // the data object owns the memory from here
        OleSetClipboard(&data)
    }
}

/// What is on the system clipboard as files: (paths, cut?). None = no files there.
/// Something Paste can take: files, shell items such as a phone's (#160), or virtual files such as RDP's (#617).
/// Without any of them it is greyed out (#438).
pub fn can_paste() -> bool {
    unsafe {
        IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok()
            || IsClipboardFormatAvailable(RegisterClipboardFormatW(w!("Shell IDList Array"))).is_ok()
            || has_clipboard_format(w!("FileGroupDescriptorW"))
            || has_clipboard_format(w!("FileGroupDescriptor"))
    }
}

fn has_clipboard_format(name: PCWSTR) -> bool {
    unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok() }
}

/// Files or folders with paths on the clipboard: what "Paste shortcut" can point shortcuts at. Shell items and virtual
/// files (a phone's, RDP's) have no path for a `.lnk`, so they leave it greyed out.
pub fn can_paste_link() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() }
}

pub fn clip_get() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        let o = OleGetClipboard().ok()?;
        let paths = hdrop_paths(&o).ok().filter(|p| !p.is_empty())?;
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let cut = o.GetData(&fmt).ok().is_some_and(|mut m| {
            let p = GlobalLock(m.u.hGlobal) as *const u32;
            let v = if p.is_null() { 0 } else { *p };
            let _ = GlobalUnlock(m.u.hGlobal);
            ReleaseStgMedium(&mut m);
            v & DROPEFFECT_MOVE.0 != 0
        });
        Some((paths, cut))
    }
}

pub fn clip_clear() { unsafe { let _ = OleSetClipboard(None); } }

/// Creates a `.lnk` shortcut to `src` in folder `dest` and returns the file it made (#1017).
pub fn create_shortcut(src: &Path, dest: &Path) -> std::result::Result<PathBuf, String> {
    let name = src.file_name().ok_or_else(|| "no file name".to_string())?.to_string_lossy();
    let lnk = super::jobs::free_name(dest, &format!("{name} - Shortcut.lnk"), false);
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let src_w = wide(src);
    let dir_w = src.parent().map(wide);
    let lnk_w = wide(&lnk);
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        link.SetPath(PCWSTR(src_w.as_ptr())).map_err(|e| e.message())?;
        if let Some(d) = dir_w.as_ref() {
            let _ = link.SetWorkingDirectory(PCWSTR(d.as_ptr()));
        }
        link.cast::<IPersistFile>().map_err(|e| e.message())?.Save(PCWSTR(lnk_w.as_ptr()), true).map_err(|e| e.message())?;
    }
    Ok(lnk)
}

struct Pidls(Vec<*mut ITEMIDLIST>);
impl Drop for Pidls { fn drop(&mut self) { for p in &self.0 { unsafe { CoTaskMemFree(Some(*p as *const c_void)) }; } } }

/// Shell menus, clipboard and drag data all use the same item binding.
fn ui<T: Interface>(h: HWND, paths: &[PathBuf]) -> Result<T> {
    selection_ui(h, paths, super::desk())
}

fn selection_ui<T: Interface>(h: HWND, paths: &[PathBuf], desktop: bool) -> Result<T> {
    unsafe {
        let mut abs = Pidls(vec![]);
        for p in paths {
            abs.0.push(SHGetIDListFromObject(&item(p)?)?);
        }
        if desktop && paths.windows(2).any(|p| p[0].parent() != p[1].parent()) {
            // User and Public Desktop files have different filesystem parents. Binding a Public Desktop
            // child ID to the first item's folder can target another file with the same name.
            // Full PIDLs remain relative to their common virtual Desktop parent.
            let ids: Vec<*const ITEMIDLIST> = abs.0.iter().map(|p| p.cast_const()).collect();
            return SHGetDesktopFolder()?.GetUIObjectOf(h, &ids, None);
        }
        let parent: IShellFolder = SHBindToParent(abs.0[0], None)?;
        let kids: Vec<*const ITEMIDLIST> = abs.0.iter().map(|&p| ILFindLastID(p) as *const _).collect();
        parent.GetUIObjectOf(h, &kids, None)
    }
}

enum MenuMessages {
    Native(IContextMenu2),
    Themed(IContextMenu3),
}

thread_local! { static MENU_MESSAGES: RefCell<Option<MenuMessages>> = const { RefCell::new(None) }; }

/// Forward popup initialization and drawing back to the Shell, including dynamic submenus.
/// The opt-in palette also needs the V3 result for native menu mnemonics.
pub fn menu_msg(m: u32, wp: usize, lp: isize) -> Option<isize> {
    let handled = if matches!(m, super::WM_DRAWITEM | super::WM_MEASUREITEM) { 1 } else { 0 };
    MENU_MESSAGES.with_borrow(|c| unsafe {
        match c.as_ref()? {
            MenuMessages::Themed(cm) => {
                let mut result = LRESULT(handled);
                cm.HandleMenuMsg2(m, WPARAM(wp), LPARAM(lp), Some(&mut result)).ok()?;
                Some(if handled != 0 { handled } else { result.0 })
            }
            MenuMessages::Native(cm) if m != super::WM_MENUCHAR => cm.HandleMenuMsg(m, WPARAM(wp), LPARAM(lp)).ok().map(|_| handled),
            _ => None,
        }
    })
}

/// The real shell context menu for `paths`, so 7-Zip/Git/etc. entries show up. `extra` = our own items on top
/// (ids above the shell's range); returns the one picked, None when the shell handled the pick or nothing was picked.
/// The name Windows shows for its own "Send to > Compressed (zipped) folder": the stem of the .ZFSendToTarget file in SendTo.
pub(crate) fn system_zip_name() -> Option<String> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\SendTo");
    let f = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ZFSendToTarget")))?;
    f.file_stem().map(|s| s.to_string_lossy().into_owned())
}

/// Takes Windows' own zip entry out of the menu: our "Compress to ZIP" is the one. (Menus of other zip tools, 7-Zip etc., stay.)
unsafe fn hide_system_zip(cm: &IContextMenu, menu: HMENU) {
    use windows::Win32::UI::WindowsAndMessaging::{DeleteMenu, GetMenuItemCount, GetMenuStringW, GetSubMenu, MF_BYPOSITION};
    let Some(name) = system_zip_name() else { return };
    // WM_INITMENUPOPUP: the Send to submenu fills itself only when it is opened
    if let Ok(c2) = cm.cast::<IContextMenu2>() { let _ = unsafe { c2.HandleMenuMsg(0x0117, WPARAM(menu.0 as usize), LPARAM(0)) }; }
    unsafe fn strip(m: HMENU, name: &str) { unsafe {
        for i in (0..GetMenuItemCount(Some(m)).max(0)).rev() {
            let mut b = [0u16; 256];
            let n = GetMenuStringW(m, i as u32, Some(&mut b), MF_BYPOSITION);
            if String::from_utf16_lossy(&b[..n.max(0) as usize]).replace('&', "").eq_ignore_ascii_case(name) {
                let _ = DeleteMenu(m, i as u32, MF_BYPOSITION);
                continue;
            }
            let sub = GetSubMenu(m, i);
            if !sub.is_invalid() { strip(sub, name); }
        }
    } }
    unsafe { strip(menu, &name) };
}

/// Replace the Shell's Home pin verbs without changing its other command IDs.
fn hide_shell_pins(cm: &IContextMenu, menu: HMENU) {
    unsafe {
        for pos in (0..GetMenuItemCount(Some(menu)).max(0)).rev() {
            let id = GetMenuItemID(menu, pos);
            if !(1..=0x7FFF).contains(&id) { continue; }
            let mut verb = [0u16; 64];
            if cm.GetCommandString((id - 1) as usize, GCS_VERBW, None, PSTR(verb.as_mut_ptr().cast()), verb.len() as u32).is_err() { continue; }
            let end = verb.iter().position(|&c| c == 0).unwrap_or(verb.len());
            let verb = String::from_utf16_lossy(&verb[..end]);
            if verb.eq_ignore_ascii_case("pintohome") || verb.eq_ignore_ascii_case("unpinfromhome") {
                let _ = DeleteMenu(menu, pos as u32, MF_BYPOSITION);
            }
        }
    }
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    unsafe { (*(lp.0 as *mut Vec<isize>)).push(h.0 as isize); }
    TRUE
}

pub(crate) fn top_windows() -> Vec<isize> {
    let mut v: Vec<isize> = vec![];
    unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize)); }
    v
}

/// Dialogs the shell opens for a command ("Open with" > choose another app, Properties) can land partly off screen on some
/// setups. For a few seconds after the command, any new window that sticks out of its monitor is moved back inside.
pub(crate) fn keep_on_screen(before: Vec<isize>) {
    std::thread::spawn(move || unsafe {
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            for h in top_windows().into_iter().filter(|h| !before.contains(h)) {
                let h = HWND(h as *mut c_void);
                let mut r = RECT::default();
                if !IsWindowVisible(h).as_bool() || IsZoomed(h).as_bool() || GetWindowRect(h, &mut r).is_err() || r.right <= r.left { continue; }
                let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO { cbSize: size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32, ..Default::default() };
                let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST);
                if !windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() { continue; }
                let a = mi.rcWork;
                if r.right - r.left > a.right - a.left || r.bottom - r.top > a.bottom - a.top { continue; } // maximized-like: not a stray dialog
                let x = r.left.min(a.right - (r.right - r.left)).max(a.left);
                let y = r.top.min(a.bottom - (r.bottom - r.top)).max(a.top);
                if (x, y) != (r.left, r.top) {
                    let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
    });
}

pub enum MenuChoice { Dismissed, Shell, Custom(u32) }

pub fn show(h: *mut c_void, paths: &[PathBuf], extra: &[(u32, &str)], at: Option<windows_sys::Win32::Foundation::POINT>) -> Result<MenuChoice> {
    unsafe {
        let hwnd = HWND(h);
        let pt = match at {
            Some(at) => POINT { x: at.x, y: at.y },
            None => {
                let mut pt = POINT::default();
                GetCursorPos(&mut pt)?;
                pt
            }
        };
        let cm: IContextMenu = ui(hwnd, paths)?;
        let menu = CreatePopupMenu()?;
        let mut popup = super::menu::Popup::new(menu.0);
        // Shift: the extended verbs like in Explorer, "Copy as path" among them (#239)
        let shift = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0; // VK_SHIFT
        cm.QueryContextMenu(menu, 0, 1, 0x7FFF, if shift { CMF_NORMAL | CMF_EXTENDEDVERBS } else { CMF_NORMAL }).ok()?;
        hide_system_zip(&cm, menu);
        if extra.iter().any(|&(id, _)| id == super::MENU_PIN) { hide_shell_pins(&cm, menu); }
        if !extra.is_empty() {
            let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
            for (id, text) in extra.iter().rev() {
                let t: Vec<u16> = text.encode_utf16().chain([0]).collect();
                let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_STRING, *id as usize, PCWSTR(t.as_ptr()));
            }
        }
        if super::desk() && super::desktop_menu_theme().exists() { popup.apply_shell_theme(); }
        let themed = if super::menu::themed_shell_active() {
            cm.cast::<IContextMenu3>().ok().map(MenuMessages::Themed)
        } else { None };
        MENU_MESSAGES.set(themed.or_else(|| cm.cast::<IContextMenu2>().ok().map(MenuMessages::Native)));
        let id = TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0, pt.x, pt.y, hwnd, None).0;
        MENU_MESSAGES.set(None);
        if id == 0 || extra.iter().any(|e| e.0 as i32 == id) {
            return Ok(if id == 0 { MenuChoice::Dismissed } else { MenuChoice::Custom(id as u32) });
        }
        if id > 0 {
            // ptInvoke: without it dialogs the shell opens ("Open with" > choose another app) land off screen
            let ci = CMINVOKECOMMANDINFOEX {
                cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                fMask: CMIC_MASK_PTINVOKE,
                hwnd,
                lpVerb: PCSTR((id - 1) as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ptInvoke: pt,
                ..Default::default()
            };
            let before = top_windows();
            cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO)?;
            keep_on_screen(before);
        }
        Ok(MenuChoice::Shell)
    }
}

#[test]
fn mixed_desktop_selection_keeps_same_named_files_distinct() {
    use std::fs;

    init();
    let root = std::env::temp_dir().join(format!("rx-mixed-desktop-{}", std::process::id()));
    let paths = [root.join("user").join("same.txt"), root.join("public").join("same.txt")];
    for path in &paths {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"desktop selection fixture").unwrap();
    }
    unsafe {
        let data: IDataObject = selection_ui(HWND::default(), &paths, true).unwrap();
        let selected = hdrop_paths(&data).unwrap();
        let cm: IContextMenu = selection_ui(HWND::default(), &paths, true).unwrap();
        let menu = CreatePopupMenu().unwrap();
        let loaded = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL);
        let menu_items = GetMenuItemCount(Some(menu));
        DestroyMenu(menu).unwrap();
        // the shell answers with long names, TEMP may be a short one (RUNNER~1 on CI)
        let real = |v: &[PathBuf]| { let mut v: Vec<PathBuf> = v.iter().map(|p| fs::canonicalize(p).unwrap()).collect(); v.sort(); v };
        let (got, want) = (real(&selected), real(&paths));
        fs::remove_dir_all(root).unwrap();
        assert_eq!(got, want);
        loaded.ok().unwrap();
        assert!(menu_items > 0);
    }
}

#[cfg(test)]
pub fn menu_dump(paths: &[PathBuf]) -> Vec<String> {
    use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemCount, GetMenuItemID, GetMenuStringW, GetSubMenu, MF_BYPOSITION};
    fn walk(m: HMENU, depth: usize, out: &mut Vec<String>) {
        unsafe {
            for i in 0..GetMenuItemCount(Some(m)).max(0) as u32 {
                let mut b = [0u16; 256];
                let n = GetMenuStringW(m, i, Some(&mut b), MF_BYPOSITION);
                out.push(format!("{}{} (id {})", "  ".repeat(depth), String::from_utf16_lossy(&b[..n.max(0) as usize]), GetMenuItemID(m, i as i32)));
                let sub = GetSubMenu(m, i as i32);
                if !sub.is_invalid() { walk(sub, depth + 1, out); }
            }
        }
    }
    let mut out = vec![];
    unsafe {
        let cm: IContextMenu = ui(HWND::default(), paths).unwrap();
        let menu = CreatePopupMenu().unwrap();
        cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL).ok().unwrap();
        hide_system_zip(&cm, menu);
        walk(menu, 0, &mut out);
    }
    out
}

/// Starts an OLE drag of `paths` with an Explorer-style translucent drag ghost (blocks until dropped).
pub fn drag(h: *mut c_void, list: *mut c_void, paths: &[PathBuf], drag_bmp: Option<(*mut c_void, i32, i32)>) -> Result<()> {
    unsafe {
        let hwnd = HWND(h);
        let data: IDataObject = ui(hwnd, paths)?;
        if let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) {
            if let Some((hbmp, bw, bh)) = drag_bmp.filter(|(b, w, h)| !b.is_null() && *w > 0 && *h > 0) {
                let shdi = SHDRAGIMAGE { sizeDragImage: SIZE { cx: bw, cy: bh }, ptOffset: POINT { x: bw / 2, y: bh / 2 }, hbmpDragImage: windows::Win32::Graphics::Gdi::HBITMAP(hbmp), crColorKey: COLORREF(0x00FF_00FF) };
                if helper.InitializeFromBitmap(&shdi, &data).is_err() { let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(hbmp)); }
            } else if !list.is_null() {
                let _ = helper.InitializeFromWindow(Some(HWND(list)), None, &data);
            }
        } else if let Some((hbmp, ..)) = drag_bmp.filter(|(b, ..)| !b.is_null()) {
            let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(hbmp));
        }
        SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
        Ok(())
    }
}

fn hdrop_paths(o: &IDataObject) -> Result<Vec<PathBuf>> {
    unsafe {
        let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut med = o.GetData(&fmt)?;
        let hd = HDROP(med.u.hGlobal.0);
        let mut out = vec![];
        for i in 0..DragQueryFileW(hd, u32::MAX, None) {
            let mut buf = vec![0u16; DragQueryFileW(hd, i, None) as usize + 1];
            let n = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
        }
        ReleaseStgMedium(&mut med);
        Ok(out)
    }
}

#[implement(IDropTarget)]
struct DropT { main: isize, own: isize, dragged: std::cell::RefCell<Vec<PathBuf>>, lit: std::cell::Cell<isize>, helper: Option<IDropTargetHelper> }


/// Same drive moves, another drive copies, Ctrl forces a copy, like Explorer.
fn copies(k: MODIFIERKEYS_FLAGS, from: Option<&PathBuf>, to: &std::path::Path) -> bool {
    k.0 & 8 != 0 || from.and_then(|p| p.components().next()) != to.components().next() // 8 = MK_CONTROL
}

/// What a drop onto `to` really has to do: nothing for a folder onto itself, or a move into the folder it is in.
pub(super) fn to_do(paths: Vec<PathBuf>, to: &std::path::Path, copy: bool) -> Vec<PathBuf> {
    paths.into_iter().filter(|p| p != to && (copy || p.parent() != Some(to))).collect()
}

impl DropT {
    /// The folder a drop at screen point `pt` goes into, lighting what the pointer is over (#187): a folder of the
    /// left pane, a folder row (or the bin) of the pane under the pointer — else that pane's own folder.
    fn target(&self, pt: &POINTL) -> Option<PathBuf> {
        use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ScreenToClient};
        let mut p = POINT { x: pt.x, y: pt.y };
        let nav = super::ui::nav_window();
        if self.own == nav {
            unsafe { ScreenToClient(nav as _, &mut p) };
            let hit = super::ui::nav_at(p.y);
            super::ui::nav_hot(hit.as_ref().map_or(-1, |h| h.0 as i32));
            return hit.map(|h| h.1).filter(|p| !super::this_pc(p));
        }
        // the pane this target was registered on (dual panes have one each); the focused one used to be the only one
        let pane = super::ST.with_borrow(|st| st.panes.iter().position(|p| p.list as isize == self.own).unwrap_or(st.focus));
        let (list, dir) = super::ST.with_borrow(|st| { let p = &st.panes[pane]; (p.list, p.dir.clone()) });
        unsafe { ScreenToClient(list, &mut p) };
        let mut ht: super::LVHITTESTINFO = unsafe { std::mem::zeroed() };
        ht.pt = p;
        let i = super::put(list, super::LVM_HITTEST, 0, &mut ht as *mut _ as isize);
        let row = super::ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.panes[pane].rows.get(i)).filter(|r| (r.dir || r.name == super::BIN) && !r.hdr).map(|r| dir.join(&r.name)));
        // a folder that is being dragged is no target for itself
        let row = row.filter(|t| !self.dragged.borrow().contains(t));
        self.light(if row.is_some() { i } else { -1 });
        // an archive accepts drops now: they land as a rewrite (paste's path)
        row.or_else(|| (!super::this_pc(&dir)).then_some(dir))
    }

    fn light(&self, i: isize) {
        let old = self.lit.replace(i);
        if old == i { return; }
        let list = super::ST.with_borrow(|st| st.p().list);
        for (row, state) in [(old, 0), (i, super::LVIS_DROPHILITED)] {
            if row < 0 { continue; }
            let mut it: super::LVITEMW = unsafe { std::mem::zeroed() };
            it.stateMask = super::LVIS_DROPHILITED;
            it.state = state;
            super::put(list, super::LVM_SETITEMSTATE, row as usize, &it as *const _ as isize);
            super::put(list, super::LVM_REDRAWITEMS, row as usize, row);
        }
        if super::desk() { unsafe { super::desk_alpha::request_render(list) }; }
    }

    fn unlight(&self) {
        if self.own == super::ui::nav_window() { super::ui::nav_hot(-1); } else { self.light(-1); }
    }

    unsafe fn offer(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) {
        let to = self.target(pt);
        unsafe {
            *e = match to {
                None => DROPEFFECT_NONE,
                Some(to) if super::is_bin(&to) => DROPEFFECT_MOVE,
                Some(_) if super::in_zip() => DROPEFFECT_COPY, // a drop into an archive is a copy: the rewrite has no "move"
                Some(to) if copies(k, self.dragged.borrow().first(), &to) => DROPEFFECT_COPY,
                Some(_) => DROPEFFECT_MOVE,
            }
        };
    }
    fn notify_drop(&self, o: &Ref<'_, IDataObject>, pt: &POINTL, eff: DROPEFFECT) {
        if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) {
            let p = POINT { x: pt.x, y: pt.y };
            unsafe { let _ = h.Drop(obj, &p, eff); }
        }
    }
}

impl IDropTarget_Impl for DropT_Impl {
    fn DragEnter(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        *self.dragged.borrow_mut() = o.ok().and_then(hdrop_paths).unwrap_or_default();
        unsafe {
            self.offer(k, pt, e);
            if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) {
                let p = POINT { x: pt.x, y: pt.y };
                let _ = h.DragEnter(HWND(self.own as *mut c_void), obj, &p, *e);
            }
        }
        Ok(())
    }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            self.offer(k, pt, e);
            if let Some(h) = &self.helper { let p = POINT { x: pt.x, y: pt.y }; let _ = h.DragOver(&p, *e); }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        self.unlight();
        if let Some(h) = &self.helper { unsafe { let _ = h.DragLeave(); } }
        Ok(())
    }
    fn Drop(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let to = self.target(pt);
        self.unlight();
        if super::desk::dragging() {
            // desktop icons dropped back on the desktop: a move of the icons, not of the files (the dragger finishes it)
            super::desk::dropped_here((pt.x, pt.y));
            unsafe { *e = DROPEFFECT_NONE };
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            return Ok(());
        }
        let Some(to) = to else {
            unsafe { *e = DROPEFFECT_NONE };
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            return Ok(());
        };
        let paths = hdrop_paths(o.ok()?)?;
        if super::is_bin(&to) {
            // onto the Recycle Bin icon: into the bin, undoable, like Explorer
            unsafe { *e = DROPEFFECT_MOVE };
            self.notify_drop(&o, pt, DROPEFFECT_MOVE);
            let _ = fileop(self.main as *mut c_void, Op::Delete, &paths, &to);
            unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
            return Ok(());
        }
        if paths.iter().all(|p| super::recycle::bin_item(p).is_some()) {
            unsafe { *e = DROPEFFECT_NONE }; // done here: the source must not delete anything
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            let failed = paths.iter().filter(|p| super::recycle::restore_into(p, &to).is_err()).count();
            unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
            return if failed == 0 { Ok(()) } else { Err(E_FAIL.into()) };
        }
        let copy = copies(k, paths.first(), &to);
        let paths = to_do(paths, &to, copy);
        if paths.is_empty() {
            unsafe { *e = DROPEFFECT_NONE };
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            return Ok(());
        }
        let want = if copy { DROPEFFECT_COPY } else { DROPEFFECT_MOVE };
        let out = fileop(self.main as *mut c_void, if copy { Op::Copy } else { Op::Move }, &paths, &to);
        let eff = if out == Outcome::Done { want } else { DROPEFFECT_NONE };
        unsafe { *e = eff };
        self.notify_drop(&o, pt, eff);
        unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
        Ok(())
    }
}

pub fn register_drop(list: *mut c_void, main: isize) -> Result<()> {
    let helper = unsafe { CoCreateInstance::<_, IDropTargetHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok() };
    let t: IDropTarget = DropT { main, own: list as isize, dragged: Default::default(), lit: std::cell::Cell::new(-1), helper }.into();
    unsafe { RegisterDragDrop(HWND(list), &t) }
}

/// Files dropped onto a tab go into that tab's folder; held over another tab for a moment, that tab opens, so they
/// can be dropped into its list (or a second window's) instead.
#[implement(IDropTarget)]
struct TabDrop { main: isize, chrome: isize, first: std::cell::RefCell<Option<PathBuf>> }

thread_local! { static OVER: std::cell::Cell<Option<(usize, std::time::Instant)>> = const { std::cell::Cell::new(None) }; }

impl TabDrop {
    /// The tab under the drag and its folder, when something can be dropped there (not into an open archive).
    fn target(&self, pt: &POINTL) -> Option<(usize, PathBuf)> {
        let mut p = windows_sys::Win32::Foundation::POINT { x: pt.x, y: pt.y };
        let i = unsafe {
            windows_sys::Win32::Graphics::Gdi::ScreenToClient(self.chrome as _, &mut p);
            super::ui::tab_at(self.chrome as _, p.x, p.y)?
        };
        let dir = super::ST.with(|c| c.try_borrow().ok().and_then(|s| s.p().tabs.get(i).map(|t| t.dir.clone())))?;
        dir.is_dir().then_some((i, dir))
    }

    fn over(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL) -> DROPEFFECT {
        let Some((i, dir)) = self.target(pt) else {
            OVER.set(None);
            return DROPEFFECT_NONE;
        };
        let active = super::ST.with(|c| c.try_borrow().map_or(i, |s| s.p().active));
        match OVER.get() {
            Some((j, since)) if j == i => {
                if i != active && since.elapsed().as_millis() > 700 {
                    // the tab opens under the pointer, like a browser's
                    unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::ui::WM_UI, WPARAM(1), LPARAM(i as isize)); }
                    OVER.set(None);
                }
            }
            _ => OVER.set(Some((i, std::time::Instant::now()))),
        }
        if copies(k, self.first.borrow().as_ref(), &dir) { DROPEFFECT_COPY } else { DROPEFFECT_MOVE }
    }
}

impl IDropTarget_Impl for TabDrop_Impl {
    fn DragEnter(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        *self.first.borrow_mut() = o.ok().ok().and_then(|o| hdrop_paths(o).ok()).and_then(|v| v.into_iter().next());
        unsafe { *e = self.over(k, pt) };
        Ok(())
    }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> { unsafe { *e = self.over(k, pt) }; Ok(()) }
    fn DragLeave(&self) -> Result<()> { OVER.set(None); Ok(()) }
    fn Drop(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        OVER.set(None);
        unsafe { *e = DROPEFFECT_NONE };
        let Some((_, to)) = self.target(pt) else { return Ok(()) };
        let paths = hdrop_paths(o.ok()?)?;
        // like the list: same drive moves, other drive copies, Ctrl forces copy; a folder never goes into itself
        let copy = copies(k, paths.first(), &to);
        let paths: Vec<PathBuf> = to_do(paths, &to, copy).into_iter().filter(|p| !to.starts_with(p)).collect();
        if paths.is_empty() { return Ok(()); }
        let out = fileop(self.main as *mut c_void, if copy { Op::Copy } else { Op::Move }, &paths, &to);
        unsafe { *e = if out == Outcome::Done { if copy { DROPEFFECT_COPY } else { DROPEFFECT_MOVE } } else { DROPEFFECT_NONE } };
        unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), WM_APP, WPARAM(0), LPARAM(0)); }
        Ok(())
    }
}

pub fn register_tab_drop(chrome: *mut c_void, main: isize) -> Result<()> {
    let t: IDropTarget = TabDrop { main, chrome: chrome as isize, first: Default::default() }.into();
    unsafe { RegisterDragDrop(HWND(chrome), &t) }
}

#[cfg(test)]
mod drop_tests {
    use std::path::PathBuf;

    #[test]
    fn a_drop_that_changes_nothing_is_skipped() {
        let p = |s: &str| PathBuf::from(s);
        let to = p(r"C:\a");
        let list = || vec![p(r"C:\a"), p(r"C:\a\x.txt"), p(r"C:\b\y.txt")];
        assert_eq!(super::to_do(list(), &to, false), [p(r"C:\b\y.txt")]);
        assert_eq!(super::to_do(list(), &to, true), [p(r"C:\a\x.txt"), p(r"C:\b\y.txt")]); // Ctrl: a copy next to it
    }
}
