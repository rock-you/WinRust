//! rust-explorer: the left pane's rows with Explorer's coloured icons instead of the one-colour glyphs (View menu, off by default).
//! The shell reads them on a thread of their own, a row shows its glyph until then.
use super::*;
use std::sync::{Mutex, OnceLock, mpsc};
use windows_sys::Win32::UI::Shell::{SHGFI_PIDL, SIID_FOLDER, SIID_SERVERSHARE};

const FILE: &str = "nav-icons";
const HOME: &str = "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}";
const ONEDRIVE: &str = "::{018D5C66-4533-4307-9B53-224DE2ED1FE6}";
const PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const LINUX: &str = "::{B2B4A4D1-2754-4140-A2EB-9A76D9D7CDC6}";

static ON: AtomicBool = AtomicBool::new(false);
static INIT: OnceLock<()> = OnceLock::new();
static FOUND: Mutex<Option<HashMap<PathBuf, Found>>> = Mutex::new(None);

/// A row's icon (-1: not read yet, or the shell has none) and whether it was asked for since the rows were read.
struct Found { icon: i32, asked: bool }

fn dir() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("rust-explorer") }

fn load_in(dir: &Path) -> bool { dir.join(FILE).exists() }

fn set_in(dir: &Path, on: bool) {
    let p = dir.join(FILE);
    if on {
        let _ = fs::create_dir_all(dir);
        let _ = fs::write(p, "1");
    } else {
        let _ = fs::remove_file(p);
    }
}

/// Coloured icons in the left pane are switched on.
pub(crate) fn on() -> bool {
    INIT.get_or_init(|| ON.store(load_in(&dir()), Relaxed));
    ON.load(Relaxed)
}

pub(crate) fn toggle() {
    let next = !on();
    ON.store(next, Relaxed);
    set_in(&dir(), next);
    nav_dirty();
}

pub(crate) fn label() -> &'static str {
    t!("Цветные значки в левой панели", "Colored icons in the left pane", ja: "左ペインに色付きアイコンを表示", pt: "Ícones coloridos no painel esquerdo", zh: "左侧窗格使用彩色图标", cs: "Barevné ikony v levém panelu", es: "Íconos de colores en el panel izquierdo", de: "Farbige Symbole im linken Bereich", fr: "Icônes en couleur dans le volet gauche", tr: "Sol bölmede renkli simgeler", tw: "左側窗格使用彩色圖示", ko: "왼쪽 창에 컬러 아이콘 표시", uk: "Кольорові значки на лівій панелі", pl: "Kolorowe ikony w lewym panelu")
}

/// Where a row's icon comes from.
#[derive(Debug, PartialEq)]
enum Source { Glyph, Shell(PathBuf), Stock(SHSTOCKICONID), Bin }

/// A path on another computer or in a Linux system is never opened for its icon: that could wait for the network or start the system.
fn source(path: &Path, home: &Path, onedrive: Option<&Path>) -> Source {
    let text = path.to_string_lossy();
    match &*text {
        RECENT | FAVORITES | SAVENET => Source::Glyph,
        MAPDRIVE => Source::Shell(NETWORK.into()),
        THIS_PC => Source::Shell(PC.into()),
        HOME => Source::Shell(HOME.into()),
        _ if crate::sh::is_portable(&path.to_path_buf()) => Source::Glyph,
        t if t.starts_with(r"\\wsl.localhost\") || t.starts_with(r"\\wsl$\") => Source::Shell(LINUX.into()),
        t if t.starts_with(r"\\") => Source::Stock(SIID_SERVERSHARE),
        _ if crate::is_bin(path) => Source::Bin,
        _ if path == home => Source::Shell(HOME.into()),
        _ if Some(path) == onedrive => Source::Shell(ONEDRIVE.into()),
        _ => Source::Shell(path.into()),
    }
}

fn read(path: &Path) -> i32 {
    let home = PathBuf::from(env::var_os("USERPROFILE").unwrap_or_default());
    let on_disk = || Some(own_icon(&w(&path.to_string_lossy()))).filter(|&i| i >= 0).unwrap_or_else(|| stock_icon(SIID_FOLDER)); // a pinned folder that is gone still shows a folder
    match source(path, &home, onedrive().as_deref()) {
        Source::Glyph => -1,
        Source::Bin => icon_of(&path.to_path_buf(), true),
        Source::Stock(id) => stock_icon(id),
        Source::Shell(p) if p == path && !crate::is_network(path) => on_disk(),
        Source::Shell(p) => match place_icon(&p.to_string_lossy()) {
            -1 if path.is_absolute() && !path.starts_with(r"\\") => on_disk(), // OneDrive's place is there only while it is signed in
            i => i,
        },
    }
}

/// The icon of a place of the shell that is no folder on the disk (`::{...}`); -1 = this Windows has no such place.
fn place_icon(name: &str) -> i32 {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::{Common::ITEMIDLIST, SHParseDisplayName}};
    let (name, mut id) = (w(name), ptr::null_mut::<ITEMIDLIST>());
    if unsafe { SHParseDisplayName(windows::core::PCWSTR(name.as_ptr()), None, &mut id, 0, None) }.is_err() { return -1; }
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let ok = unsafe { SHGetFileInfoW(id as *const u16, 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON) };
    unsafe { CoTaskMemFree(Some(id as *const _)) };
    if ok != 0 { fi.iIcon } else { -1 }
}

