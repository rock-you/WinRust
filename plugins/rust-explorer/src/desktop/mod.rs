//! rust-explorer: the desktop: icon options and its background menu.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

mod app_menu;
mod menu;
pub(super) use menu::bg_menu;

thread_local! {
    pub(super) static DESK_IL: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    pub(super) static DESK_FONT: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    pub(super) static DESK_ICON_MAP: std::cell::RefCell<std::collections::HashMap<i32, i32>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

type BinStamp = Vec<(String, Option<std::time::SystemTime>)>;

fn bin_query_needed(last: Option<&BinStamp>, now: &BinStamp, known: bool) -> bool {
    !known || last.map(Vec::as_slice) != Some(now.as_slice())
}

/// Write times of each local drive's user `$Recycle.Bin\<sid>` folder; no handle is kept open (safe for eject).
fn bin_stamp(sid: &str) -> BinStamp {
    recycle::drives()
        .into_iter()
        .map(|root| {
            let mtime = fs::metadata(format!(r"{root}$Recycle.Bin\{sid}")).and_then(|m| m.modified()).ok();
            (root, mtime)
        })
        .collect()
}

fn wake_bin_worker() {
    use std::sync::{OnceLock, mpsc::{SyncSender, sync_channel}};
    static BIN_TX: OnceLock<SyncSender<()>> = OnceLock::new();
    let tx = BIN_TX.get_or_init(|| {
        let (tx, rx) = sync_channel::<()>(1);
        std::thread::spawn(move || {
            use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
            let sid = recycle::user_sid();
            let mut last: Option<BinStamp> = None;
            while rx.recv().is_ok() {
                let stamp = sid.as_deref().map(bin_stamp);
                let known = BIN_FULL.load(Relaxed) != 0;
                if let Some(now) = stamp.as_ref() {
                    if !bin_query_needed(last.as_ref(), now, known) { continue; }
                }
                let mut q = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
                if unsafe { SHQueryRecycleBinW(ptr::null(), &mut q) } >= 0 {
                    BIN_FULL.store(if q.i64NumItems > 0 { 2 } else { 1 }, Relaxed);
                    last = stamp;
                }
            }
        });
        tx
    });
    let _ = tx.try_send(());
}

pub(super) fn is_bin(p: &std::path::Path) -> bool { p.file_name().is_some_and(|n| n == BIN) }

/// The desktop's 2 s timer: the bin icon turns empty / full when its contents change, whoever emptied or filled it.
pub(super) fn follow_bin(list: HWND) {
    if bin_hidden() { return; }
    wake_bin_worker();
    let now = BIN_FULL.load(Relaxed);
    if now == 0 || BIN_SHOWN.replace(now) == now { return; }
    let i = ST.with_borrow_mut(|st| st.rows.iter_mut().position(|r| r.name == BIN).inspect(|&i| st.rows[i].icon = -1));
    if let Some(i) = i {
        put(list, LVM_REDRAWITEMS, i, i as isize);
        unsafe { desk_alpha::request_render(list) };
    }
}

/// The desktop follows its folders without F5 (#286).
pub(super) fn watch_desktop(hw: isize) {
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
    for dir in sh::desktop_dirs() {
        std::thread::spawn(move || unsafe {
            let c = FindFirstChangeNotificationW(w(&dir.to_string_lossy()).as_ptr(), 0, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME);
            if c == INVALID_HANDLE_VALUE { return; }
            while WaitForSingleObject(c, INFINITE) == 0 {
                PostMessageW(hw as HWND, WM_DESKCHANGED, 0, 0);
                if FindNextChangeNotification(c) == 0 { break; }
            }
        });
    }
}

/// A picture Windows can show as the wallpaper.
pub(super) fn is_wallpaper_image(p: &Path) -> bool {
    p.is_file() && p.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "jpg" | "jpeg" | "png" | "bmp" | "gif" | "tif" | "tiff" | "jfif" | "heic" | "webp"))
}

pub(super) fn set_wallpaper(h: HWND, p: &Path) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE};
    let ok = unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, w(&p.to_string_lossy()).as_ptr() as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) } != 0;
    if ok { winrust_common::live_wallpaper::off(); winrust_common::wallpaper::end_slideshow(); } else { warn(h, &std::io::Error::last_os_error().to_string()); }
}

/// "Hide desktop icons" is a marker file, so it survives restarts.
pub(super) fn icons_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"WinRust\desktop-icons-hidden.txt") }

pub(super) fn small_marker() -> PathBuf { icons_marker().with_file_name("small-icons") }

pub(super) fn desktop_menu_theme() -> PathBuf { icons_marker().with_file_name("desktop-menu-theme.txt") }

pub(super) fn desktop_scale_file() -> PathBuf { icons_marker().with_file_name("desktop-scale.txt") }

