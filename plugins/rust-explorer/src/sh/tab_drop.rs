use std::{cell::RefCell, ffi::c_void, path::PathBuf};
use windows::{core::*, Win32::{Foundation::*, System::{Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject}, Ole::*, SystemServices::{MK_RBUTTON, MODIFIERKEYS_FLAGS}}, UI::{Shell::{CLSID_DragDropHelper, IDropTargetHelper}, WindowsAndMessaging::*}}};
use super::{drop_util::{ask, create_shortcut, drop_virtual_folder, has_hdrop_format, hdrop_paths, virtual_drop_effect}, fileop::has_virtual_files, drop::{from_bin, restore_dropped, to_do, transfer}};

/// Files dropped onto a tab or an address-bar breadcrumb go into that folder; holding over another tab
/// switches to it after a short hover so files can be dropped into its list instead.
#[implement(IDropTarget)]
struct TabDrop {
    main: isize,
    chrome: isize,
    dragged: RefCell<Vec<PathBuf>>,
    right: std::cell::Cell<bool>,
    virtual_files: std::cell::Cell<bool>,
    helper: Option<IDropTargetHelper>,
}

enum ChromeDrop {
    Tab(usize, PathBuf),
    Crumb(usize, PathBuf),
}

impl ChromeDrop {
    fn dir(&self) -> &PathBuf {
        match self { ChromeDrop::Tab(_, d) | ChromeDrop::Crumb(_, d) => d }
    }
}

thread_local! { static OVER: std::cell::Cell<Option<(usize, std::time::Instant)>> = const { std::cell::Cell::new(None) }; }

fn writable_target_dir(dir: &PathBuf) -> bool {
    if crate::no_folder(dir) || crate::zipx::split_zip(dir).is_some() { return false; }
    dir.is_dir() || (crate::sh::is_portable(dir) && dir.as_os_str() != crate::sh::PORTABLE)
}

impl TabDrop {
    /// The tab or breadcrumb folder under screen point `pt`, when something can be dropped there.
    fn target(&self, pt: &POINTL) -> Option<ChromeDrop> {
        let mut p = windows_sys::Win32::Foundation::POINT { x: pt.x, y: pt.y };
        unsafe { windows_sys::Win32::Graphics::Gdi::ScreenToClient(self.chrome as _, &mut p) };
        if let Some(i) = unsafe { crate::ui::tab_at(self.chrome as _, p.x, p.y) } {
            let dir = crate::ST.with(|c| c.try_borrow().ok().and_then(|s| s.tabs.get(i).map(|t| t.dir.clone())))?;
            return writable_target_dir(&dir).then_some(ChromeDrop::Tab(i, dir));
        }
        if !crate::ui::searching() {
            if let Some(i) = crate::ui::crumb_at_client(p.x, p.y) {
                let dir = crate::ui::crumb_path(i)?;
                return writable_target_dir(&dir).then_some(ChromeDrop::Crumb(i, dir));
            }
        }
        None
    }