/// The rows were read again: so are their icons, the old ones stay until then.
pub(crate) fn ask_again() {
    if let Some(found) = FOUND.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { found.values_mut().for_each(|f| f.asked = false); }
}

/// System image-list index of the icon of the row for `path`; -1 = its glyph (switched off, not read yet, or it has none).
pub(crate) fn icon(path: &Path) -> i32 {
    if !on() { return -1; }
    lookup_or_ask(path, 0)
}

/// Non-blocking icon lookup for a tab's folder path; schedules an async Shell fetch and repaints `chrome` when ready.
pub(crate) fn tab_icon(path: &Path, chrome: HWND) -> i32 {
    if path.as_os_str().is_empty() { return -1; }
    lookup_or_ask(path, chrome as isize)
}

fn lookup_or_ask(path: &Path, extra_hwnd: isize) -> i32 {
    let (icon, asked) = {
        let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
        let found = found.get_or_insert_default();
        match found.get_mut(path) {
            Some(f) => (f.icon, std::mem::replace(&mut f.asked, true)),
            None => { found.insert(path.into(), Found { icon: -1, asked: true }); (-1, false) }
        }
    };
    if !asked { ask(path, extra_hwnd); }
    icon
}

fn ask(path: &Path, extra_hwnd: isize) {
    static WORK: OnceLock<mpsc::Sender<(isize, isize, PathBuf)>> = OnceLock::new();
    let work = WORK.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(isize, isize, PathBuf)>();
        let _ = std::thread::Builder::new().spawn(move || unsafe {
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            for (nav, extra, path) in rx {
                let icon = read(&path);
                let old = FOUND.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|f| f.get_mut(&path)).map(|f| std::mem::replace(&mut f.icon, icon));
                if old != Some(icon) {
                    if nav != 0 { InvalidateRect(nav as HWND, ptr::null(), 0); }
                    if extra != 0 && extra != nav { InvalidateRect(extra as HWND, ptr::null(), 0); }
                }
            }
        });
        tx
    });
    let _ = work.send((NAVWND.get(), extra_hwnd, path.into()));
}

/// Computes horizontal placement for an optional tab icon, optional colour spot, and caption start.
fn tab_icon_slots(tab_left: i32, end: i32, iw: i32, has_spot: bool) -> Option<(i32, Option<i32>, i32)> {
    if iw <= 0 || end - tab_left < sc(56) { return None; }
    let ix = tab_left + sc(10);
    if has_spot { Some((ix, Some(ix + iw + sc(8)), ix + iw + sc(16))) } else { Some((ix, None, ix + iw + sc(7))) }
}

fn fallback_tab_glyph(td: &Path) -> &'static str {
    if crate::is_home(td) { "\u{E80F}" }
    else if crate::is_network(td) { "\u{E968}" }
    else if td.as_os_str() == RECENT { "\u{E823}" }
    else if crate::sh::is_portable(&td.to_path_buf()) { "\u{E8EA}" }
    else { "\u{E8B7}" }
}

