//! The shell's shortcut arrow overlay: %SystemRoot%\System32\imageres.dll icon 163 (the blue arrow in a
//! white rounded square that Explorer puts at the bottom-left of .lnk and .url icons), cached per icon size.
//! Windows' own setting for another arrow, or none (a blank icon), comes first: "Shell Icons" value 29 (#3778).
//! Users can also toggle shortcut arrows off across the desktop and folder windows (#3949).
#![allow(unsafe_op_in_unsafe_fn)]
use std::{cell::RefCell, collections::HashMap, fs, path::{Path, PathBuf}, ptr, sync::{OnceLock, atomic::{AtomicBool, Ordering::Relaxed}}};
use windows_sys::Win32::{Foundation::*, Graphics::{Gdi::{HDC, InvalidateRect}, GdiPlus::*}, System::LibraryLoader::*, UI::{Shell::SHDefExtractIconW, WindowsAndMessaging::*}};
use winrust_common::t;
use crate::{desk_icons, w};

static SHOWN: AtomicBool = AtomicBool::new(true);

/// Present when the user chose to hide shortcut arrows on desktop and folder icons (#3949).
fn marker() -> PathBuf { crate::place_file().with_file_name("no-shortcut-arrows") }

pub(crate) fn load_in(path: &Path) -> bool { !path.exists() }

pub(crate) fn set_in(path: &Path, show: bool) -> bool {
    if show {
        fs::remove_file(path).map_or_else(|e| e.kind() == std::io::ErrorKind::NotFound, |()| true)
    } else {
        if let Some(d) = path.parent() {
            if fs::create_dir_all(d).is_err() { return false; }
        }
        fs::write(path, "1").is_ok()
    }
}

/// Cached visibility state: `true` by default, `false` when shortcut arrows are hidden.
pub(crate) fn shown() -> bool { SHOWN.load(Relaxed) }

/// Re-reads the marker file into the cache; returns `true` when the state changed.
pub(crate) fn reload() -> bool {
    let now = load_in(&marker());
    SHOWN.swap(now, Relaxed) != now
}

/// Registered broadcast message so every open rust-explorer window and `--desktop` sync immediately.
pub(crate) fn msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w("WinRustShortcutArrowsChanged").as_ptr()) })
}

/// Allows `WinRustShortcutArrowsChanged` across UIPI boundaries between elevated and standard windows.
pub(crate) fn allow_broadcast(h: HWND) {
    let m = msg();
    if m != 0 && !h.is_null() {
        unsafe { ChangeWindowMessageFilterEx(h, m, MSGFLT_ALLOW, ptr::null_mut()); }
    }
}

/// Repaints this desktop or folder window after the shortcut arrow toggle changes.
pub(crate) fn apply(h: HWND) {
    if crate::desk() {
        let list = crate::ST.with_borrow(|st| st.list);
        unsafe {
            if !list.is_null() { crate::desk_alpha::invalidate_wallpaper(list); }
            crate::redraw_desktop(h);
        }
        return;
    }
    let (main_list, glist, active) = crate::ST.with_borrow(|st| (st.main_list, st.glist, st.list));
    unsafe {
        for l in [main_list, glist] {
            if !l.is_null() { InvalidateRect(l, ptr::null(), 1); }
        }
        if !active.is_null() && active != main_list && active != glist {
            InvalidateRect(active, ptr::null(), 1);
        }
    }
}

/// Menu switch: toggles the marker file, repaints this window live, and broadcasts to other windows.
pub(crate) fn flip(h: HWND) {
    let next = !load_in(&marker());
    if !set_in(&marker(), next) { return; }
    SHOWN.store(next, Relaxed);
    apply(h);
    let m = msg();
    if m != 0 { unsafe { PostMessageW(HWND_BROADCAST, m, h as usize, 0); } }
}

pub(crate) fn label() -> &'static str {
    t!("Стрелки ярлыков", "Shortcut arrows", ar: "أسهم الاختصارات", ja: "ショートカットの矢印", pt: "Setas de atalho", zh: "快捷方式箭头", cs: "Šipky zástupců", es: "Flechas de acceso directo", de: "Verknüpfungspfeile", fr: "Flèches de raccourci", tr: "Kısayol okları", tw: "捷徑箭頭", ko: "바로 가기 화살표", uk: "Стрілки ярликів", pl: "Strzałki skrótów")
}

struct CachedArrow { gp: *mut GpBitmap, _buf: Box<[u32]> }
impl Drop for CachedArrow {
    fn drop(&mut self) { if !self.gp.is_null() { unsafe { GdipDisposeImage(self.gp as *mut GpImage); } } }
}

thread_local! {
    static ARROW: RefCell<HashMap<i32, CachedArrow>> = RefCell::new(HashMap::new());
}

