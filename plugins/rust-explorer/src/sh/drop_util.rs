use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::{Path, PathBuf}};
use windows::{core::*, Win32::{Foundation::*, System::{Com::*, DataExchange::RegisterClipboardFormatW, Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE}, Ole::*, SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS}}, UI::{Shell::*, WindowsAndMessaging::*}}};
use super::clip::ui;
use winrust_common::t;

/// Starts an OLE drag of `paths`. A non-null `list` supplies the shell's default drag image; desktop icon drags
/// pass null and draw their own live, snapped target preview.
pub fn drag(h: *mut c_void, list: *mut c_void, paths: &[PathBuf]) -> Result<()> {
    unsafe {
        let hwnd = HWND(h);
        let data = drag_data(hwnd, paths)?;
        if !list.is_null() {
            if let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) {
                let mut pt = POINT::default();
                let ppt = if GetCursorPos(&mut pt).is_ok() {
                    let mut c = windows_sys::Win32::Foundation::POINT { x: pt.x, y: pt.y };
                    let _ = windows_sys::Win32::Graphics::Gdi::ScreenToClient(list, &mut c);
                    pt.x = c.x;
                    pt.y = c.y;
                    Some(&pt as *const POINT)
                } else {
                    None
                };
                let _ = helper.InitializeFromWindow(Some(HWND(list)), ppt, &data);
            }
        }
        SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
        Ok(())
    }
}

pub(super) fn has_hdrop_format(data: &IDataObject) -> bool {
    unsafe {
        let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        data.QueryGetData(&fmt) == S_OK
    }
}

pub(super) fn virtual_drop_effect(allowed: DROPEFFECT) -> DROPEFFECT {
    let copy = DROPEFFECT(DROPEFFECT_COPY.0 & allowed.0);
    if copy != DROPEFFECT_NONE { copy } else { DROPEFFECT(DROPEFFECT_MOVE.0 & allowed.0) }
}

