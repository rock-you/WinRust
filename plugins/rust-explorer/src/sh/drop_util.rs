use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::{Path, PathBuf}};
use windows::{core::*, Win32::{Foundation::*, System::{Com::*, Ole::*}, UI::{Shell::*, WindowsAndMessaging::*}}};
use super::clip::ui;

/// Starts an OLE drag of `paths`. A non-null `list` supplies the shell's default drag image; desktop icon drags
/// pass null and draw their own live, snapped target preview.
pub fn drag(h: *mut c_void, list: *mut c_void, paths: &[PathBuf]) -> Result<()> {
    unsafe {
        let hwnd = HWND(h);
        let data = drag_data(hwnd, paths)?;
        if !list.is_null() {
            if let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) {
                let _ = helper.InitializeFromWindow(Some(HWND(list)), None, &data);
            }
        }
        SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
        Ok(())
    }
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
    let dir = target.parent().map(|p| p.to_path_buf());
    let hw = h.0 as usize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let ut = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
        let (file, args) = (ut(target.as_os_str()), params.encode_utf16().chain([0]).collect::<Vec<u16>>());
        let d = dir.as_ref().map(|p| ut(p.as_os_str()));
        let dptr = d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        let open = ut(std::ffi::OsStr::new("open"));
        let hw = HWND(hw as *mut c_void);
        let r = ShellExecuteW(Some(hw), PCWSTR(open.as_ptr()), PCWSTR(file.as_ptr()), PCWSTR(args.as_ptr()), PCWSTR(dptr), SW_SHOWNORMAL);
        if crate::actions::try_default_verb(r.0 as isize, GetLastError().0) {
            ShellExecuteW(Some(hw), PCWSTR::null(), PCWSTR(file.as_ptr()), PCWSTR(args.as_ptr()), PCWSTR(dptr), SW_SHOWNORMAL);
        }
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
    // A preference, not a restriction. Shell targets can still negotiate a move or an explicit link.
    if !paths.is_empty() && paths.iter().all(|p| p.is_absolute()) {
        // A read-only shell provider can reject SetData. Keep its original drag usable.
        let _ = super::clip::set_preference(&data, DROPEFFECT_COPY.0);
    }
    Ok(data)
}
#[cfg(test)]
use super::{clip::preferred_drop_effect, fileop::{drop_onto_folder, item}};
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
    let same = actual.len() == paths.len() && actual.iter().zip(&paths).all(|(a,b)| a.canonicalize().unwrap() == b.canonicalize().unwrap());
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