/// "Hide Recycle Bin on the desktop" marker file (#1073); absent by default, so the bin shows.
pub(super) fn bin_hidden_marker() -> PathBuf { icons_marker().with_file_name("desktop-bin-hidden.txt") }

pub(super) fn bin_hidden() -> bool { bin_hidden_marker().exists() }

/// The desktop sizes, smallest first: the "Desktop size" menu and Ctrl+wheel step through them.
pub(super) const DESKTOP_SIZES: [u32; 4] = [75, 85, 100, 125];

pub(super) fn desktop_scale() -> u32 {
    fs::read_to_string(desktop_scale_file()).ok().and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|v| DESKTOP_SIZES.contains(v))
        .unwrap_or(if small_marker().exists() { 75 } else { 100 })
}

/// The label sizes in percent of the system's icon font, smallest first: the "Icon label size" menu (#1112).
pub(super) const LABEL_SIZES: [u32; 3] = [85, 100, 125];

fn desktop_label_file() -> PathBuf { icons_marker().with_file_name("desktop-label-size.txt") }

pub(super) fn desktop_label_size() -> u32 {
    fs::read_to_string(desktop_label_file()).ok().and_then(|s| s.trim().parse::<u32>().ok()).filter(|v| LABEL_SIZES.contains(v)).unwrap_or(100)
}

/// Saves the label size and draws the desktop with it; a reload after it, as for `set_desktop_scale`.
pub(super) fn set_desktop_label_size(size: u32) {
    let k = desktop_label_file();
    if let Some(parent) = k.parent() { let _ = fs::create_dir_all(parent); }
    let _ = fs::write(k, size.to_string());
    unsafe { apply_icon_size(ST.with_borrow(|st| st.list)) };
}

/// The next desktop size up or down from `size`, staying at the ends.
pub(super) fn desktop_size_step(size: u32, bigger: bool) -> u32 {
    let i = DESKTOP_SIZES.iter().position(|&s| s == size).unwrap_or(2);
    DESKTOP_SIZES[if bigger { (i + 1).min(DESKTOP_SIZES.len() - 1) } else { i.saturating_sub(1) }]
}

/// Saves the desktop size and resizes icons, labels and grid; a reload after it maps the saved positions to the new grid.
pub(super) fn set_desktop_scale(size: u32) {
    let k = desktop_scale_file();
    if let Some(parent) = k.parent() { let _ = fs::create_dir_all(parent); }
    let _ = fs::write(k, size.to_string());
    unsafe { apply_icon_size(ST.with_borrow(|st| st.list)) };
}

/// Fit one more usable row when the remaining desktop height is nearly a full icon cell.
pub(super) fn desktop_row_spacing(height: i32, desired: i32) -> i32 {
    if height <= 0 || desired <= 0 { return desired; }
    let rows = (height + desired - 1) / desired;
    let fitted = height / rows;
    if fitted * 5 >= desired * 4 { fitted } else { desired }
}

pub(super) fn set_desktop_spacing(list: HWND) -> bool {
    let (_, cx, desired_cy) = desk_metrics::desktop_metrics(desktop_scale());
    // the list spans every monitor (#125): rows are fitted to the primary monitor's free height, where desk::Grid starts
    let height = (unsafe { GetSystemMetrics(SM_CYSCREEN) }) - desk_top() - desk_bottom();
    let cy = desktop_row_spacing(height, ui::sc(desired_cy + desk_metrics::label_cell_extra(desktop_label_size())));
    let want = ((cy as isize) << 16) | ui::sc(cx) as isize;
    if put(list, LVM_GETITEMSPACING, 0, 0) == want { return false; }
    put(list, LVM_SETICONSPACING, 0, want);
    true
}

/// Resize an icon from the high-DPI shell list (SHIL_EXTRALARGE / SHIL_JUMBO) into the desktop's image list.
#[allow(unsafe_op_in_unsafe_fn)]
pub(super) unsafe fn desktop_icon(system_index: i32) -> i32 {
    if system_index < 0 { return I_IMAGENONE; }
    if let Some(index) = DESK_ICON_MAP.with_borrow(|map| map.get(&system_index).copied()) { return index; }
    let px = ui::sc(desk_metrics::desktop_metrics(desktop_scale()).0).max(1);
    let mut icon = desk_icons::build_hd_hicon(system_index, px);
    if icon.is_null() {
        let mut fi: SHFILEINFOW = std::mem::zeroed();
        let source = SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_LARGEICON);
        let raw = ImageList_GetIcon(source as _, system_index, ILD_NORMAL);
        if raw.is_null() { return I_IMAGENONE; }
        let resized = CopyImage(raw as _, IMAGE_ICON, px, px, 0) as HICON;
        if !resized.is_null() { DestroyIcon(raw); icon = resized; } else { icon = raw; }
    }
    let index = ImageList_ReplaceIcon(DESK_IL.get() as _, -1, icon);
    DestroyIcon(icon);
    if index >= 0 { DESK_ICON_MAP.with_borrow_mut(|map| { map.insert(system_index, index); }); }
    index
}

