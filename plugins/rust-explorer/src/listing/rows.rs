//! rust-explorer: formatting, reading, diffing, and refreshing folder rows.

use super::{auto_sizes_marker, group_by, sort_and_regroup, sort_rows};
use crate::*;

/// The list is sorted by Size and folder sizes keep arriving: sort again, with the selection and the focus kept on
/// the same items (by name), so the chosen rows stay chosen when they move. The rows of folded groups take
/// part too (they are in `hidden`). Nothing to do in the thumbnail views, where sizes are not listed.
/// False = a name box is open; its row must not move, so the caller tries again later.
pub(crate) fn resort_by_size(list: HWND) -> bool {
    if ST.with_borrow(|st| st.thumbs || st.grouped_icons) { return true; }
    if unsafe { SendMessageW(list, LVM_GETEDITCONTROL, 0, 0) } != 0 { return false; }
    let (sel, focus, asc) = ST.with_borrow(|st| {
        let mut sel = std::collections::HashSet::new();
        let mut i = -1isize;
        loop {
            i = put(st.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            let Some(r) = usize::try_from(i).ok().and_then(|i| st.rows.get(i)) else { break };
            if !r.hdr { sel.insert(r.name.clone()); }
        }
        let fi = put(st.list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
        let focus = usize::try_from(fi).ok().and_then(|i| st.rows.get(i)).filter(|r| !r.hdr).map(|r| r.name.clone());
        (sel, focus, SORT_ASC.load(Relaxed))
    });
    let mut item: LVITEMW = unsafe { std::mem::zeroed() };
    item.stateMask = LVIS_SELECTED | LVIS_FOCUSED; // the old indices hold other rows now
    put(list, LVM_SETITEMSTATE, usize::MAX, &item as *const _ as isize);
    let n = ST.with_borrow_mut(|st| sort_and_regroup(st, 3, asc));
    if n == 0 { return true; }
    ST.with_borrow(|st| {
        for (i, r) in st.rows.iter().enumerate() {
            let state = (if !r.hdr && sel.contains(&r.name) { LVIS_SELECTED } else { 0 })
                | (if !r.hdr && focus.as_deref() == Some(r.name.as_str()) { LVIS_FOCUSED } else { 0 });
            if state == 0 { continue; }
            item.stateMask = state;
            item.state = state;
            put(list, LVM_SETITEMSTATE, i, &item as *const _ as isize);
        }
    });
    put(list, LVM_REDRAWITEMS, 0, n as isize - 1);
    true
}

/// Explorer's "Type" column in short form: "File folder", "TXT file", "File".
pub(crate) fn type_text(name: &str, dir: bool) -> String {
    if dir { return t!("Папка с файлами", "File folder", ja: "ファイル フォルダー", pt: "Pasta de arquivos", zh: "文件夹", es: "Carpeta de archivos", de: "Dateiordner", fr: "Dossier", tr: "Dosya klasörü", tw: "檔案資料夾", uk: "Тека з файлами").into(); }
    let file = name.rsplit('\\').next().unwrap_or(name);
    match file.rsplit_once('.') { Some((stem, e)) if !stem.is_empty() && !e.is_empty() => tf!("Файл {}", "{} file", ja: "{} ファイル", pt: "Arquivo {}", zh: "{} 文件", es: "Archivo {}", de: "{}-Datei", fr: "{} fichier", tr: "{} dosyası", tw: "{} 檔案", uk: "Файл {}", e.to_uppercase()), _ => t!("Файл", "File", ja: "ファイル", pt: "Arquivo", zh: "文件", es: "Archivo", de: "Datei", fr: "Fichier", tr: "Dosya", tw: "檔案", uk: "Файл").into() }
}

/// Explorer shows file sizes in KB; the bigger ones read better in MB / GB.
pub(crate) fn size_text(b: u64) -> String {
    const MB: u64 = 1 << 20;
    if b < MB { format!("{} KB", b.div_ceil(1024)) } else if b < 1 << 30 { format!("{:.1} MB", b as f64 / MB as f64) } else { format!("{:.2} GB", b as f64 / (1u64 << 30) as f64) }
}

pub(crate) fn date_text(ft: u64) -> String {
    use windows_sys::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}};
    if ft == 0 { return String::new(); }
    unsafe {
        let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let (mut u, mut l): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        if FileTimeToSystemTime(&f, &mut u) == 0 || SystemTimeToTzSpecificLocalTime(ptr::null(), &u, &mut l) == 0 { return String::new(); }
        format!("{:04}-{:02}-{:02} {:02}:{:02}", l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute)
    }
}

