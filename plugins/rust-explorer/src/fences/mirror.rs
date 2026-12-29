use super::*;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Storage::FileSystem::{FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification, FindFirstChangeNotificationW},
    System::Threading::WaitForSingleObject,
};

/// One non-recursive notification per mapped sheet. Poll it without blocking the desktop
/// thread. Periodically reopen by path in case the directory itself was replaced.
pub(super) struct FolderWatch {
    handle: isize,
    started: Instant,
}

impl FolderWatch {
    fn open(folder: &Path) -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<_> = folder.as_os_str().encode_wide().chain([0]).collect();
        let mask = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME;
        let handle = unsafe { FindFirstChangeNotificationW(path.as_ptr(), 0, mask) };
        (handle != INVALID_HANDLE_VALUE).then(|| Self { handle: handle as isize, started: Instant::now() })
    }

    fn quiet(&self) -> bool {
        self.started.elapsed() < Duration::from_secs(60)
            && unsafe { WaitForSingleObject(self.handle as _, 0) == WAIT_TIMEOUT }
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.handle as _); }
    }
}

/// Generated title of a blank items sheet at 1-based tab position `n`, shared by "+", the New sheet menu item and
/// conversion of a folder mirror back to an ordinary storage sheet.
pub(crate) fn default_sheet_title(n: usize) -> String { format!("{} {}", t!("Вкладка", "Fence", de: "Fence", zh: "收纳格", es: "Valla", tw: "收納格", pl: "Zagroda"), n) }

/// Default tab title for a newly mapped folder: its own final path component (e.g. `示例资料`), so the mirror is
/// recognizable without the user renaming the blank sheet first. Drive roots have no file name and keep the title.
pub(crate) fn folder_sheet_title(folder: &Path) -> Option<String> {
    folder.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty())
}

/// Reads a mirrored folder's direct children for its sheet. `std::fs::read_dir` follows the sync-root / reparse paths
/// used by OneDrive and lists cloud-placeholder names without downloading file contents. Names are sorted
/// case-insensitively so the wall does not reshuffle between enumerations. None on an unavailable folder: the caller
/// keeps its last successfully loaded names.
pub(crate) fn folder_names(folder: &Path) -> Option<Vec<String>> {
    let rd = fs::read_dir(folder).ok()?;
    let mut names = Vec::new();
    for entry in rd { names.push(entry.ok()?.file_name().to_string_lossy().into_owned()); }
    names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    Some(names)
}

/// Reconciles a live folder listing with the sheet's remembered display order: members still present keep their
/// positions (including a manual drag or menu sort), names that disappeared are dropped, and newly created files are
/// appended in the folder's case-insensitive name order.
pub(crate) fn merge_folder_order(existing: &[String], current_alpha: &[String]) -> Vec<String> {
    let mut remaining: std::collections::HashSet<&str> = current_alpha.iter().map(String::as_str).collect();
    let mut order: Vec<String> = existing.iter().filter(|n| remaining.remove(n.as_str())).cloned().collect();
    for name in current_alpha { if remaining.remove(name.as_str()) { order.push(name.clone()); } }
    order
}

/// Refreshes one folder-backed sheet's runtime item list from disk while preserving the remembered relative order.
/// True when the visible membership or order changed.
pub(crate) fn refresh_sheet_folder(sheet: &mut Sheet) -> bool {
    let Some(folder) = sheet.folder.as_deref() else { return false };
    // Arm before reading so changes during enumeration trigger another pass. An unavailable
    // folder or unsupported watch falls back to the next ordinary two-second poll.
    sheet.watch = None;
    let watch = FolderWatch::open(folder);
    let Some(current) = folder_names(folder) else { return false };
    sheet.watch = watch;
    let names = merge_folder_order(&sheet.items, &current);
    if sheet.items == names { return false; }
    sheet.items = names;
    true
}

fn poll_sheet_folder(sheet: &mut Sheet) -> bool {
    if sheet.watch.as_ref().is_some_and(FolderWatch::quiet) { return false; }
    refresh_sheet_folder(sheet)
}

/// Initial load and explicit drops need an immediate listing even before a notification arrives.
pub(crate) fn refresh_folder_sheets() {
    update_folder_sheets(refresh_sheet_folder);
}

pub(crate) fn poll_folder_sheets() {
    update_folder_sheets(poll_sheet_folder);
}

fn update_folder_sheets(refresh: fn(&mut Sheet) -> bool) {
    let mut changed = vec![];
    if let Ok(mut fences) = FENCES.lock() {
        for f in fences.iter_mut() {
            let mut dirty = false;
            let mut active_changed = false;
            for (k, sh) in f.sheets.iter_mut().enumerate() {
                if sh.folder.is_none() { continue; }
                if refresh(sh) {
                    dirty = true;
                    if k == f.active { active_changed = true; }
                }
            }
            if active_changed { f.sel.borrow_mut().clear(); }
            if dirty { changed.push(f.hwnd.get()); }
        }
    }
    invalidate_hwnds(&changed);
}