/// True for the file types Windows draws the shortcut arrow on.
pub(crate) fn is_shortcut_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.ends_with(".lnk") || lower.ends_with(".url")
}

/// "file,index" as the registry holds it; the index may be missing or negative (a resource id).
fn icon_location(text: &str) -> Option<(String, i32)> {
    let (file, index) = text.rsplit_once(',').and_then(|(f, i)| Some((f, i.trim().parse().ok()?))).unwrap_or((text, 0));
    let file = crate::newfile::expand_env(file.trim().trim_matches('"'));
    (!file.is_empty()).then_some((file, index))
}

/// The icon Windows is told to use instead of its arrow, scaled to `px`; None when nothing is set or it cannot be read.
unsafe fn load_custom(px: i32) -> Option<(Box<[u32]>, *mut GpBitmap)> {
    let text = winrust_common::reg::get_text(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Icons", "29")?;
    let (file, index) = icon_location(&text)?;
    load_file(&file, index, px)
}

unsafe fn load_file(file: &str, index: i32, px: i32) -> Option<(Box<[u32]>, *mut GpBitmap)> {
    let mut hi: HICON = ptr::null_mut();
    if SHDefExtractIconW(w(file).as_ptr(), index, 0, &mut hi, ptr::null_mut(), px as u32 & 0xFFFF) != 0 || hi.is_null() { return None; }
    let ext = desk_icons::hicon_pixels(hi);
    DestroyIcon(hi);
    let (sw, sh, src) = ext?;
    desk_icons::scale_to_px(sw, sh, src, px)
}

/// Loads the arrow from imageres.dll (RT_GROUP_ICON 163, its largest RT_ICON = 256 px) and scales it to `px`.
unsafe fn load_arrow(px: i32) -> Option<(Box<[u32]>, *mut GpBitmap)> {
    let root = std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), std::path::PathBuf::from);
    let dll = root.join(r"System32\imageres.dll");
    let hmod = LoadLibraryExW(w(&dll.to_string_lossy()).as_ptr(), ptr::null_mut(), LOAD_LIBRARY_AS_DATAFILE);
    if hmod.is_null() { return None; }
    let hi = (|| {
        let (rt_group, rt_icon) = (14usize as *const u16, 3usize as *const u16); // RT_GROUP_ICON, RT_ICON
        let grp = FindResourceW(hmod, 163usize as *const u16, rt_group);
        if grp.is_null() { return None; }
        let g = LockResource(LoadResource(hmod, grp)) as *const u8;
        if g.is_null() { return None; }
        let count = *(g.add(4) as *const u16) as usize;
        let (mut best_w, mut best_id) = (0u16, 0u16);
        for i in 0..count {
            let e = g.add(6 + i * 14);
            let width = if *e == 0 { 256 } else { *e as u16 };
            if width > best_w { best_w = width; best_id = *(e.add(12) as *const u16); }
        }
        if best_id == 0 { return None; }
        let res = FindResourceW(hmod, best_id as usize as *const u16, rt_icon);
        if res.is_null() { return None; }
        let size = SizeofResource(hmod, res);
        let bits = LockResource(LoadResource(hmod, res));
        if bits.is_null() || size == 0 { return None; }
        let hicon = CreateIconFromResourceEx(bits as *const u8, size, 1, 0x0003_0000, 0, 0, 0);
        if hicon.is_null() { None } else { Some(hicon) }
    })();
    FreeLibrary(hmod);
    let hi = hi?;
    let ext = desk_icons::hicon_pixels(hi);
    DestroyIcon(hi);
    let (sw, sh, src) = ext?;
    desk_icons::scale_to_px(sw, sh, src, px)
}

/// Cache-only lookup: callers holding a surface borrow call `ensure` before painting.
pub(crate) fn get(px: i32) -> *mut GpBitmap {
    if !shown() { return ptr::null_mut(); }
    ARROW.with_borrow(|m| m.get(&px).map_or(ptr::null_mut(), |c| c.gp))
}

/// The arrow bitmap for `px`, built once (never call inside a `SURFACE` borrow).
pub(crate) unsafe fn ensure(px: i32) -> *mut GpBitmap {
    if px <= 0 || !shown() { return ptr::null_mut(); }
    let hit = get(px);
    if !hit.is_null() { return hit; }
    let Some((buf, gp)) = load_custom(px).or_else(|| load_arrow(px)) else { return ptr::null_mut(); };
    ARROW.with_borrow_mut(|m| { m.insert(px, CachedArrow { gp, _buf: buf }); });
    gp
}