/// Change desktop icons, labels, and grid spacing together. The regular file manager keeps its own scale.
#[allow(unsafe_op_in_unsafe_fn)]
pub(super) unsafe fn apply_icon_size(list: HWND) {
    let px = ui::sc(desk_metrics::desktop_metrics(desktop_scale()).0).max(1);
    desk_icons::clear_cache(px);
    crate::desk_thumbs::reset(); // pictures were made for the old icon size
    desk_alpha::clear_label_cache();
    let il = ImageList_Create(px, px, ILC_COLOR32 | ILC_MASK, 64, 64);
    if il == 0 { return; }
    let old = DESK_IL.replace(il as isize);
    DESK_ICON_MAP.with_borrow_mut(|map| map.clear());
    put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, il as isize);
    if old != 0 { ImageList_Destroy(old as _); }
    set_desktop_spacing(list);
    let font = windows_sys::Win32::Graphics::Gdi::CreateFontW(-desk_metrics::scaled_label_px(ui::sc(12), desktop_label_size()), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, w(ui::ui_face()).as_ptr());
    put(list, WM_SETFONT, font as usize, 1);
    let old_font = DESK_FONT.replace(font as isize);
    if old_font != 0 { windows_sys::Win32::Graphics::Gdi::DeleteObject(old_font as _); }
    desk_alpha::request_render(list);
}

pub(super) fn icons_hidden() -> bool { icons_marker().exists() }

pub(super) fn set_icons_hidden(hide: bool) {
    let m = icons_marker();
    if hide { if let Some(d) = m.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&m, "1"); } else { let _ = fs::remove_file(&m); }
    let list = ST.with_borrow(|st| st.list);
    unsafe {
        if !hide { place_desk_list(list); }
        ShowWindow(list, if hide { SW_HIDE } else { SW_SHOW });
        desk::check_live(GetParent(list), list);
        if !hide { desk_alpha::request_render(list); }
    }
}


pub(super) struct DesktopGuard(HANDLE);

impl Drop for DesktopGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Atomic single-instance guard for `rust-explorer --desktop`: `FindWindowW` alone races while
/// an earlier instance is still initializing or waiting in `wait_for_explorer`, leaving two
/// `rs-desktop` windows fighting over `HWND_BOTTOM` on every click and drag.
pub(super) fn claim_desktop_instance() -> Option<DesktopGuard> {
    claim_named_desktop_mutex(r"Local\WinRust-RustExplorer-Desktop").filter(|_| unsafe {
        FindWindowW(w("Progman").as_ptr(), w("rs-desktop").as_ptr()).is_null()
    })
}

fn claim_named_desktop_mutex(name: &str) -> Option<DesktopGuard> {
    use windows_sys::Win32::System::Threading::CreateMutexW;
    unsafe {
        let h = CreateMutexW(ptr::null(), 0, w(name).as_ptr());
        let err = GetLastError();
        if h.is_null() {
            // ERROR_ACCESS_DENIED means an elevated desktop instance already owns the mutex.
            return None;
        }
        if err == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            return None;
        }
        Some(DesktopGuard(h))
    }
}

#[cfg(test)]
mod tests {
    use super::{bin_query_needed, claim_named_desktop_mutex};
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn bin_query_needed_only_when_unknown_or_stamp_changes() {
        let t1 = UNIX_EPOCH + Duration::from_secs(10);
        let t2 = UNIX_EPOCH + Duration::from_secs(20);
        let s1 = vec![("C:\\".to_string(), Some(t1))];
        let s2 = vec![("C:\\".to_string(), Some(t2))];
        let s_drive = vec![("C:\\".to_string(), Some(t1)), ("D:\\".to_string(), None)];
        let s_none = vec![("C:\\".to_string(), None)];
        assert!(bin_query_needed(None, &s1, false));
        assert!(bin_query_needed(Some(&s1), &s1, false));
        assert!(!bin_query_needed(Some(&s1), &s1, true));
        assert!(bin_query_needed(Some(&s1), &s2, true));
        assert!(bin_query_needed(Some(&s1), &s_drive, true));
        assert!(bin_query_needed(Some(&s_none), &s1, true));
    }

    #[test]
    fn desktop_mutex_allows_only_one_owner_until_dropped() {
        let name = format!(r"Local\WinRust-RustExplorer-Desktop-Test-{}", std::process::id());
        let first = claim_named_desktop_mutex(&name);
        assert!(first.is_some(), "first desktop claim should succeed");
        assert!(claim_named_desktop_mutex(&name).is_none(), "second desktop claim must be rejected while first lives");
        drop(first);
        assert!(claim_named_desktop_mutex(&name).is_some(), "desktop claim should succeed again after release");
    }
}