/// Drops item-sheet members whose real desktop file no longer exists (deleted, cut/moved or renamed through a Shell
/// menu opened from the fence). They were only references, so keeping a ghost icon after a successful Shell verb
/// would misrepresent the filesystem. The timer reconciles shortly after the Shell's asynchronous verb completes.
pub(crate) fn prune_missing_item_members() {
    let dirs: Vec<PathBuf> = sh::desktop_dirs();
    if dirs.is_empty() { return; }
    let mut changed = vec![];
    if let Ok(mut fences) = FENCES.lock() {
        for f in fences.iter_mut() {
            let mut dirty = false;
            let mut active_changed = false;
            for (k, sh) in f.sheets.iter_mut().enumerate() {
                if sh.folder.is_some() { continue; }
                let before = sh.items.len();
                sh.items.retain(|name| dirs.iter().any(|d| d.join(name).exists()));
                if sh.items.len() != before {
                    dirty = true;
                    if k == f.active { active_changed = true; }
                }
            }
            if active_changed { f.sel.borrow_mut().clear(); }
            if dirty { changed.push(f.hwnd.get()); }
        }
    }
    invalidate_hwnds(&changed);
}

/// Sorts a sheet's items in place with the same `listing::sort_rows` rules and real file metadata as the desktop's
/// right-click "Sort icons by …" commands: folders first, ascending, by name / modification time / size. For mirrors
/// this starts from the live folder metadata; for storage sheets from the real desktop files. True when order changed.
pub(crate) fn sort_sheet_items(sheet: &mut Sheet, col: usize) -> bool {
    if sheet.items.len() < 2 { return false; }
    let before = sheet.items.clone();
    let mut rows: Vec<Row> = sheet.items.iter().map(|name| {
        let path = item_path(sheet, name);
        let md = fs::metadata(&path).ok();
        let dir = md.as_ref().is_some_and(|m| m.is_dir());
        let size = if dir { SIZE_UNKNOWN } else { md.as_ref().map_or(0, |m| m.len()) };
        let time = md.as_ref().map_or(0, |m| m.last_write_time());
        let avail = crate::availability::state_at(&path, md.as_ref().map_or(0, |m| m.file_attributes()));
        Row { avail, display_date: None, name: name.clone(), dir, size, time, icon: -1, thumb: -2, hdr: false, grp: -1 }
    }).collect();
    crate::listing::sort_rows(&mut rows, col, true, None);
    sheet.items = rows.into_iter().map(|r| r.name).collect();
    let changed = sheet.items != before;
    // A sort that produced no movement still materializes the chosen order for a mirror whose runtime list had not
    // yet been persisted; the caller saves on any successful invocation below.
    changed
}

/// The real path of an item name: a folder sheet's folder, else the first desktop folder (the user's, then the
/// public one) that holds the name — the listing merges both, so a fence may hold either kind.
pub(crate) fn item_path(sheet: &Sheet, name: &str) -> PathBuf {
    if let Some(d) = sheet.dir() { return d.join(name); }
    let dirs = sh::desktop_dirs();
    for d in &dirs { let p = d.join(name); if p.exists() { return p; } }
    dirs.first().map_or_else(|| PathBuf::from(name), |d| d.join(name))
}

#[cfg(test)]
mod watch_tests {
    use super::*;

    #[test]
    fn idle_poll_keeps_the_watch_and_name_changes_refresh_the_sheet() {
        let dir = std::env::temp_dir().join(format!("winrust-fence-watch-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("b"), "").unwrap();
        let mut sheet = Sheet::new("mirror");
        sheet.folder = Some(dir.clone());
        assert!(poll_sheet_folder(&mut sheet));
        let started = sheet.watch.as_ref().unwrap().started;
        for _ in 0..30 { assert!(!poll_sheet_folder(&mut sheet)); }
        assert_eq!(sheet.watch.as_ref().unwrap().started, started);

        let refresh = |sheet: &mut Sheet| {
            let watch = sheet.watch.as_ref().unwrap();
            assert_eq!(unsafe { WaitForSingleObject(watch.handle as _, 2000) }, 0);
            assert!(poll_sheet_folder(sheet));
        };
        fs::create_dir(dir.join("a")).unwrap();
        refresh(&mut sheet);
        assert_eq!(sheet.items, ["b", "a"]);
        fs::rename(dir.join("b"), dir.join("c")).unwrap();
        refresh(&mut sheet);
        assert_eq!(sheet.items, ["a", "c"]);
        fs::remove_dir(dir.join("a")).unwrap();
        refresh(&mut sheet);
        assert_eq!(sheet.items, ["c"]);

        sheet.watch.as_mut().unwrap().started -= Duration::from_secs(61);
        assert!(!poll_sheet_folder(&mut sheet));
        assert!(sheet.watch.as_ref().unwrap().quiet());
        drop(sheet);
        fs::remove_dir_all(dir).unwrap();
    }
}