    fn over(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
        let Some(dest) = self.target(pt) else {
            OVER.set(None);
            crate::ui::set_drop_crumb(self.chrome as _, None);
            return DROPEFFECT_NONE;
        };
        let to = dest.dir().clone();
        match &dest {
            ChromeDrop::Tab(i, _) => {
                crate::ui::set_drop_crumb(self.chrome as _, None);
                let i = *i;
                let active = crate::ST.with(|c| c.try_borrow().map_or(i, |s| s.active));
                match OVER.get() {
                    Some((j, since)) if j == i => {
                        if i != active && since.elapsed().as_millis() > 700 {
                            unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), crate::wm::WM_UI, WPARAM(1), LPARAM(i as isize)); }
                            OVER.set(None);
                        }
                    }
                    _ => OVER.set(Some((i, std::time::Instant::now()))),
                }
            }
            ChromeDrop::Crumb(seg, _) => {
                OVER.set(None);
                crate::ui::set_drop_crumb(self.chrome as _, Some(*seg));
            }
        }
        let link = DROPEFFECT(crate::drop_effect::shortcut(k.0, allowed.0));
        let eff = if self.virtual_files.get() {
            virtual_drop_effect(allowed)
        } else if link != DROPEFFECT_NONE {
            link
        } else {
            let dragged = self.dragged.borrow();
            let eff = transfer(k, allowed, &dragged, &to);
            if eff != DROPEFFECT_NONE && !dragged.is_empty() && !self.right.get() && to_do(dragged.clone(), &to, eff == DROPEFFECT_COPY).is_empty() {
                DROPEFFECT_NONE
            } else {
                eff
            }
        };
        if eff == DROPEFFECT_NONE {
            crate::ui::set_drop_crumb(self.chrome as _, None);
        }
        eff
    }

    fn notify_drop(&self, o: &Ref<'_, IDataObject>, pt: &POINTL, eff: DROPEFFECT) {
        if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) {
            let p = POINT { x: pt.x, y: pt.y };
            unsafe { let _ = h.Drop(obj, &p, eff); }
        }
    }
}

impl IDropTarget_Impl for TabDrop_Impl {
    fn DragEnter(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let has_hdrop = o.ok().is_ok_and(has_hdrop_format);
        let paths = if has_hdrop { o.ok().and_then(hdrop_paths).unwrap_or_default() } else { Vec::new() };
        self.virtual_files.set(paths.is_empty() && (has_hdrop || o.ok().is_ok_and(has_virtual_files)));
        *self.dragged.borrow_mut() = paths;
        self.right.set(k.contains(MK_RBUTTON));
        unsafe {
            *e = self.over(k, pt, *e);
            if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) {
                let p = POINT { x: pt.x, y: pt.y };
                let _ = h.DragEnter(HWND(self.chrome as *mut c_void), obj, &p, *e);
            }
        }
        Ok(())
    }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *e = self.over(k, pt, *e);
            if let Some(h) = &self.helper {
                let p = POINT { x: pt.x, y: pt.y };
                let _ = h.DragOver(&p, *e);
            }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        OVER.set(None);
        crate::ui::set_drop_crumb(self.chrome as _, None);
        if let Some(h) = &self.helper { unsafe { let _ = h.DragLeave(); } }
        Ok(())
    }
    fn Drop(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        OVER.set(None);
        crate::ui::set_drop_crumb(self.chrome as _, None);
        let allowed = unsafe { *e };
        unsafe { *e = DROPEFFECT_NONE };
        let Some(dest) = self.target(pt) else {
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            return Ok(());
        };
        let to = dest.dir().clone();
        if self.right.get() {
            self.notify_drop(&o, pt, DROPEFFECT_COPY);
            unsafe { *e = ask(self.main, o.ok()?, &self.dragged.borrow(), pt, allowed, &to)? };
            return Ok(());
        }
        let paths = if self.virtual_files.get() {
            let late_paths = o.ok().and_then(hdrop_paths).unwrap_or_default();
            if late_paths.is_empty() {
                let eff = drop_virtual_folder(self.main, o.ok()?, &to, *pt, k, allowed)?;
                unsafe { *e = eff };
                self.notify_drop(&o, pt, eff);
                return Ok(());
            }
            late_paths
        } else {
            hdrop_paths(o.ok()?)?
        };
        if from_bin(&paths) {
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            return restore_dropped(self.main, &paths, &to);
        } // as in the list: `e` says none, the source deletes nothing
        if crate::drop_effect::shortcut(k.0, allowed.0) == DROPEFFECT_LINK.0 {
            let mut made = false;
            for p in &paths {
                match create_shortcut(p, &to) {
                    Ok(_) => made = true,
                    Err(e) => crate::warn(self.main as *mut c_void, &e),
                }
            }
            let eff = if made { DROPEFFECT_LINK } else { DROPEFFECT_NONE };
            unsafe { *e = eff };
            self.notify_drop(&o, pt, eff);
            if made {
                unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), crate::WM_APP, WPARAM(0), LPARAM(0)); }
            }
            return Ok(());
        }
        // a folder never goes into itself
        let eff = transfer(k, allowed, &paths, &to);
        let copy = eff == DROPEFFECT_COPY;
        let paths: Vec<PathBuf> = to_do(paths, &to, copy).into_iter().filter(|p| !to.starts_with(p)).collect();
        if paths.is_empty() || eff == DROPEFFECT_NONE {
            self.notify_drop(&o, pt, DROPEFFECT_NONE);
            return Ok(());
        }
        self.notify_drop(&o, pt, eff);
        unsafe { *e = super::drop_async::dispatch_drop(self.main, o.ok().ok(), paths, to, !copy, eff, crate::actions::AfterTransfer::Refresh) };
        Ok(())
    }
}