/// Draws the arrow over the square icon area at `(x, y, px)` on a GDI DC (details rows, file windows).
pub(crate) unsafe fn draw_overlay(dc: HDC, x: i32, y: i32, px: i32) {
    if px <= 0 || !shown() { return; }
    let gp = ensure(px);
    if gp.is_null() { return; }
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipDrawImageRectI(g, gp as *mut GpImage, x, y, px, px);
        GdipDeleteGraphics(g);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_extensions_are_recognized_case_insensitively() {
        assert!(is_shortcut_name("Chrome.LNK"));
        assert!(is_shortcut_name(r"C:\Users\Public\Desktop\video.url"));
        assert!(!is_shortcut_name("notes.txt"));
        assert!(!is_shortcut_name("shortcut.lnk.txt"));
    }

    #[test]
    fn the_registry_names_a_file_and_an_icon_in_it() {
        let windir = std::env::var("windir").unwrap();
        assert_eq!(icon_location(r"%windir%\System32\shell32.dll,-50"), Some((format!(r"{windir}\System32\shell32.dll"), -50)));
        assert_eq!(icon_location(r#""C:\a, b\blank.ico", 0"#), Some((r"C:\a, b\blank.ico".into(), 0)));
        assert_eq!(icon_location(r"C:\a, b\blank.ico"), Some((r"C:\a, b\blank.ico".into(), 0)));
        assert_eq!(icon_location(" "), None);
    }

    /// The usual way to hide the arrow: it must draw nothing, not fall back to the stock arrow or a black square.
    #[test]
    fn a_blank_icon_draws_nothing() {
        let mut ico: Vec<u8> = vec![0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0];
        for v in [40u32 + 1024 + 64, 22, 40, 16, 32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] { ico.extend(v.to_le_bytes()); }
        ico.extend([0; 1024]); // clear pixels
        ico.extend([0xFF; 64]); // and a mask that hides all of them
        let file = std::env::temp_dir().join(format!("rx-blank-{}.ico", std::process::id()));
        std::fs::write(&file, ico).unwrap();
        unsafe {
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
            inp.GdiplusVersion = 1;
            assert_eq!(GdiplusStartup(&mut tok, &inp, ptr::null_mut()), 0);
            let loaded = load_file(&file.to_string_lossy(), 0, 48).map(|(buf, gp)| { GdipDisposeImage(gp as *mut GpImage); buf });
            GdiplusShutdown(tok);
            let _ = std::fs::remove_file(&file);
            assert!(loaded.expect("the icon loads").iter().all(|&p| p == 0));
        }
    }

    struct Guard {
        _lock: std::sync::MutexGuard<'static, ()>,
        prev: bool,
    }
    impl Drop for Guard {
        fn drop(&mut self) { SHOWN.store(self.prev, Relaxed); }
    }
    fn force_for_test(on: bool) -> Guard {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = SHOWN.swap(on, Relaxed);
        Guard { _lock, prev }
    }

    #[test]
    fn marker_persistence_defaults_to_shown_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("rx-shortcut-arrow-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("no-shortcut-arrows");
        assert!(load_in(&path));
        assert!(set_in(&path, true)); // idempotent when marker is already absent
        assert!(set_in(&path, false));
        assert!(!load_in(&path));
        assert!(set_in(&path, true));
        assert!(load_in(&path));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hiding_arrows_suppresses_get_and_ensure_without_breaking_shortcut_detection() {
        let _g = force_for_test(false);
        assert!(!shown());
        assert!(get(48).is_null());
        assert!(unsafe { ensure(48) }.is_null());
        assert!(is_shortcut_name("App.lnk"));
        assert!(is_shortcut_name("Site.URL"));
    }

    #[test]
    fn arrow_loads_from_imageres_and_sits_in_the_bottom_left() {
        let _g = force_for_test(true);
        unsafe {
            let (mut tok, mut inp): (usize, windows_sys::Win32::Graphics::GdiPlus::GdiplusStartupInput) = (0, std::mem::zeroed());
            inp.GdiplusVersion = 1;
            assert_eq!(windows_sys::Win32::Graphics::GdiPlus::GdiplusStartup(&mut tok, &inp, ptr::null_mut()), 0);
            let _ = ensure(48);
            let ok = ARROW.with_borrow(|m| {
                let Some(c) = m.get(&48) else { return false; };
                if c._buf.len() != 48 * 48 { return false; }
                let (mut top, mut bottom_right, mut any) = (0usize, 0usize, 0usize);
                for y in 0..48 { for x in 0..48 {
                    if c._buf[y * 48 + x] >> 24 > 8 { any += 1; if y < 24 { top += 1; } else if x >= 24 { bottom_right += 1; } }
                }}
                any > 100 && top == 0 && bottom_right == 0
            });
            windows_sys::Win32::Graphics::GdiPlus::GdiplusShutdown(tok);
            assert!(ok, "the arrow should be opaque only in the bottom-left quadrant");
        }
    }
}