/// Delegates a delayed/empty-`CF_HDROP` drag (e.g. Bandizip Fast Drag & Drop) to the folder's own Shell
/// `IDropTarget` so registered `Directory\shellex\DragDropHandlers` receive the destination folder directly.
pub(super) fn drop_onto_folder_at(h: HWND, data: &IDataObject, to: &PathBuf, pt: POINTL, keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> Result<DROPEFFECT> {
    unsafe {
        let dest = super::fileop::item(to)?;
        let folder: IShellFolder = dest.BindToHandler(None, &BHID_SFObject)?;
        let target: IDropTarget = folder.CreateViewObject(h)?;
        drop_onto_target(&target, data, pt, keys, allowed)
    }
}

fn drop_onto_target(target: &IDropTarget, data: &IDataObject, pt: POINTL, keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> Result<DROPEFFECT> {
    unsafe {
        let mut eff = allowed;
        target.DragEnter(data, MK_LBUTTON | keys, pt, &mut eff)?;
        if eff == DROPEFFECT_NONE { let _ = target.DragLeave(); return Ok(DROPEFFECT_NONE); }
        let mut drop_eff = allowed;
        if let Err(err) = target.Drop(data, keys, pt, &mut drop_eff) { let _ = target.DragLeave(); return Err(err); }
        Ok(drop_eff)
    }
}

fn drop_virtual_folder_sync(h: HWND, data: &IDataObject, dir: &PathBuf, pt: POINTL, keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> Result<DROPEFFECT> {
    if has_hdrop_format(data) {
        drop_onto_folder_at(h, data, dir, pt, keys, allowed)
    } else if super::fileop::paste_data_object(h, data, dir)? {
        Ok(DROPEFFECT(DROPEFFECT_COPY.0 & allowed.0))
    } else {
        Ok(DROPEFFECT_NONE)
    }
}

struct VirtualDropJob {
    id: u64,
    main: isize,
    marshaled: super::drop_async::MarshaledDataObject,
    dir: PathBuf,
    pt: POINTL,
    keys: MODIFIERKEYS_FLAGS,
    allowed: DROPEFFECT,
    pidls: Vec<(PathBuf, super::portable::PortablePidl)>,
}

fn run_virtual_drop_worker(job: VirtualDropJob) -> crate::actions::ShellTransferDone {
    if let Err(e) = unsafe { OleInitialize(None) } {
        // Avoid calling COM Release / CoReleaseMarshalData on a thread without COM initialized.
        std::mem::forget(job.marshaled);
        return crate::actions::external_done(job.id, false, false, Some(e.to_string()));
    }
    let res = {
        let _portable = super::portable::enter_portable(job.pidls);
        unsafe { job.marshaled.unmarshal() }.and_then(|data| {
            drop_virtual_folder_sync(HWND(job.main as *mut c_void), &data, &job.dir, job.pt, job.keys, job.allowed)
        })
    };
    unsafe { OleUninitialize() };
    match res {
        Ok(eff) => {
            let ok = eff != DROPEFFECT_NONE;
            crate::actions::external_done(job.id, ok, ok, None)
        }
        Err(e) => {
            let msg = match super::failed(e) {
                super::Outcome::Failed(s) => Some(s),
                super::Outcome::Done | super::Outcome::Cancelled => None,
            };
            crate::actions::external_done(job.id, false, false, msg)
        }
    }
}

pub(super) fn drop_virtual_folder(main: isize, data: &IDataObject, dir: &PathBuf, pt: POINTL, keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> Result<DROPEFFECT> {
    let eff_hint = virtual_drop_effect(allowed);
    if main != 0 && eff_hint != DROPEFFECT_NONE {
        if let Some(async_id) = super::drop_async::begin_async_drop(Some(data), eff_hint) {
            match super::drop_async::MarshaledDataObject::marshal(data) {
                Ok(marshaled) => {
                    let pidls = super::portable::marshal_portable(&[], dir);
                    let transfer_id = crate::actions::register_external(crate::actions::AfterTransfer::Refresh, Some(async_id));
                    let job = VirtualDropJob { id: transfer_id, main, marshaled, dir: dir.clone(), pt, keys, allowed, pidls };
                    let spawned = std::thread::Builder::new().name("virtual-drop".into()).spawn(move || {
                        let done = run_virtual_drop_worker(job);
                        let _ = crate::wm::SHELL_TRANSFER.post(main, done);
                    });
                    if spawned.is_ok() {
                        return Ok(super::drop_async::drop_return_effect(eff_hint == DROPEFFECT_COPY, eff_hint));
                    }
                    crate::actions::cancel_external(transfer_id);
                    return Ok(DROPEFFECT_NONE);
                }
                Err(_) => super::drop_async::end_async_drop(Some(async_id), false),
            }
        }
    }
    let h = HWND(main as *mut c_void);
    let eff = drop_virtual_folder_sync(h, data, dir, pt, keys, allowed)?;
    if eff != DROPEFFECT_NONE { crate::undo::record_unsupported(); }
    unsafe { let _ = PostMessageW(Some(h), crate::WM_APP, WPARAM(0), LPARAM(0)); }
    Ok(eff)
}

pub(super) fn hdrop_paths(o: &IDataObject) -> Result<Vec<PathBuf>> {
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

struct MenuGuard(windows_sys::Win32::UI::WindowsAndMessaging::HMENU);
impl Drop for MenuGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyMenu(self.0); }
        }
    }
}

fn portable_right_drop_menu(main: isize, pt: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
    use windows_sys::Win32::UI::WindowsAndMessaging::{AppendMenuW, CreatePopupMenu, MF_SEPARATOR, MF_STRING, PostMessageW as SysPostMsg, SetForegroundWindow as SysSetFg, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL};
    let can_copy = allowed.0 & DROPEFFECT_COPY.0 != 0;
    let can_move = allowed.0 & DROPEFFECT_MOVE.0 != 0;
    if !can_copy && !can_move { return DROPEFFECT_NONE; }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let copy = t!("Копировать сюда", "Copy here", ar: "نسخ هنا", ja: "ここにコピー", pt: "Copiar aqui", zh: "复制到此处", cs: "Kopírovat sem", es: "Copiar aquí", de: "Hierher kopieren", fr: "Copier ici", tr: "Buraya kopyala", tw: "複製至此", ko: "여기에 복사", uk: "Копіювати сюди", pl: "Kopiuj tutaj");
    let mov = t!("Переместить сюда", "Move here", ar: "نقل هنا", ja: "ここに移動", pt: "Mover aqui", zh: "移动到此处", cs: "Přesunout sem", es: "Mover aquí", de: "Hierher verschieben", fr: "Déplacer ici", tr: "Buraya taşı", tw: "移動至此", ko: "여기로 이동", uk: "Перемістити сюди", pl: "Przenieś tutaj");
    let cancel = t!("Отмена", "Cancel", ar: "إلغاء الأمر", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소", uk: "Скасувати", pl: "Anuluj");
    unsafe {
        let menu = MenuGuard(CreatePopupMenu());
        if menu.0.is_null() { return DROPEFFECT_NONE; }
        if can_copy { AppendMenuW(menu.0, MF_STRING, 1, wide(copy).as_ptr()); }
        if can_move { AppendMenuW(menu.0, MF_STRING, 2, wide(mov).as_ptr()); }
        AppendMenuW(menu.0, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu.0, MF_STRING, 0, wide(cancel).as_ptr());
        SysSetFg(main as _);
        let cmd = TrackPopupMenu(menu.0, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, main as _, std::ptr::null());
        let _ = SysPostMsg(main as _, WM_NULL, 0, 0);
        match cmd {
            1 => DROPEFFECT_COPY,
            2 => DROPEFFECT_MOVE,
            _ => DROPEFFECT_NONE,
        }
    }
}

/// A drag with the right button: the folder's own drop target shows Explorer's menu (copy, move or link here, and what other
/// programs add, such as "Extract here") and does what is chosen there. Portable (MTP) targets use a direct async popup.
pub(super) fn ask(main: isize, o: &IDataObject, paths: &[PathBuf], pt: &POINTL, allowed: DROPEFFECT, to: &Path) -> Result<DROPEFFECT> {
    let dest_buf = to.to_path_buf();
    if super::portable::is_portable(&dest_buf) && !paths.is_empty() {
        let choice = portable_right_drop_menu(main, pt, allowed);
        if choice == DROPEFFECT_NONE { return Ok(DROPEFFECT_NONE); }
        let cut = choice == DROPEFFECT_MOVE;
        let paths = super::drop::to_do(paths.to_vec(), &dest_buf, !cut);
        if paths.is_empty() { return Ok(DROPEFFECT_NONE); }
        return Ok(super::drop_async::dispatch_drop(
            main,
            Some(o),
            paths,
            dest_buf,
            cut,
            choice,
            crate::actions::AfterTransfer::Refresh,
        ));
    }
    let h = HWND(main as *mut c_void);
    let mut eff = allowed;
    unsafe {
        let item: IShellItem = super::fileop::item(&dest_buf)?;
        let folder: IShellFolder = item.BindToHandler(None, &BHID_SFObject)?;
        let target: IDropTarget = folder.CreateViewObject(h)?;
        target.DragEnter(o, MK_RBUTTON, *pt, &mut eff)?;
        let _ = SetForegroundWindow(h); // a menu of a window in the background does not close by itself
        eff = allowed;
        if let Err(err) = target.Drop(o, MODIFIERKEYS_FLAGS(0), *pt, &mut eff) {
            let _ = target.DragLeave();
            return Err(err);
        }
        // a move within a drive answers "none", like Cancel: there the files are gone from their place
        if eff != DROPEFFECT_NONE || paths.iter().any(|p| p.symlink_metadata().is_err()) { crate::undo::record_unsupported(); }
        let _ = PostMessageW(Some(h), crate::WM_APP, WPARAM(0), LPARAM(0));
    }
    Ok(eff)
}

/// Handles a right-button drop: folders open the shell menu via `ask`, while Recycle Bin / program targets ask via a
/// small confirmation menu instead of deleting or launching silently. Returns `None` when the caller should proceed normally.
pub(super) fn handle_right_drop(main: isize, o: &IDataObject, dragged: &[PathBuf], pt: &POINTL, allowed: DROPEFFECT, to: &DropAt, before_menu: impl FnOnce(DROPEFFECT)) -> Option<Result<DROPEFFECT>> {
    match to {
        DropAt::Folder(dir) if dragged.is_empty() || !super::drop::from_bin(dragged) => {
            before_menu(DROPEFFECT_COPY); // clear the drag image before showing the menu
            Some(ask(main, o, dragged, pt, allowed, dir))
        }
        DropAt::Bin(_) => {
            before_menu(DROPEFFECT_MOVE);
            let act = winrust_common::t!("Переместить в корзину", "Move to Recycle Bin", ar: "النقل إلى سلة المحذوفات", zh: "移至回收站", tw: "移至資源回收筒", ja: "ごみ箱に移動", pt: "Mover para a Lixeira", es: "Mover a la Papelera", de: "In den Papierkorb verschieben", fr: "Déplacer vers la Corbeille", tr: "Geri Dönüşüm Kutusuna taşı", ko: "휴지통으로 이동", uk: "Перемістити в Кошик", pl: "Przenieś do Kosza");
            (!confirm_drop_menu(main, pt, act)).then_some(Ok(DROPEFFECT_NONE))
        }
        DropAt::File(target) => {
            before_menu(DROPEFFECT_LINK);
            let name = target.file_name().unwrap_or_default().to_string_lossy();
            let act = winrust_common::tf!("Открыть с помощью {name}", "Open with {name}", ar: "الفتح باستخدام {name}", zh: "使用 {name} 打开", tw: "以 {name} 開啟", ja: "{name} で開く", pt: "Abrir com {name}", es: "Abrir con {name}", de: "Mit {name} öffnen", fr: "Ouvrir avec {name}", tr: "{name} ile aç", ko: "{name}(으)로 열기", uk: "Відкрити за допомогою {name}", pl: "Otwórz za pomocą {name}");
            (!confirm_drop_menu(main, pt, &act)).then_some(Ok(DROPEFFECT_NONE))
        }
        _ => None,
    }
}

/// Shows a minimal right-drag action menu for non-folder targets (Recycle Bin, executables) so right-dragging never acts silently.
pub(super) fn confirm_drop_menu(main: isize, pt: &POINTL, action: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{AppendMenuW, CreatePopupMenu, DestroyMenu, MF_STRING, SetForegroundWindow as SysSetFg, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let cancel = winrust_common::t!("Отмена", "Cancel", ar: "إلغاء الأمر", ja: "キャンセル", pt: "Cancelar", zh: "取消", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소", uk: "Скасувати", pl: "Anuluj");
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() { return false; }
        AppendMenuW(menu, MF_STRING, 1, wide(action).as_ptr());
        AppendMenuW(menu, MF_STRING, 0, wide(cancel).as_ptr());
        SysSetFg(main as _);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, main as _, std::ptr::null());
        DestroyMenu(menu);
        cmd == 1
    }
}

/// What lies under a drop: a folder (its folder), the Recycle Bin, or a file to run with the dropped files (#1055).
pub(super) enum DropAt { Folder(PathBuf), Bin(PathBuf), File(PathBuf) }

impl DropAt {
    pub(super) fn path(&self) -> &Path {
        match self { DropAt::Folder(p) | DropAt::Bin(p) | DropAt::File(p) => p }
    }
}

/// Only programs take dropped files (Explorer's rule): a slip onto a document or a script must not open it.
pub fn takes_files(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["exe", "com", "bat", "cmd", "lnk"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub(super) fn drop_args(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join(" ")
}

/// Runs `target` with the dropped files as its command line, like Explorer's drop on a file (#1055).
pub fn open_with_files(h: HWND, target: &Path, paths: &[PathBuf]) {
    let params = drop_args(paths);
    let target = target.to_path_buf();
    let hw = h.0 as usize;
    std::thread::spawn(move || unsafe {
        let _com = crate::actions::ComGuard::init_sta();
        let run_as = crate::actions::link_runas(&target);
        crate::actions::shell_execute_path(hw as windows_sys::Win32::Foundation::HWND, &target, Some(&params), run_as);
    });
}


/// Creates a `.lnk` shortcut to `src` in folder `dest` and returns the file it made (#1017).
pub fn create_shortcut(src: &Path, dest: &Path) -> std::result::Result<PathBuf, String> {
    let name = src.file_name().ok_or_else(|| "no file name".to_string())?.to_string_lossy();
    write_shortcut(src, "", crate::jobs::free_name(dest, &format!("{name} - Shortcut.lnk"), false))
}

/// Writes the shortcut file `lnk` to `src`, started with `args`, and returns it.
pub fn write_shortcut(src: &Path, args: &str, lnk: PathBuf) -> std::result::Result<PathBuf, String> {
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
        if !args.is_empty() { link.SetArguments(&HSTRING::from(args)).map_err(|e| e.message())?; }
        link.cast::<IPersistFile>().map_err(|e| e.message())?.Save(PCWSTR(lnk_w.as_ptr()), true).map_err(|e| e.message())?;
    }
    Ok(lnk)
}

fn drag_data(hwnd: HWND, paths: &[PathBuf]) -> Result<IDataObject> {
    let data: IDataObject = ui(hwnd, paths)?;
    // Advertise async drop capability so Shell targets (including right-drag CFSFolder) transfer off our UI thread.
    if let Ok(cap) = data.cast::<IDataObjectAsyncCapability>() {
        let _ = unsafe { cap.SetAsyncMode(true) };
    }
    // A preference, not a restriction. Shell targets can still negotiate a move or an explicit link.
    if !paths.is_empty() && paths.iter().all(|p| p.is_absolute()) {
        // A read-only shell provider can reject SetData. Keep its original drag usable.
        let _ = super::clip::set_preference(&data, DROPEFFECT_COPY.0);
    }
    Ok(data)
}
#[repr(C)]
struct DropDesc { kind: i32, message: [u16; 260], insert: [u16; 260] }

fn drop_desc_format() -> FORMATETC {
    unsafe { FORMATETC { cfFormat: RegisterClipboardFormatW(w!("DropDescription")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 } }
}

/// Remember the source's own drag caption (for example 移动) so it can be restored after leaving an insertion gap.
pub(super) fn take_drop_description(o: &IDataObject) -> Option<Vec<u8>> {
    unsafe {
        let mut m = o.GetData(&drop_desc_format()).ok()?;
        let p = GlobalLock(m.u.hGlobal) as *const u8;
        if p.is_null() { ReleaseStgMedium(&mut m); return None; }
        let n = GlobalSize(m.u.hGlobal);
        let out = std::slice::from_raw_parts(p, n).to_vec();
        let _ = GlobalUnlock(m.u.hGlobal);
        ReleaseStgMedium(&mut m);
        Some(out)
    }
}

fn put_drop_desc(o: &IDataObject, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false; };
        let p = GlobalLock(hg) as *mut u8;
        if p.is_null() { let _ = GlobalFree(Some(hg)); return false; }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(hg);
        let mut med = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
        let ok = o.SetData(&drop_desc_format(), &med, true).is_ok();
        if !ok { ReleaseStgMedium(&mut med); }
        ok
    }
}

/// Set the shell's little drag caption to "插入" while the pointer is in an insertion gap; restore the original
/// caption elsewhere. Only the target has the live pointer position, so it updates this on the drag IDataObject.
pub(super) fn set_drop_description(o: &IDataObject, inserting: bool, original: Option<&[u8]>) -> bool {
    if !inserting {
        if let Some(bytes) = original { return put_drop_desc(o, bytes); }
    }
    let msg = if inserting {
        t!("Вставить", "Insert", ar: "إدراج", ja: "挿入", pt: "Inserir", zh: "插入", es: "Insertar", de: "Einfügen", fr: "Insérer", tr: "Ekle", tw: "插入", ko: "삽입", uk: "Вставити", pl: "Wstaw")
    } else {
        t!("Переместить", "Move", ja: "移動", pt: "Mover", zh: "移动", es: "Mover", de: "Verschieben", fr: "Déplacer", tr: "Taşı", tw: "移動", ko: "이동", uk: "Перемістити", pl: "Przenieś")
    };
    let mut d = DropDesc { kind: 2, message: [0; 260], insert: [0; 260] };
    for (slot, ch) in d.message.iter_mut().zip(msg.encode_utf16()) { *slot = ch; }
    let bytes = unsafe { std::slice::from_raw_parts(&d as *const _ as *const u8, std::mem::size_of::<DropDesc>()) };
    put_drop_desc(o, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{clip::preferred_drop_effect, fileop::{drop_onto_folder, item}};

    #[test]
    fn chat_drag_real_paths_and_copy_preference() {
        unsafe { OleInitialize(None).unwrap() };
        let root = std::env::temp_dir().join(format!("wr-drag-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let paths = [root.join("照片 測試.txt"), root.join("second.txt")];
        for p in &paths { std::fs::write(p, b"drag fixture").unwrap(); }
        let (actual, effect) = {
            let data = drag_data(HWND::default(), &paths).unwrap();
            (hdrop_paths(&data).unwrap(), preferred_drop_effect(&data))
        };
        let same = actual.len() == paths.len() && actual.iter().zip(&paths).all(|(a, b)| a.canonicalize().unwrap() == b.canonicalize().unwrap());
        for p in &paths { std::fs::remove_file(p).unwrap(); }
        std::fs::remove_dir(root).unwrap();
        unsafe { OleUninitialize() };
        assert!(same);
        assert_eq!(effect, Some(DROPEFFECT_COPY.0));
    }

    #[test]
    fn chat_drag_shell_receiver_keeps_sources_and_copies_exact_files() {
        unsafe { OleInitialize(None).unwrap() };
        let root = std::env::temp_dir().join(format!("wr-chat-copy-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let dest = root.join("收件區");
        std::fs::create_dir(&dest).unwrap();
        let paths = [root.join("測試 中文.txt"), root.join("second.bin")];
        for (i, p) in paths.iter().enumerate() { std::fs::write(p, [i as u8, 0, 255]).unwrap(); }
        {
            let data = drag_data(HWND::default(), &paths).unwrap();
            let folder = item(&dest).unwrap();
            drop_onto_folder(HWND::default(), &data, &folder).unwrap();
        }
        for _ in 0..100 {
            if paths.iter().all(|p| dest.join(p.file_name().unwrap()).is_file()) { break; }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 2);
        for (i, p) in paths.iter().enumerate() {
            let copy = dest.join(p.file_name().unwrap());
            assert_eq!(std::fs::read(p).unwrap(), [i as u8, 0, 255]);
            assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(p).unwrap());
            std::fs::remove_file(copy).unwrap();
            std::fs::remove_file(p).unwrap();
        }
        std::fs::remove_dir(dest).unwrap();
        std::fs::remove_dir(root).unwrap();
        unsafe { OleUninitialize() };
    }

    #[test]
    fn drop_description_turns_into_insert_and_restores() {
        unsafe { OleInitialize(None).unwrap() };
        let p = std::env::temp_dir().join(format!("wr-dropdesc-{}.txt", std::process::id()));
        std::fs::write(&p, b"x").unwrap();
        let data = drag_data(HWND::default(), std::slice::from_ref(&p)).unwrap();
        let orig = take_drop_description(&data);
        assert!(set_drop_description(&data, true, orig.as_deref()));
        let raw = take_drop_description(&data).unwrap();
        let d = unsafe { &*(raw.as_ptr() as *const DropDesc) };
        let want: Vec<u16> = t!("Вставить", "Insert", ar: "إدراج", ja: "挿入", pt: "Inserir", zh: "插入", es: "Insertar", de: "Einfügen", fr: "Insérer", tr: "Ekle", tw: "插入", ko: "삽입", uk: "Вставити", pl: "Wstaw").encode_utf16().collect();
        assert_eq!(d.kind, 2);
        assert_eq!(&d.message[..want.len()], &want[..]);
        assert!(set_drop_description(&data, false, orig.as_deref()));
        let after = take_drop_description(&data).unwrap();
        assert!(orig.as_ref().is_none_or(|o| *o == after));
        let _ = std::fs::remove_file(&p);
        unsafe { OleUninitialize() };
    }

    #[test]
    fn declined_drop_preserves_none_instead_of_drag_enter_move() {
        #[implement(IDropTarget)]
        struct DeclineAtDrop;
        impl IDropTarget_Impl for DeclineAtDrop_Impl {
            fn DragEnter(&self, _: Ref<'_, IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, eff: *mut DROPEFFECT) -> Result<()> {
                unsafe { *eff = DROPEFFECT_MOVE; }
                Ok(())
            }
            fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, eff: *mut DROPEFFECT) -> Result<()> {
                unsafe { *eff = DROPEFFECT_MOVE; }
                Ok(())
            }
            fn DragLeave(&self) -> Result<()> { Ok(()) }
            fn Drop(&self, _: Ref<'_, IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, eff: *mut DROPEFFECT) -> Result<()> {
                unsafe { *eff = DROPEFFECT_NONE; }
                Ok(())
            }
        }
        unsafe { OleInitialize(None).unwrap() };
        let p = std::env::temp_dir().join(format!("wr-decline-{}.txt", std::process::id()));
        std::fs::write(&p, b"x").unwrap();
        let data = drag_data(HWND::default(), std::slice::from_ref(&p)).unwrap();
        let target: IDropTarget = DeclineAtDrop.into();
        let res = drop_onto_target(&target, &data, POINTL { x: 0, y: 0 }, MODIFIERKEYS_FLAGS(0), DROPEFFECT_MOVE).unwrap();
        let _ = std::fs::remove_file(&p);
        unsafe { OleUninitialize() };
        assert_eq!(res, DROPEFFECT_NONE);
    }
}