pub fn register_tab_drop(chrome: *mut c_void, main: isize) -> Result<()> {
    let helper = unsafe { CoCreateInstance::<_, IDropTargetHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok() };
    let t: IDropTarget = TabDrop { main, chrome: chrome as isize, dragged: Default::default(), right: Default::default(), virtual_files: Default::default(), helper }.into();
    super::drop::lifetime::register(HWND(chrome), &t)
}

#[cfg(test)]
mod drop_tests {
    use std::path::PathBuf;

    #[test]
    fn only_programs_take_dropped_files() {
        assert!(super::super::drop_util::takes_files(&PathBuf::from(r"C:\a\tool.EXE")));
        for name in ["notes.txt", "page.hta", "run.vbs", "setup.msi", "noext"] {
            assert!(!super::super::drop_util::takes_files(&PathBuf::from(name)), "{name}");
        }
    }

    #[test]
    fn dropped_files_become_quoted_arguments() {
        let paths = [PathBuf::from(r"C:\a b\one.txt"), PathBuf::from(r"D:\two.txt")];
        assert_eq!(super::super::drop_util::drop_args(&paths), r#""C:\a b\one.txt" "D:\two.txt""#);
    }

    #[test]
    fn alt_drop_creates_a_shortcut_with_a_free_name() {
        use windows::{core::{PCWSTR, Interface}, Win32::{System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, IPersistFile, COINIT_APARTMENTTHREADED, STGM_READ}, UI::Shell::{IShellLinkW, ShellLink}}};
        use std::ptr;
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let base = std::env::temp_dir().join(format!("rx-shortcut-{}", std::process::id()));
        let (dest, src) = (base.join("dest"), base.join("src dir"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        let file = src.join("a file.txt");
        std::fs::write(&file, "x").unwrap();
        let a = super::super::drop_util::create_shortcut(&file, &dest).unwrap();
        assert_eq!(a.file_name().unwrap(), "a file.txt - Shortcut.lnk");
        let b = super::super::drop_util::create_shortcut(&file, &dest).unwrap();
        assert_eq!(b.file_name().unwrap(), "a file.txt - Shortcut (2).lnk");
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            l.cast::<IPersistFile>().unwrap().Load(PCWSTR(super::super::fileop::wide(&a).as_ptr()), STGM_READ).unwrap();
            let mut buf = [0u16; 1024];
            l.GetPath(&mut buf, ptr::null_mut(), 0).unwrap();
            let n = buf.iter().position(|&c| c == 0).unwrap();
            // GetPath can return the 8.3 short form (RUNNER~1), so compare resolved paths.
            let got = std::fs::canonicalize(String::from_utf16_lossy(&buf[..n])).unwrap();
            let want = std::fs::canonicalize(&file).unwrap();
            assert_eq!(got, want);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_drop_that_changes_nothing_is_skipped() {
        let p = |s: &str| PathBuf::from(s);
        let to = p(r"C:\a");
        assert!(super::super::drop::to_do(vec![p(r"C:\a")], &p(r"C:\a\child"), true).is_empty());
        let list = || vec![p(r"C:\a"), p(r"C:\a\x.txt"), p(r"C:\b\y.txt")];
        assert_eq!(super::super::drop::to_do(list(), &to, false), [p(r"C:\b\y.txt")]);
        assert_eq!(super::super::drop::to_do(list(), &to, true), [p(r"C:\a\x.txt"), p(r"C:\b\y.txt")]); // Ctrl: a copy next to it
    }

    #[test]
    fn ctrl_copies_and_shift_moves_like_explorer() {
        let (c, d) = (PathBuf::from(r"C:\a\x.txt"), PathBuf::from(r"D:\b"));
        let any = windows::Win32::System::Ole::DROPEFFECT(windows::Win32::System::Ole::DROPEFFECT_COPY.0 | windows::Win32::System::Ole::DROPEFFECT_MOVE.0);
        let effect = |keys, to: &PathBuf| super::super::drop::transfer(windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS(keys), any, std::slice::from_ref(&c), to);
        let copies = |keys, to: &PathBuf| effect(keys, to) == windows::Win32::System::Ole::DROPEFFECT_COPY;
        assert!(copies(0, &d)); // another drive copies
        assert!(!copies(0, &PathBuf::from(r"C:\b"))); // the same drive moves
        assert!(copies(8, &PathBuf::from(r"C:\b"))); // Ctrl
        assert!(!copies(4, &d)); // Shift
        assert!(effect(12, &d) == windows::Win32::System::Ole::DROPEFFECT_NONE); // both ask for a shortcut: never a transfer
    }

    fn encode_descriptor_name(name: &str) -> [u16; 260] {
        let mut buf = [0u16; 260];
        for (dst, src) in buf[..259].iter_mut().zip(name.encode_utf16()) {
            *dst = src;
        }
        buf
    }

    #[test]
    fn encode_descriptor_name_always_nul_terminates() {
        let long_name = "a".repeat(300);
        let out = encode_descriptor_name(&long_name);
        assert_eq!(out[259], 0);
        assert_eq!(out[258], b'a' as u16);
    }

    #[test]
    fn paste_data_object_transfers_virtual_rdp_files() {
        use windows::{core::*, Win32::{Foundation::*, System::{Com::*, DataExchange::RegisterClipboardFormatW, Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock}, Ole::*}, UI::Shell::*}};

        #[implement(IDataObject)]
        struct VirtualFiles {
            cf_desc: u16,
            cf_contents: u16,
            cf_effect: u16,
            items: Vec<(String, bool, Vec<u8>)>,
        }

        impl IDataObject_Impl for VirtualFiles_Impl {
            fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
                unsafe {
                    let f = &*f;
                    if f.cfFormat == self.cf_desc && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0 {
                        let header = size_of::<u32>();
                        let elem = size_of::<FILEDESCRIPTORW>();
                        let hg = GlobalAlloc(GMEM_MOVEABLE, header + elem * self.items.len())?;
                        let base = GlobalLock(hg) as *mut u8;
                        if base.is_null() {
                            let _ = GlobalFree(Some(hg));
                            return Err(E_OUTOFMEMORY.into());
                        }
                        std::ptr::write_unaligned(base as *mut u32, self.items.len() as u32);
                        for (i, (name, is_dir, data)) in self.items.iter().enumerate() {
                            let mut fd: FILEDESCRIPTORW = std::mem::zeroed();
                            fd.dwFlags = (FD_ATTRIBUTES.0 | FD_FILESIZE.0) as u32;
                            fd.dwFileAttributes = if *is_dir { 0x10 } else { 0x80 };
                            fd.nFileSizeLow = data.len() as u32;
                            fd.cFileName = encode_descriptor_name(name);
                            std::ptr::write_unaligned(base.add(header + i * elem) as *mut FILEDESCRIPTORW, fd);
                        }
                        let _ = GlobalUnlock(hg);
                        return Ok(STGMEDIUM {
                            tymed: TYMED_HGLOBAL.0 as u32,
                            u: STGMEDIUM_0 { hGlobal: hg },
                            pUnkForRelease: std::mem::ManuallyDrop::new(None),
                        });
                    }
                    if f.cfFormat == self.cf_contents && (f.tymed & TYMED_ISTREAM.0 as u32) != 0 {
                        let idx = usize::try_from(f.lindex).map_err(|_| Error::from(DV_E_LINDEX))?;
                        let (_, _, data) = self.items.get(idx).ok_or_else(|| Error::from(DV_E_LINDEX))?;
                        let stm = SHCreateMemStream(Some(data)).ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
                        return Ok(STGMEDIUM {
                            tymed: TYMED_ISTREAM.0 as u32,
                            u: STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new(Some(stm)) },
                            pUnkForRelease: std::mem::ManuallyDrop::new(None),
                        });
                    }
                    if f.cfFormat == self.cf_effect && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0 {
                        let hg = GlobalAlloc(GMEM_MOVEABLE, 4)?;
                        let ptr = GlobalLock(hg) as *mut u32;
                        if ptr.is_null() {
                            let _ = GlobalFree(Some(hg));
                            return Err(E_OUTOFMEMORY.into());
                        }
                        *ptr = DROPEFFECT_COPY.0;
                        let _ = GlobalUnlock(hg);
                        return Ok(STGMEDIUM {
                            tymed: TYMED_HGLOBAL.0 as u32,
                            u: STGMEDIUM_0 { hGlobal: hg },
                            pUnkForRelease: std::mem::ManuallyDrop::new(None),
                        });
                    }
                    Err(DV_E_FORMATETC.into())
                }
            }
            fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> { Err(E_NOTIMPL.into()) }
            fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
                unsafe {
                    let f = &*f;
                    let ok = (f.cfFormat == self.cf_desc && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0)
                        || (f.cfFormat == self.cf_contents && (f.tymed & TYMED_ISTREAM.0 as u32) != 0 && (f.lindex == -1 || (f.lindex >= 0 && (f.lindex as usize) < self.items.len())))
                        || (f.cfFormat == self.cf_effect && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0);
                    if ok { S_OK } else { DV_E_FORMATETC }
                }
            }
            fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
                unsafe { if !out.is_null() { (*out).ptd = std::ptr::null_mut(); } }
                DATA_S_SAMEFORMATETC
            }
            fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> { Ok(()) }
            fn EnumFormatEtc(&self, dir: u32) -> Result<IEnumFORMATETC> {
                if dir != DATADIR_GET.0 as u32 {
                    return Err(E_NOTIMPL.into());
                }
                let fmts = [
                    FORMATETC { cfFormat: self.cf_desc, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 },
                    FORMATETC { cfFormat: self.cf_contents, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_ISTREAM.0 as u32 },
                    FORMATETC { cfFormat: self.cf_effect, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 },
                ];
                unsafe { SHCreateStdEnumFmtEtc(&fmts) }
            }
            fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> Result<u32> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
            fn DUnadvise(&self, _: u32) -> Result<()> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
            fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
        }

        unsafe { let _ = OleInitialize(None); }
        let dir = std::env::temp_dir().join(format!("rust-explorer-rdp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let data: IDataObject = unsafe {
            VirtualFiles {
                cf_desc: RegisterClipboardFormatW(w!("FileGroupDescriptorW")) as u16,
                cf_contents: RegisterClipboardFormatW(w!("FileContents")) as u16,
                cf_effect: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16,
                items: vec![
                    ("hello.txt".into(), false, b"from rdp".to_vec()),
                    ("sub".into(), true, vec![]),
                    (r"sub\nested.txt".into(), false, b"nested payload".to_vec()),
                ],
            }.into()
        };

        // Verify IFileOperation::CopyItems alone rejects virtual FileGroupDescriptorW data (reproduces #617)
        let copy_items_hr = unsafe {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).unwrap();
            let dest = super::super::fileop::item(&dir).unwrap();
            fo.CopyItems(&data, &dest)
        };
        assert!(copy_items_hr.is_err(), "expected IFileOperation::CopyItems to reject virtual FileGroupDescriptorW data");

        // Verify paste_data_object succeeds and materializes both files and subdirectories
        super::super::fileop::paste_data_object(HWND::default(), &data, &dir).expect("paste_data_object should transfer virtual files");
        assert_eq!(std::fs::read(dir.join("hello.txt")).unwrap(), b"from rdp");
        assert_eq!(std::fs::read(dir.join("sub").join("nested.txt")).unwrap(), b"nested payload");

        // Verify non-file virtual data objects (e.g. plain text / URLs) are not pasted as files
        let empty_data: IDataObject = VirtualFiles {
            cf_desc: 0,
            cf_contents: 0,
            cf_effect: 0,
            items: vec![],
        }.into();
        assert!(!super::super::fileop::has_virtual_files(&empty_data));
        assert!(super::super::fileop::paste_data_object(HWND::default(), &empty_data, &dir).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_hdrop_delegates_to_shell_folder_drop_target() {
        use windows::{core::*, Win32::{Foundation::*, System::{Com::*, Memory::{GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock}, Ole::*, SystemServices::MODIFIERKEYS_FLAGS}, UI::Shell::*}};

        #[implement(IDataObject)]
        struct EmptyHdrop;

        impl IDataObject_Impl for EmptyHdrop_Impl {
            fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
                unsafe {
                    let f = &*f;
                    if f.cfFormat != CF_HDROP.0 || (f.tymed & TYMED_HGLOBAL.0 as u32) == 0 {
                        return Err(DV_E_FORMATETC.into());
                    }
                    let hg = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size_of::<DROPFILES>() + 4)?;
                    let p = GlobalLock(hg) as *mut DROPFILES;
                    if p.is_null() { let _ = GlobalFree(Some(hg)); return Err(E_OUTOFMEMORY.into()); }
                    (*p).pFiles = size_of::<DROPFILES>() as u32;
                    (*p).fWide = TRUE;
                    let _ = GlobalUnlock(hg);
                    Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) })
                }
            }
            fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> { Err(E_NOTIMPL.into()) }
            fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
                unsafe { if (*f).cfFormat == CF_HDROP.0 && ((*f).tymed & TYMED_HGLOBAL.0 as u32) != 0 { S_OK } else { DV_E_FORMATETC } }
            }
            fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
                unsafe { if !out.is_null() { (*out).ptd = std::ptr::null_mut(); } }
                DATA_S_SAMEFORMATETC
            }
            fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> { Err(E_NOTIMPL.into()) }
            fn EnumFormatEtc(&self, dir: u32) -> Result<IEnumFORMATETC> {
                if dir != DATADIR_GET.0 as u32 { return Err(E_NOTIMPL.into()); }
                let fmts = [FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }];
                unsafe { SHCreateStdEnumFmtEtc(&fmts) }
            }
            fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> Result<u32> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
            fn DUnadvise(&self, _: u32) -> Result<()> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
            fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
        }

        unsafe { let _ = OleInitialize(None); }
        let dir = std::env::temp_dir().join(format!("rust-explorer-empty-hdrop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let data: IDataObject = EmptyHdrop.into();
        assert!(super::super::drop_util::has_hdrop_format(&data));
        assert!(super::super::drop_util::hdrop_paths(&data).unwrap().is_empty());
        assert_eq!(super::super::drop_util::virtual_drop_effect(DROPEFFECT_COPY | DROPEFFECT_MOVE), DROPEFFECT_COPY);
        assert_eq!(super::super::drop_util::virtual_drop_effect(DROPEFFECT_MOVE), DROPEFFECT_MOVE);
        assert!(!super::super::drop::from_bin(&[]));

        let eff = super::super::drop_util::drop_onto_folder_at(
            HWND::default(),
            &data,
            &dir,
            POINTL { x: 100, y: 100 },
            MODIFIERKEYS_FLAGS(0),
            DROPEFFECT_COPY | DROPEFFECT_MOVE,
        ).expect("empty CF_HDROP should delegate cleanly to CFSFolder IDropTarget");
        assert_eq!(eff, DROPEFFECT_COPY);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