/// Rows of `dir`, folders first. Desktop mode merges the public desktop (absolute names) and hides hidden files.
/// None = `dir` itself is unreadable. The rows carry their group; headings are added by the caller.
pub(crate) fn rows_of(dir: &PathBuf) -> Option<Vec<Row>> { rows_sorted(dir, (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed))) }

/// The same in the order `(col, asc)`; for a plain folder also away from the UI thread.
pub(super) fn rows_sorted(dir: &PathBuf, (col, asc): (usize, bool)) -> Option<Vec<Row>> {
    if this_pc(dir) { return Some(ui::drive_rows()); }
    if let Some(server) = unc_server(dir) { // bare \\server: its shares, like Explorer's network computer
        let mut rows: Vec<Row> = shares_of_cached(&server)?.into_iter().map(|name| Row { name, dir: true, size: 0, time: 0, icon: -1, thumb: -2, hdr: false, grp: -1 }).collect();
        sort_rows(&mut rows, col, asc, None);
        return Some(rows);
    }
    let by = group_by(dir);
    if sh::is_portable(dir) {
        let mut rows: Vec<Row> = sh::portable_rows(dir)?.into_iter().map(|(name, folder)| Row { name, dir: folder, size: if folder { SIZE_UNKNOWN } else { 0 }, time: 0, icon: -1, thumb: -2, hdr: false, grp: -1 }).collect();
        sort_rows(&mut rows, col, asc, None);
        return Some(rows);
    }
    if !desk() {
        if let Some((arc, inner)) = zipx::split_zip(dir) { // inside a .zip: its entries are the rows
            let mut rows: Vec<Row> = zipx::list_dir(&arc, &inner).ok()?.into_iter().map(|i| Row { name: i.name, dir: i.dir, size: i.size, time: zipx::dos_to_filetime(i.time), icon: -1, thumb: -2, hdr: false, grp: -1 }).collect();
            sort_rows(&mut rows, col, asc, by);
            return Some(rows);
        }
    }
    let mut dirs = vec![dir.clone()];
    if desk() { dirs.extend(sh::desktop_dirs().into_iter().skip(1)); }
    // the desktop shows the Recycle Bin like Explorer's (#219): a row named by its shell address, opened by Explorer;
    // View -> Show Recycle Bin switches it off (#1073), while the bar's own Recycle Bin button stays independent
    let mut rows = if desk() && !bin_hidden() { vec![Row { name: BIN.into(), dir: false, size: 0, time: 0, icon: -1, thumb: -2, hdr: false, grp: -1 }] } else { vec![] };
    for (n, d) in dirs.iter().enumerate() {
        let Ok(rd) = exact::read_dir(d) else { if n == 0 { return None } else { continue } };
        for e in rd.flatten() {
            let m = e.metadata().ok();
            let m = if m.as_ref().is_none_or(|m| m.is_symlink() || (m.file_attributes() & 0x400 != 0)) {
                fs::metadata(e.path()).ok().or(m)
            } else {
                m
            };
            if (desk() || !SHOW_HIDDEN.load(Relaxed)) && m.as_ref().is_some_and(|m| m.file_attributes() & 2 != 0) { continue; } // FILE_ATTRIBUTE_HIDDEN
            let name = if n == 0 { exact::show_name(&e.file_name()) } else { exact::show_name(e.path().as_os_str()) };
            rows.push(row(name, m.as_ref()));
        }
    }
    if !desk() { fill_known_sizes(dir, &mut rows); } // sizes found earlier this session: a tab opened again shows them at once
    sort_rows(&mut rows, col, asc, by);
    Some(rows)
}