/// Draws the folder/drive/special-place icon and optional colour label dot inside a tab,
/// shifting `text_r.left` right of them when the tab is wide enough.
pub(crate) unsafe fn draw_tab_icon(
    dc: HDC, hwnd: HWND, td: &Path, t: RECT, close: RECT, color: Option<u32>,
    ta: f32, f_small: HFONT, text_r: &mut RECT, has_spot: bool,
) {
    let himl = small_icons();
    let (mut iw, mut ih) = (0, 0);
    if himl != 0 { ImageList_GetIconSize(himl as _, &mut iw, &mut ih); }
    let end = if close.right > close.left { close.left } else { t.right };
    if himl != 0 {
        if let Some((ix, spot_x, text_left)) = tab_icon_slots(t.left, end, iw, has_spot) {
            thread_local! {
                static FALLBACK_FOLDER_ICON: Cell<i32> = const { Cell::new(-2) };
                static FALLBACK_PC_ICON: Cell<i32> = const { Cell::new(-2) };
            }
            let own = DRIVES.with_borrow(|d| d.iter().find(|d| Path::new(&d.root) == td).map(drive_icon));
            let sys_icon = own.unwrap_or_else(|| {
                let cached = tab_icon(td, hwnd);
                if cached >= 0 { cached }
                else if this_pc(td) {
                    let v = FALLBACK_PC_ICON.get();
                    if v != -2 { v } else { let idx = stock_icon(SIID_DESKTOPPC); FALLBACK_PC_ICON.set(idx); idx }
                } else if crate::is_home(td) || crate::is_network(td) || td.as_os_str() == RECENT || crate::sh::is_portable(&td.to_path_buf()) {
                    -1
                } else {
                    let v = FALLBACK_FOLDER_ICON.get();
                    if v != -2 { v } else { let idx = stock_icon(SIID_FOLDER); FALLBACK_FOLDER_ICON.set(idx); idx }
                }
            });
            if sys_icon >= 0 {
                ImageList_Draw(himl as _, sys_icon, dc, ix, (t.top + t.bottom - ih) / 2, ILD_TRANSPARENT);
            } else {
                SelectObject(dc, f_small);
                text(dc, fallback_tab_glyph(td), rc(ix, t.top, ix + iw, t.bottom), mix(pal().dim, pal().accent, ta), DT_CENTER);
            }
            if let (Some(sx), Some(c)) = (spot_x, color) { spot(dc, sx, (t.top + t.bottom) / 2, c); }
            text_r.left = text_left;
            return;
        }
    }
    if has_spot { if let Some(c) = color { spot(dc, t.left + sc(16), (t.top + t.bottom) / 2, c); } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_s_icon_never_opens_another_computer() {
        let home = Path::new(r"C:\Users\me");
        let of = |p: &str| source(Path::new(p), home, Some(Path::new(r"D:\OneDrive")));
        assert_eq!(of(r"\\nas\media"), Source::Stock(SIID_SERVERSHARE));
        assert_eq!(of(r"\\wsl.localhost\Ubuntu\"), Source::Shell(LINUX.into()));
        assert_eq!(of(MAPDRIVE), Source::Shell(NETWORK.into()));
        assert_eq!(of(r"C:\Users\me"), Source::Shell(HOME.into()));
        assert_eq!(of(r"D:\OneDrive"), Source::Shell(ONEDRIVE.into()));
        assert_eq!(of(r"C:\Users\me\Pictures"), Source::Shell(r"C:\Users\me\Pictures".into()));
        assert_eq!((of(RECENT), of(FAVORITES)), (Source::Glyph, Source::Glyph));
        assert_eq!(of(&format!(r"{}\XPLORE 6", crate::sh::PORTABLE)), Source::Glyph);
        assert_eq!(of(crate::BIN), Source::Bin);
    }

    #[test]
    fn the_shell_knows_the_icons_of_the_fixed_rows() {
        for p in [PC, NETWORK] { assert!(place_icon(p) >= 0, "{p}"); } // Home is new in Windows 11
        assert!(stock_icon(SIID_SERVERSHARE) >= 0);
    }

    #[test]
    fn tab_icon_slots_hide_on_narrow_tabs_and_shift_text_on_wide_tabs() {
        set_dpi(96);
        assert_eq!(tab_icon_slots(12, 60, 16, false), None);
        assert_eq!(tab_icon_slots(12, 68, 16, false), Some((22, None, 45)));
        assert_eq!(tab_icon_slots(12, 120, 16, true), Some((22, Some(46), 54)));
        assert_eq!(fallback_tab_glyph(Path::new(crate::HOME)), "\u{E80F}");
        assert_eq!(fallback_tab_glyph(Path::new(NETWORK)), "\u{E968}");
        assert_eq!(fallback_tab_glyph(Path::new(RECENT)), "\u{E823}");
        assert_eq!(fallback_tab_glyph(Path::new(&format!(r"{}\Phone", crate::sh::PORTABLE))), "\u{E8EA}");
    }

    #[test]
    fn the_choice_is_kept() {
        let tmp = std::env::temp_dir().join(format!("winrust-nav-icons-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        assert!(!load_in(&tmp), "off when missing");
        set_in(&tmp, true);
        assert!(load_in(&tmp));
        set_in(&tmp, false);
        assert!(!load_in(&tmp));
        let _ = fs::remove_dir_all(&tmp);
    }
}