/// Loads `dir` into the file list and the active tab. Unreadable dir (access denied, gone) leaves the view unchanged.
/// Never call with ST borrowed: the list sends GETDISPINFO back into the window proc.
pub(crate) fn changed_at(dir: &Path) -> Option<std::time::SystemTime> {
    if unc_server(dir).is_some() { return None; } // bare \\server: not a file-system folder, do not wait on the network
    exact::metadata(dir).and_then(|m| m.modified()).ok()
}

pub(super) fn rows_differ(shown: &[&Row], fresh: &[Row]) -> bool {
    shown.len() != fresh.len()
        || shown.iter().zip(fresh).any(|(a, b)| a.name != b.name || a.dir != b.dir || a.size != b.size || a.time != b.time || a.grp != b.grp)
}

pub(super) fn rows_changed_from(dir: &PathBuf, fresh: &[Row]) -> bool {
    ST.with_borrow(|st| {
        if st.dir != *dir { return true; }
        let mut shown: Vec<&Row> = Vec::with_capacity(fresh.len());
        for r in &st.rows {
            if r.hdr {
                if let Some(bucket) = usize::try_from(r.grp).ok().and_then(|g| st.hidden.get(g)) {
                    shown.extend(bucket.iter());
                }
            } else {
                shown.push(r);
            }
        }
        rows_differ(&shown, fresh)
    })
}

/// Row `(name, time)` entries of the folders in `rows` whose full paths appear in `paths`.
pub(crate) fn folder_names_for(dir: &Path, rows: &[Row], paths: &[PathBuf]) -> Vec<(String, u64)> {
    if paths.is_empty() { return Vec::new(); }
    let wanted: std::collections::HashSet<_> = paths.iter().map(PathBuf::as_path).collect();
    rows.iter()
        .filter(|r| r.dir && !r.hdr && wanted.contains(crate::exact::row_path(dir, &r.name).as_path()))
        .map(|r| (r.name.clone(), r.time))
        .collect()
}

/// Starts folder-size walks for the current listing (`unknown_only`: skip folders with a known size).
pub(crate) fn calc_dir_folder_sizes(h: HWND, unknown_only: bool, max_dirs: Option<usize>) {
    let (dir, items) = ST.with_borrow(|st| {
        let items: Vec<(String, u64)> = st.rows.iter().chain(st.hidden.iter().flatten())
            .filter(|r| r.dir && !r.hdr && (!unknown_only || r.size == SIZE_UNKNOWN))
            .map(|r| (r.name.clone(), r.time))
            .collect();
        (st.dir.clone(), items)
    });
    if !items.is_empty() { folder_sizes(h, dir, items, max_dirs); }
}

pub(crate) fn maybe_auto_calc_folder_sizes(h: HWND, dir: &Path) {
    let thumbs = ST.with_borrow(|st| st.thumbs);
    let minimized = unsafe { IsIconic(h) != 0 };
    if should_auto_calc_folder_sizes(
        auto_sizes_marker().exists(),
        thumbs,
        minimized,
        ui::searching(),
        can_calc_folder_sizes(dir),
        is_drive_root(dir),
    ) {
        calc_dir_folder_sizes(h, true, Some(AUTO_SIZE_MAX_DIRS));
    }
}

/// True when the desktop listing differs from what is on screen. Folder notifications that change no visible item (for
/// example synced temporary files under Parallels Desktop) must not redraw the desktop in a loop (#1064).
pub(crate) fn desk_rows_changed() -> bool {
    let dir = cur_dir();
    let Some(fresh) = rows_of(&dir) else { return true };
    rows_changed_from(&dir, &fresh)
}
