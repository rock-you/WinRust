// rust-explorer [path] [--new-window] — file manager window (Explorer replacement).
// Virtual list (LVS_OWNERDATA, only visible rows are asked for text/icon), system icons, tabs,
// IFileOperation (recycle bin / undo / elevation prompts), real shell context menu with submenus, OLE drag and drop.
// Keys: Enter open, Backspace up, F2 rename, Del recycle, Ctrl+C/X/V copy/cut/paste, Ctrl+N new folder,
// Ctrl+T new tab, Ctrl+W close tab/window, Ctrl+Tab switch tabs, Ctrl+M thumbnails, Ctrl+L/F4 address bar,
// Ctrl+F or "? terms" in the bar = instant search through the rs service, right click / Menu key = shell context menu.
// Look: topbar's palette, painted tabs / toolbar / address pill and status line (src/ui.rs), dark title bar and list.
// Clipboard is the system one (Ctrl+C/X/V interoperate with Explorer). Also: Alt+Left/Right back/forward, Alt+Up up,
// Alt+Enter properties, F5 refresh, Ctrl+H hidden files, click a column header to sort, right click on empty space = folder menu,
// middle click on a folder = open it in a new tab.
// shortcuts: the listing is one FindFirstFileExW pass with the sizes riding on it (enum_dir, no MFT) and runs on a
// background thread (WM_DIR), so a big folder or a dead share cannot stall the window; a bare \\server lists its
// shares and a share that is not open logs on (with the login box when the server wants one), on a worker as well
// (netpaths, WM_NET); folder sizes walk with four
// workers and a write-time cache; icons are extension-based (exe/lnk/ico/url/scr
// per file); thumbnails have a disk cache (thumbs_cache) and skip what scrolled away; the search runs on a worker
// (Esc cancels) and its quick-filter syntax (ext:, size:, dm:, globs, !term) lives in filters; Shift+Delete on
// plain local paths erases in parallel (erase_plan) behind our own confirm box; a folder remembers its sort
// (folderview) and a tab its selection and scroll; a refused rename now reports in the status line.
// upgrade: each of those one at a time; then register as the folder-open handler.
// rust-explorer --desktop  - the desktop for rs-shell: borderless bottom-most color-keyed window with the Desktop folders
//   (user + public) as big icons over the wallpaper it paints itself (without explorer nothing else does): reads the BMP
//   that rs-shell converts into %LOCALAPPDATA%\rs-shell\wallpaper.bmp, "fill" style, scaled once at start.
//   shortcuts: wallpaper is loaded once (changing it needs a restart), icon labels are always white, no background menu /
//   drag-to-position / auto-arrange, items from the public desktop can't be renamed.
#![windows_subsystem = "windows"]
use std::{cell::RefCell, env, fs, os::windows::fs::MetadataExt, path::{Path, PathBuf}, ptr, sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicUsize, Ordering::Relaxed}};
use winrust_common::{t, tf, THIS_PC, is_this_pc_address};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::{GetStockObject, InvalidateRect, ScreenToClient}, System::{DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener}, LibraryLoader::GetModuleHandleW}, UI::{Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{GetCapture, GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT}, Shell::*, WindowsAndMessaging::*}};

mod zipx; // our own ZIP engine (deflate, inflate, container)
mod thumbs_cache; // list thumbnails on disk, keyed by path + size + write time
mod clipcue; // the cue on files waiting on the clipboard: cut = dimmed icon, copy = outline (#681)
mod undo; // Ctrl+Z / Ctrl+Y: undo and redo file operations made through this window
mod progress; // the Windows 11 style file-operation dialog: percentage, speed, remaining time, Pause / Resume and Cancel
mod erase_plan; // the parallel Shift+Delete plan: disjoint units, children before parents
mod enum_dir; // one-pass directory enumeration (FindFirstFileExW large fetch): name, size, time, flags
mod netpaths; // UNC addresses: a bare \\server lists its shares, a share that is not open connects with a login (on a worker)
mod folderview; // per-folder sort memory with ancestor inheritance (Arke's folder memory)
mod dims; // picture dimensions from the file header (PNG/JPEG/GIF/BMP/WebP/TIFF), no decoder
mod filters; // the quick-filter / search syntax: ext:, size:, dm:, globs, !negation, file:/folder:
mod jobs; // our own copier, ZIP packer, ZIP/7z unpacker (background, progress in the status line)
mod shellwin; // registers the window as a shell window: "Show in folder" from other apps selects the file
mod menu; // the folder's own menu, painted in our colours
mod preview; // the picture next to the pointer over pictures and videos
mod power; // the desktop's Alt+F4: shut down, restart, sleep, sign out
mod task_dialog; // Windows' task dialog through TaskDialogIndirect (the shut-down box uses it)
mod ui; // the look: palette, painted tabs / toolbar / address pill / status line, dark theme
mod pins;
mod explorer_pins; // Windows Explorer's pinned Quick access folders, imported on first run (#1109)
mod recycle; // rust-explorer --bin: the Recycle Bin window (restore, delete, empty) without Explorer
mod extras; // quick-filter, streaming SHA-256 checksum, multi-select batch rename
mod desk_icons; // high-DPI shell icons (SHIL_EXTRALARGE / SHIL_JUMBO) and drag ghost bitmaps
mod desk_alpha; // unified 32-bit ARGB dirty-rect desktop compositor (live wallpapers + static)
mod desk_thumbs; // desktop file thumbnails loaded in the background (#1123)

static DESKTOP: AtomicBool = AtomicBool::new(false);
pub static GEN: AtomicU32 = AtomicU32::new(0); // the desktop listing's generation: stale file thumbnails are dropped (#1123)
fn desk() -> bool { DESKTOP.load(Relaxed) }
const CLR_NONE: isize = 0xFFFF_FFFF; // list background / text background: let the parent's wallpaper show through
thread_local! { static WALL: std::cell::Cell<(isize, i32, i32)> = const { std::cell::Cell::new((0, 0, 0)) }; } // (HBITMAP, w, h)
/// The virtual screen (every monitor): x, y, width, height. The desktop window covers it so each monitor gets its wallpaper.
fn virt() -> (i32, i32, i32, i32) {
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) }
}
/// The desktop's icon list: anchored at the primary monitor's icon area (where desk::Grid starts), sized to the rest of
/// the virtual screen. The list's own item flow starts at its top-left — anchored at (0, 0) of a spanning window that
/// corner sits on the secondary monitor when one is placed left/up of the primary, and every flow and
/// LVM_SETICONSPACING re-flow lays the whole icon grid on that screen with the labels cut at its edges. Anchored at
/// the primary instead, the wallpaper (the parent) still spans every screen and icons can flow onto monitors right
/// or below the primary (#125).
fn place_desk_list(list: HWND) {
    let (x, y, w, h) = desk_list_rect();
    unsafe { MoveWindow(list, x, y, w, h, 1) };
    desk::relayout(list); // the bar's strips or a monitor changed
}
/// Where the list belongs for the current bar strips: (x, y, w, h) in the desktop window's client px. The bar slides in
/// from off screen at start, so a notification read mid-slide can still see no strip; the desktop timer compares this
/// with the live rect and moves the list once the bar has settled.
fn desk_list_rect() -> (i32, i32, i32, i32) {
    let (vx, vy, vw, vh) = virt();
    let (l, _) = desk_sides();
    let x = -vx + l;
    let y = -vy + desk_top();
    (x, y, vw - x, vh - y)
}
/// Renders the wallpaper for the current monitor layout (at start and when monitors change), freeing the old one.
/// A render that fails while a picture is up (the BMP locked mid-conversion, monitors mid-change) keeps the old
/// picture instead of latching black: the 2 s timer retries until it succeeds.
fn reload_wall() {
    let (vx, vy, cw, ch) = virt();
    let new = wall::load(vx, vy, cw, ch, wall::fit());
    let old = WALL.replace((new, cw, ch));
    if new == 0 && old.0 != 0 {
        WALL.set(old);
    } else if old.0 != 0 {
        unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(old.0 as _) };
    }
}
thread_local! {
    static WALL_STAMP: std::cell::RefCell<Option<(Option<PathBuf>, Option<std::time::SystemTime>)>> = const { std::cell::RefCell::new(None) };
}
/// Repaints the desktop when the wallpaper was changed (#188). Without explorer a change is not always announced, so the
/// desktop's 2 s timer asks too. The first call only remembers what is there. It also heals a latched load failure:
/// no wallpaper while the source still exists means the last render failed, and the timer tries again.
fn follow_wallpaper(h: HWND) {
    let now = winrust_common::wallpaper::stamp();
    let changed = WALL_STAMP.replace(Some(now.clone())).is_some_and(|old| old != now);
    if !changed && WALL.get().0 != 0 { return; } // a picture is up and nothing changed
    if !changed && winrust_common::wallpaper::bmp(false).is_none() { return; } // no wallpaper at all: blank is intended
    if changed { winrust_common::wallpaper::bmp(true); }
    reload_wall();
    unsafe { InvalidateRect(h, ptr::null(), 1) };
    let list = ST.with_borrow(|st| st.p().list);
    unsafe { desk_alpha::invalidate_wallpaper(list); InvalidateRect(list, ptr::null(), 1); }
}
/// Where the file manager window was when it last closed: %APPDATA%\rust-explorer\window.txt, `max|normal left top right bottom`
/// (the restored rectangle, so un-maximizing goes back to the size it had).
fn place_file() -> PathBuf {
    PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\window.txt")
}
/// A sibling marker/state file in the same folder (`dual-pane`, `panes.txt`, `sort.txt`).
fn marker_file(name: &str) -> PathBuf {
    place_file().with_file_name(name)
}
fn parse_place(s: &str) -> Option<(bool, RECT)> {
    let mut it = s.split_whitespace();
    let max = match it.next()? { "max" => true, "normal" => false, _ => return None };
    let n: Vec<i32> = it.map(str::parse).collect::<Result<_, _>>().ok()?;
    let [left, top, right, bottom] = n[..] else { return None };
    (right - left >= 200 && bottom - top >= 150).then_some((max, RECT { left, top, right, bottom })) // junk or a collapsed window: default size
}
fn save_place(h: HWND) {
    let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(h, &mut wp) } == 0 { return; }
    let r = wp.rcNormalPosition;
    let f = place_file();
    let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
    let _ = fs::write(f, format!("{} {} {} {} {}", if wp.showCmd == SW_SHOWMAXIMIZED as u32 { "max" } else { "normal" }, r.left, r.top, r.right, r.bottom));
    let _ = fs::write(sort_file(), format!("{} {}", SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed) as u8));
    write_split(); // the dual-pane divider, if there was one
}
/// The file manager's sort order: %APPDATA%\rust-explorer\sort.txt, `column ascending` (columns of sort_rows, 1 = ascending).
fn sort_file() -> PathBuf { place_file().with_file_name("sort.txt") }
fn parse_sort(s: &str) -> Option<(usize, bool)> {
    let (c, a) = s.trim().split_once(' ')?;
    let c: usize = c.parse().ok()?;
    (c <= 3).then_some((c, a == "1"))
}
/// The saved place, if it is still on a monitor (one may have been unplugged since).
fn saved_place() -> Option<(bool, RECT)> {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
    let (max, r) = parse_place(&fs::read_to_string(place_file()).ok()?)?;
    (!unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONULL) }.is_null()).then_some((max, r))
}
/// The bar's actual edge wins over a stale work area left by its previous position.
fn bar_strips(side: winrust_common::style::Side, theme: winrust_common::style::Style, autohide: bool, b: RECT, sh: i32) -> (i32, i32) {
    use winrust_common::style::{Side, Style};
    if autohide || (theme == Style::Dock && side == Side::Bottom) { return (0, 0); }
    if side == Side::Top || (side == Side::Bottom && theme == Style::Tiling) {
        (b.bottom.max(0), 0)
    } else if side == Side::Bottom {
        (0, (sh - b.top).max(0))
    } else {
        (0, 0)
    }
}

/// The bar's on-edge rect wins over a stale work area; while the bar is still sliding in at start (its window sits
/// off screen and reads as no strip) the work area is the truth.
fn bar_strip_or_work(from_bar: (i32, i32), work: (i32, i32)) -> (i32, i32) {
    if from_bar.0 > 0 || from_bar.1 > 0 { from_bar } else { work }
}

/// What the bar reserves at the top and bottom of the screen.
fn work_strips() -> (i32, i32) {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut _, 0) } == 0 { return (0, 0); }
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let fallback = (r.top.max(0), (sh - r.bottom).max(0));
    let bar = unsafe { FindWindowW(w("topbar").as_ptr(), ptr::null()) };
    if bar.is_null() { return fallback; }
    use winrust_common::style;
    let mut b: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(bar, &mut b) } == 0 { return fallback; }
    bar_strip_or_work(bar_strips(style::side(), style::style(), style::autohide(), b, sh), fallback)
}
/// What a side bar covers on the left and right (#295).
fn desk_sides() -> (i32, i32) {
    use winrust_common::style::{self, Side};
    let bar = unsafe { FindWindowW(w("topbar").as_ptr(), ptr::null()) };
    let mut b: RECT = unsafe { std::mem::zeroed() };
    if bar.is_null() || style::autohide() || unsafe { GetWindowRect(bar, &mut b) } == 0 { return (0, 0); }
    match style::side() {
        Side::Left => (b.right.max(0), 0),
        Side::Right => (0, (unsafe { GetSystemMetrics(SM_CXSCREEN) } - b.left).max(0)),
        _ => (0, 0),
    }
}
/// Margins of the desktop's icon list, from the bar's real size: its reserved strip (any height, top or bottom).
/// The dock style reserves nothing but floats over the bottom edge, so it gets a fixed gap while topbar runs.
fn desk_top() -> i32 { work_strips().0 + ui::sc(8) }
fn desk_bottom() -> i32 {
    let (top, reserved) = work_strips();
    if reserved > 0 { return reserved + ui::sc(4); }
    if top > 0 { return 0; } // a top bar leaves the bottom edge available for desktop icons
    let bar_up = unsafe { !FindWindowW(w("topbar").as_ptr(), ptr::null()).is_null() };
    if bar_up && winrust_common::style::style() == winrust_common::style::Style::Dock { ui::sc(52) } else { ui::sc(8) }
}
/// Thumbnail edge in physical pixels; Ctrl+wheel and Ctrl+Shift+N step it through THUMB_SIZES.
static THUMB_PX: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(96);
fn thumb_px() -> i32 { THUMB_PX.load(Relaxed) }
/// Zoom steps of the icon views (thumbnails and the grouped list) in pixels, smallest first
/// (Explorer: medium 48, large 96, extra large 256).
const THUMB_SIZES: [i32; 8] = [48, 64, 80, 96, 128, 160, 192, 256];
/// The size step the list shows now: the smallest step that is at least the current edge.
fn zoom_level(px: i32) -> i32 { THUMB_SIZES.iter().position(|&s| s >= px).map_or(THUMB_SIZES.len() as i32 - 1, |i| i as i32) }
const WM_THUMB: u32 = WM_APP + 2; // worker -> UI: wp = Box<(pane, era, file ID, HBITMAP)>

// ---------- thumbnails: one background worker over a shared wanted set (Arke's loader model) ----------
// The list asks only for visible rows (LVS_OWNERDATA), but scrolling fast still queues hundreds of rows
// that are already gone. The wanted set is the visible range (+ a small margin, LVN_ODCACHEHINT); a job
// popped after it left the range is dropped without decoding, and the disk cache answers the revisits.

struct ThumbJob { pane: usize, era: u32, id: u32, path: PathBuf }
type ThumbKey = (usize, u32, u32); // (pane, era, file ID)

struct ThumbState { queue: Vec<(u64, ThumbJob)>, seq: u64, wanted: std::collections::HashSet<ThumbKey>, queued: std::collections::HashSet<ThumbKey>, in_flight: std::collections::HashSet<ThumbKey>, failed: std::collections::HashSet<ThumbKey> }

impl ThumbState {
    fn new() -> Self {
        ThumbState { queue: Vec::new(), seq: 0, wanted: std::collections::HashSet::new(), queued: std::collections::HashSet::new(), in_flight: std::collections::HashSet::new(), failed: std::collections::HashSet::new() }
    }
    fn push(&mut self, job: ThumbJob) {
        let key = (job.pane, job.era, job.id);
        if self.in_flight.contains(&key) || self.queued.contains(&key) || self.failed.contains(&key) { return; }
        self.seq += 1;
        self.queued.insert(key);
        self.queue.push((self.seq, job));
    }
    /// The oldest job that is still wanted: requests that scrolled away are dropped, never decoded.
    fn pop(&mut self) -> Option<ThumbJob> {
        loop {
            let i = self.queue.iter().enumerate().min_by_key(|(_, (s, _))| *s)?.0;
            let (_, job) = self.queue.swap_remove(i);
            let key = (job.pane, job.era, job.id);
            self.queued.remove(&key);
            if !self.wanted.contains(&key) || self.in_flight.contains(&key) { continue; }
            self.in_flight.insert(key);
            return Some(job);
        }
    }
    /// A decode finished (or gave up): the row is done until the folder changes.
    fn done(&mut self, key: ThumbKey, ok: bool) {
        self.in_flight.remove(&key);
        self.wanted.remove(&key);
        if !ok { self.failed.insert(key); } // a file with no thumbnail: not asked again until the folder reloads
    }
}

static THUMB_M: std::sync::OnceLock<std::sync::Mutex<ThumbState>> = std::sync::OnceLock::new();
static THUMB_CV: std::sync::Condvar = std::sync::Condvar::new();
static MAIN_HW: AtomicIsize = AtomicIsize::new(0); // the window the workers post to

/// The thumbnail queue, built once. Never panics on a poisoned lock: the queue survives a worker's panic.
fn thumb_m() -> std::sync::MutexGuard<'static, ThumbState> {
    THUMB_M.get_or_init(|| std::sync::Mutex::new(ThumbState::new())).lock().unwrap_or_else(|e| e.into_inner())
}

fn thumb_want(pane: usize, era: u32, id: u32, path: PathBuf) {
    let mut q = thumb_m();
    q.wanted.insert((pane, era, id));
    q.push(ThumbJob { pane, era, id, path });
    THUMB_CV.notify_all();
}

/// The list is about to paint rows `from..=to` (a scroll): wanted becomes exactly that range (+ a margin of
/// 32 rows where the scroll lands next), and rows whose thumbnail is still pending are queued again.
fn thumb_visible(pane: usize, era: u32, from: usize, to: usize) {
    let jobs: Vec<ThumbJob> = ST.with_borrow(|st| {
        let Some(p) = st.panes.get(pane) else { return vec![] };
        let (a, b) = (from.saturating_sub(32), (to + 32).min(p.rows.len().saturating_sub(1)));
        (a..=b).filter_map(|i| p.rows.get(i).filter(|r| !r.hdr && r.thumb < 0).map(|r| ThumbJob { pane, era, id: r.id, path: p.dir.join(&r.name) })).collect()
    });
    let keys: std::collections::HashSet<ThumbKey> = jobs.iter().map(|j| (j.pane, j.era, j.id)).collect();
    let mut q = thumb_m();
    q.wanted.retain(|k| !(k.0 == pane && k.1 == era) || keys.contains(k)); // scrolled away: no longer wanted
    for j in jobs { q.push(j); }
    THUMB_CV.notify_all();
}

/// The pane loaded another folder: its pending thumbnails are gone (each era's rows re-ask on paint).
fn thumb_reset(pane: usize) {
    let mut q = thumb_m();
    q.wanted.retain(|k| k.0 != pane);
    q.queued.retain(|k| k.0 != pane);
    q.in_flight.retain(|k| k.0 != pane);
    q.failed.retain(|k| k.0 != pane);
}

fn thumbs_worker() {
    unsafe {
        use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        let _ = CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32);
    }
    loop {
        let job = {
            let mut q = thumb_m();
            loop {
                match q.pop() {
                    Some(j) => break j,
                    None => {
                        let (g, _) = THUMB_CV.wait_timeout(q, std::time::Duration::from_secs(30)).unwrap_or_else(|e| e.into_inner());
                        q = g; // an idle worker just sleeps on; nothing runs when nothing is wanted
                    }
                }
            }
        };
        let key = (job.pane, job.era, job.id);
        let bmp = unsafe { sh::thumb_image(&job.path) };
        if let Some(bmp) = bmp {
            let b = Box::into_raw(Box::new((job.pane, job.era, job.id, bmp)));
            unsafe { if PostMessageW(MAIN_HW.load(Relaxed) as HWND, WM_THUMB, b as usize, 0) == 0 { drop(Box::from_raw(b)); windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp as _); } }
        }
        thumb_m().done(key, bmp.is_some()); // a file with no thumbnail is not asked again until the folder reloads
    }
}
const WM_GO: u32 = WM_APP + 1; // address bar: Enter (wp 13) / Esc (wp 27)
static EDIT_OLD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static LABEL_OLD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0); // the rename box (only one exists at a time)

/// The Recycle Bin's shell address: the name of its row on the desktop.
const BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
fn is_bin(p: &std::path::Path) -> bool { p.file_name().is_some_and(|n| n == BIN) }
/// Whether the bin holds anything: 0 not known yet, 1 empty, 2 full. Asked off the UI thread (a big bin is slow to count).
static BIN_FULL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static BIN_ASKING: AtomicBool = AtomicBool::new(false);
thread_local! { static BIN_SHOWN: std::cell::Cell<u8> = const { std::cell::Cell::new(0) }; }
/// The desktop's 2 s timer: the bin icon turns empty / full when its contents change, whoever emptied or filled it.
fn follow_bin(list: HWND) {
    if !BIN_ASKING.swap(true, Relaxed) {
        spawn_bg(|| {
            use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
            let mut q = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
            if unsafe { SHQueryRecycleBinW(ptr::null(), &mut q) } >= 0 { BIN_FULL.store(if q.i64NumItems > 0 { 2 } else { 1 }, Relaxed); }
            BIN_ASKING.store(false, Relaxed);
        });
    }
    let now = BIN_FULL.load(Relaxed);
    if now == 0 || BIN_SHOWN.replace(now) == now { return; }
    let i = ST.with_borrow_mut(|st| st.pm().rows.iter_mut().position(|r| r.name == BIN).inspect(|&i| st.pm().rows[i].icon = -1));
    if let Some(i) = i {
        put(list, LVM_REDRAWITEMS, i, i as isize);
        unsafe { desk_alpha::request_render(list) };
    }
}
#[derive(Clone)]
struct Row { id: u32, name: String, dir: bool, size: u64, time: u64, icon: i32, thumb: i32, hdr: bool } // time: FILETIME ticks; thumb: -2 not asked, -1 asked, >=0 image-list index

/// Back / forward trail of visited folders (one for the whole window, not per tab).
#[derive(Default)]
struct Hist { v: Vec<PathBuf>, pos: usize }
impl Hist {
    fn visit(&mut self, p: PathBuf) {
        if self.v.get(self.pos) == Some(&p) { return; }
        self.v.truncate(self.pos + usize::from(!self.v.is_empty())); // a new visit drops the forward trail
        self.v.push(p);
        self.pos = self.v.len() - 1;
    }
    fn back(&mut self) -> Option<PathBuf> { if self.pos > 0 { self.pos -= 1; Some(self.v[self.pos].clone()) } else { None } }
    fn forward(&mut self) -> Option<PathBuf> { if self.pos + 1 < self.v.len() { self.pos += 1; Some(self.v[self.pos].clone()) } else { None } }
}

/// One tab: the folder it shows plus what was selected and scrolled to in it, restored on return (Arke keeps
/// tabs alive this way; a closed tab remembers its view until it is reopened or bumped out of the last 20).
#[derive(Clone)]
struct Tab { dir: PathBuf, sel: Vec<String>, top: i32 }
impl Tab {
    fn new(dir: PathBuf) -> Self { Tab { dir, sel: vec![], top: -1 } }
}

/// One half of the window: its list control and everything the listing needs. Dual-pane mode keeps two,
/// single-pane mode one; every command acts on the focused pane (`State::p`).
struct Pane { list: HWND, glist: HWND, dir: PathBuf, rows: Vec<Row>, all_rows: Option<Vec<Row>>, filter: String, positions: Vec<u32>, tabs: Vec<Tab>, closed_tabs: Vec<Tab>, active: usize, hist: Hist, era: u32, changed_at: Option<std::time::SystemTime>, himl: isize, load_gen: u32, grouped: bool, collapsed: u8 }

impl Pane {
    fn new() -> Self {
        Pane { list: 0 as _, glist: 0 as _, dir: PathBuf::new(), rows: vec![], all_rows: None, filter: String::new(), positions: vec![], tabs: vec![], closed_tabs: vec![], active: 0, hist: Hist::default(), era: 0, changed_at: None, himl: 0, load_gen: 0, grouped: false, collapsed: 0 }
    }

    /// The list that has the floor: the virtual one, or the grouped icon list when that view is on.
    /// In the grouped view `rows` carries no heading rows, so a glist item's index is a row's index.
    fn al(&self) -> HWND { if self.grouped && !self.glist.is_null() { self.glist } else { self.list } }

    /// File IDs survive a sort within one listing. Date headers have no ID and can come and go.
    fn set_rows(&mut self, mut rows: Vec<Row>) {
        self.era += 1;
        self.positions.clear();
        for (i, r) in rows.iter_mut().enumerate().filter(|(_, r)| !r.hdr) {
            r.id = self.positions.len() as u32;
            self.positions.push(i as u32);
        }
        self.rows = rows;
    }

    fn position(&self, id: u32) -> usize { self.positions[id as usize] as usize }
}

struct State { panes: Vec<Pane>, focus: usize, dual: bool, split: i32, tab: HWND, edit: HWND, thumbs: bool }

impl State {
    /// The focused pane: what the toolbar, the address bar, the menus and every shortcut act on.
    fn p(&self) -> &Pane { &self.panes[self.focus] }
    fn pm(&mut self) -> &mut Pane { &mut self.panes[self.focus] }
    /// Which pane a notification came from, by its list control (the virtual one or the grouped icon list).
    fn pane_of(&self, h: HWND) -> Option<usize> { self.panes.iter().position(|p| p.list == h || (!p.glist.is_null() && p.glist == h)) }
    /// The pane on the other side of the split (the focused one in single-pane mode).
    fn other(&self) -> usize { if self.panes.len() > 1 { 1 - self.focus } else { self.focus } }
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State { panes: vec![Pane::new()], focus: 0, dual: false, split: 0, tab: 0 as _, edit: 0 as _, thumbs: false });
}
static SORT_COL: AtomicUsize = AtomicUsize::new(0); // 0 name, 1 size, 2 modified
static SORT_ASC: AtomicBool = AtomicBool::new(true);
static SPLIT_DRAG: AtomicBool = AtomicBool::new(false); // the divider is being dragged
static PANE_ERA: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
static UI_TID: AtomicU32 = AtomicU32::new(0);
fn set_pane_era(pane: usize, era: u32) { if let Some(s) = PANE_ERA.get(pane) { s.store(era, Relaxed); } }

/// The client x of a mouse message.
fn x_of(lp: LPARAM) -> i32 { (lp & 0xFFFF) as u16 as i32 }
static SHOW_HIDDEN: AtomicBool = AtomicBool::new(false); // Ctrl+H
static NAV: AtomicBool = AtomicBool::new(false); // loading from the back / forward trail: do not record it again
const WM_NAV: u32 = WM_APP + 3; // wp: 1 back, 2 forward, 3 properties, 4 up (sent from the message loop for Alt+key)
const WM_DESKCHANGED: u32 = WM_APP + 9; // something appeared or vanished on the desktop
/// The desktop follows its folders without F5 (#286).
fn watch_desktop(hw: isize) {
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
const WM_DIRSIZE: u32 = WM_APP + 7; // folder-size worker -> UI: wp = Box<(era, file ID, bytes)> (#147)
const WM_SELECT: u32 = WM_APP + 8; // wp = Box<String>: the row to select once the window is up (started with /select)
const WM_TAB: u32 = WM_APP + 10; // wp = Box<String>: "folder\0file to select" from another rust-explorer that gave way to this window
const TAB_MAGIC: usize = 0x5258_5441; // WM_COPYDATA's dwData for it
const WM_JOB: u32 = WM_APP + 5; // jobs.rs worker finished: wp = Box<Option<String>> (the error, if any)
const WM_HASH: u32 = WM_APP + 11; // extras::sha256_file worker -> UI: wp = Box<(String, Result<String, String>)>
const WM_ICON: u32 = WM_APP + 12; // icon worker -> UI: wp = Box<(era, file ID, image-list index)>
const WM_DIR: u32 = WM_APP + 13; // listing worker -> UI: wp = Box<DirResult> (+4 is ui::WM_UI, +6 shellwin::WM_SHELL_SELECT)
const WM_SEARCH: u32 = WM_APP + 14; // search worker -> UI: wp = Box<SearchResult>
const WM_DIMS: u32 = WM_APP + 15; // dims worker -> UI: wp = Box<(pane, era, file ID, String)>
const WM_NET: u32 = WM_APP + 17; // network worker -> UI: wp = Box<netpaths::Reached>: a bare \\server's shares, or a share's login (#23)
const WM_DESTHUMB: u32 = WM_APP + 42; // desktop thumbnail worker -> UI: wp = Box<desk_thumbs::ThumbResult> (#1123)

/// The Dimensions column's cache: path → (write time, text). A pending ask is (0, ""), the answer carries
/// the picture's write time (so a changed file is read again); capped by a wholesale clear at 4096.
static DIMS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, (u64, String)>>> = std::sync::OnceLock::new();
static DIM_TX: std::sync::OnceLock<std::sync::mpsc::Sender<(usize, u32, u32, PathBuf)>> = std::sync::OnceLock::new(); // (pane, era, file ID, path)

/// The Dimensions cell of one row: the cached dimensions, or nothing while the worker reads the picture's
/// header (asked once — the pending marker stays until the answer lands over `WM_DIMS`).
fn dims_for(pane: usize, era: u32, id: u32, dir: &Path, name: &str) -> String {
    let p = dir.join(name);
    if !is_pic(&p) { return String::new(); }
    let mut map = DIMS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    match map.get(&p) {
        Some((t, s)) if *t > 0 => return s.clone(), // answered; the write time says the picture has not changed
        Some(_) => return String::new(),            // asked already, the answer is on its way
        None => {}
    }
    map.insert(p.clone(), (0, String::new()));
    if map.len() > 4096 { map.clear(); }
    if let Some(tx) = DIM_TX.get() { let _ = tx.send((pane, era, id, p)); }
    String::new()
}

/// Reads picture headers in the background and posts the "W×H" text back (`WM_DIMS`). A row that scrolled
/// away has its answer dropped by the era check; the cache keeps it for the next paint.
fn start_dims(main: isize) -> std::sync::mpsc::Sender<(usize, u32, u32, PathBuf)> {
    let (tx, rx) = std::sync::mpsc::channel::<(usize, u32, u32, PathBuf)>();
    spawn_bg(move || {
        for (pane, era, id, path) in rx {
            if era != era_of(pane) { continue; }
            let text = dims::read(&path).map_or_else(String::new, |(w, h)| format!("{w}×{h}"));
            let t = enum_dir::write_time(&path).unwrap_or(0).max(1); // never 0: that is the pending marker
            DIMS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).insert(path, (t, text.clone()));
            let b = Box::into_raw(Box::new((pane, era, id, text)));
            unsafe { if PostMessageW(main as HWND, WM_DIMS, b as usize, 0) == 0 { drop(Box::from_raw(b)); } }
        }
    });
    tx
}

/// What the listing worker brings back (`WM_DIR`): the rows of one pane's folder. `same` decides whether the
/// install keeps the scroll (a reload) or resets it (a new folder); `seq` is dropped when the pane has asked
/// for another folder since; `record` = this navigation belongs in the back / forward trail (the flag was up
/// at request time: a back / forward step does not record itself again); `restore` = a tab being revisited:
/// select these row names and land the scroll on `top` once the rows are in.
struct DirResult { pane: usize, seq: u32, dir: PathBuf, same: bool, seen: Option<std::time::SystemTime>, rows: Result<Vec<Row>, String>, reselect: Vec<PathBuf>, record: bool, restore: Option<(Vec<String>, i32)> }

/// Spawns a background thread at below-normal priority: never let background work compete with the UI for the CPU.
fn spawn_bg(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        f();
    });
}

fn row(name: String, m: Option<&fs::Metadata>) -> Row {
    Row { name, dir: m.is_some_and(|m| m.is_dir()), size: m.map_or(0, |m| m.len()), time: m.map_or(0, |m| m.last_write_time()), id: 0, icon: -1, thumb: -2, hdr: false }
}

/// A Windows sort key for a file name, so "2" comes before "10" and "1-9" before "1-10". Not `StrCmpLogicalW`:
/// it answers in a circle for digits like `²` ("11" < "²" < "9" < "11"), and a sort that notices panics, which ends the process.
pub(crate) fn name_key(s: &str) -> Vec<u8> {
    use windows_sys::Win32::Globalization::{LCMAP_SORTKEY, LCMapStringEx, NORM_IGNORECASE, SORT_DIGITSASNUMBERS};
    let u: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: the source is `u.len()` characters long; for a sort key the size of `to` is in bytes, and nothing is written past it.
    let map = |to: *mut u8, n: usize| unsafe {
        LCMapStringEx(ptr::null(), LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS, u.as_ptr(), u.len() as i32, to.cast(), n as i32, ptr::null(), ptr::null(), 0).max(0) as usize
    };
    let mut b = [0u8; 1024];
    let n = map(b.as_mut_ptr(), b.len());
    if n > 0 || u.is_empty() { return b[..n].to_vec(); }
    let mut v = vec![0; map(ptr::null_mut(), 0)]; // a very long one: ask for its size first
    if !v.is_empty() { map(v.as_mut_ptr(), v.len()); }
    v
}

/// Sorts by a key made once per item; equal ones keep their order, both ways.
pub(crate) fn sort_by<T, K: Ord>(v: &mut [T], asc: bool, key: impl Fn(&T) -> K) {
    if asc { v.sort_by_cached_key(key) } else { v.sort_by_cached_key(|x| std::cmp::Reverse(key(x))) }
}

/// Folders first unless mixed (#162). Ties on modified, type or size always use ascending file names.
fn sort_rows(rows: &mut [Row], col: usize, asc: bool) {
    use std::cmp::Reverse;
    let mixed = !desk() && mixed_marker().exists();
    let group = |r: &Row| !mixed && !r.dir;
    let name = |r: &Row| r.name.rsplit('\\').next().unwrap_or("").to_lowercase();
    match (col, asc) {
        (1 | 3, _) => {
            // Most timestamps are unique. Only build name keys for actual ties.
            let key = |r: &Row| {
                let n = if col == 1 { r.time } else { r.size };
                (group(r), if asc { n } else { !n })
            };
            rows.sort_by_key(key);
            for ties in rows.chunk_by_mut(|a, b| key(a) == key(b)) {
                if ties.len() > 1 { ties.sort_by_cached_key(name); }
            }
        }
        (2, true) => rows.sort_by_cached_key(|r| (group(r), type_text(&r.name, r.dir), name(r))),
        (2, false) => rows.sort_by_cached_key(|r| (group(r), Reverse(type_text(&r.name, r.dir)), name(r))),
        (_, true) => rows.sort_by_cached_key(|r| (group(r), name(r))),
        (_, false) => rows.sort_by_cached_key(|r| (group(r), Reverse(name(r)))),
    }
    // grouped by date: the groups are contiguous (the stable sort keeps the order above inside each one)
    if group_on() { bucket_refresh(); rows.sort_by_cached_key(|r| bucket(r.time)); }
}

/// The virtual list remembers row numbers. Move selection, keyboard focus and the Shift anchor with the files.
fn resort(list: HWND, col: usize, asc: bool) {
    let id_at = |i: isize| ST.with_borrow(|st| st.p().rows.get(i as usize).filter(|r| !r.hdr).map(|r| r.id));
    let focus = id_at(put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize));
    let anchor = id_at(put(list, LVM_GETSELECTIONMARK, 0, 0));
    let mut selected = Vec::new();
    let mut i = -1isize;
    loop {
        i = put(list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
        if i < 0 { break; }
        if let Some(id) = id_at(i) { selected.push(id); }
    }
    let (old, n) = ST.with_borrow_mut(|st| {
        let p = st.pm();
        let old = p.rows.len();
        p.rows.retain(|r| !r.hdr);
        sort_rows(&mut p.rows, col, asc);
        add_headers(&mut p.rows);
        for (i, r) in p.rows.iter().enumerate().filter(|(_, r)| !r.hdr) {
            p.positions[r.id as usize] = i as u32;
        }
        (old, p.rows.len())
    });
    // Keep the listing generation: pending thumbnails and sizes now resolve their IDs through positions.
    if n != old { put(list, LVM_SETITEMCOUNT, n, LVSICF_NOSCROLL as isize); }
    let pos = |id| ST.with_borrow(|st| st.p().position(id));
    let set = |i, mask, state| {
        let it = LVITEMW { stateMask: mask, state, ..unsafe { std::mem::zeroed() } };
        put(list, LVM_SETITEMSTATE, i, &it as *const _ as isize);
    };
    set(usize::MAX, LVIS_SELECTED | LVIS_FOCUSED, 0);
    if selected.len() == n && n > 0 {
        set(usize::MAX, LVIS_SELECTED, LVIS_SELECTED);
    } else {
        for id in selected { set(pos(id), LVIS_SELECTED, LVIS_SELECTED); }
    }
    if let Some(id) = focus { set(pos(id), LVIS_FOCUSED, LVIS_FOCUSED); }
    put(list, LVM_SETSELECTIONMARK, 0, anchor.map_or(-1, |id| pos(id) as isize));
    if n > 0 { put(list, LVM_REDRAWITEMS, 0, n as isize - 1); }
    // the grouped icon view: the system list is the one on the floor, its groups are rebuilt in the new order
    if ST.with_borrow(|st| st.p().grouped) { fill_icon_groups(ST.with_borrow(|st| st.focus), true); }
}

// ---------- grouping by date ("Group by date" in the folder's menu): Today, Yesterday, Earlier this week, ... ----------

const DAY: i64 = 864_000_000_000; // FILETIME ticks per day
/// The date headings of "Group by date", in bucket order: shown above the rows of each group.
fn bucket_name(i: usize) -> &'static str {
    [
        t!("Сегодня", "Today", ja: "今日", pt: "Hoje", zh: "今天", es: "Hoy", de: "Heute", fr: "Aujourd’hui", tr: "Bugün", tw: "今天"),
        t!("Вчера", "Yesterday", ja: "昨日", pt: "Ontem", zh: "昨天", es: "Ayer", de: "Gestern", fr: "Hier", tr: "Dün", tw: "昨天"),
        t!("Ранее на этой неделе", "Earlier this week", ja: "今週", pt: "No início desta semana", zh: "本周早些时候", es: "Anteriormente esta semana", de: "Früher in dieser Woche", fr: "Plus tôt cette semaine", tr: "Bu hafta", tw: "本週較早"),
        t!("На прошлой неделе", "Last week", ja: "先週", pt: "Semana passada", zh: "上周", es: "La semana pasada", de: "Letzte Woche", fr: "La semaine dernière", tr: "Geçen hafta", tw: "上週"),
        t!("Ранее в этом месяце", "Earlier this month", ja: "今月", pt: "No início deste mês", zh: "本月早些时候", es: "Anteriormente este mes", de: "Früher in diesem Monat", fr: "Plus tôt ce mois-ci", tr: "Bu ay", tw: "本月較早"),
        t!("В прошлом месяце", "Last month", ja: "先月", pt: "Mês passado", zh: "上个月", es: "El mes pasado", de: "Letzter Monat", fr: "Le mois dernier", tr: "Geçen ay", tw: "上個月"),
        t!("Ранее в этом году", "Earlier this year", ja: "今年", pt: "No início deste ano", zh: "今年早些时候", es: "Anteriormente este año", de: "Früher in diesem Jahr", fr: "Plus tôt cette année", tr: "Bu yıl", tw: "今年較早"),
        t!("Давно", "A long time ago", ja: "ずっと前", pt: "Há muito tempo", zh: "很久以前", es: "Hace mucho tiempo", de: "Vor langer Zeit", fr: "Il y a longtemps", tr: "Uzun zaman önce", tw: "很久以前"),
    ][i]
}

thread_local! {
    static BCTX: std::cell::Cell<(i64, i64)> = const { std::cell::Cell::new((0, 0)) }; // (today's local day number, local - UTC in ticks)
}

/// The file is there = the option is on.
fn flip_marker(k: &Path) {
    if k.exists() { let _ = fs::remove_file(k); } else { if let Some(d) = k.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(k, "1"); }
}
/// One window, every folder a tab of it (#313).
fn single_marker() -> PathBuf { mixed_marker().with_file_name("single-window") }
fn mixed_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("rust-explorer").join("folders-mixed") }
fn group_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\group-by-date") }
static THUMBS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // thumbnail view: no headings
static GROUPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // grouped icon view: a real list view whose date groups the system folds (Ctrl+Shift+G)
// tests list folders as they are: the "Group by date" of whoever runs them would add headings and reorder the rows
fn group_on() -> bool { !cfg!(test) && !desk() && !THUMBS.load(Relaxed) && !GROUPED.load(Relaxed) && group_marker().exists() }

/// Takes "now" and the time zone offset once, so bucket() is plain arithmetic while a folder is sorted and painted.
fn bucket_refresh() {
    use windows_sys::Win32::{Foundation::FILETIME, Storage::FileSystem::FileTimeToLocalFileTime};
    let now = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() / 100) as i64) + 116_444_736_000_000_000;
    let (utc, mut local) = (FILETIME { dwLowDateTime: now as u32, dwHighDateTime: (now >> 32) as u32 }, FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 });
    let off = if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } != 0 { ((local.dwHighDateTime as i64) << 32 | local.dwLowDateTime as i64) - now } else { 0 };
    BCTX.set(((now + off) / DAY, off));
}

/// Index into BUCKETS of a FILETIME (UTC ticks).
fn bucket(time: u64) -> i32 {
    let (today, off) = BCTX.get();
    match today - (time as i64 + off) / DAY {
        i64::MIN..=0 => 0,
        1 => 1,
        2..=6 => 2,
        7..=13 => 3,
        14..=29 => 4,
        30..=59 => 5,
        60..=364 => 6,
        _ => 7,
    }
}

/// The UTC ticks of this morning's local midnight: what `dm:today` means (`filters` pins its day terms with it).
fn today_ticks() -> i64 {
    bucket_refresh();
    let (today, off) = BCTX.get();
    today * DAY - off
}

/// A heading row ("Today", ...) before the first row of each date group. Its name starts with '?', which no file can have.
fn add_headers(rows: &mut Vec<Row>) {
    if !group_on() { return; }
    bucket_refresh();
    let mut out = Vec::with_capacity(rows.len() + 8);
    let mut last = -1;
    for r in rows.drain(..) {
        let b = bucket(r.time);
        if b != last {
            last = b;
            out.push(Row { name: format!("?{}", bucket_name(b as usize)), dir: false, size: 0, time: 0, id: 0, icon: -1, thumb: -1, hdr: true });
        }
        out.push(r);
    }
    *rows = out;
}

/// Explorer's "Type" column in short form: "File folder", "TXT file", "File".
fn type_text(name: &str, dir: bool) -> String {
    if dir { return t!("Папка с файлами", "File folder", ja: "ファイル フォルダー", pt: "Pasta de arquivos", zh: "文件夹", es: "Carpeta de archivos", de: "Dateiordner", fr: "Dossier", tr: "Dosya klasörü", tw: "檔案資料夾").into(); }
    let file = name.rsplit('\\').next().unwrap_or(name);
    match file.rsplit_once('.') { Some((stem, e)) if !stem.is_empty() && !e.is_empty() => tf!("Файл {}", "{} file", ja: "{} ファイル", pt: "Arquivo {}", zh: "{} 文件", es: "Archivo {}", de: "{}-Datei", fr: "{} fichier", tr: "{} dosyası", tw: "{} 檔案", e.to_uppercase()), _ => t!("Файл", "File", ja: "ファイル", pt: "Arquivo", zh: "文件", es: "Archivo", de: "Datei", fr: "Fichier", tr: "Dosya", tw: "檔案").into() }
}

/// Explorer shows file sizes in KB; the bigger ones read better in MB / GB.
fn size_text(b: u64) -> String {
    const MB: u64 = 1 << 20;
    if b < MB { format!("{} KB", b.div_ceil(1024)) } else if b < 1 << 30 { format!("{:.1} MB", b as f64 / MB as f64) } else { format!("{:.2} GB", b as f64 / (1u64 << 30) as f64) }
}

fn date_text(ft: u64) -> String {
    use windows_sys::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}};
    if ft == 0 { return String::new(); }
    unsafe {
        let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let (mut u, mut l): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        if FileTimeToSystemTime(&f, &mut u) == 0 || SystemTimeToTzSpecificLocalTime(ptr::null(), &u, &mut l) == 0 { return String::new(); }
        format!("{:04}-{:02}-{:02} {:02}:{:02}", l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute)
    }
}

/// Our own tools installed by the launcher (photoview): the exe in Program Files, None when not installed.
fn tool(name: &str) -> Option<PathBuf> {
    let p = winrust_common::program_files().join(name).join(format!("{name}.exe"));
    p.is_file().then_some(p)
}

/// Same list as photoview's EXTS.
/// Windows' "single-click to open an item" folder option (#139): a click opens, a click on empty space goes up.
fn single_click() -> bool {
    let mut f: SHELLFLAGSTATE = unsafe { std::mem::zeroed() };
    unsafe { SHGetSettings(&mut f, SSF_DOUBLECLICKINWEBVIEW) };
    f._bitfield & 0x20 == 0 // fDoubleClickInWebView, the 6th flag
}

fn is_pic(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["jpg", "jpeg", "jfif", "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "avif"].contains(&e.to_ascii_lowercase().as_str()))
}

fn properties(path: &PathBuf) {
    let (f, v) = (w(&path.to_string_lossy()), w("properties"));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = 0x0C; // SEE_MASK_INVOKEIDLIST
    sei.lpVerb = v.as_ptr(); sei.lpFile = f.as_ptr(); sei.nShow = SW_SHOW;
    unsafe { ShellExecuteExW(&mut sei) };
}

/// New folder / new empty file with a free name ("New folder", "New folder (2)", ...); returns the name it got.
fn new_entry(dir: &PathBuf, base: &str, folder: bool) -> Option<String> {
    if zipx::split_zip(dir).is_some() { return None; }
    let (stem, ext) = match base.rsplit_once('.') { Some((s, e)) if !folder => (s.to_string(), format!(".{e}")), _ => (base.to_string(), String::new()) };
    let path = (1..).map(|n| dir.join(if n == 1 { base.to_string() } else { format!("{stem} ({n}){ext}") })).find(|p| !p.exists());
    let p = path?;
    if folder { fs::create_dir(&p) } else { fs::File::create(&p).map(drop) }.ok()?;
    p.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// After the reload that shows it: selects the new entry `name` and opens the name box on it, as Explorer does.
fn rename_new(name: Option<String>) {
    let Some(name) = name else { return };
    select_row(&name);
    let (list, i) = ST.with_borrow(|st| (st.p().list, st.p().rows.iter().position(|r| r.name.eq_ignore_ascii_case(&name))));
    if let Some(i) = i { unsafe { SetFocus(list); } put(list, LVM_EDITLABELW, i, 0); }
}

/// Pastes what is on the system clipboard (files copied or cut here or in any other file manager).
/// Copies and moves to another drive run in our own copier (jobs.rs: parallel on SSDs, unbuffered for big files); moves on the
/// same drive (a rename), shell items, and folders that need elevation go through the shell.
/// Pastes that arrived while a job was running: one job at a time (see `paste`) (#985).
struct Queued { paths: Vec<PathBuf>, dir: PathBuf, cut: bool }

thread_local! {
    static QUEUED: RefCell<Vec<Queued>> = const { RefCell::new(Vec::new()) };
}

/// Our own copier can take `paths` into `dir` directly: no name clash other than the items themselves, and writable.
fn direct_copy(paths: &[PathBuf], dir: &PathBuf, cut: bool) -> bool {
    !(cut && paths.iter().all(|p| jobs::same_volume(p, dir))) && jobs::can_fast_copy(paths, dir) && !jobs::clashes(paths, dir) && jobs::writable(dir)
}

/// Starts pastes held while another job was running (see `paste`); called when a job finishes (#985).
fn drain_queued(h: HWND) {
    if jobs::busy() { return; }
    while let Some(Queued { paths, dir, cut }) = QUEUED.with_borrow_mut(|q| (!q.is_empty()).then(|| q.remove(0))) {
        // The disk may have changed while it waited (a name appeared, a source went away): judge it again as a fresh paste.
        if direct_copy(&paths, &dir, cut) {
            if jobs::busy() { QUEUED.with_borrow_mut(|q| q.insert(0, Queued { paths, dir, cut })); return; } // a drained paste started a job
            jobs::copy(h as isize, paths, dir, cut);
        } else {
            let _ = sh::fileop(h, if cut { sh::Op::Move } else { sh::Op::Copy }, &paths, &dir);
        }
    }
}

fn paste(h: HWND, dir: &PathBuf) {
    if let Some((arc, inner)) = zipx::split_zip(dir) {
        // an archive is written through a rewrite: the clipboard's real files land under the folder shown
        let Some((paths, _cut)) = sh::clip_get() else { return }; // a move out of a zip is a plain copy: the archive is rewritten whole
        zip_add(h, &arc, &inner, &paths);
        return;
    }
    // shortcut: "cut" on a phone pastes as a copy, the originals stay
    let Some((paths, cut)) = sh::clip_get() else { let _ = sh::paste_items(h, dir); return };
    // a name already in `dir` goes to the shell, which asks what to do with it; our copier would only rename (#433)
    let fast = direct_copy(&paths, dir, cut);
    if fast && !jobs::busy() {
        jobs::copy(h as isize, paths, dir.clone(), cut);
    } else if fast {
        // One job runs at a time: hold this paste until the running one finishes. Falling through to the shell would
        // start a second copy of the same folder onto itself — "the destination folder is the same as the source folder".
        QUEUED.with_borrow_mut(|q| q.push(Queued { paths, dir: dir.clone(), cut }));
    } else {
        let _ = sh::fileop(h, if cut { sh::Op::Move } else { sh::Op::Copy }, &paths, dir);
    }
    if cut { sh::clip_clear(); }
}

/// "Paste shortcut", as in Explorer: a `.lnk` in `dir` for each file or folder on the clipboard ("name - Shortcut",
/// numbered when taken). The clipboard keeps what it holds, also after a cut (#1332).
fn paste_shortcuts(h: HWND, dir: &Path) -> Vec<PathBuf> {
    if in_zip() { return Vec::new(); } // an archive is read-only here
    let Some((paths, _)) = sh::clip_get() else { return Vec::new() };
    let mut made = Vec::new();
    for p in &paths {
        match sh::create_shortcut(p, dir) {
            Ok(lnk) => made.push(lnk),
            Err(e) => { warn(h, &e); break; } // one box, not one per item: the rest would fail the same way (a read-only folder)
        }
    }
    made
}

fn warn_job_busy(h: HWND) {
    warn(h, &tf!("已有任务在运行，压缩包稍后再写入。", "A job is already running — the archive was not written.", ja: "別のタスクが実行中のため、圧縮包は書き込まれませんでした。", pt: "Uma tarefa já está em execução — o arquivo não foi escrito.", zh: "已有任务在运行，压缩包稍后再写入。", es: "Ya hay una tarea en ejecución: el archivo no se escribió.", de: "Ein Auftrag läuft bereits — das Archiv wurde nicht geschrieben.", fr: "Une tâche est déjà en cours — l’archive n’a pas été écrite.", tr: "Bir görev zaten çalışıyor — arşiv yazılmadı.", tw: "已有任務在執行，壓縮包稍後再寫入。"));
}

/// What Del / Shift+Del / the toolbar's delete do with the selection: recycle through the shell, our
/// parallel erase on Shift, or — inside a .zip — a whole-archive rewrite behind our own confirm box
/// (nothing is recoverable there).
fn delete_selection(h: HWND, paths: &[PathBuf], dir: &PathBuf, shift: bool) {
    if in_zip() {
        if let Some((arc, names)) = zip_names(paths) && unsafe { extras::show_erase_confirm(h, names.len()) } {
            let edits: Vec<zipx::Edit> = names.into_iter().map(zipx::Edit::Remove).collect();
            if !jobs::rewrite_zip(h as isize, arc, edits) { warn_job_busy(h); }
        }
    } else if shift {
        erase_forever(h, paths);
    } else {
        let _ = sh::fileop(h, sh::Op::Delete, paths, dir);
    }
}

/// Adds real files and folders into `arc` under the folder `inner` shown ('/' separated, "" = the top): one
/// rewrite, progress in the status line, Esc to stop. A name already in the archive refuses — delete it
/// there first. Nothing starts while another job is running.
fn zip_add(h: HWND, arc: &Path, inner: &str, paths: &[PathBuf]) {
    let mut edits: Vec<zipx::Edit> = vec![];
    for p in paths {
        let Some(base) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        let name = if inner.is_empty() { base } else { format!("{}/{}", inner.trim_matches('/'), base) };
        edits.push(zipx::Edit::Add { name, path: p.clone() });
    }
    if edits.is_empty() { return; }
    if !jobs::rewrite_zip(h as isize, arc.to_path_buf(), edits) {
        warn_job_busy(h);
    }
}

const MENU_ZIP: u32 = 0x9001;
const MENU_EXTRACT: u32 = 0x9002;
const MENU_PIN: u32 = 0x9003;
const MENU_RENAME: u32 = 0x9004;
const MENU_CMD: u32 = 0x9005;
const MENU_TERM: u32 = 0x9006;
const MENU_CODE: u32 = 0x9007;
const MENU_CMD_ADMIN: u32 = 0x9008;
const MENU_PS_ADMIN: u32 = 0x9009;
const MENU_NAV_HIDE: u32 = 0x900A;
const MENU_NAV_RESTORE: u32 = 0x900B;
const MENU_SHA256: u32 = 0x900C;
const MENU_BATCH_RENAME: u32 = 0x900D;
const MENU_LOCKSMITH: u32 = 0x900E;

/// True while the window shows the inside of a .zip: its rows are no files on disk (paste, delete, rename
/// and drops work through a whole-archive rewrite; extracted and copied-out items materialize in temp).
fn in_zip() -> bool { zipx::split_zip(&cur_dir()).is_some() }

fn warn(h: HWND, text: &str) {
    unsafe { MessageBoxW(h, w(text).as_ptr(), w("WinRust Explorer").as_ptr(), MB_ICONWARNING) };
}

/// (archive, archive paths) when every one of `paths` is something inside one and the same .zip.
fn zip_names(paths: &[PathBuf]) -> Option<(PathBuf, Vec<String>)> {
    let mut arc = None;
    let mut names = vec![];
    for p in paths {
        let (a, inner) = zipx::split_zip(p).filter(|(_, i)| !i.is_empty())?;
        if arc.get_or_insert_with(|| a.clone()) != &a { return None; }
        names.push(inner);
    }
    Some((arc?, names))
}

/// Things from an archive as real files in a temp folder: the clipboard, drag and "open with" need files on disk. One path per name.
/// Folders of earlier days are cleaned up here.
fn materialize(arc: &Path, names: &[String]) -> Result<Vec<PathBuf>, String> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = env::temp_dir().join("WinRust-zip");
    for e in fs::read_dir(&root).into_iter().flatten().flatten() {
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > std::time::Duration::from_secs(86_400)) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
    let out = root.join(format!("{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
    zipx::extract_some(arc, names, &out)?;
    Ok(names.iter().map(|n| out.join(n.rsplit('/').next().unwrap_or(n))).collect())
}

/// `paths` as files on disk: unchanged, or taken out of the archive they are in first.
fn real_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    match zip_names(paths) {
        Some((arc, names)) => materialize(&arc, &names),
        None => Ok(paths.to_vec()),
    }
}

/// Enter / double click on a row.
unsafe fn activate(h: HWND, p: PathBuf, is_dir: bool) {
    // a file inside a zip: a real copy in the temp folder first
    let p = match zip_names(std::slice::from_ref(&p)) {
        Some((arc, names)) if !is_dir => match materialize(&arc, &names) {
            Ok(mut v) => v.remove(0),
            Err(e) => return warn(h, &e),
        },
        _ => p,
    };
    if is_bin(&p) { let _ = std::process::Command::new(env::current_exe().unwrap_or_default()).arg("--bin").spawn(); }
    else if is_dir && desk() { let _ = std::process::Command::new(env::current_exe().unwrap_or_default()).arg(p).spawn(); }
    else if is_dir { netpaths::open_path(h, p) } // a folder on a share that is not open gets its login box, off the window's thread
    else if sh::is_portable(&p) { let _ = sh::open_portable(h, &p); } // a file on a phone: the shell copies it out and opens it
    else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) && p.is_file() { load(h, p) } // a zip opens like a folder; "Extract here" is in its menu
    else if let Some(exe) = tool("photoview").filter(|_| is_pic(&p)) { let _ = std::process::Command::new(exe).arg(&p).spawn(); }
    else {
        // like Explorer: the exe starts in its own folder (games look for files next to it)
        let dir = p.parent().map(|d| w(&d.to_string_lossy()));
        let before = sh::top_windows();
        unsafe { ShellExecuteW(h, ptr::null(), w(&p.to_string_lossy()).as_ptr(), ptr::null(), dir.as_ref().map_or(ptr::null(), |d| d.as_ptr()), SW_SHOWNORMAL) };
        // an unassociated file makes Windows show its "How do you want to open this file?" chooser, which lands partly off
        // screen without Explorer as the shell (#191): pull it back in, as the context menu's own dialogs already are
        sh::keep_on_screen(before);
    }
}

/// The menu for rows inside a zip. They are no shell items, so this is a small menu of our own.
fn zip_menu(h: HWND, paths: &[PathBuf]) {
    let id = unsafe {
        let m = CreatePopupMenu();
        let items = [
            (1usize, t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기")),
            (2, t!("Копировать", "Copy", ja: "コピー", pt: "Copiar", zh: "复制", es: "Copia", de: "Kopieren", fr: "Copie", tr: "Kopyala", tw: "複製")),
            (3, t!("Извлечь сюда", "Extract here", ja: "ここに展開", pt: "Extrair aqui", zh: "解压到此处", es: "Extraer aquí", de: "Hier entpacken", fr: "Extraire ici", tr: "Buraya çıkar", tw: "解壓縮至此處")),
        ];
        for (i, lbl) in items { AppendMenuW(m, MF_STRING, i, w(lbl).as_ptr()); }
        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, ptr::null());
        DestroyMenu(m);
        id
    };
    let Some((arc, names)) = zip_names(paths) else { return };
    match id {
        1 => if let [p] = paths {
            let is_dir = ST.with_borrow(|st| st.p().rows.iter().any(|r| r.dir && st.p().dir.join(&r.name) == *p));
            unsafe { activate(h, p.clone(), is_dir) };
        },
        2 => match materialize(&arc, &names) {
            Ok(v) => { let _ = sh::clip_set(h, &v, false); }
            Err(e) => warn(h, &e),
        },
        3 => {
            // next to the archive, in a new folder named after it, with the job's progress line and Esc-cancel
            let (Some(parent), Some(stem)) = (arc.parent(), arc.file_stem()) else { return };
            let out = jobs::free_name(parent, &stem.to_string_lossy(), true);
            if !jobs::extract_selected(h as isize, arc.clone(), names.clone(), out.clone()) {
                std::thread::spawn(move || _ = zipx::extract_some(&arc, &names, &out)); // a job is running: quietly as before
            }
        }
        _ => {}
    }
}

/// Opens a command prompt in `dir`.
fn open_cmd(dir: &Path) {
    let comspec = env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into());
    let _ = std::process::Command::new(comspec).current_dir(dir).spawn();
}

/// Splits a bare command from the address bar into `(program, args)`.
/// Rejects paths, URLs, URI schemes, and shell addresses so only command names hit `ShellExecuteExW`.
fn split_address_cmd(raw: &str) -> Option<(&str, &str)> {
    let raw = raw.trim();
    if raw.is_empty() { return None; }
    let (exe, args) = raw.split_once(char::is_whitespace).unwrap_or((raw, ""));
    (!exe.is_empty() && !exe.contains(['\\', '/', ':'])).then_some((exe, args.trim()))
}

/// The name to rename `from` to: a shortcut's `.lnk` / `.url` / `.pif` is never shown by Windows, so a typed name
/// without it keeps it; the Shell's rename drops it otherwise and the shortcut no longer opens (#986).
fn keep_link_ext(from: &std::path::Path, new: String) -> String {
    let Some(ext) = from.extension().and_then(|e| e.to_str()).filter(|e| ["lnk", "url", "pif"].iter().any(|x| e.eq_ignore_ascii_case(x))) else { return new };
    if std::path::Path::new(&new).extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) { new } else { format!("{new}.{ext}") }
}

/// True when `name` cannot be a file name: \ / : * ? " < > | or a control character (a rename to it is refused, #683).
fn has_invalid_name_chars(name: &str) -> bool {
    name.chars().any(|c| c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

/// Runs an address bar command like `cmd` or `code .` in the current folder (#1060). True when something started.
fn run_address_cmd(h: HWND, raw: &str, dir: &Path) -> bool {
    let Some((exe, args)) = split_address_cmd(raw) else { return false };
    let cwd = if console_dir(dir) {
        Some(dir.to_path_buf())
    } else {
        env::var_os("USERPROFILE").map(PathBuf::from).filter(|p| p.is_dir())
    };
    if exe.eq_ignore_ascii_case("cmd") && args.is_empty() {
        if let Some(d) = cwd.as_deref() {
            open_cmd(d);
            return true;
        }
    }
    let (verb, file, params) = (w("open"), w(exe), w(args));
    let cwd_w = cwd.as_deref().map(|d| w(&d.to_string_lossy()));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_FLAG_NO_UI;
    sei.hwnd = h;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = if args.is_empty() { ptr::null() } else { params.as_ptr() };
    sei.lpDirectory = cwd_w.as_ref().map_or(ptr::null(), |c| c.as_ptr());
    sei.nShow = SW_SHOWNORMAL;
    unsafe { ShellExecuteExW(&mut sei) != 0 }
}

/// A folder on disk a console can start in: not the Recycle Bin, a phone or the inside of an archive.
fn console_dir(dir: &Path) -> bool { dir.is_absolute() && dir.is_dir() && zipx::split_zip(dir).is_none() && !sh::is_portable(&dir.to_path_buf()) }

/// cmd's arguments to start in `dir`. Inside quotes only `%` still means something to cmd (file names cannot hold `"`):
/// each one goes outside the quotes as `^%`, so a folder named `%x%` is not expanded; /V:OFF keeps `!` plain.
fn cmd_args(dir: &str) -> String { format!("/V:OFF /k pushd \"{}\"", dir.replace('%', "\"^%\"")) }

/// PowerShell's command to go to `dir`: a single-quoted literal path, PowerShell's four single-quote characters doubled.
fn ps_cd(dir: &str) -> String {
    let q: String = dir.chars().flat_map(|c| if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') { vec![c, c] } else { vec![c] }).collect();
    format!("Set-Location -LiteralPath '{q}'")
}

/// cmd or Windows PowerShell as administrator in `dir` (UAC asks), by full path from System32. An elevated System32
/// program starts in System32 whatever folder is asked for, so the folder goes in its arguments.
fn open_admin(h: HWND, dir: &Path, ps: bool) {
    let mut sys = [0u16; 260];
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(sys.as_mut_ptr(), 260) } as usize;
    if n == 0 || n >= sys.len() { return; }
    let sys = PathBuf::from(String::from_utf16_lossy(&sys[..n]));
    let d = dir.to_string_lossy();
    let (exe, args) = if ps { (sys.join(r"WindowsPowerShell\v1.0\powershell.exe"), format!("-NoExit -Command \"{}\"", ps_cd(&d))) } else { (sys.join("cmd.exe"), cmd_args(&d)) };
    let (f, a, v, cwd) = (w(&exe.to_string_lossy()), w(&args), w("runas"), w(&d));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.hwnd = h;
    sei.lpVerb = v.as_ptr(); sei.lpFile = f.as_ptr(); sei.lpParameters = a.as_ptr(); sei.lpDirectory = cwd.as_ptr(); sei.nShow = SW_SHOWNORMAL;
    unsafe { ShellExecuteExW(&mut sei) }; // "No" in the prompt: nothing opens, nothing to report
}

fn cmd_admin_label() -> &'static str { t!("Открыть cmd от имени администратора", "Open cmd as administrator", ja: "管理者としてコマンド プロンプトを開く", pt: "Abrir cmd como administrador", zh: "以管理员身份打开命令提示符", es: "Abrir cmd como administrador", de: "cmd als Administrator öffnen", fr: "Ouvrir l’invite de commandes en tant qu’administrateur", tr: "cmd'yi yönetici olarak aç", tw: "以系統管理員身分開啟命令提示字元") }
fn ps_admin_label() -> &'static str { t!("Открыть PowerShell от имени администратора", "Open PowerShell as administrator", ja: "管理者として PowerShell を開く", pt: "Abrir PowerShell como administrador", zh: "以管理员身份打开 PowerShell", es: "Abrir PowerShell como administrador", de: "PowerShell als Administrator öffnen", fr: "Ouvrir PowerShell en tant qu’administrateur", tr: "PowerShell'i yönetici olarak aç", tw: "以系統管理員身分開啟 PowerShell") }

fn wt() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join(r"Microsoft\WindowsApps\wt.exe")).filter(|p| p.symlink_metadata().is_ok()) // an app alias: is_file() is false for it
}

/// Visual Studio Code, installed for this user or for everybody.
fn code() -> Option<PathBuf> {
    [("LOCALAPPDATA", r"Programs\Microsoft VS Code\Code.exe"), ("ProgramFiles", r"Microsoft VS Code\Code.exe")]
        .into_iter()
        .find_map(|(v, sub)| Some(PathBuf::from(env::var_os(v)?).join(sub)).filter(|p| p.is_file()))
}

fn term_label() -> &'static str { t!("Открыть в Терминале", "Open in Terminal", ja: "ターミナルで開く", pt: "Abrir no Terminal", zh: "在终端中打开", es: "Abrir en Terminal", de: "In Terminal öffnen", fr: "Ouvrir dans le terminal", tr: "Terminal'de aç", tw: "在終端機中開啟") }
fn code_label() -> &'static str { t!("Открыть в VS Code", "Open in VS Code", ja: "VS Code で開く", pt: "Abrir no VS Code", zh: "在 VS Code 中打开", es: "Abrir en VS Code", de: "In VS Code öffnen", fr: "Ouvrir dans VS Code", tr: "VS Code'da aç", tw: "在 VS Code 中開啟") }

fn open_term(dir: &Path) {
    // "-d ." and not the path: wt reads a ";" in it as the next command
    if let Some(exe) = wt() { let _ = std::process::Command::new(exe).args(["-d", "."]).current_dir(dir).spawn(); }
}

fn open_code(what: &Path) {
    if let Some(exe) = code() { let _ = std::process::Command::new(exe).arg(what).spawn(); }
}

/// The shell menu for the selection, with our "Compress to ZIP" / "Extract here" on top.
fn item_menu(h: HWND, dir: &Path, paths: &[PathBuf], at: Option<POINT>) {
    if zipx::split_zip(dir).is_some() { return zip_menu(h, paths); }
    let mut extra = vec![
        (MENU_CMD, t!("Открыть командную строку здесь", "Open cmd here", ja: "ここでコマンド プロンプトを開く", pt: "Abrir cmd aqui", zh: "在此处打开命令提示符", es: "Abrir cmd aquí", de: "Eingabeaufforderung hier öffnen", fr: "Ouvrir l’invite de commandes ici", tr: "cmd'yi burada aç", tw: "在此處開啟命令提示字元")),
        (MENU_ZIP, t!("Сжать в ZIP", "Compress to ZIP", ja: "ZIP に圧縮", pt: "Compactar em ZIP", zh: "压缩为 ZIP", es: "Comprimir en ZIP", de: "In ZIP-Datei komprimieren", fr: "Compresser en ZIP", tr: "ZIP olarak sıkıştır", tw: "壓縮為 ZIP")),
    ];
    if code().is_some() && paths.len() == 1 { extra.insert(1, (MENU_CODE, code_label())); }
    if wt().is_some() { extra.insert(1, (MENU_TERM, term_label())); }
    let here = match paths { [p] if p.is_dir() => p.as_path(), _ => dir };
    if console_dir(here) { extra.splice(1..1, [(MENU_CMD_ADMIN, cmd_admin_label()), (MENU_PS_ADMIN, ps_admin_label())]); }
    if paths.iter().all(|p| p.is_file() && jobs::is_archive(p)) {
        extra.insert(0, (MENU_EXTRACT, t!("Извлечь сюда", "Extract here", ja: "ここに展開", pt: "Extrair aqui", zh: "解压到此处", es: "Extraer aquí", de: "Hier entpacken", fr: "Extraire ici", tr: "Buraya çıkar", tw: "解壓縮至此處")));
    }
    // the shell menu has no Rename here (it needs the shell's own folder view to answer it): the same edit box as F2
    if paths.len() == 1 { extra.push((MENU_RENAME, t!("Переименовать", "Rename", ja: "名前の変更", pt: "Renomear", zh: "重命名", es: "Cambiar nombre", de: "Umbenennen", fr: "Renommer", tr: "Yeniden adlandır", tw: "重新命名", ko: "이름 바꾸기"))); }
    if paths.len() >= 2 { extra.push((MENU_BATCH_RENAME, t!("Пакетное переименование…", "Batch rename…", ja: "一括名前変更…", pt: "Renomear em lote…", zh: "批量重命名…"))); }
    if let [p] = paths {
        if p.is_file() { extra.push((MENU_SHA256, t!("Копировать SHA-256", "Copy SHA-256", ja: "SHA-256 をコピー", pt: "Copiar SHA-256", zh: "复制 SHA-256 校验和"))); }
    }
    let pin = match paths { [path] => ui::pin_action(path), _ => None };
    if let Some(action) = pin { extra.push((MENU_PIN, action.label())); }
    if winrust_common::config::load().file_locksmith.enabled && !paths.is_empty() {
        extra.push((MENU_LOCKSMITH, t!("Кто занимает файл? (Разблокировать)", "File Locksmith (Unlock)…", zh: "查看文件占用 / 解锁…")));
    }
    let extra = if jobs::busy() || paths.iter().any(sh::is_portable) { &[][..] } else { &extra[..] };
    let picked = sh::show(h, paths, extra, at);
    match picked {
        Ok(sh::MenuChoice::Custom(MENU_CMD)) => open_cmd(here),
        Ok(sh::MenuChoice::Custom(MENU_TERM)) => open_term(here),
        Ok(sh::MenuChoice::Custom(MENU_CMD_ADMIN)) => open_admin(h, here, false),
        Ok(sh::MenuChoice::Custom(MENU_PS_ADMIN)) => open_admin(h, here, true),
        Ok(sh::MenuChoice::Custom(MENU_CODE)) => open_code(&paths[0]),
        Ok(sh::MenuChoice::Custom(MENU_PIN)) => { if let Some(action) = pin { edit_pin(h, &paths[0], action); } }
        Ok(sh::MenuChoice::Custom(MENU_RENAME)) => unsafe {
            let (list, ..) = selected();
            let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
            if i >= 0 {
                SetFocus(list);
                put(list, LVM_EDITLABELW, i as usize, 0);
            }
        },
        Ok(sh::MenuChoice::Custom(MENU_BATCH_RENAME)) => run_batch_rename(h, paths),
        Ok(sh::MenuChoice::Custom(MENU_SHA256)) => start_sha256(h, paths[0].clone()),
        Ok(sh::MenuChoice::Custom(MENU_LOCKSMITH)) => {
            let tm = winrust_common::program_files().join(r"rtaskmgr\rtaskmgr-win32.exe");
            let beside = std::env::current_exe().ok().map(|e| e.with_file_name("rtaskmgr-win32.exe"));
            if let Some(exe) = if tm.is_file() { Some(tm) } else { beside.filter(|p| p.is_file()) } {
                let _ = winrust_common::locksmith::spawn_unlock(&exe, paths);
            }
        }
        Ok(sh::MenuChoice::Custom(MENU_ZIP)) => {
            let base = if paths.len() == 1 { paths[0].file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { dir.file_name().map_or("Archive".into(), |n| n.to_string_lossy().into_owned()) };
            let dest = jobs::free_name(dir, &format!("{base}.zip"), false);
            jobs::zip(h as isize, paths.to_vec(), dest);
        }
        Ok(sh::MenuChoice::Custom(MENU_EXTRACT)) => _ = jobs::extract(h as isize, paths.to_vec(), dir.to_path_buf()),
        Ok(sh::MenuChoice::Dismissed) | Err(_) if desk() => {}, // keep the desktop selection when no command ran
        Ok(sh::MenuChoice::Dismissed) | Err(_) if desk() => {} // keep the desktop selection when no command ran
        _ => reload(h),
    }
}

fn edit_pin(h: HWND, path: &Path, action: pins::Action) {
    if let Err(e) = ui::save_pin(path, action) {
        warn(h, &tf!("Не удалось сохранить быстрый доступ: {}", "Couldn't save Quick access: {}", ja: "クイック アクセスを保存できませんでした: {}", pt: "Não foi possível salvar o Acesso rápido: {}", zh: "无法保存快速访问：{}", e));
        return;
    }
    ui::nav_refresh_pins();
    let message = pins::changed_msg();
    if message != 0 { unsafe { PostMessageW(HWND_BROADCAST, message, h as usize, 0); } }
}

fn nav_menu(h: HWND, row: usize, path: PathBuf, pinned_row: bool, at: POINT) {
    if sh::is_portable(&path) { return; }
    let mut extra: Vec<(u32, &str)> = Vec::new();
    if pinned_row { extra.push((MENU_PIN, pins::Action::Unpin.label())); }
    if ui::nav_hidden_id(row).is_some() { extra.push((MENU_NAV_HIDE, t!("Убрать из быстрого доступа", "Remove from Quick access", ja: "クイック アクセスから削除", pt: "Remover do Acesso rápido", zh: "从快速访问移除"))); }
    if ui::nav_hidden_any() { extra.push((MENU_NAV_RESTORE, t!("Восстановить быстрый доступ", "Restore default Quick access", ja: "クイック アクセスを既定に戻す", pt: "Restaurar o Acesso rápido padrão", zh: "恢复默认快速访问"))); }
    let custom_only = !extra.is_empty();
    match sh::show(h, std::slice::from_ref(&path), &extra, custom_only.then_some(at)) {
        Ok(sh::MenuChoice::Custom(MENU_PIN)) => edit_pin(h, &path, pins::Action::Unpin),
        Ok(sh::MenuChoice::Custom(MENU_NAV_HIDE)) => { if let Some(id) = ui::nav_hidden_id(row) { ui::nav_hide(&id); } }
        Ok(sh::MenuChoice::Custom(MENU_NAV_RESTORE)) => ui::nav_unhide_all(),
        Ok(_) => ui::nav_refresh(), // e.g. a drive was ejected
        Err(_) if pinned_row => unsafe {
            // The Shell may not have a menu for a disconnected folder. Its shortcut can still be removed.
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, MENU_PIN as usize, w(pins::Action::Unpin.label()).as_ptr());
            let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, 0, h, ptr::null());
            DestroyMenu(menu);
            if picked == MENU_PIN as i32 { edit_pin(h, &path, pins::Action::Unpin); }
        },
        _ => {}
    }
}

/// "Hide desktop icons" is a marker file, so it survives restarts.
fn icons_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"WinRust\desktop-icons-hidden.txt") }
fn small_marker() -> PathBuf { icons_marker().with_file_name("small-icons") }
fn desktop_menu_theme() -> PathBuf { icons_marker().with_file_name("desktop-menu-theme.txt") }
fn desktop_scale_file() -> PathBuf { icons_marker().with_file_name("desktop-scale.txt") }
fn desktop_scale() -> u32 {
    fs::read_to_string(desktop_scale_file()).ok().and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|v| [75, 85, 100, 125].contains(v))
        .unwrap_or(if small_marker().exists() { 75 } else { 100 })
}
/// Fit one more usable row when the remaining desktop height is nearly a full icon cell.
fn desktop_row_spacing(height: i32, desired: i32) -> i32 {
    if height <= 0 || desired <= 0 { return desired; }
    let rows = (height + desired - 1) / desired;
    let fitted = height / rows;
    if fitted * 5 >= desired * 4 { fitted } else { desired }
}
fn set_desktop_spacing(list: HWND) -> bool {
    let scale = desktop_scale() as i32;
    let (cx, desired_cy) = ((76 * scale + 50) / 100, (86 * scale + 50) / 100);
    // the list spans every monitor (#125): rows are fitted to the primary monitor's free height, where desk::Grid starts
    let height = (unsafe { GetSystemMetrics(SM_CYSCREEN) }) - desk_top() - desk_bottom();
    let cy = desktop_row_spacing(height, ui::sc(desired_cy));
    let want = ((cy as isize) << 16) | ui::sc(cx) as isize;
    if put(list, LVM_GETITEMSPACING, 0, 0) == want { return false; }
    put(list, LVM_SETICONSPACING, 0, want);
    true
}
thread_local! {
    static DESK_IL: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static DESK_FONT: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static DESK_ICON_MAP: std::cell::RefCell<std::collections::HashMap<i32, i32>> = std::cell::RefCell::new(std::collections::HashMap::new());
}
/// Resize an icon from the high-DPI shell list (SHIL_EXTRALARGE / SHIL_JUMBO) into the desktop's image list.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn desktop_icon(system_index: i32) -> i32 {
    if system_index < 0 { return I_IMAGENONE; }
    if let Some(index) = DESK_ICON_MAP.with_borrow(|map| map.get(&system_index).copied()) { return index; }
    let px = ui::sc((32 * desktop_scale() as i32 + 50) / 100).max(1);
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
unsafe fn apply_icon_size(list: HWND) {
    let scale = desktop_scale() as i32;
    let px = ui::sc((32 * scale + 50) / 100).max(1);
    desk_icons::clear_cache(px);
    desk_thumbs::reset(); // pictures were made for the old icon size
    desk_alpha::clear_label_cache();
    let il = ImageList_Create(px, px, ILC_COLOR32 | ILC_MASK, 64, 64);
    if il == 0 { return; }
    let old = DESK_IL.replace(il as isize);
    DESK_ICON_MAP.with_borrow_mut(|map| map.clear());
    put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, il as isize);
    if old != 0 { ImageList_Destroy(old as _); }
    set_desktop_spacing(list);
    let font = windows_sys::Win32::Graphics::Gdi::CreateFontW(-ui::sc((13 * scale + 50) / 100), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, w(ui::ui_face()).as_ptr());
    put(list, WM_SETFONT, font as usize, 1);
    let old_font = DESK_FONT.replace(font as isize);
    if old_font != 0 { windows_sys::Win32::Graphics::Gdi::DeleteObject(old_font as _); }
    desk_alpha::request_render(list);
}
fn icons_hidden() -> bool { icons_marker().exists() }
fn set_icons_hidden(hide: bool) {
    let m = icons_marker();
    if hide { if let Some(d) = m.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&m, "1"); } else { let _ = fs::remove_file(&m); }
    let list = ST.with_borrow(|st| st.p().list);
    unsafe {
        ShowWindow(list, if hide { SW_HIDE } else { SW_SHOW });
        desk::check_live(GetAncestor(list, GA_ROOT), list); // the wallpaper surface hears right clicks again (#1319)
        if !hide { desk_alpha::request_render(list); }
    }
}

/// Right click on empty space: the folder's own menu.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn bg_menu(h: HWND, at: Option<POINT>) {
    if this_pc(&cur_dir()) {
        let menu = CreatePopupMenu();
        menu::item(menu, 1, "\u{E72C}", t!("Обновить", "Refresh", ja: "最新の情報に更新", pt: "Atualizar", zh: "刷新", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理"), false);
        if menu::track(h, menu) == 1 { ui::nav_refresh(); reload(h); }
        return;
    }
    let m = CreatePopupMenu();
    menu::item(m, 1, "\u{E8F4}", t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹", es: "Nueva carpeta", de: "Neuer Ordner", fr: "Nouveau dossier", tr: "Yeni klasör", tw: "新增資料夾"), false);
    menu::item(m, 2, "\u{E8A5}", t!("Новый текстовый файл", "New text file", ja: "新しいテキスト ドキュメント", pt: "Novo arquivo de texto", zh: "新建文本文件", es: "Nuevo archivo de texto", de: "Neue Textdatei", fr: "Nouveau fichier texte", tr: "Yeni metin dosyası", tw: "新增文字檔"), false);
    let paste_lbl = t!("Вставить", "Paste", ja: "貼り付け", pt: "Colar", zh: "粘贴", es: "Pegar", de: "Einfügen", fr: "Coller", tr: "Yapıştır", tw: "貼上");
    if sh::can_paste() { menu::item(m, 3, "\u{E77F}", paste_lbl, false); } else { menu::item_off(m, 3, "\u{E77F}", paste_lbl); }
    // Explorer's "Paste shortcut": a .lnk to each copied file or folder, right under Paste (#1332)
    let lnk_lbl = t!("Вставить ярлык", "Paste shortcut", ja: "ショートカットの貼り付け", pt: "Colar atalho", zh: "粘贴快捷方式", es: "Pegar acceso directo", de: "Verknüpfung einfügen", fr: "Coller le raccourci", tr: "Kısayol yapıştır", tw: "貼上捷徑");
    if sh::can_paste_link() && !in_zip() { menu::item(m, 48, "\u{E71B}", lnk_lbl, false); } else { menu::item_off(m, 48, "\u{E71B}", lnk_lbl); }
    if console_dir(&cur_dir()) {
        menu::item(m, 17, "\u{E756}", t!("Открыть командную строку здесь", "Open cmd here", ja: "ここでコマンド プロンプトを開く", pt: "Abrir cmd aqui", zh: "在此处打开命令提示符", es: "Abrir cmd aquí", de: "Eingabeaufforderung hier öffnen", fr: "Ouvrir l’invite de commandes ici", tr: "cmd'yi burada aç", tw: "在此處開啟命令提示字元"), false);
        menu::item(m, 33, "\u{E7EF}", cmd_admin_label(), false);
        menu::item(m, 34, "\u{E7EF}", ps_admin_label(), false);
        if wt().is_some() { menu::item(m, 18, "\u{E756}", term_label(), false); }
        if code().is_some() { menu::item(m, 19, "\u{E943}", code_label(), false); }
    }
    menu::sep(m);
    if !desk() {
        let sort = CreatePopupMenu();
        let (col, asc) = (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
        // columns of sort_rows: 0 name, 1 modified, 2 type, 3 size
        let cols = [
            (0usize, "\u{E8D2}", t!("По имени", "Name", ja: "名前", pt: "Nome", zh: "名称", es: "Nombre", fr: "Nom", tr: "Ad", tw: "名稱")),
            (1, "\u{E787}", t!("По дате изменения", "Date modified", ja: "更新日時", pt: "Data de modificação", zh: "修改日期", es: "Fecha de modificación", de: "Änderungsdatum", fr: "Date de modification", tr: "Değiştirilme tarihi", tw: "修改日期")),
            (2, "\u{E7C3}", t!("По типу", "Type", ja: "種類", pt: "Tipo", zh: "类型", es: "Tipo", de: "Typ", tr: "Tür", tw: "類型")),
            (3, "\u{E9D9}", t!("По размеру", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小", es: "Tamaño", de: "Größe", fr: "Taille", tr: "Boyut", tw: "大小")),
        ];
        for (c, glyph, lbl) in cols { menu::item(sort, 20 + c, glyph, lbl, col == c); }
        menu::sep(sort);
        menu::item(sort, 30, "\u{E74A}", t!("По возрастанию", "Ascending", ja: "昇順", pt: "Crescente", zh: "升序", es: "Ascendente", de: "Aufsteigend", fr: "Croissant", tr: "Artan", tw: "遞增"), asc);
        menu::item(sort, 31, "\u{E74B}", t!("По убыванию", "Descending", ja: "降順", pt: "Decrescente", zh: "降序", es: "Descendente", de: "Absteigend", fr: "Décroissant", tr: "Azalan", tw: "遞減"), !asc);
        menu::sep(sort);
        menu::item(sort, 14, "\u{E8B7}", t!("Папки сверху", "Folders first", ja: "フォルダーを先頭に表示", pt: "Pastas primeiro", zh: "文件夹优先", es: "Carpetas primero", de: "Ordner zuerst", fr: "Dossiers en premier", tr: "Önce klasörler", tw: "資料夾優先"), !mixed_marker().exists());
        menu::submenu(m, "\u{E8CB}", t!("Сортировка", "Sort by", ja: "並べ替え", pt: "Classificar por", zh: "排序方式", es: "Ordenar por", de: "Sortieren nach", fr: "Trier par", tr: "Sırala", tw: "排序方式"), sort);
        menu::item(m, 15, "\u{E91B}", t!("Предпросмотр при наведении", "Preview on hover", ja: "ポイントしてプレビュー", pt: "Pré-visualizar ao passar o mouse", zh: "悬停预览", es: "Vista previa al pasar el ratón", de: "Vorschau beim Zeigen", fr: "Aperçu au survol", tr: "Üzerine gelince önizle", tw: "游標懸停預覽"), !preview::off_marker().exists());
        // the same switch as Ctrl+H, here because nobody finds the shortcut (#264)
        menu::item(m, 16, "\u{E7B3}", t!("Скрытые элементы", "Hidden items", ja: "隠しファイル", pt: "Itens ocultos", zh: "隐藏的项目", es: "Elementos ocultos", de: "Ausgeblendete Elemente", fr: "Éléments masqués", tr: "Gizli öğeler", tw: "隱藏的項目"), SHOW_HIDDEN.load(Relaxed));
        menu::item(m, 13, "\u{E81C}", t!("Группировать по дате", "Group by date", ja: "日付でグループ化", pt: "Agrupar por data", zh: "按日期分组", es: "Agrupar por fecha", de: "Nach Datum gruppieren", fr: "Grouper par date", tr: "Tarihe göre grupla", tw: "依日期分組"), group_on());
        menu::item(m, 32, "\u{E737}", t!("Все папки в одном окне", "All folders in one window", ja: "すべてのフォルダーを 1 つのウィンドウで", pt: "Todas as pastas em uma janela", zh: "所有文件夹使用同一窗口", es: "Todas las carpetas en una ventana", de: "Alle Ordner in einem Fenster", fr: "Tous les dossiers dans une seule fenêtre", tr: "Tüm klasörler tek pencerede", tw: "所有資料夾使用同一視窗"), single_marker().exists());
        // Ctrl+B does the same; F5/F6 copy/move across when two panes are up
        menu::item(m, 45, "\u{E71D}", t!("Две панели", "Dual pane", ja: "2 ペイン", pt: "Painel duplo", zh: "双窗格", es: "Panel doble", de: "Zwei Fensterbereiche", fr: "Double volet", tr: "Çift panel", tw: "雙窗格"), dual());
        // Ctrl+Shift+G does the same: an icon view whose date groups the system folds itself (#790)
        menu::item(m, 46, "\u{E8FD}", &format!("{}\tCtrl+Shift+G", t!("Группированные значки", "Grouped icons", ja: "グループ化アイコン", pt: "Ícones agrupados", zh: "分组图标", es: "Iconos agrupados", de: "Gruppierte Symbole", fr: "Icônes groupées", tr: "Gruplanmış simgeler", tw: "分組圖示")), GROUPED.load(Relaxed));
    } else {
        menu::item(m, 8, "\u{E8D2}", t!("Упорядочить значки по имени", "Sort icons by name", ja: "名前順にアイコンを並べ替え", pt: "Classificar ícones por nome", zh: "按名称排列图标", es: "Ordenar íconos por nombre", de: "Symbole nach Name sortieren", fr: "Trier les icônes par nom", tr: "Simgeleri ada göre sırala", tw: "依名稱排列圖示"), false);
        menu::item(m, 9, "\u{E787}", t!("Упорядочить значки по дате", "Sort icons by date", ja: "日付順にアイコンを並べ替え", pt: "Classificar ícones por data", zh: "按日期排列图标", es: "Ordenar íconos por fecha", de: "Symbole nach Datum sortieren", fr: "Trier les icônes par date", tr: "Simgeleri tarihe göre sırala", tw: "依日期排列圖示"), false);
        menu::item(m, 10, "\u{E9D9}", t!("Упорядочить значки по размеру", "Sort icons by size", ja: "サイズ順にアイコンを並べ替え", pt: "Classificar ícones por tamanho", zh: "按大小排列图标", es: "Ordenar íconos por tamaño", de: "Symbole nach Größe sortieren", fr: "Trier les icônes par taille", tr: "Simgeleri boyuta göre sırala", tw: "依大小排列圖示"), false);
        menu::item(m, 11, "\u{E80A}", t!("Выровнять значки", "Arrange icons", ja: "アイコンの整列", pt: "Alinhar ícones", zh: "排列图标", es: "Organizar íconos", de: "Symbole anordnen", fr: "Organiser les icônes", tr: "Simgeleri düzenle", tw: "排列圖示"), false);
        let sizes = CreatePopupMenu();
        for (id, size) in [(40usize, 75), (41, 85), (42, 100), (43, 125)] {
            menu::item(sizes, id, "\u{E8A9}", &format!("{size}%"), desktop_scale() == size);
        }
        menu::submenu(m, "\u{E8A9}", t!("Размер рабочего стола (значки и текст)", "Desktop size (icons and text)", ja: "デスクトップのサイズ (アイコンと文字)", pt: "Tamanho da área de trabalho (ícones e texto)", zh: "桌面大小（图标和文字）", es: "Tamaño del escritorio (iconos y texto)", de: "Desktopgröße (Symbole und Text)", fr: "Taille du bureau (icônes et texte)", tr: "Masaüstü boyutu (simge ve metin)", tw: "桌面大小（圖示與文字）"), sizes);
        desk_cards::menu(m); // which cards show, and how much wallpaper the calendar lets through
        let lbl = if desktop_scale() < 100 { t!("Крупные значки", "Large icons", ja: "大きいアイコン", pt: "Ícones grandes", zh: "大图标", es: "Íconos grandes", de: "Große Symbole", fr: "Grandes icônes", tr: "Büyük simgeler", tw: "大圖示") } else { t!("Мелкие значки", "Small icons", ja: "小さいアイコン", pt: "Ícones pequenos", zh: "小图标", es: "Íconos pequeños", de: "Kleine Symbole", fr: "Petites icônes", tr: "Küçük simgeler", tw: "小圖示") };
        menu::item(m, 12, "\u{E8A9}", lbl, false);
        let lbl = if icons_hidden() { t!("Показать значки рабочего стола", "Show desktop icons", ja: "デスクトップ アイコンを表示", pt: "Mostrar ícones da área de trabalho", zh: "显示桌面图标", es: "Mostrar íconos del escritorio", de: "Desktopsymbole anzeigen", fr: "Afficher les icônes du bureau", tr: "Masaüstü simgelerini göster", tw: "顯示桌面圖示") } else { t!("Скрыть значки рабочего стола", "Hide desktop icons", ja: "デスクトップ アイコンを非表示", pt: "Ocultar ícones da área de trabalho", zh: "隐藏桌面图标", es: "Ocultar íconos del escritorio", de: "Desktopsymbole ausblenden", fr: "Masquer les icônes du bureau", tr: "Masaüstü simgelerini gizle", tw: "隱藏桌面圖示") };
        menu::item(m, 7, "\u{E7B3}", lbl, false);
        menu::item(m, 44, "\u{E790}", t!("Стиль WinRust для меню значков", "Use WinRust theme for icon menus",
            ja: "アイコンのメニューに WinRust テーマを使う", pt: "Usar o tema WinRust nos menus dos ícones",
            zh: "图标右键菜单使用 WinRust 主题"), desktop_menu_theme().exists());
        menu::sep(m);
        menu::item(m, 35, "\u{E7F4}", t!("Параметры экрана", "Display settings", ja: "ディスプレイ設定", pt: "Configurações de exibição", zh: "显示设置", es: "Configuración de pantalla", de: "Anzeigeeinstellungen", fr: "Paramètres d’affichage", tr: "Ekran ayarları", tw: "顯示設定"), false);
        menu::item(m, 36, "\u{E771}", t!("Персонализация", "Personalize", ja: "個人用設定", pt: "Personalizar", zh: "个性化", es: "Personalizar", de: "Anpassen", fr: "Personnaliser", tr: "Kişiselleştir", tw: "個人化"), false);
    }
    menu::sep(m);
    menu::item(m, 4, "\u{E72C}", t!("Обновить", "Refresh", ja: "最新の情報に更新", pt: "Atualizar", zh: "刷新", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理"), false);
    // in its own folder: Program Files\wiztree\wiztree.exe may be the real WizTree (#410)
    let disk = winrust_common::program_files().join(r"winrust-disk\wiztree.exe");
    let disk = disk.is_file().then_some(disk);
    if disk.is_some() { menu::item(m, 6, "\u{EDA2}", t!("Занятое место (WinRust Disk)", "Disk usage (WinRust Disk)", ja: "ディスク使用量 (WinRust Disk)", pt: "Uso do disco (WinRust Disk)", zh: "磁盘占用（WinRust Disk）", es: "Uso del disco (WinRust Disk)", de: "Speicherbelegung (WinRust Disk)", fr: "Utilisation du disque (WinRust Disk)", tr: "Disk kullanımı (WinRust Disk)", tw: "磁碟使用量（WinRust Disk）"), false); }
    menu::item(m, 5, "\u{E946}", t!("Свойства", "Properties", ja: "プロパティ", pt: "Propriedades", zh: "属性", es: "Propiedades", de: "Eigenschaften", fr: "Propriétés", tr: "Özellikler", tw: "內容"), false);
    let id = menu::track_at(h, m, at);
    let dir = cur_dir();
    match id {
        7 => return set_icons_hidden(!icons_hidden()), // the list is still filled: no reload (#267)
        44 => return flip_marker(&desktop_menu_theme()),
        16 => { SHOW_HIDDEN.fetch_xor(true, Relaxed); } // the reload below lists them
        17 => open_cmd(&dir),
        33 | 34 => return open_admin(h, &dir, id == 34),
        35 => return winrust_common::settings::open("ms-settings:display"),
        36 => return winrust_common::settings::open("ms-settings:personalization"),
        20..=23 => SORT_COL.store(id as usize - 20, Relaxed),
        30 | 31 => SORT_ASC.store(id == 30, Relaxed),
        13 => flip_marker(&group_marker()),
        14 => flip_marker(&mixed_marker()),
        15 => flip_marker(&preview::off_marker()),
        18 => open_term(&dir),
        19 => open_code(&dir),
        32 => flip_marker(&single_marker()),
        45 => { if !desk() { toggle_dual(h); } } // the lists keep their folders: no reload
        46 => { if !desk() { toggle_grouped(h); } } // the grouped icon view; the folder reloads into it
        40..=43 => { // keep saved icon positions, mapped to the new grid
            let size = [75, 85, 100, 125][id as usize - 40];
            let k = desktop_scale_file();
            if let Some(parent) = k.parent() { let _ = fs::create_dir_all(parent); }
            let _ = fs::write(k, size.to_string());
            apply_icon_size(ST.with_borrow(|st| st.p().list));
        }
        60..=desk_cards::LAST => return desk_cards::command(h, id), // the cards: translucency, shown or not, a card's form, back to their places
        12 => { // the grid changes with the size: icons are laid out again
            let size = if desktop_scale() < 100 { 100 } else { 75 };
            let k = desktop_scale_file();
            if let Some(parent) = k.parent() { let _ = fs::create_dir_all(parent); }
            let _ = fs::write(k, size.to_string());
            apply_icon_size(ST.with_borrow(|st| st.p().list));
        }
        8..=11 => { // the saved cells are dropped: reload lays every icon out again, down the columns in sort order
            if id != 11 { SORT_COL.store([0, 1, 3][id as usize - 8], Relaxed); SORT_ASC.store(true, Relaxed); }
            let _ = fs::remove_file(desk::pos_file());
        }
        6 => { // wiztree takes the drive letter and asks for admin rights itself
            let drive: String = dir.to_string_lossy().chars().take(2).collect();
            if let Some(exe) = disk { let _ = std::process::Command::new(exe).arg(drive).spawn(); }
        }
        1 | 2 => {
            let made = if id == 1 { new_entry(&dir, t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹", es: "Nueva carpeta", de: "Neuer Ordner", fr: "Nouveau dossier", tr: "Yeni klasör", tw: "新增資料夾"), true) }
                else { new_entry(&dir, t!("Новый текстовый документ.txt", "New text document.txt", ja: "新しいテキスト ドキュメント.txt", pt: "Novo documento de texto.txt", zh: "新建文本文档.txt", es: "Nuevo documento de texto.txt", de: "Neues Textdokument.txt", fr: "Nouveau document texte.txt", tr: "Yeni metin belgesi.txt", tw: "新增文字文件.txt"), false) };
            reload(h);
            rename_new(made);
            return;
        }
        3 => paste(h, &dir),
        48 => { paste_shortcuts(h, &dir); reload(h); return; }
        5 => properties(&dir),
        _ => {}
    }
    if matches!(id, 13 | 14 | 20..=23 | 30 | 31) && !desk() {
        resort(ST.with_borrow(|st| st.p().list), SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
        if matches!(id, 20..=23 | 30 | 31) && !ui::searching() && !this_pc(&dir) {
            // the folder remembers its sort (Arke's folder memory); the date grouping of 13/14 is global
            folderview::record(&folderview::file(), &dir, folderview::View { col: SORT_COL.load(Relaxed), asc: SORT_ASC.load(Relaxed) });
        }
    } else if id != 0 {
        reload(h);
    }
}

/// Command line -> (folder to open, file to select there). Understands `/select,"C:\a\b.txt"` (what browsers and other
/// apps pass for "show in folder"), a plain folder, or a plain file path (its folder, file selected).
fn start_target() -> (PathBuf, Option<String>) {
    parse_start_target(winrust_common::launch::args().skip(1))
}

fn parse_start_target(args: impl Iterator<Item = String>) -> (PathBuf, Option<String>) {
    let mut explicit_select = false;
    let mut rest: Vec<String> = Vec::new();
    for raw in args.filter(|arg| arg != "--new-window") {
        if !rest.is_empty() {
            let t = raw.trim().trim_matches('"');
            if !t.is_empty() {
                rest.push(t.to_string());
            }
            continue;
        }
        let mut s = raw.trim();
        loop {
            let low = s.to_ascii_lowercase();
            if let Some(after) = low
                .strip_prefix("/n,")
                .or_else(|| low.strip_prefix("/e,"))
                .or_else(|| low.strip_prefix("/separate,"))
                .or_else(|| low.strip_prefix("/reuse,"))
            {
                let cut = s.len() - after.len();
                s = s[cut..].trim_start();
                continue;
            }
            if matches!(low.as_str(), "/n" | "/e" | "/separate" | "/reuse") {
                s = "";
                break;
            }
            if low.starts_with("/select,") || low.starts_with("--select,") || low.starts_with("--select=") {
                explicit_select = true;
                s = s.get(if low.starts_with("/select,") { 8 } else { 9 }..).unwrap_or("").trim_start();
                break;
            }
            if matches!(low.as_str(), "/select" | "--select") {
                explicit_select = true;
                s = "";
                break;
            }
            if let Some(after) = low.strip_prefix("/root,") {
                let cut = s.len() - after.len();
                s = s[cut..].trim_start();
                break;
            }
            break;
        }
        let clean = s.trim_matches('"');
        if !clean.is_empty() {
            rest.push(clean.to_string());
        }
    }
    if rest.is_empty() {
        return (PathBuf::from("C:\\"), None);
    }
    let p = normalize_launch_path(&rest.join(" "));
    if p.as_os_str().is_empty() {
        return (PathBuf::from("C:\\"), None);
    }
    if explicit_select {
        if let (Some(d), Some(name)) = (p.parent(), p.file_name()) {
            return (d.to_path_buf(), Some(name.to_string_lossy().into_owned()));
        }
        return (p, None);
    }
    match (p.is_file(), p.parent()) {
        (true, Some(d)) => (d.to_path_buf(), p.file_name().map(|n| n.to_string_lossy().into_owned())),
        _ => (p, None),
    }
}

fn normalize_launch_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches('"');
    let without_sep = trimmed.trim_end_matches(['\\', '/']);
    if without_sep.len() == 2 && without_sep.as_bytes()[1] == b':' {
        PathBuf::from(format!("{without_sep}\\"))
    } else if !without_sep.is_empty() {
        PathBuf::from(without_sep)
    } else {
        PathBuf::from(trimmed)
    }
}

fn parse_tab(s: &str) -> Option<(PathBuf, Option<String>)> {
    let (dir, name) = s.split_once('\0')?;
    (!dir.is_empty()).then(|| (dir.into(), (!name.is_empty()).then(|| name.to_string())))
}

/// Hands this start's folder to the open window as a new tab; false = there is none, or it does not answer.
fn give_to_open_window() -> bool {
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    let (dir, name) = window_target();
    let dir = if this_pc(&dir) || sh::is_portable(&dir) { dir } else { std::path::absolute(&dir).unwrap_or(dir) };
    let text = w(&format!("{}\0{}", dir.display(), name.unwrap_or_default()));
    unsafe {
        let open = FindWindowW(w("RustExplorer").as_ptr(), ptr::null());
        if open.is_null() { return false; }
        let mut pid = 0;
        GetWindowThreadProcessId(open, &mut pid);
        AllowSetForegroundWindow(pid);
        let c = COPYDATASTRUCT { dwData: TAB_MAGIC, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as *mut _ };
        let mut r = 0usize;
        SendMessageTimeoutW(open, WM_COPYDATA, 0, &c as *const _ as isize, SMTO_ABORTIFHUNG, 3000, &mut r) != 0 && r == 1
    }
}

/// Another app asked the shell to show `p` in a folder window (SHOpenFolderAndSelectItems): open its folder here, select it, come to front.
/// A different folder is loaded in the background and the file reselected once its rows arrive; the same folder selects right away.
fn shell_select(h: isize, p: PathBuf) {
    let h = h as HWND;
    let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { return };
    if !cur_dir().as_os_str().eq_ignore_ascii_case(dir.as_os_str()) {
        if netpaths::is_unc(dir) {
            netpaths::open_with(h, dir.to_path_buf(), netpaths::How { reselect: vec![p.clone()], ..Default::default() }); // a server or a share connects first
        } else {
            load_pane_impl(h, ST.with_borrow(|st| st.focus), dir.to_path_buf(), vec![p.clone()], None);
        }
    } else {
        select_row(&name.to_string_lossy());
    }
    unsafe {
        if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
        SetForegroundWindow(h);
    }
}

/// Selects and scrolls to the row called `name` in the current folder.
fn select_row(name: &str) {
    let (list, i) = ST.with_borrow(|st| (st.p().list, st.p().rows.iter().position(|r| r.name.eq_ignore_ascii_case(name))));
    let Some(i) = i else { return };
    unsafe {
        let mut it: LVITEMW = std::mem::zeroed();
        it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize); // the shell selects it alone
        it.state = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, i, &it as *const _ as isize);
        put(list, LVM_ENSUREVISIBLE, i, 0);
    }
}

/// Back / forward along the visited-folder trail.
fn nav(h: HWND, back: bool) {
    let to = ST.with_borrow_mut(|st| if back { st.pm().hist.back() } else { st.pm().hist.forward() });
    if let Some(p) = to { netpaths::open_from_trail(h, p); }
}

fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

fn put(h: HWND, msg: u32, wp: usize, lp: isize) -> isize { unsafe { SendMessageW(h, msg, wp, lp) } }

fn wstr(p: *const u16) -> String {
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 { n += 1; }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

pub fn cur_dir() -> PathBuf { ST.with_borrow(|st| st.p().dir.clone()) }

/// System image-list index. Extension-based (no disk access) except for files that carry their own icon.
fn icon_of(p: &PathBuf, dir: bool) -> i32 {
    if is_bin(p) {
        use windows_sys::Win32::UI::Shell::{SHGSI_SYSICONINDEX, SHSTOCKICONINFO, SIID_RECYCLER, SIID_RECYCLERFULL, SHGetStockIconInfo};
        let mut si: SHSTOCKICONINFO = unsafe { std::mem::zeroed() };
        si.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        // the stock empty / full bin by what follow_bin last saw; not known yet: empty
        let id = if BIN_FULL.load(Relaxed) == 2 { SIID_RECYCLERFULL } else { SIID_RECYCLER };
        unsafe { SHGetStockIconInfo(id, SHGSI_SYSICONINDEX, &mut si) };
        return si.iSysImageIndex;
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let own = !dir && matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "scr");
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let attr = if dir { 0x10 } else { 0x80 }; // DIRECTORY / NORMAL
    let flags = SHGFI_SYSICONINDEX | SHGFI_SMALLICON | if own { 0 } else { SHGFI_USEFILEATTRIBUTES };
    unsafe { SHGetFileInfoW(w(&p.to_string_lossy()).as_ptr(), attr, &mut fi, size_of::<SHFILEINFOW>() as u32, flags) };
    fi.iIcon
}

/// Files whose icon lives in the file itself, so resolving it may mean reading the file (a big installer on a cold cache).
fn own_icon_ext(p: &Path) -> bool {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).is_some_and(|e| matches!(e.as_str(), "exe" | "lnk" | "ico" | "url" | "scr"))
}

/// Generic folder / file icon (extension-based, no disk access) shown while a row's own icon is still being read.
fn placeholder(dir: bool) -> i32 {
    static D: AtomicI32 = AtomicI32::new(-1);
    static F: AtomicI32 = AtomicI32::new(-1);
    let (cell, name, attr) = if dir { (&D, "folder", 0x10) } else { (&F, "file", 0x80) }; // FILE_ATTRIBUTE_DIRECTORY / NORMAL
    let v = cell.load(Relaxed);
    if v >= 0 { return v; }
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let flags = SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES;
    let ok = unsafe { SHGetFileInfoW(w(name).as_ptr(), attr, &mut fi, size_of::<SHFILEINFOW>() as u32, flags) };
    if ok != 0 { cell.store(fi.iIcon, Relaxed); fi.iIcon } else { -1 }
}

/// The icon worker reads the image-list index of files that carry their own icon; `row_icon` queues a row's first
/// request and a generic placeholder is drawn until the answer arrives. Without this, the first view of a folder full
/// of freshly downloaded installers blocks the window for seconds: every icon read stalls the UI thread.
static ICON_TX: std::sync::OnceLock<std::sync::mpsc::Sender<(usize, u32, u32, PathBuf, bool)>> = std::sync::OnceLock::new();

fn start_icons(main: isize) -> std::sync::mpsc::Sender<(usize, u32, u32, PathBuf, bool)> {
    let (tx, rx) = std::sync::mpsc::channel::<(usize, u32, u32, PathBuf, bool)>();
    spawn_bg(move || unsafe {
        use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let _ = CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32); // a .lnk's icon may resolve through shell COM
        for (pane, era, id, path, dir) in rx {
            if era != era_of(pane) { continue; }
            let idx = icon_of(&path, dir);
            let b = Box::into_raw(Box::new((pane, era, id, idx)));
            if PostMessageW(main as HWND, WM_ICON, b as usize, 0) == 0 { drop(Box::from_raw(b)); }
        }
    });
    tx
}

/// The listing generation of one pane, readable from both UI and worker threads.
fn era_of(pane: usize) -> u32 {
    let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    let ui = UI_TID.load(Relaxed);
    if ui == 0 || (tid != 0 && tid == ui) {
        return ST.with_borrow(|s| s.panes.get(pane).map(|p| p.era).unwrap_or(0));
    }
    PANE_ERA.get(pane).map_or(0, |a| a.load(Relaxed))
}

/// The row's image-list index, resolving on first use. Cheap rows (folders, extension-based files) resolve inline as
/// before; a file that carries its own icon goes to the icon worker and `icon` is parked at -3 until the answer lands.
/// Never call with ST borrowed.
fn row_icon(r: &mut Row, dir: &Path, pane: usize, era: u32) -> i32 {
    if r.icon == -3 { return placeholder(r.dir); } // pending
    if r.icon >= 0 { return r.icon; }
    let p = dir.join(&r.name);
    if !r.dir && !is_bin(&p) && own_icon_ext(&p) {
        if let Some(tx) = ICON_TX.get() {
            r.icon = -3; // pending: WM_ICON fills in the real index and repaints the row
            let _ = tx.send((pane, era, r.id, p, r.dir));
            return placeholder(r.dir);
        }
    }
    r.icon = icon_of(&p, r.dir);
    r.icon
}

fn json_esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn format_active_tabs_json(active: &str, tabs: &[String]) -> String {
    let items: Vec<String> = tabs.iter().map(|t| json_esc(t)).collect();
    format!("{{\"active\":{},\"tabs\":[{}]}}", json_esc(active), items.join(","))
}

fn write_active_tabs() {
    if desk() {
        return;
    }
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let (act_raw, tab_raws): (PathBuf, Vec<PathBuf>) = ST.with_borrow(|st| (
        st.p().dir.clone(),
        st.p().tabs.iter().map(|t| t.dir.clone()).collect(),
    ));
    let keep = |p: &Path| !p.as_os_str().is_empty() && (netpaths::is_remote_path(p) || p.is_dir());
    let active = if keep(&act_raw) { act_raw.to_string_lossy().into_owned() } else { Default::default() };
    let mut seen: Vec<String> = Vec::new();
    for t in &tab_raws {
        if keep(t) {
            let s = t.to_string_lossy().into_owned();
            if !seen.contains(&s) { seen.push(s); }
        }
    }
    let payload = format_active_tabs_json(&active, &seen);
    let mut prev = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *prev == payload {
        return;
    }
    let dir = winrust_common::config::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let dst = dir.join("active-tabs.json");
    let tmp = dir.join("active-tabs.json.tmp");
    if std::fs::write(&tmp, payload.as_bytes()).is_ok() {
        let _ = std::fs::rename(&tmp, &dst);
        *prev = payload;
    }
}

/// The tabs are painted by the chrome window from State.tabs: "setting a tab's text" is just a repaint.
fn tab_text(tab: HWND, _i: usize, _text: &str, _insert: bool) {
    if !tab.is_null() { unsafe { InvalidateRect(tab, ptr::null(), 0) }; }
    write_active_tabs();
}

/// The text of a desktop row. Rows from the public desktop carry absolute paths: only the file name is shown, and shortcuts
/// lose their ".lnk" / ".url" like in Explorer. Other windows show the row as it is.
fn shown_name(name: &str, desktop: bool) -> String {
    if !desktop { return name.to_string(); }
    if name == BIN { return t!("Корзина", "Recycle Bin", ja: "ごみ箱", pt: "Lixeira", zh: "回收站", es: "Papelera de reciclaje", de: "Papierkorb", fr: "Corbeille", tr: "Geri Dönüşüm Kutusu", tw: "資源回收筒", ko: "휴지통").to_string(); }
    let file = std::path::Path::new(name).file_name().map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned());
    let lower = file.to_lowercase();
    if lower.ends_with(".lnk") || lower.ends_with(".url") || lower.ends_with(".pif") { file[..file.len() - 4].to_string() } else { file }
}

/// Type-ahead of the virtual list (LVN_ODFINDITEM): the first row at or after `start` whose name begins with `typed`, wrapping
/// round to the top. Case is ignored; `name_at(i)` is None for the date-group heading rows, which are never a match. A list
/// with LVS_OWNERDATA asks us because it has no items of its own to search: unanswered, it always lands on the first row.
fn find_row(len: usize, start: usize, typed: &str, name_at: impl Fn(usize) -> Option<String>) -> Option<usize> {
    let typed = typed.to_lowercase();
    if typed.is_empty() || len == 0 { return None; }
    (0..len).map(|k| (start.min(len) + k) % len).find(|&i| name_at(i).is_some_and(|n| n.to_lowercase().starts_with(&typed)))
}

fn this_pc(path: &Path) -> bool { path.as_os_str() == THIS_PC }
fn pc_label() -> &'static str { t!("Этот компьютер", "This PC", ja: "PC", pt: "Este Computador", zh: "此电脑", es: "Este equipo", de: "Dieser PC", fr: "Ce PC", tr: "Bu Bilgisayar", tw: "本機", ko: "내 PC") }
fn address_text(path: &Path) -> String {
    if this_pc(path) { pc_label().into() } else { path.to_string_lossy().into_owned() }
}

/// The window title's name of a place: a drive root reads like the pane's row; the address box stays typeable.
fn title_text(path: &Path) -> String { ui::place_label(path).unwrap_or_else(|| address_text(path)) }

fn window_target() -> (PathBuf, Option<String>) {
    if namespace_target_from(&winrust_common::launch::args().collect::<Vec<_>>()).as_deref().is_some_and(is_this_pc_address) { (THIS_PC.into(), None) } else { start_target() }
}

fn up_target(path: &Path) -> Option<PathBuf> {
    if netpaths::unc_server(path).is_some() { return Some(THIS_PC.into()); } // \\server: up to This PC
    if let Some(server) = netpaths::unc_root_server(path) { return Some(PathBuf::from(format!(r"\\{server}"))); } // \\server\share: up to the server's shares
    path.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf)
        .or_else(|| path.has_root().then(|| THIS_PC.into()))
}

#[cfg(test)]
#[test]
fn this_pc_addresses_and_navigation_stay_in_the_supported_drive_view() {
    for alias in [THIS_PC, "SHELL:mycomputerfolder", "::{20d04fe0-3aea-1069-a2d8-08002b30309d}", "shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"] {
        assert!(is_this_pc_address(alias));
    }
    for other in ["shell:ControlPanelFolder", "shell:RecycleBinFolder", "shell:MyComputerFolder\\", r"C:\"] {
        assert!(!is_this_pc_address(other));
    }
    assert_eq!(up_target(Path::new(r"C:\")), Some(THIS_PC.into()));
    assert_eq!(up_target(Path::new(THIS_PC)), None);
}

fn showing_drives() -> bool { !ui::searching() && this_pc(&cur_dir()) }

fn drive_at(i: isize) -> Option<PathBuf> {
    ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.p().rows.get(i)).map(|r| PathBuf::from(&r.name)))
}

fn label(dir: &PathBuf) -> String {
    if this_pc(dir) { return pc_label().into(); }
    if let Some(t) = ui::place_label(dir) { return t; } // a drive root or a UNC leaf: the friendly name, not the raw data
    dir.file_name().map_or_else(|| dir.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

/// Rows of `dir`, folders first, sorted by `(col, asc)` — the folder's remembered order (`folderview`) or the
/// global default. One FindFirstFileExW pass carries every row's data (`enum_dir`), no stat per file. Desktop
/// mode merges the public desktop (absolute names) and hides hidden files. None = `dir` itself is unreadable.
fn rows_of(dir: &PathBuf, col: usize, asc: bool) -> Option<Vec<Row>> {
    if this_pc(dir) { return Some(ui::drive_rows()); }
    if let Some(server) = netpaths::unc_server(dir) { // bare \\server: its shares as rows, like Explorer's network computer
        let mut rows: Vec<Row> = netpaths::shares_of_cached(&server)?.into_iter().map(|name| Row { name, dir: true, size: 0, time: 0, id: 0, icon: -1, thumb: -2, hdr: false }).collect();
        sort_rows(&mut rows, col, asc);
        return Some(rows);
    }
    if sh::is_portable(dir) {
        let mut rows: Vec<Row> = sh::portable_rows(dir)?.into_iter().map(|(name, folder)| Row { name, dir: folder, size: 0, time: 0, id: 0, icon: -1, thumb: -2, hdr: false }).collect();
        sort_rows(&mut rows, col, asc);
        return Some(rows);
    }
    if !desk() {
        if let Some((arc, inner)) = zipx::split_zip(dir) { // inside a .zip: its entries are the rows
            let mut rows: Vec<Row> = zipx::list_dir(&arc, &inner).ok()?.into_iter().map(|i| Row { name: i.name, dir: i.dir, size: i.size, time: zipx::dos_to_filetime(i.time), id: 0, icon: -1, thumb: -2, hdr: false }).collect();
            sort_rows(&mut rows, col, asc);
            add_headers(&mut rows);
            return Some(rows);
        }
    }
    let mut dirs = vec![dir.clone()];
    if desk() { dirs.extend(sh::desktop_dirs().into_iter().skip(1)); }
    // the desktop shows the Recycle Bin like Explorer's (#219): a row named by its shell address, opened by Explorer
    let mut rows = if desk() { vec![Row { name: BIN.into(), dir: false, size: 0, time: 0, id: 0, icon: -1, thumb: -2, hdr: false }] } else { vec![] };
    for (n, d) in dirs.iter().enumerate() {
        let Some(es) = enum_dir::entries(d) else { if n == 0 { return None } else { continue } };
        for e in es {
            if (desk() || !SHOW_HIDDEN.load(Relaxed)) && e.hidden { continue; } // FILE_ATTRIBUTE_HIDDEN
            let name = if n == 0 { e.name } else { d.join(&e.name).to_string_lossy().into_owned() };
            rows.push(Row { name, dir: e.dir, size: e.size, time: e.time, id: 0, icon: -1, thumb: -2, hdr: false });
        }
    }
    sort_rows(&mut rows, col, asc);
    add_headers(&mut rows);
    Some(rows)
}

fn start_sha256(h: HWND, path: PathBuf) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    extras::set_notice(tf!("Вычисление SHA-256: {}…", "Computing SHA-256: {}…", ja: "SHA-256 を計算中: {}…", pt: "Calculando SHA-256: {}…", zh: "正在计算 SHA-256：{}…", name));
    unsafe { ui::status_dirty(h) };
    let hw = h as isize;
    spawn_bg(move || {
        let res = extras::sha256_file(&path);
        unsafe { PostMessageW(hw as HWND, WM_HASH, Box::into_raw(Box::new((name, res))) as usize, 0) };
    });
}

fn run_batch_rename(h: HWND, paths: &[PathBuf]) {
    let n = unsafe { extras::show_batch_rename(h, paths) };
    if n > 0 {
        extras::set_notice(tf!("Переименовано объектов: {}", "Renamed {} item(s)", ja: "{} 件の名前を変更しました", pt: "{} item(ns) renomeado(s)", zh: "已批量重命名 {} 项", n));
        reload(h);
        unsafe {
            ui::status_dirty(h);
            SetTimer(h, 12, 6200, None);
        }
    }
}

/// Loads `dir` into the virtual list and the active tab. Unreadable dir (access denied, gone) leaves the view unchanged.
/// Never call with ST borrowed: the list sends GETDISPINFO back into the window proc.
fn changed_at(dir: &Path) -> Option<std::time::SystemTime> {
    if netpaths::unc_server(dir).is_some() { return None; } // a bare \\server is no folder on disk: the poll never waits on the network
    fs::metadata(dir).and_then(|m| m.modified()).ok()
}

/// A local folder's write time moves when something in it appears, vanishes or is renamed; polled, so no handle is held
/// that would block renaming a parent or ejecting a drive.
// shortcut: network folders (a dead share would stall the window) and FAT drives (no folder times) still need F5
unsafe fn refresh_if_changed(h: HWND) {
    let (list, dir, paths) = selected();
    if ui::searching() || this_pc(&dir) || in_zip() || sh::is_portable(&dir) || dir.to_string_lossy().starts_with(r"\\") { return; }
    let root: PathBuf = dir.components().take(2).collect();
    if unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(w(&root.to_string_lossy()).as_ptr()) } == 4 { return; } // DRIVE_REMOTE
    if changed_at(&dir) == ST.with_borrow(|st| st.p().changed_at) { return; }
    // not under a drag, an open menu or a name box: the next tick
    let busy = unsafe {
        !windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture().is_null()
            || IsWindowVisible(FindWindowW(w("#32768").as_ptr(), ptr::null())) != 0
            || put(list, LVM_GETEDITCONTROL, 0, 0) != 0
    };
    if busy { return; }
    load_pane_impl(h, ST.with_borrow(|st| st.focus), dir, paths, None); // the reselection rides along in the job
}

fn load(h: HWND, dir: PathBuf) { load_pane(h, ST.with_borrow(|st| st.focus), dir) }

fn load_pane(h: HWND, pane: usize, dir: PathBuf) { load_pane_impl(h, pane, dir, vec![], None) }

/// Loads with a tab's remembered view: the selection comes back and the scroll lands where it was.
fn load_tab(h: HWND, dir: PathBuf, restore: Option<(Vec<String>, i32)>) {
    load_pane_impl(h, ST.with_borrow(|st| st.focus), dir, vec![], restore)
}

/// Remembers what pane `pane`'s current tab shows: the selected row names and the top row, so coming back
/// (a tab switch or a reopen) can put them back. Cheap: no repaint, just list queries.
fn remember_tab(pane: usize) {
    let (list, active) = ST.with_borrow(|st| (st.panes[pane].list, st.panes[pane].active));
    let mut sel = vec![];
    let mut k = -1isize;
    loop {
        k = put(list, LVM_GETNEXTITEM, k as usize, LVNI_SELECTED as isize);
        if k < 0 { break; }
        let n = ST.with_borrow(|st| st.panes[pane].rows.get(k as usize).filter(|r| !r.hdr).map(|r| r.name.clone()));
        if let Some(n) = n { sel.push(n); }
    }
    let top = put(list, LVM_GETTOPINDEX, 0, 0) as i32;
    ST.with_borrow_mut(|st| if let Some(t) = st.panes[pane].tabs.get_mut(active) { t.sel = sel; t.top = top; });
}

/// Asks for `dir` to be loaded into pane `pane`, `reselect` = full paths to select again once the fresh rows arrive.
/// The listing runs on a background thread (`WM_DIR` brings it back): a folder of 100k entries or a dead share cannot
/// stall the window — the rows on screen stay until the fresh ones arrive, and the status line says what is happening.
/// This PC is resolved right here: its rows come from a cached inventory (a handful of calls, no disk walk), and that
/// inventory lives on the UI thread. Never call with ST borrowed: the list sends GETDISPINFO back.
fn load_pane_impl(h: HWND, pane: usize, dir: PathBuf, reselect: Vec<PathBuf>, restore: Option<(Vec<String>, i32)>) {
    let (same, seq, focused, record) = ST.with_borrow_mut(|st| {
        let p = &mut st.panes[pane];
        p.load_gen += 1;
        (p.dir == dir, p.load_gen, pane == st.focus, !NAV.load(Relaxed))
    });
    // the folder's own sort, or the nearest remembered ancestor, or the global sort.txt default
    let (col, asc) = folderview::for_dir(&dir).map_or((SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed)), |v| (v.col, v.asc));
    if this_pc(&dir) {
        let seen = changed_at(&dir);
        let rows = rows_of(&dir, col, asc).ok_or_else(|| dir.to_string_lossy().into_owned());
        dir_ready(h, DirResult { pane, seq, dir, same, seen, rows, reselect, record, restore });
        return;
    }
    if focused && !desk() {
        unsafe { SetWindowTextW(h, w(&title_text(&dir)).as_ptr()) }; // where we are going, before the rows are in
        let edit = ST.with_borrow(|st| st.edit);
        unsafe { SetWindowTextW(edit, w(&address_text(&dir)).as_ptr()) };
    }
    if !desk() { reading_notice(h, &dir); }
    let hw = h as isize;
    spawn_bg(move || {
        use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        unsafe { let _ = CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32); } // a phone's rows resolve through shell COM
        let seen = changed_at(&dir); // taken before reading, so a change in between is not missed
        let rows = rows_of(&dir, col, asc).ok_or_else(|| dir.to_string_lossy().into_owned());
        let b = Box::into_raw(Box::new(DirResult { pane, seq, dir, same, seen, rows, reselect, record, restore }));
        unsafe { if PostMessageW(hw as HWND, WM_DIR, b as usize, 0) == 0 { drop(Box::from_raw(b)); } }
    });
}

/// Installs the rows the listing worker brought back (`WM_DIR`). The focused pane drives the chrome: window title,
/// address bar, tab bar. Never call with ST borrowed: the list sends GETDISPINFO back.
fn dir_ready(h: HWND, r: DirResult) {
    let DirResult { pane, seq, dir, same, seen, rows, reselect, record, restore } = r;
    if !ST.with_borrow(|st| st.panes.get(pane).is_some_and(|p| p.load_gen == seq)) { return; } // the pane has asked for another folder since
    if desk() {
        // a new listing: the desktop's pending file thumbnails are stale (#1123), and their cache entries go with them:
        // a path left `Loading` would never be asked for again
        GEN.fetch_add(1, Relaxed);
        desk_thumbs::reset();
    }
    let rows = match rows {
        Ok(rows) => rows,
        Err(d) => {
            ST.with_borrow_mut(|st| st.panes[pane].changed_at = seen); // the poll timer does not retry the same broken state
            load_failed(h, pane, PathBuf::from(d));
            return;
        }
    };
    let focused = ST.with_borrow(|st| pane == st.focus);
    let (list, al, tab, edit, active, n) = ST.with_borrow_mut(|st| {
        let (tab, edit) = (st.tab, st.edit);
        let p = &mut st.panes[pane];
        if let Some(t) = p.tabs.get_mut(p.active) {
            if t.dir != dir { *t = Tab::new(dir.clone()); } else { t.dir = dir.clone(); } // a new folder wipes the tab's remembered view
        }
        p.dir = dir.clone();
        p.all_rows = None;
        p.filter.clear();
        p.changed_at = seen;
        p.set_rows(rows);
        set_pane_era(pane, p.era);
        if record { p.hist.visit(dir.clone()); }
        (p.list, p.al(), tab, edit, p.active, p.rows.len())
    });
    if focused {
        unsafe { SetWindowTextW(edit, w(&address_text(&dir)).as_ptr()) };
        shellwin::navigated(&dir);
        ui::set_search(None); // a folder again: the pill shows its path
        if !desk() { list_view(list, this_pc(&dir)); ui::place_edit(tab); }
        tab_text(tab, active, &label(&dir), false);
    }
    ui::nav_dirty(); // the pane highlights where we are
    reset_thumbs(pane);
    let grouped = ST.with_borrow(|st| st.panes[pane].grouped);
    if grouped && !desk() {
        // the grouped icon list: rows keep no headings in this view, so item i is row i; the folds survive the same folder
        sync_group_state(pane);
        ST.with_borrow_mut(|st| if !same { st.panes[pane].collapsed = 0; });
        fill_icon_groups(pane, same);
    } else if same && !desk() {
        let mut none: LVITEMW = unsafe { std::mem::zeroed() };
        none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &none as *const _ as isize); // rows moved: selection would hit others
        put(list, LVM_SETITEMCOUNT, n, 2); // LVSICF_NOSCROLL
    } else {
        put(list, LVM_DELETEALLITEMS, 0, 0);
        if desk() { desk::fill(list, n); } else { put(list, LVM_SETITEMCOUNT, n, 0); }
    }
    if !reselect.is_empty() {
        let again: Vec<usize> = ST.with_borrow(|st| st.panes[pane].rows.iter().enumerate().filter(|(_, r)| !r.hdr && reselect.contains(&st.panes[pane].dir.join(&r.name))).map(|(i, _)| i).collect());
        for (k, i) in again.iter().enumerate() {
            let mut item: LVITEMW = unsafe { std::mem::zeroed() };
            (item.stateMask, item.state) = (LVIS_SELECTED, LVIS_SELECTED);
            put(al, LVM_SETITEMSTATE, *i, &item as *const _ as isize);
            if k == 0 { put(al, LVM_ENSUREVISIBLE, *i, 0); } // "show in folder" wants the file on screen
        }
    }
    if let Some((sel, top)) = restore {
        let mut first = -1isize;
        for want in &sel {
            let at: Vec<usize> = ST.with_borrow(|st| st.panes[pane].rows.iter().enumerate().filter(|(_, r)| !r.hdr && r.name.eq_ignore_ascii_case(want)).map(|(i, _)| i).collect());
            for i in at {
                let mut item: LVITEMW = unsafe { std::mem::zeroed() };
                (item.stateMask, item.state) = (LVIS_SELECTED, LVIS_SELECTED);
                put(al, LVM_SETITEMSTATE, i, &item as *const _ as isize);
                if first < 0 { first = i as isize; }
            }
        }
        if top > 0 && n > 0 {
            put(al, LVM_ENSUREVISIBLE, (top as usize).min(n - 1), 0); // the scroll lands where it was
        } else if first >= 0 {
            put(al, LVM_ENSUREVISIBLE, first as usize, 0);
        }
    }
    if !this_pc(&dir) {
        folder_sizes(h, dir, ST.with_borrow(|st| st.panes[pane].rows.iter().filter(|r| r.dir && !r.hdr).map(|r| (r.id, r.name.clone())).collect()));
    }
    extras::clear_notice();
    unsafe { ui::status_dirty(h) };
}

/// "Reading <folder>…" in the status line while a listing, or a network path's logon, is under way.
fn reading_notice(h: HWND, dir: &Path) {
    extras::set_notice(tf!("Чтение {}…", "Reading {}…", ja: "{} を読み込み中…", pt: "Lendo {}…", zh: "正在读取 {}…", es: "Leyendo {}…", de: "{} wird gelesen…", fr: "Lecture de {}…", tr: "{} okunuyor…", tw: "正在讀取 {}…", ko: "{} 읽는 중…", dir.to_string_lossy()));
    unsafe { ui::status_dirty(h) };
}

/// The folder could not be read (gone, denied, a share that never answered): the rows on screen stay (the ones the
/// window really shows), the status line says what happened and the chrome goes back to the folder that is shown.
fn load_failed(h: HWND, pane: usize, dir: PathBuf) {
    let (focused, old) = ST.with_borrow(|st| (pane == st.focus, st.panes[pane].dir.clone()));
    extras::set_notice(tf!("Не удалось открыть {}", "Could not open {}", ja: "{} を開けませんでした", pt: "Não foi possível abrir {}", zh: "无法打开 {}", es: "No se pudo abrir {}", de: "„{}“ ließ sich nicht öffnen", fr: "Impossible d’ouvrir {}", tr: "{} açılamadı", tw: "無法開啟 {}", ko: "{} 을(를) 열 수 없습니다", dir.to_string_lossy()));
    unsafe { ui::status_dirty(h); SetTimer(h, 12, 6200, None); }
    if focused && !desk() {
        unsafe { SetWindowTextW(h, w(&title_text(&old)).as_ptr()) };
        let edit = ST.with_borrow(|st| st.edit);
        unsafe { SetWindowTextW(edit, w(&address_text(&old)).as_ptr()) };
    }
}

/// Is the window in dual-pane mode (two side-by-side panes, each with its own folder and tabs)?
fn dual() -> bool { ST.with_borrow(|st| st.dual && st.panes.len() > 1) }

/// `%APPDATA%\rust-explorer\dual-pane`: the mode survives the restart, like the other markers.
fn dual_marker() -> PathBuf { marker_file("dual-pane") }
/// `%APPDATA%\rust-explorer\panes.txt`: the split position in DIP from the window's left edge (after the nav pane).
fn panes_file() -> PathBuf { marker_file("panes.txt") }

fn read_split() -> i32 {
    fs::read_to_string(panes_file()).ok().and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(0)
}

fn write_split() {
    let v = ST.with_borrow(|st| st.split);
    if v > 0 { let _ = fs::write(panes_file(), v.to_string()); }
}

/// One SysListView32 with the shared look: columns, styles, its own thumbnail image list, drop target,
/// hover preview. Never called with ST borrowed (a control sends notifications the moment it is created).
fn make_list(h: HWND, edit: HWND) -> (HWND, isize) {
    let inst = unsafe { GetModuleHandleW(ptr::null()) };
    let list = unsafe { CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | LVS_REPORT | LVS_OWNERDATA | LVS_EDITLABELS | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS, 0, 0, 0, 0, h, 0 as _, inst, ptr::null()) };
    put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let il = unsafe { SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON) };
    put(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, il as isize);
    let himl = unsafe { ImageList_Create(thumb_px(), thumb_px(), ILC_COLOR32, 64, 64) };
    put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, himl);
    put(list, LVM_SETICONSPACING, 0, ((thumb_px() as isize + 34) << 16) | (thumb_px() as isize + 24));
    // the same columns, in the same order, as Explorer's details view
    col(list, 0, t!("Имя", "Name", ja: "名前", pt: "Nome", zh: "名称", es: "Nombre", fr: "Nom", tr: "Ad", tw: "名稱", ko: "이름"), ui::sc(360), false);
    col(list, 1, t!("Дата изменения", "Date modified", ja: "更新日時", pt: "Data de modificação", zh: "修改日期", es: "Fecha de modificación", de: "Änderungsdatum", fr: "Date de modification", tr: "Değiştirilme tarihi", tw: "修改日期"), ui::sc(160), false);
    col(list, 2, t!("Тип", "Type", ja: "種類", pt: "Tipo", zh: "类型", es: "Tipo", de: "Typ", tr: "Tür", tw: "類型", ko: "유형"), ui::sc(140), false);
    col(list, 3, t!("Размер", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小", es: "Tamaño", de: "Größe", fr: "Taille", tr: "Boyut", tw: "大小", ko: "크기"), ui::sc(96), true);
    col(list, 4, t!("Размеры", "Dimensions", ja: "画像サイズ", pt: "Dimensões", zh: "尺寸", es: "Dimensiones", de: "Abmessungen", fr: "Dimensions", tr: "Boyutlar", tw: "尺寸", ko: "크기"), ui::sc(110), true);
    unsafe {
        ui::style_browser_list(list, edit);
        if single_click() { put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_ONECLICKACTIVATE as usize, LVS_EX_ONECLICKACTIVATE as isize); }
        preview::attach(list);
        let _ = sh::register_drop(list as _, h as isize);
    }
    (list, himl)
}

/// The grouped icon list: a real (non-virtual) SysListView32, so the system draws the date groups and folds them
/// on a click. Icons come from the pane's thumb image list; pictures are asked for as items are painted.
fn make_glist(h: HWND, pane: usize) -> HWND {
    let inst = unsafe { GetModuleHandleW(ptr::null()) };
    let (edit, himl) = ST.with_borrow(|st| (st.edit, st.panes[pane].himl));
    let glist = unsafe { CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | LVS_ICON | LVS_EDITLABELS | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS, 0, 0, 0, 0, h, 0 as _, inst, ptr::null()) };
    put(glist, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
    put(glist, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, himl);
    unsafe {
        ui::style_browser_list(glist, edit);
        if single_click() { put(glist, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_ONECLICKACTIVATE as usize, LVS_EX_ONECLICKACTIVATE as isize); }
        preview::attach(glist);
        let _ = sh::register_drop(glist as _, h as isize);
    }
    ST.with_borrow_mut(|st| st.panes[pane].glist = glist);
    glist
}

/// Reads the groups' own folded flags back into `pane.collapsed` before the list is rebuilt or the view left.
fn sync_group_state(pane: usize) {
    let (glist, grouped) = ST.with_borrow(|st| (st.panes[pane].glist, st.panes[pane].grouped));
    if !grouped || glist.is_null() { return; }
    for b in 0..8usize {
        let mut g: LVGROUP = unsafe { std::mem::zeroed() };
        g.cbSize = size_of::<LVGROUP>() as u32;
        g.mask = LVGF_STATE;
        g.stateMask = LVGS_COLLAPSED;
        g.iGroupId = b as i32 + 1;
        if put(glist, LVM_GETGROUPINFO, b + 1, &mut g as *const _ as isize) >= 0 {
            let folded = g.state & LVGS_COLLAPSED != 0;
            ST.with_borrow_mut(|st| if folded { st.panes[pane].collapsed |= 1 << b; } else { st.panes[pane].collapsed &= !(1 << b); });
        }
    }
}

/// Fills the grouped icon list: one group per date bucket present, items in the details order inside it
/// (`rows` carries no heading rows in this view, so item `i` is row `i`). `keep`: stay where it was scrolled.
fn fill_icon_groups(pane: usize, keep: bool) {
    bucket_refresh();
    let (glist, specs, present, collapsed) = ST.with_borrow(|st| {
        let p = &st.panes[pane];
        let mut present = [false; 8];
        let specs: Vec<(String, i32)> = p.rows.iter().map(|r| {
            let b = bucket(r.time).clamp(0, 7) as usize;
            present[b] = true;
            (shown_name(&r.name, desk()), b as i32 + 1)
        }).collect();
        (p.glist, specs, present, p.collapsed)
    });
    if glist.is_null() { return; }
    let mut was = POINT { x: 0, y: 0 };
    if keep { put(glist, LVM_GETORIGIN, 0, &mut was as *const _ as isize); }
    put(glist, LVM_DELETEALLITEMS, 0, 0);
    put(glist, LVM_ENABLEGROUPVIEW, 0, 0);
    for b in 0..8usize { put(glist, LVM_REMOVEGROUP, b + 1, 0); }
    for b in 0..8usize {
        if !present[b] { continue; }
        let title = bucket_name(b);
        let mut hdr = w(title);
        let mut g: LVGROUP = unsafe { std::mem::zeroed() };
        g.cbSize = size_of::<LVGROUP>() as u32;
        g.mask = LVGF_HEADER | LVGF_GROUPID | LVGF_STATE;
        g.pszHeader = hdr.as_mut_ptr();
        g.cchHeader = title.encode_utf16().count() as i32;
        g.iGroupId = b as i32 + 1;
        g.stateMask = LVGS_COLLAPSIBLE | LVGS_COLLAPSED;
        g.state = LVGS_COLLAPSIBLE; // laid out unfolded first, so the system measures the heading band
        put(glist, LVM_INSERTGROUP, usize::MAX, &g as *const _ as isize);
    }
    for (i, (label, gid)) in specs.iter().enumerate() {
        let mut text = w(label);
        let mut it: LVITEMW = unsafe { std::mem::zeroed() };
        it.mask = LVIF_TEXT | LVIF_GROUPID | LVIF_IMAGE;
        it.iItem = i as i32;
        it.pszText = text.as_mut_ptr();
        it.iGroupId = *gid;
        it.iImage = -1; // I_IMAGECALLBACK: LVN_GETDISPINFO asks for the icon as the item is painted
        put(glist, LVM_INSERTITEMW, 0, &it as *const _ as isize);
    }
    put(glist, LVM_ENABLEGROUPVIEW, 1, 0);
    for b in 0..8usize {
        if collapsed & (1 << b) == 0 { continue; }
        let mut g: LVGROUP = unsafe { std::mem::zeroed() };
        g.cbSize = size_of::<LVGROUP>() as u32;
        g.mask = LVGF_STATE;
        g.iGroupId = b as i32 + 1;
        g.stateMask = LVGS_COLLAPSED;
        g.state = LVGS_COLLAPSIBLE | LVGS_COLLAPSED;
        put(glist, LVM_SETGROUPINFO, b + 1, &g as *const _ as isize);
    }
    if keep {
        let mut now = POINT { x: 0, y: 0 };
        put(glist, LVM_GETORIGIN, 0, &mut now as *const _ as isize);
        put(glist, LVM_SCROLL, 0, (was.y - now.y) as isize);
    }
}

/// Grouped icon view on/off (Ctrl+Shift+G): the panes swap the virtual list for the system one with the
/// date groups. The folders reload, so their rows drop the heading rows the glist cannot use.
fn toggle_grouped(h: HWND) {
    GROUPED.store(!GROUPED.load(Relaxed), Relaxed);
    let dual = ST.with_borrow(|st| st.dual);
    let panes = if dual { 2 } else { 1 };
    for pane in 0..panes {
        let on = GROUPED.load(Relaxed);
        let (list, glist) = ST.with_borrow(|st| (st.panes[pane].list, st.panes[pane].glist));
        let glist = if glist.is_null() { make_glist(h, pane) } else { glist };
        sync_group_state(pane); // no-op while the view is not on; the folds are read before the flag flips
        ST.with_borrow_mut(|st| {
            let p = &mut st.panes[pane];
            p.grouped = on;
            if !on { p.collapsed = 0; }
        });
        unsafe {
            if on { ShowWindow(list, SW_HIDE); ShowWindow(glist, SW_SHOW); }
            else { ShowWindow(glist, SW_HIDE); ShowWindow(list, SW_SHOW); }
        }
    }
    let mut cr: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(h, &mut cr) };
    unsafe { ui::layout_children(cr.right, cr.bottom) };
    for pane in 0..panes {
        let dir = ST.with_borrow(|st| st.panes[pane].dir.clone());
        load_pane(h, pane, dir);
    }
}

/// Turns dual-pane on: a second list beside the focused one, starting in the same folder (pick a target on the other side).
/// At WM_CREATE the window is still 0x0, so the width is not asked here — layout_children hides the
/// second pane while the window is too narrow for two, and brings it back when it widens.
fn dual_on(h: HWND) {
    if desk() || dual() { return; }
    let (edit, dir, cw) = ST.with_borrow(|st| (st.edit, st.p().dir.clone(), ui::client_w()));
    let mut split = read_split();
    if split <= 0 { split = cw.max(ui::sc(1000)) / 2; } // first time: half of the list area
    let (list2, himl2) = make_list(h, edit);
    ST.with_borrow_mut(|st| {
        st.dual = true;
        st.split = split;
        let mut p = Pane::new();
        p.list = list2;
        p.himl = himl2;
        p.tabs = vec![Tab::new(dir)];
        st.panes.push(p);
        set_pane_era(1, st.panes[1].era);
    });
    load_pane(h, 1, cur_dir());
    unsafe { ui::relayout(h); ui::chrome_dirty() };
}

/// Turns dual-pane off: the second pane's list goes away, the first keeps everything.
fn dual_off(h: HWND) {
    if !dual() { return; }
    let list2 = ST.with_borrow_mut(|st| {
        st.dual = false;
        st.focus = 0;
        let l = st.panes[1].list;
        st.panes.truncate(1);
        set_pane_era(1, 0);
        l
    });
    unsafe {
        DestroyWindow(list2);
        SetFocus(ST.with_borrow(|st| st.p().list));
        ui::relayout(h);
        ui::chrome_dirty();
    }
}

fn toggle_dual(h: HWND) {
    write_split();
    if dual() { dual_off(h) } else { dual_on(h) };
    let on = dual();
    if on { let _ = fs::create_dir_all(dual_marker().parent().unwrap()); let _ = fs::write(dual_marker(), ""); } else { let _ = fs::remove_file(dual_marker()); }
    unsafe { ui::status_dirty(h) };
}

/// The other pane becomes the focused one: the toolbar, the address bar, the menus and every shortcut follow.
fn switch_focus(h: HWND, i: usize) {
    let (was, n) = ST.with_borrow(|st| (st.focus, st.panes.len()));
    if i == was || i >= n || !ST.with_borrow(|st| st.dual) { return; }
    ST.with_borrow_mut(|st| st.focus = i);
    let (list, edit, dir) = ST.with_borrow(|st| (st.p().list, st.edit, st.p().dir.clone()));
    unsafe {
        SetFocus(list);
        if !desk() { SetWindowTextW(edit, w(&address_text(&dir)).as_ptr()); }
        InvalidateRect(h, ptr::null(), 0);
        ui::chrome_dirty();
        ui::nav_dirty();
        ui::status_dirty(h);
    }
}

/// F5 / F6 in dual-pane mode: copy / move the selection to the other pane (the Total Commander habit).
/// The same rules as paste(): our copier when it can, the shell (with its clash box) when it cannot.
fn to_other_pane(h: HWND, mv: bool) {
    if !dual() { return; }
    let (_, _, paths) = selected();
    if paths.is_empty() || in_zip() { return; }
    let target = ST.with_borrow(|st| st.panes[st.other()].dir.clone());
    if this_pc(&target) || sh::is_portable(&target) { return; }
    let fast = jobs::can_fast_copy(&paths, &target)
        && !(mv && paths.iter().all(|p| jobs::same_volume(p, &target)))
        && !jobs::clashes(&paths, &target)
        && jobs::writable(&target);
    if fast && !jobs::busy() {
        jobs::copy(h as isize, paths, target, mv);
    } else {
        let _ = sh::fileop(h, if mv { sh::Op::Move } else { sh::Op::Copy }, &paths, &target);
    }
}

fn list_view(list: HWND, drives: bool) {
    ui::drive_columns(list, drives);
    let thumbs = ST.with_borrow(|st| st.thumbs) && !drives;
    let mode = if thumbs { LV_VIEW_ICON } else { LV_VIEW_DETAILS };
    if put(list, LVM_GETVIEW, 0, 0) != mode as isize {
        ui::row_height(list, !thumbs);
        put(list, LVM_SETVIEW, mode as usize, 0);
    }
}

/// Asks the rust-search service of drive `d` (see plugins/rust-search): terms in, one path per line out.
/// None = no service for that drive or no access (its pipe is admin-only unless started with --allow).
fn ask(d: char, q: &str) -> Option<String> {
    use std::{fs::OpenOptions, io::{Read, Write}};
    let mut p = OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\rs-search-{d}")).ok()?;
    p.write_all(q.as_bytes()).ok()?;
    let (mut out, mut chunk) = (Vec::new(), [0u8; 1 << 16]);
    // the server ends its reply by hanging up, which surfaces as a read error: treat any error as EOF
    while let Ok(n @ 1..) = p.read(&mut chunk) { out.extend_from_slice(&chunk[..n]); }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// The search generation: a new query or Esc bumps it, and a worker's stale answer is dropped (by the worker
/// itself on the way out, by the window proc on arrival).
static SEARCH_SEQ: AtomicU32 = AtomicU32::new(0);

/// What the search worker brings back (`WM_SEARCH`): the hits of one query.
struct SearchResult { q: String, seq: u32, indexed: bool, rows: Vec<Row>, more: String }

/// Fills the list with search hits from every drive's service; without services, a walk of the current folder and
/// below. The query runs on a background thread: a slow pipe server and the per-hit metadata reads cannot stall the
/// window, and Esc (or a new query) bumps the generation so a hanging answer is dropped. Rows hold absolute paths,
/// so joining them onto the current dir still yields the right file. Never call with ST borrowed.
fn search(h: HWND, q: &str) {
    let seq = SEARCH_SEQ.fetch_add(1, Relaxed) + 1;
    let (dir, hw) = (cur_dir(), h as isize);
    let qq = q.to_string();
    spawn_bg(move || {
        let mut rows = vec![];
        let mut more = String::new();
        let mut indexed = false; // some drive had a rust-search service
        let parsed = filters::Query::parse(&qq); // the service matched the words; the row filters apply here
        let today = today_ticks();
        // every drive answers through its own service; asking them all at once (26 short threads, most fail
        // the pipe open on the spot) makes the wait the slowest service instead of the sum of them all
        let (txr, rxr) = std::sync::mpsc::channel::<(char, Option<String>)>();
        for d in 'A'..='Z' {
            let (txr, q) = (txr.clone(), qq.clone());
            std::thread::spawn(move || { let _ = txr.send((d, ask(d, &q))); });
        }
        drop(txr);
        let mut replies: Vec<(char, String)> = rxr.iter().filter_map(|(d, r)| r.map(|r| (d, r))).collect();
        if SEARCH_SEQ.load(Relaxed) != seq { return; } // cancelled while the pipes were being read
        replies.sort_by_key(|(d, _)| *d); // the drive order of the serial era
        for (_, reply) in replies {
            indexed = true;
            for line in reply.lines() {
                if line.starts_with("... ") { more = format!(", {}", line.trim_start_matches("... ")); continue; }
                let m = fs::metadata(line).ok();
                let r = row(line.to_string(), m.as_ref());
                let fname = Path::new(line).file_name().and_then(|n| n.to_str()).unwrap_or(line);
                if parsed.matches(today, fname, r.size, r.time, r.dir, true) { rows.push(r); }
            }
        }
        if !indexed {
            // no rust-search installed: look through the current folder and below instead
            let (local, cut, flipped) = local_search(&dir, &qq);
            if flipped { more = tf!(" для «{}»", " for \u{201C}{}\u{201D}", ja: "「{}」として", pt: " para \u{201C}{}\u{201D}", zh: "（按「{}」）", es: " para «{}»", de: " für „{}“", fr: " pour « {} »", tr: "  “{}” için", flip_layout(&qq)); } // typed in the wrong layout: shown what was meant
            rows = local;
            if cut { more += t!(", остановлено: уточните запрос", ", stopped early: narrow the search", ja: "、中断: 検索範囲を狭めてください", pt: ", interrompido: refine a pesquisa", zh: "，已提前停止：请缩小搜索范围", es: ", se detuvo antes: afina la búsqueda", de: ", vorzeitig beendet: Suche eingrenzen", fr: ", arrêtée prématurément : affinez la recherche", tr: " , erken durduruldu: aramayı daralt"); }
        }
        if SEARCH_SEQ.load(Relaxed) != seq { return; } // Esc or a new query won
        let b = Box::into_raw(Box::new(SearchResult { q: qq, seq, indexed, rows, more }));
        unsafe { if PostMessageW(hw as HWND, WM_SEARCH, b as usize, 0) == 0 { drop(Box::from_raw(b)); } }
    });
}

/// Installs the search worker's answer (`WM_SEARCH`): the same title and list plumbing the blocking search had.
/// Never call with ST borrowed.
fn search_done(h: HWND, r: SearchResult) {
    let n = r.rows.len();
    let where_ = if r.indexed { "" } else { t!(" в этой папке", " in this folder", ja: "（このフォルダー内）", pt: " nesta pasta", zh: "（仅此文件夹）", es: " en esta carpeta", de: " in diesem Ordner", fr: " dans ce dossier", tr: "  bu klasörde") };
    let title = if n == 0 {
        tf!("поиск: {} - ничего не найдено{}{}", "search: {} - nothing{}{}", ja: "検索: {} - 見つかりません{}{}", pt: "pesquisa: {} - nada encontrado{}{}", zh: "搜索：{} - 无结果{}{}", es: "búsqueda: {} - nada{}{}", de: "Suche: {} - nichts gefunden{}{}", fr: "recherche : {} — aucun résultat{}{}", tr: "arama: {} - sonuç yok{}{}", r.q, where_, "")
    } else {
        tf!("поиск: {} - совпадений: {}{}{}", "search: {} - {} hits{}{}", ja: "検索: {} - {} 件{}{}", pt: "pesquisa: {} - {} resultados{}{}", zh: "搜索：{} - {} 个结果{}{}", es: "búsqueda: {} - {} resultados{}{}", de: "Suche: {} - {} Treffer{}{}", fr: "recherche : {} — {} résultats{}{}", tr: "arama: {} - {} sonuç{}{}", r.q, n, where_, r.more)
    };
    ui::set_search(Some(r.q));
    unsafe { SetWindowTextW(h, w(&title).as_ptr()) };
    let list = ST.with_borrow_mut(|st| { let f = st.focus; st.pm().set_rows(r.rows); set_pane_era(f, st.p().era); st.p().list });
    list_view(list, false);
    reset_thumbs(ST.with_borrow(|st| st.focus));
    put(list, LVM_DELETEALLITEMS, 0, 0);
    put(list, LVM_SETITEMCOUNT, n, 0);
}

// ---------- parallel permanent delete (Shift+Delete on plain local paths) ----------

static ERASE_TOTAL: AtomicUsize = AtomicUsize::new(0);
static ERASE_DONE: AtomicUsize = AtomicUsize::new(0);
static ERASE_CANCEL: AtomicBool = AtomicBool::new(false);

/// The progress line while the erase runs (read by the status paint between the job text and the notices).
fn erase_progress() -> Option<String> {
    let total = ERASE_TOTAL.load(Relaxed);
    if total == 0 || ERASE_CANCEL.load(Relaxed) { return None; }
    let done = ERASE_DONE.load(Relaxed);
    (done < total).then(|| tf!("Удаление: {done} из {total}…", "Deleting: {done} of {total}…", ja: "削除中: {done}/{total}…", pt: "Excluindo: {done} de {total}…", zh: "正在删除：{done}/{total}…", es: "Eliminando: {done} de {total}…", de: "Löschen: {done} von {total}…", fr: "Suppression : {done} sur {total}…", tr: "Siliniyor: {done}/{total}…", tw: "正在刪除：{done}/{total}…"))
}

/// One entry at the bottom of a unit: the read-only bit cleared (the shell clears it after its box, ours has
/// no box per file; only that bit — FILE_ATTRIBUTE_NORMAL is not valid for a directory), then DeleteFile /
/// RemoveDirectory — whichever this path answers to.
unsafe fn erase_one(p: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::*;
    let name = w(&p.to_string_lossy());
    unsafe {
        let a = GetFileAttributesW(name.as_ptr());
        if a != INVALID_FILE_ATTRIBUTES && a & FILE_ATTRIBUTE_READONLY != 0 {
            SetFileAttributesW(name.as_ptr(), a & !FILE_ATTRIBUTE_READONLY);
        }
        DeleteFileW(name.as_ptr()) != 0 || RemoveDirectoryW(name.as_ptr()) != 0
    }
}

/// Shift+Delete on plain local paths: our own parallel erase — Arke wipes tens of thousands of files in a
/// second or two where the shell's single thread needs ten. An own box confirms; disjoint units (children
/// before parents, `erase_plan`) go to at most eight low-priority workers; Esc stops between files. Phones,
/// the Recycle Bin, shares and .zip rows fall back to the shell, and the recycle-bin delete always used it.
fn erase_forever(h: HWND, paths: &[PathBuf]) {
    if !erase_plan::all_local(paths) { let _ = sh::fileop(h, sh::Op::Erase, paths, &cur_dir()); return; }
    let units = erase_plan::build(paths);
    let total: usize = units.iter().map(|u| u.order.len()).sum();
    if total == 0 { return; }
    if !unsafe { extras::show_erase_confirm(h, total) } { return; }
    ERASE_TOTAL.store(total, Relaxed);
    ERASE_DONE.store(0, Relaxed);
    ERASE_CANCEL.store(false, Relaxed);
    unsafe { ui::status_dirty(h) };
    let hw = h as isize;
    let k = erase_plan::MAX_WORKERS.min(units.len());
    let queue = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from(units)));
    let fail: std::sync::Arc<std::sync::Mutex<Vec<String>>> = std::sync::Arc::default();
    let alive = std::sync::Arc::new(AtomicUsize::new(k));
    for _ in 0..k {
        let (queue, fail, alive) = (queue.clone(), fail.clone(), alive.clone());
        spawn_bg(move || {
            while let Some(unit) = queue.lock().map(|mut q| q.pop_front()).unwrap_or(None) {
                for p in unit.order {
                    if ERASE_CANCEL.load(Relaxed) { break; }
                    let ok = unsafe { erase_one(&p) };
                    if !ok { let _ = fail.lock().map(|mut f| f.push(p.to_string_lossy().into_owned())); }
                    ERASE_DONE.fetch_add(1, Relaxed);
                }
            }
            // the last worker standing reports: WM_JOB reloads the folder and clears the progress line
            if alive.fetch_sub(1, Relaxed) == 1 {
                let bad = fail.lock().map(|f| f.len()).unwrap_or(0);
                let msg = if ERASE_CANCEL.load(Relaxed) {
                    Some(t!("Удаление остановлено.", "Deletion stopped.", ja: "削除を停止しました。", pt: "Exclusão interrompida.", zh: "删除已停止。", es: "Eliminación detenida.", de: "Löschen gestoppt.", fr: "Suppression arrêtée.", tr: "Silme durduruldu.", tw: "刪除已停止。").to_string())
                } else if bad > 0 {
                    Some(tf!("{bad} объект(ов) не удалось стереть (заняты или отказано).", "{bad} item(s) could not be erased (in use or denied).", ja: "{bad} 件を削除できませんでした（使用中またはアクセス拒否）。", pt: "{bad} item(ns) não puderam ser apagados (em uso ou acesso negado).", zh: "{bad} 项无法删除（占用中或被拒绝）。", es: "{bad} elemento(s) no se pudieron borrar (en uso o denegado).", de: "{bad} Element(e) ließen sich nicht löschen (in Benutzung oder verweigert).", fr: "{bad} élément(s) n’ont pas pu être supprimés (utilisé ou refusé).", tr: "{bad} öğe silinemedi (kullanımda veya erişim reddi).", tw: "{bad} 項無法刪除（使用中或被拒絕）。"))
                } else { None };
                let b = Box::into_raw(Box::new(msg));
                unsafe { if PostMessageW(hw as HWND, WM_JOB, b as usize, 0) == 0 { drop(Box::from_raw(b)); } }
            }
        });
    }
    // the status strip repaints itself until the work is over (no timer runs for it)
    spawn_bg(move || {
        while ERASE_DONE.load(Relaxed) < ERASE_TOTAL.load(Relaxed) && !ERASE_CANCEL.load(Relaxed) {
            unsafe { ui::status_dirty(hw as HWND) };
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        unsafe { ui::status_dirty(hw as HWND) };
    });
}

/// The same keys typed in the other layout (QWERTY <-> ЙЦУКЕН): "сфкпщ" -> "cargo", "ljrevtyns" -> "документы".
fn flip_layout(q: &str) -> String {
    let en: Vec<char> = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>~".chars().collect();
    let ru: Vec<char> = "йцукенгшщзхъфывапролджэячсмитьбюёЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮЁ".chars().collect();
    q.chars().map(|c| en.iter().position(|&x| x == c).map(|i| ru[i]).or_else(|| ru.iter().position(|&x| x == c).map(|i| en[i])).unwrap_or(c)).collect()
}

/// Files and folders under `dir` whose name contains the query's plain words (any case), as rows with absolute
/// names; the row filters (`ext:`, `size:`, `dm:`, globs, `!term`) decide about each hit (`filters`). Walks
/// breadth-first and stops after LOCAL_MAX hits or LOCAL_MS so a search from C:\ cannot hang the window. The
/// same walk also matches the words typed in the other keyboard layout; those hits are used only when the
/// query itself found nothing. Returns (rows, stopped early, rows are for the other layout).
/// Runs on the search worker now — the UI never waits for it.
fn local_search(dir: &Path, q: &str) -> (Vec<Row>, bool, bool) {
    const LOCAL_MAX: usize = 500;
    const LOCAL_MS: u128 = 1500;
    let parsed = filters::Query::parse(q);
    let words: Vec<String> = parsed.walk_words().into_iter().map(String::from).collect();
    let today = today_ticks(); // pinned once: the dm day terms compare against this walk's morning
    let (q, t0) = (q.to_lowercase(), std::time::Instant::now());
    let alt = flip_layout(&q);
    let parsed_alt = filters::Query::parse(&alt); // the wrong-layout hits matched the flipped words, not the query
    let (mut out, mut other, mut queue) = (vec![], vec![], std::collections::VecDeque::from([dir.to_path_buf()]));
    let mut cut = false;
    let hit_words = |name: &str, ws: &[String]| ws.is_empty() || ws.iter().all(|w| name.contains(w));
    'walk: while let Some(d) = queue.pop_front() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            if out.len() >= LOCAL_MAX || t0.elapsed().as_millis() > LOCAL_MS { cut = true; break 'walk; }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() && !ft.is_symlink() { queue.push_back(e.path()); } // no junction loops
            let name = e.file_name().to_string_lossy().to_lowercase();
            let m = e.metadata().ok();
            let hit = |v: &mut Vec<Row>, pq: &filters::Query| {
                let r = row(e.path().to_string_lossy().into_owned(), m.as_ref());
                if pq.matches(today, &r.name, r.size, r.time, r.dir, false) { v.push(r); }
            };
            if hit_words(&name, &words) { hit(&mut out, &parsed); } else if alt != q && other.len() < LOCAL_MAX && name.contains(&alt) { hit(&mut other, &parsed_alt); }
        }
    }
    if out.is_empty() && !other.is_empty() { (other, cut, true) } else { (out, cut, false) }
}

/// Drop the old image list contents after set_rows invalidated in-flight work. Each pane has its own
/// thumbnail list (the panes reload independently).
fn reset_thumbs(pane: usize) {
    let himl = ST.with_borrow(|st| st.panes.get(pane).map(|p| p.himl).unwrap_or(0));
    if himl != 0 { unsafe { ImageList_Remove(himl as _, -1) }; }
    thumb_reset(pane); // the old folder's wanted / queued / failed entries mean nothing now
}

/// Bytes under `p`, not following junctions or symlinks (they point elsewhere, often back up the tree); stops when `stale`.
/// One enumeration per directory, the sizes riding on it (`enum_dir`).
fn tree_size(p: &std::path::Path, stale: &dyn Fn() -> bool) -> u64 {
    let Some(es) = enum_dir::entries(p) else { return 0 };
    let mut n = 0;
    for e in es {
        if stale() { return n; }
        if e.reparse { continue; }
        n += if e.dir { tree_size(&p.join(&e.name), stale) } else { e.size };
    }
    n
}

/// The folder-size cache: path → (write time, bytes). A folder's write time moves when something appears,
/// vanishes or is renamed in it — the same cheap validity check Arke's tree keeps per child. A file that
/// merely grew inside a kept subfolder is not noticed until something in the subfolder itself moves.
static SIZES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, (u64, u64)>>> = std::sync::OnceLock::new();

/// A remembered size whose folder has not moved since, or none.
fn size_cache_hit(p: &std::path::Path) -> Option<u64> {
    let map = SIZES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let (t, n) = map.get(p)?;
    if *t == enum_dir::write_time(p)? { Some(*n) } else { None }
}

/// Remembers a computed size against the folder's write time.
fn size_cache_note(p: &std::path::Path, n: u64) {
    if let Some(t) = enum_dir::write_time(p) {
        SIZES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).insert(p.to_path_buf(), (t, n));
    }
}

/// One folder's size for the Size column, posted back (`WM_DIRSIZE`).
fn post_size(hw: usize, pane: usize, era: u32, id: u32, n: u64) {
    let b = Box::into_raw(Box::new((pane, era, id, n)));
    unsafe { if PostMessageW(hw as HWND, WM_DIRSIZE, b as usize, 0) == 0 { drop(Box::from_raw(b)); } }
}

/// Fills the Size column of the folders in `dir` in the background; a new listing stops it. Up to four
/// walkers share one folder's children (Arke's WALKERS=4: on a 3.3M-file SSD four were the sweet spot), and
/// each folder's size is cached against its write time, so revisiting an unchanged folder answers from
/// memory. A drive root or spinning HDD is skipped so navigating folders does not saturate mechanical disks
/// with recursive seeks.
fn folder_sizes(h: HWND, dir: PathBuf, names: Vec<(u32, String)>) {
    if desk() || dir.parent().is_none() || names.is_empty() || jobs::seek_penalty(&dir) { return; }
    const WALKERS: usize = 4;
    static DIRSIZE_TX: std::sync::OnceLock<std::sync::mpsc::Sender<(usize, u32, usize, PathBuf, Vec<(u32, String)>)>> = std::sync::OnceLock::new();
    let tx = DIRSIZE_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<(usize, u32, usize, PathBuf, Vec<(u32, String)>)>();
        spawn_bg(move || {
            for (pane, era, hw, dir, names) in rx {
                let stale = move || era_of(pane) != era; // Copy captures: every walker gets its own
                if stale() { continue; }
                // the cache answers the unchanged folders; the rest go to the walkers
                let mut todo: std::collections::VecDeque<(u32, PathBuf)> = std::collections::VecDeque::new();
                for (id, name) in names {
                    if stale() { break; }
                    let p = dir.join(&name);
                    match size_cache_hit(&p) {
                        Some(n) => post_size(hw, pane, era, id, n),
                        None => todo.push_back((id, p)),
                    }
                }
                if todo.is_empty() || stale() { continue; }
                let q = std::sync::Arc::new(std::sync::Mutex::new(todo));
                for _ in 0..WALKERS {
                    let q = q.clone();
                    spawn_bg(move || {
                        while let Some((id, p)) = q.lock().map(|mut q| q.pop_front()).unwrap_or(None) {
                            if stale() { break; } // the pane moved on: the rest of the queue is dead weight
                            let n = tree_size(&p, &stale);
                            if !stale() { post_size(hw, pane, era, id, n); size_cache_note(&p, n); }
                        }
                    });
                }
            }
        });
        tx
    });
    let (pane, era) = ST.with_borrow(|st| (st.focus, st.p().era));
    let _ = tx.send((pane, era, h as usize, dir, names));
}

fn reload(h: HWND) {
    let dir = cur_dir();
    if netpaths::unc_server(&dir).is_some() { netpaths::clear_shares(); } // the shares of \\server are asked for again, not served from the cache
    netpaths::open_path(h, dir); // a network address asks its server again, with the logon first
}

/// (list, current dir, full paths of the selected rows)
fn selected() -> (HWND, PathBuf, Vec<PathBuf>) {
    ST.with_borrow(|st| {
        // Drive roots are destinations, not ordinary rows you can cut, rename or delete.
        if this_pc(&st.p().dir) && !ui::searching() { return (st.p().al(), st.p().dir.clone(), Vec::new()); }
        let (mut sel, mut i) = (vec![], -1isize);
        loop {
            i = put(st.p().al(), LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            let Some(r) = usize::try_from(i).ok().and_then(|i| st.p().rows.get(i)) else { break };
            if !r.hdr && r.name != BIN { sel.push(st.p().dir.join(&r.name)); } // the bin is no file: not deleted, copied or dragged
        }
        (st.p().list, st.p().dir.clone(), sel)
    })
}

fn col(list: HWND, i: i32, text: &str, width: i32, right: bool) {
    let mut t = w(text);
    let mut c: LVCOLUMNW = unsafe { std::mem::zeroed() };
    c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_FMT; c.pszText = t.as_mut_ptr(); c.cx = width;
    c.fmt = if right { LVCFMT_RIGHT } else { LVCFMT_LEFT };
    put(list, LVM_INSERTCOLUMNW, i as usize, &c as *const _ as isize);
}

/// Opens a new tab on the current folder.
fn tab_new() {
    let tab = ST.with_borrow_mut(|st| {
        let p = st.pm();
        p.tabs.push(Tab::new(p.dir.clone()));
        p.active = p.tabs.len() - 1;
        st.tab
    });
    tab_text(tab, 0, "", true);
}

/// Opens `dir` in a new tab, staying on the current one (middle click on a folder row).
fn tab_open(dir: PathBuf) {
    let tab = ST.with_borrow_mut(|st| { st.pm().tabs.push(Tab::new(dir)); st.tab });
    tab_text(tab, 0, "", true); // insert: the bar repaints with the new tab, the listing stays
}

fn tab_select(h: HWND, i: usize) {
    remember_tab(ST.with_borrow(|st| st.focus)); // the tab being left keeps its selection and scroll
    let (dir, restore) = ST.with_borrow_mut(|st| {
        let p = &mut st.pm();
        p.active = i;
        p.tabs.get(i).map_or((PathBuf::new(), None), |t| (t.dir.clone(), Some((t.sel.clone(), t.top))))
    });
    if netpaths::is_unc(&dir) {
        netpaths::open_with(h, dir, netpaths::How { restore, ..Default::default() }); // the tab's view comes back with its rows
    } else {
        load_tab(h, dir, restore);
    }
}

fn tab_close(h: HWND) {
    let (count, active) = ST.with_borrow(|st| (st.p().tabs.len(), st.p().active));
    if count == 1 {
        unsafe { SendMessageW(h, WM_CLOSE, 0, 0) };
    } else {
        tab_close_at(h, active);
    }
}

/// Closes tab `i` (the last one stays). The listing changes only when the active tab was the one closed.
fn tab_close_at(h: HWND, i: usize) {
    let (tab, was_active) = ST.with_borrow_mut(|st| {
        let p = st.pm();
        if p.tabs.len() < 2 || i >= p.tabs.len() { return (st.tab, None); }
        let removed = p.tabs.remove(i);
        p.closed_tabs.push(removed);
        if p.closed_tabs.len() > 20 {
            p.closed_tabs.remove(0);
        }
        let before = p.active;
        p.active = if i < before { before - 1 } else { before.min(p.tabs.len() - 1) };
        (st.tab, Some(i == before))
    });
    match was_active {
        Some(true) => { let a = ST.with_borrow(|st| st.p().active); tab_select(h, a); }
        Some(false) => tab_text(tab, 0, "", false),
        None => {}
    }
}

/// Reopens the most recently closed tab (`Ctrl+Shift+T`), with the selection and scroll it had when closed.
fn tab_reopen(h: HWND) {
    let target = ST.with_borrow_mut(|st| {
        let mut chosen = None;
        while let Some(t) = st.pm().closed_tabs.pop() {
            if netpaths::is_remote_path(&t.dir) || zipx::split_zip(&t.dir).is_some() {
                st.pm().tabs.push(t.clone());
                st.pm().active = st.pm().tabs.len() - 1;
                chosen = Some((st.tab, t));
                break;
            }
        }
        chosen
    });
    let target = target.or_else(|| {
        // Check local closed tabs outside the ST borrow so disk I/O never holds RefCell.
        let mut skipped = Vec::new();
        let picked = loop {
            let next = ST.with_borrow_mut(|st| st.pm().closed_tabs.pop())?;
            if next.dir.is_dir() || zipx::split_zip(&next.dir).is_some() {
                break next;
            }
            skipped.push(next);
        };
        ST.with_borrow_mut(|st| {
            if !skipped.is_empty() {
                skipped.reverse();
                skipped.extend(std::mem::take(&mut st.pm().closed_tabs));
                st.pm().closed_tabs = skipped;
            }
            if picked.dir.is_dir() || zipx::split_zip(&picked.dir).is_some() {
                st.pm().tabs.push(picked.clone());
                st.pm().active = st.pm().tabs.len() - 1;
                Some((st.tab, picked))
            } else {
                None
            }
        })
    });
    if let Some((tab, t)) = target {
        tab_text(tab, 0, "", true);
        load_tab(h, t.dir.clone(), Some((t.sel, t.top)));
    }
}

fn toggle_view(h: HWND) {
    if this_pc(&cur_dir()) && !ui::searching() { return; }
    let (list, on) = ST.with_borrow_mut(|st| { st.thumbs = !st.thumbs; (st.p().list, st.thumbs) });
    THUMBS.store(on, Relaxed);
    ui::row_height(list, !on);
    put(list, LVM_SETVIEW, if on { LV_VIEW_ICON } else { LV_VIEW_DETAILS } as usize, 0);
    reload(h);
}

/// Wheel `delta` on top of the `rest` of earlier ones -> (whole notches of 120, new rest). Fine wheels and
/// touchpads send parts of a notch; turning the other way starts again from zero.
fn wheel_steps(rest: i32, delta: i32) -> (i32, i32) {
    let sum = if rest.signum() == delta.signum() { rest + delta } else { delta };
    (sum / 120, sum % 120)
}

/// Ctrl+wheel over an icon view (thumbnails, the grouped list): away from you is bigger, toward you is
/// smaller, as in Explorer. The details view ignores the wheel.
fn zoom(delta: i32) {
    static REST: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
    let (steps, rest) = wheel_steps(REST.load(Relaxed), delta);
    REST.store(rest, Relaxed);
    if steps == 0 || !ST.with_borrow(|st| st.thumbs || st.p().grouped) { return; }
    let last = THUMB_SIZES.len() as i32 - 1;
    let next = (zoom_level(thumb_px()) + steps).clamp(0, last);
    if next != zoom_level(thumb_px()) { set_thumb_size(THUMB_SIZES[next as usize]); }
}

/// The thumbnail edge moves (Ctrl+wheel, Ctrl+Shift+1..4): every pane's image list is resized, which
/// empties it, so each row asks for its picture again; the era bump drops what the workers still hold
/// of the old size. Window-wide, like the size itself: both panes and the grouped lists follow.
fn set_thumb_size(size: i32) {
    if size == thumb_px() { return; }
    THUMB_PX.store(size, Relaxed);
    let panes = if dual() { 2 } else { 1 };
    for pane in 0..panes {
        let (list, glist, himl) = ST.with_borrow(|st| (st.panes[pane].list, st.panes[pane].glist, st.panes[pane].himl));
        if himl == 0 { continue; }
        ST.with_borrow_mut(|st| {
            let p = &mut st.panes[pane];
            p.era += 1;
            set_pane_era(pane, p.era);
            for r in &mut p.rows { if !r.hdr { r.thumb = -2; } }
        });
        thumb_reset(pane); // the pending pictures of the old size are not wanted
        unsafe {
            ImageList_SetIconSize(himl as _, size, size);
            put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, himl);
            put(list, LVM_SETICONSPACING, 0, ((size as isize + 34) << 16) | (size as isize + 24));
            if !glist.is_null() { put(glist, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, himl); InvalidateRect(glist, ptr::null(), 0); }
            InvalidateRect(list, ptr::null(), 0);
        }
    }
}

/// Ctrl+Shift+1..4 pick the extra large / large / medium / small icon sizes, 6 goes back to the details
/// view (#1028). Picking a size from the details view turns the thumbnail view on at it, as Explorer does.
fn view_size_key(h: HWND, vk: u32) {
    if vk == 0x36 {
        if ST.with_borrow(|st| st.p().grouped) { toggle_grouped(h); }
        else if ST.with_borrow(|st| st.thumbs) { toggle_view(h); }
        return;
    }
    set_thumb_size([256, 96, 48, 48][vk as usize - 0x31]);
    if !ST.with_borrow(|st| st.thumbs || st.p().grouped) { toggle_view(h); }
}

/// Address box in search mode: empty, a grey hint says what typing does (a "?" in front still works, for those used to it).
fn search_focus() {
    let edit = ST.with_borrow(|st| st.edit);
    ui::set_asking(true);
    let hint = w(t!("Поиск файлов на всех дисках", "Search files on every drive", ja: "すべてのドライブのファイルを検索", pt: "Pesquisar arquivos em todas as unidades", zh: "在所有驱动器中搜索文件", es: "Buscar archivos en todas las unidades", fr: "Rechercher des fichiers sur tous les lecteurs"));
    unsafe {
        SetWindowTextW(edit, w("").as_ptr());
        SendMessageW(edit, 0x1501, 1, hint.as_ptr() as isize); // EM_SETCUEBANNER, shown while focused too
        SetFocus(edit);
    }
    ui::set_asking(true); // SetFocus ran the focus handlers; the box is still taking a search
    unsafe { InvalidateRect(ST.with_borrow(|st| st.tab), ptr::null(), 0) }; // the pill's magnifier
}

/// Address box in local quick-filter mode (`Ctrl+Shift+F` or `/ terms`): filters only the current folder in memory.
fn filter_focus() {
    let (edit, cur_filter) = ST.with_borrow(|st| (st.edit, st.p().filter.clone()));
    ui::set_asking(false);
    let prefill = if cur_filter.is_empty() { "/ ".to_string() } else { format!("/ {cur_filter}") };
    unsafe {
        SetWindowTextW(edit, w(&prefill).as_ptr());
        SetFocus(edit);
        let len = prefill.encode_utf16().count() as isize;
        SendMessageW(edit, EM_SETSEL, len as usize, len);
    }
}

/// Filters the current folder's rows in memory without touching disk or the rust-search service. The syntax
/// (`ext:`, `size:`, `dm:`, `file:`/`folder:`, globs, `!term`) is `filters`'s.
fn apply_local_filter(h: HWND, query: &str) {
    let q = query.trim();
    if q.is_empty() {
        return clear_local_filter(h);
    }
    let parsed = filters::Query::parse(q);
    let (list, n) = ST.with_borrow_mut(|st| {
        let f = st.focus;
        let p = st.pm();
        let base = p.all_rows.get_or_insert_with(|| p.rows.clone()).clone();
        let today = today_ticks();
        let filtered: Vec<Row> = base
            .into_iter()
            .filter(|r| !r.hdr && parsed.matches(today, &r.name, r.size, r.time, r.dir, false))
            .collect();
        p.filter = q.to_string();
        p.set_rows(filtered);
        set_pane_era(f, p.era);
        (p.list, p.rows.len())
    });
    put(list, LVM_DELETEALLITEMS, 0, 0);
    put(list, LVM_SETITEMCOUNT, n, 0);
    unsafe { ui::status_dirty(h) };
}

fn clear_local_filter(h: HWND) {
    let restored = ST.with_borrow_mut(|st| {
        let f = st.focus;
        let base = st.pm().all_rows.take()?;
        st.pm().filter.clear();
        st.pm().set_rows(base);
        set_pane_era(f, st.p().era);
        Some((st.p().list, st.edit, st.p().dir.clone(), st.p().rows.len()))
    });
    if let Some((list, edit, dir, n)) = restored {
        unsafe { SetWindowTextW(edit, w(&dir.to_string_lossy()).as_ptr()) };
        put(list, LVM_DELETEALLITEMS, 0, 0);
        put(list, LVM_SETITEMCOUNT, n, 0);
        unsafe { ui::status_dirty(h) };
    }
}

mod wall;
mod sh;
mod desk;
mod desk_cards; // the desktop's cards: windows of their own above the icons (clock, calendar, resources), their layout and menu

/// Trace of the icon drags (%TEMP%\rx-drag.log), to find out where one stops working. Cheap: a few lines per drag.
fn drag_log(s: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("rx-drag.log");
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{s}"); }
}

/// Ctrl+Backspace in an edit box (it arrives as WM_CHAR 0x7F): deletes back to the start of the previous word.
unsafe fn delete_word(h: HWND) {
    unsafe {
        let (mut a, mut b) = (0u32, 0u32);
        SendMessageW(h, EM_GETSEL, &mut a as *mut u32 as usize, &mut b as *mut u32 as isize);
        if a == b {
            let n = GetWindowTextLengthW(h) as usize;
            let mut buf = vec![0u16; n + 1];
            GetWindowTextW(h, buf.as_mut_ptr(), n as i32 + 1);
            let mut i = a as usize;
            while i > 0 && buf[i - 1] == b' ' as u16 { i -= 1; }
            while i > 0 && buf[i - 1] != b' ' as u16 { i -= 1; }
            SendMessageW(h, EM_SETSEL, i, a as isize);
        }
        SendMessageW(h, EM_REPLACESEL, 1, w("").as_ptr() as isize);
    }
}

/// Rename box subclass: Ctrl+Backspace plus layered-desktop refresh while typing.
unsafe extern "system" fn label_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { label_body(h, m, wp, lp) }))
        .unwrap_or_else(|_| unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(LABEL_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp) })
}

unsafe fn label_body(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_CHAR && wp == 0x7F {
            delete_word(h);
            if desk() { desk_alpha::request_render(ST.with_borrow(|st| st.p().list)); }
            return 0;
        }
        let r = CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(LABEL_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp);
        if desk() && matches!(m, WM_CHAR | WM_KEYDOWN | WM_KEYUP | WM_PASTE | WM_CUT) { desk_alpha::request_render(ST.with_borrow(|st| st.p().list)); }
        r
    }
}

/// Address bar subclass: Enter / Esc go to the main window, everything else is the normal edit control.
unsafe extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { edit_body(h, m, wp, lp) }))
        .unwrap_or_else(|_| unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(EDIT_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp) })
}

unsafe fn edit_body(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if matches!(wp, 13 | 27) && matches!(m, WM_KEYDOWN | WM_CHAR) {
            if m == WM_KEYDOWN { PostMessageW(GetAncestor(h, GA_ROOT), WM_GO, wp, 0); }
            return 0; // WM_CHAR swallowed so there is no beep
        }
        if m == WM_CHAR && wp == 0x7F { delete_word(h); return 0; }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(EDIT_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp)
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Same net as desk_list_sub: a TLS panic unwinding out of this extern fn aborts the process, and both the
    // file-manager windows and the desktop run through here. The hook has logged the backtrace; catching keeps
    // the window alive.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { dispatch(h, m, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(h, m, wp, lp) })
}

unsafe fn dispatch(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_GETOBJECT {
            let r = winrust_common::uia::handle_getobject(h, wp, lp);
            if r != 0 {
                return r;
            }
        }
        if !desk() && m != WM_NULL && m == pins::changed_msg() {
            if wp != h as usize { ui::nav_refresh_pins(); }
            return 0;
        }
        if !desk() && m == WM_ACTIVATE && (wp & 0xffff) != WA_INACTIVE as usize {
            ui::nav_refresh_pins();
        }
        // Explorer can run without topbar. Desktop labels have a separate Windows font.
        let style_changed = m == winrust_common::style::msg()
            || (m == WM_SETTINGCHANGE && (wp == SPI_SETNONCLIENTMETRICS as usize || (desk() && wp == SPI_SETICONTITLELOGFONT as usize)));
        let windows_changed = (m == WM_THEMECHANGED || (m == WM_SETTINGCHANGE && wp == 0))
            && winrust_common::style::refresh_windows_look();
        if style_changed || windows_changed {
            // the topbar switched the WinRust style or UI font: take it now (the desktop's list keeps its see-through colours)
            if style_changed { winrust_common::style::reload(); }
            if desk() { desk_alpha::clear_label_cache(); InvalidateRect(h, ptr::null(), 1); } else { ui::restyle(h); winrust_common::icons::apply(h, 1); }
            return 0;
        }
        match m {
            WM_CREATE => {
                ui::set_dpi(GetDpiForWindow(h));
                let inst = GetModuleHandleW(ptr::null());
                // desktop mode has no tab bar / address bar: the null handles are harmless to every SendMessage below
                let (mut tab, mut edit) = (0 as HWND, 0 as HWND);
                if !desk() {
                    ui::dark_title(h);
                    // the chrome (tabs, toolbar, address pill) is one painted window; the address box is a real edit inside its pill
                    tab = CreateWindowExW(0, w("RxChrome").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
                    ui::nav_init(CreateWindowExW(0, w("RxNav").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, h, 0 as _, inst, ptr::null()));
                    edit = CreateWindowExW(0, w("EDIT").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32, 0, 0, 0, 0, tab, 0 as _, inst, ptr::null());
                    EDIT_OLD.store(SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize), std::sync::atomic::Ordering::Relaxed);
                }
                let _ = ICON_TX.set(start_icons(h as isize)); // rows' own icons are read off the UI thread (cold folders)
                let (list, himl0) = if desk() {
                    let view = LVS_ICON | WS_CLIPCHILDREN;
                    let list = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | view | LVS_EDITLABELS | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
                    put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
                    let mut fi: SHFILEINFOW = std::mem::zeroed();
                    let il = SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
                    put(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, il as isize);
                    (list, 0)
                } else {
                    make_list(h, edit) // columns, styles, the thumbnail list and the drop target come with it
                };
                if desk() {
                    SetWindowTheme(list, w("Explorer").as_ptr(), ptr::null()); // modern translucent selection instead of classic solid blue
                    apply_icon_size(list);
                    // transparent background (the desktop paints it) and shadowed labels, readable on light wallpapers too
                    let ex = LVS_EX_TRANSPARENTBKGND | 0x0080_0000; // LVS_EX_TRANSPARENTSHADOWTEXT
                    put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
                    for msg in [LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR] { put(list, msg, 0, CLR_NONE); }
                    put(list, LVM_SETTEXTCOLOR, 0, 0x00FF_FFFF);
                    desk_alpha::attach(list);
                    reload_wall();
                    // like explorer's desktop: wallpaper apps look for a SHELLDLL_DefView under Progman.
                    // Layered, so wallpaper_input can make it a nearly transparent hit surface over web wallpapers (#1319)
                    CreateWindowExW(WS_EX_LAYERED, w("SHELLDLL_DefView").as_ptr(), ptr::null(), WS_CHILD, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
                    watch_desktop(h as isize);
                    SetTimer(h, 7, 2000, None); // live wallpaper on / off (desk::check_live)
                } else {
                    SetTimer(h, 11, 1500, None); // refresh_if_changed
                    MAIN_HW.store(h as isize, Relaxed);
                    let _ = DIM_TX.set(start_dims(h as isize));
                    spawn_bg(thumbs_worker);
                    spawn_bg(thumbs_worker); // two decoders: one hung picture cannot stall the other's queue
                    spawn_bg(thumbs_cache::prune);
                }
                ST.with_borrow_mut(|st| { st.pm().list = list; st.pm().himl = himl0; st.tab = tab; st.edit = edit; st.pm().tabs = vec![Tab::new(PathBuf::new())]; });
                AddClipboardFormatListener(h); // cut / copy cues follow the clipboard (#681)
                if !desk() { ui::place_edit(tab); }
                if desk() { let _ = sh::register_drop(list as _, h as isize); } // the file-manager panes register inside make_list
                if !desk() { let _ = sh::register_drop(ui::nav_window() as _, h as isize); } // drops onto the left pane's folders
                if !desk() { let _ = sh::register_tab_drop(tab as _, h as isize); } // files dropped onto a tab go to its folder
                if desk() && icons_hidden() { ShowWindow(list, SW_HIDE); }
                // live wallpaper: the list is see-through (colour key), so over empty desktop OLE finds the wallpaper window under it,
                // and walks up from there to the desktop window: it must accept the drop too
                if desk() { let _ = sh::register_drop(h as _, h as isize); }
                let (start, pick) = if desk() { (sh::desktop_dirs().into_iter().next().unwrap_or_default(), None) } else { window_target() };
                if netpaths::is_unc(&start) {
                    let reselect = pick.map(|n| start.join(n)).into_iter().collect();
                    netpaths::open_with(h, start, netpaths::How { reselect, ..Default::default() }); // a server's shares or a share: its file is selected once its rows are there
                } else {
                    load(h, start);
                    // the list is still 0x0 here, so scrolling to the row now is lost: select it once the window is shown and sized
                    if let Some(name) = pick { PostMessageW(h, WM_SELECT, Box::into_raw(Box::new(name)) as usize, 0); }
                }
                if !desk() && dual_marker().exists() { dual_on(h); } // the mode survives the restart
                if desk() {
                    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos};
                    let mut dirs: Vec<PathBuf> = [&FOLDERID_Desktop, &FOLDERID_Downloads, &FOLDERID_Documents, &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos].iter().filter_map(|id| sh::known_dir(id)).collect();
                    dirs.extend(pins::load(&[]));
                    shellwin::register_resident(&dirs);
                } else {
                    shellwin::navigated(&cur_dir());
                    shellwin::register(h as isize);
                }
                0
            }
            WM_DPICHANGED => {
                let old = ui::sc(96) as isize;
                let dpi = (wp & 0xFFFF) as isize;
                if dpi == 0 || dpi == old { return 0; }
                let list = ST.with_borrow(|st| st.p().list);
                ui::set_dpi(dpi as u32);
                if desk() {
                    // The desktop spans the virtual screen, independently of the suggested window rectangle.
                    apply_icon_size(list);
                    place_desk_list(list);
                    InvalidateRect(list, ptr::null(), 1);
                } else {
                    let widths = [0, 1, 2, 3].map(|i| put(list, LVM_GETCOLUMNWIDTH, i, 0));
                    ui::restyle(h);
                    let r = &*(lp as *const RECT);
                    SetWindowPos(h, ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                    let mut client = RECT::default();
                    GetClientRect(h, &mut client);
                    ui::layout_children(client.right, client.bottom);
                    // Layout normally fills the Name column; across a DPI change, scale the user's actual widths instead.
                    for (i, width) in widths.into_iter().enumerate() {
                        put(list, LVM_SETCOLUMNWIDTH, i, (width * dpi + old / 2) / old);
                    }
                }
                0
            }
            // the bar came, went or changed size (it sets the work area), or the screen changed: the icon list follows
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE if desk() => {
                if m == WM_DISPLAYCHANGE {
                    reload_wall(); // monitors came, went or changed resolution: each one gets its picture again
                    let (vx, vy, vw, vh) = virt();
                    SetWindowPos(h, HWND_BOTTOM, vx, vy, vw, vh, SWP_NOACTIVATE); // WM_SIZE lays out
                    desk_alpha::invalidate_wallpaper(ST.with_borrow(|st| st.p().list));
                    InvalidateRect(h, ptr::null(), 1);
                } else if wp == SPI_SETDESKWALLPAPER as usize {
                    follow_wallpaper(h);
                } else if wp == SPI_SETWORKAREA as usize {
                    place_desk_list(ST.with_borrow(|st| st.p().list));
                }
                0
            }
            // mouse buttons 4 / 5 (and keyboard media keys) arrive as APPCOMMAND_BROWSER_BACKWARD / _FORWARD
            0x0319 if !desk() && matches!((lp >> 16) & 0x7FF, 1 | 2) => { nav(h, (lp >> 16) & 0x7FF == 1); 1 }
            // the list reports its button downs here: middle click on a folder row opens it in a new tab
            WM_PARENTNOTIFY if !desk() && (wp & 0xFFFF) as u32 == WM_MBUTTONDOWN => {
                let list = ST.with_borrow(|st| st.p().list);
                let mut pt: POINT = std::mem::zeroed();
                GetCursorPos(&mut pt);
                if WindowFromPoint(pt) == list {
                    ScreenToClient(list, &mut pt);
                    let mut ht: LVHITTESTINFO = std::mem::zeroed();
                    ht.pt = pt;
                    let i = put(list, LVM_SUBITEMHITTEST, 0, &mut ht as *mut _ as isize);
                    let dir = ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.p().rows.get(i)).filter(|r| r.dir && !r.hdr).map(|r| st.p().dir.join(&r.name)));
                    if let Some(d) = dir { tab_open(d); }
                }
                0
            }
            WM_SIZE => {
                let list = ST.with_borrow(|st| st.p().list);
                let (cw, ch) = ((lp & 0xFFFF) as i32, ((lp >> 16) & 0xFFFF) as i32);
                if desk() {
                    place_desk_list(list);
                    desk::size_workerw(cw, ch);
                    desk::check_live(h, list);
                } else {
                    ui::layout_children(cw, ch);
                    InvalidateRect(h, ptr::null(), 0);
                }
                0
            }
            // the dual-pane divider: grab it, drag it, remember it (panes.txt on release)
            WM_LBUTTONDOWN if !desk() && !SPLIT_DRAG.load(Relaxed) && dual()
                && (x_of(lp) - ui::divider_x().unwrap_or(ui::sc(-99))).abs() <= ui::sc(4) => {
                SetCapture(h);
                SPLIT_DRAG.store(true, Relaxed);
                0
            }
            WM_MOUSEMOVE if !desk() && SPLIT_DRAG.load(Relaxed) => {
                let x = x_of(lp);
                let mut cr: RECT = std::mem::zeroed();
                GetClientRect(h, &mut cr);
                let nw = if cr.right > ui::sc(760) { ui::nav_w() } else { 0 };
                ST.with_borrow_mut(|st| {
                    // split_widths clamps to the panes' minimum, so a wild drag can never fold one away
                    if let Some((lw, _)) = ui::split_widths(cr.right - nw, ui::sc(ui::PANE_MIN), x - nw) { st.split = lw + nw; }
                });
                ui::relayout(h);
                InvalidateRect(h, ptr::null(), 1);
                0
            }
            WM_LBUTTONUP if !desk() && SPLIT_DRAG.load(Relaxed) => {
                SPLIT_DRAG.store(false, Relaxed);
                ReleaseCapture();
                write_split();
                ui::status_dirty(h);
                0
            }
            WM_SETCURSOR if !desk() && dual() && (lp & 0xFFFF) == HTCLIENT as isize => {
                let mut pt: POINT = std::mem::zeroed();
                let pos = GetMessagePos();
                (pt.x, pt.y) = ((pos & 0xFFFF) as u16 as i32, ((pos >> 16) & 0xFFFF) as u16 as i32);
                ScreenToClient(h, &mut pt);
                if ui::divider_x().is_some_and(|x| (pt.x - x).abs() <= ui::sc(4)) {
                    let cur = LoadCursorW(ptr::null_mut(), IDC_SIZEWE);
                    if !cur.is_null() { SetCursor(cur); }
                    return 1;
                }
                DefWindowProcW(h, m, wp, lp)
            }
            WM_PAINT if !desk() => { ui::paint_status(h); ui::paint_divider(h); 0 }
            WM_COPYDATA if !desk() => {
                let c = &*(lp as *const windows_sys::Win32::System::DataExchange::COPYDATASTRUCT);
                if c.dwData != TAB_MAGIC || c.lpData.is_null() { return 0; }
                let s: Vec<u16> = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize).chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
                // later: a slow folder must not hold up the sender
                PostMessageW(h, WM_TAB, Box::into_raw(Box::new(String::from_utf16_lossy(&s))) as usize, 0);
                1
            }
            WM_TAB => {
                let s = Box::from_raw(wp as *mut String);
                if let Some((dir, name)) = parse_tab(s.strip_suffix('\0').unwrap_or(&s)) {
                    tab_new();
                    if netpaths::is_unc(&dir) {
                        let reselect = name.map(|n| dir.join(n)).into_iter().collect();
                        netpaths::open_with(h, dir, netpaths::How { reselect, ..Default::default() }); // its file is selected once its rows are there
                    } else {
                        load(h, dir);
                        if let Some(n) = name { select_row(&n); }
                    }
                    if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
                    SetForegroundWindow(h);
                }
                0
            }
            WM_DESTHUMB => {
                let res = *Box::from_raw(wp as *mut desk_thumbs::ThumbResult);
                let list = ST.with_borrow(|st| st.p().list);
                desk_thumbs::on_result(list, res);
                0
            }
            WM_DIMS => {
                let (pane, era, id, _text) = *Box::from_raw(wp as *mut (usize, u32, u32, String)); // the text sits in the cache
                if era == era_of(pane) {
                    let (list, row) = ST.with_borrow(|st| (st.panes[pane].list, st.panes[pane].position(id)));
                    put(list, LVM_REDRAWITEMS, row, row as isize);
                }
                0
            }
            ui::WM_UI => {
                match wp {
                    1 => { let n = ST.with_borrow(|st| st.p().tabs.len()); if (lp as usize) < n { tab_select(h, lp as usize); } }
                    2 => tab_close_at(h, lp as usize),
                    3 => tab_new(),
                    4 => nav(h, true),
                    5 => nav(h, false),
                    6 => { if let Some(p) = up_target(&cur_dir()) { netpaths::open_path(h, p) } }
                    7 => { ui::nav_refresh(); reload(h) }
                    8 => toggle_view(h),
                    9 => search_focus(),
                    10..=14 => {
                        let (list, dir, paths) = selected();
                        match wp {
                            10 | 11 if !paths.is_empty() => match real_paths(&paths) { Ok(p) => { let _ = sh::clip_set(h, &p, wp == 10 && !in_zip()); } Err(e) => warn(h, &e) },
                            12 if !this_pc(&dir) => { paste(h, &dir); reload(h); }
                            13 if !this_pc(&dir) && !in_zip() => {
                                let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                                if i >= 0 { SetFocus(list); put(list, LVM_EDITLABELW, i as usize, 0); }
                            }
                            14 if !paths.is_empty() => { delete_selection(h, &paths, &dir, false); reload(h); } // works inside a .zip now too
                            _ => {}
                        }
                    }
                    20 if ui::nav_path(lp as usize).is_some_and(|p| p.as_os_str() == ui::MAPDRIVE) => {
                        // the dialog is the shell's wizard and stays open as long as the user likes: on a worker, then refresh the pane
                        let hw = h as usize; // HWND is not Send
                        std::thread::spawn(move || {
                            netpaths::map_drive_dialog(hw as HWND);
                            PostMessageW(hw as HWND, ui::WM_UI, 7, 0);
                        });
                    }
                    20 => { if let Some(p) = ui::nav_path(lp as usize) { if is_bin(&p) { activate(h, p, true); } else { netpaths::open_path(h, p); } } } // a folder in the left pane
                    23 => bg_menu(h, None), // the folder menu: a long list leaves no empty spot to right-click (#320)
                    21 => { if let Some(p) = ui::crumb_path(lp as usize) { netpaths::open_path(h, p); } } // a part of the path in the address pill
                    _ => {}
                }
                0
            }
            // WM_DEVICECHANGE: a drive came or went (device tree changed, arrival, removal): debounce so bus resets don't stall (#186)
            0x0219 if !desk() && matches!(wp, 0x0007 | 0x8000 | 0x8004) => { SetTimer(h, 9, 400, None); 1 }
            WM_ERASEBKGND if desk() && desk::erase(wp as _, h) => 1,
            WM_WINDOWPOSCHANGING if desk() => { // the desktop never rises above other windows
                let wp = &mut *(lp as *mut WINDOWPOS);
                wp.hwndInsertAfter = HWND_BOTTOM;
                wp.flags |= SWP_NOACTIVATE;
                0
            }
            WM_DRAWITEM | WM_MEASUREITEM if menu::message(h, m, lp) => 1,
            WM_INITMENUPOPUP => {
                let result = sh::menu_msg(m, wp, lp);
                if menu::themed_shell_active() { menu::init_shell_popup(wp as HMENU); }
                result.unwrap_or_else(|| DefWindowProcW(h, m, wp, lp))
            }
            WM_MENUCHAR if menu::themed_shell_active() => sh::menu_msg(m, wp, lp).filter(|&r| r != 0)
                .or_else(|| menu::menu_char(lp as HMENU, wp as u16))
                .unwrap_or_else(|| DefWindowProcW(h, m, wp, lp)),
            WM_DRAWITEM | WM_MEASUREITEM => sh::menu_msg(m, wp, lp)
                .unwrap_or_else(|| DefWindowProcW(h, m, wp, lp)),
            WM_NOTIFY => {
                let nm = &*(lp as *const NMHDR);
                let list = ST.with_borrow(|st| st.p().list); // the virtual list: its rows are painted by hand
                let al = ST.with_borrow(|st| st.p().al()); // the list that has the floor (the glist in the grouped view)
                match nm.code {
                    NM_CUSTOMDRAW if nm.hwndFrom == list && !desk() => return ui::list_draw(lp), // the rows are painted by hand
                    // a click into the other pane moves the focus (toolbar, address bar, menus follow)
                    NM_SETFOCUS if !desk() => {
                        if let Some(i) = ST.with_borrow(|st| st.pane_of(nm.hwndFrom)) { switch_focus(h, i); }
                        return 0;
                    }
                    LVN_ITEMCHANGED | LVN_ODSTATECHANGED => { ui::status_dirty(h); if desk() { desk_alpha::request_render(list); } }
                    // typing a letter jumps to the next row that starts with it (#81): a virtual list asks us to search
                    LVN_ODFINDITEMW if nm.hwndFrom == list => {
                        let f = &*(lp as *const NMLVFINDITEMW);
                        if f.lvfi.flags & (LVFI_STRING | LVFI_PARTIAL) == 0 || f.lvfi.psz.is_null() { return -1; }
                        let mut n = 0;
                        while *f.lvfi.psz.add(n) != 0 { n += 1; }
                        let q = String::from_utf16_lossy(std::slice::from_raw_parts(f.lvfi.psz, n)).to_lowercase();
                        return ST.with_borrow(|st| {
                            let len = st.p().rows.len();
                            let start = usize::try_from(f.iStart).unwrap_or(0);
                            let drives = this_pc(&st.p().dir) && !ui::searching();
                            (0..len).map(|k| (start + k) % len).find(|&i| {
                                let row = &st.p().rows[i];
                                !row.hdr && (row.name.to_lowercase().starts_with(&q)
                                    || (drives && ui::drive_text(&row.name, 0).to_lowercase().starts_with(&q)))
                            }).map_or(-1, |i| i as isize)
                        });
                    }
                    LVN_GETDISPINFOW => {
                        let it = &mut (*(lp as *mut NMLVDISPINFOW)).item;
                        // a request that arrives while ST is borrowed is skipped; the list repaints later.
                        // routed by the asking control: the unfocused pane paints while the focused one owns ST's cursor
                        ST.with(|c| {
                            let Ok(mut st) = c.try_borrow_mut() else { return };
                            let pane = st.pane_of(nm.hwndFrom).unwrap_or(st.focus);
                            let drives = this_pc(&st.panes[pane].dir) && !ui::searching();
                            let thumbs = st.thumbs || st.panes[pane].grouped; // the grouped list asks for its icons too
                            let Some(i) = usize::try_from(it.iItem).ok() else { return };
                            let crate::Pane { dir, rows, era, .. } = &mut st.panes[pane];
                            let era = *era;
                            let Some(r) = rows.get_mut(i) else { return };
                            if it.mask & LVIF_TEXT != 0 && it.cchTextMax > 0 {
                                let s = if drives { if it.iSubItem > 3 { String::new() } else { ui::drive_text(&r.name, it.iSubItem) } } // a drive has no Dimensions cell
                                    else if r.hdr { if it.iSubItem == 0 { r.name[1..].to_string() } else { String::new() } }
                                    else { match it.iSubItem { 0 => shown_name(&r.name, desk()), 1 => date_text(r.time), 2 => type_text(&r.name, r.dir), 4 => dims_for(pane, era, r.id, dir, &r.name), _ if r.dir && r.size == 0 => String::new(), _ => size_text(r.size) } };
                                let u: Vec<u16> = s.encode_utf16().take(it.cchTextMax as usize - 1).collect();
                                ptr::copy_nonoverlapping(u.as_ptr(), it.pszText, u.len());
                                *it.pszText.add(u.len()) = 0;
                            }
                            if r.hdr { if it.mask & LVIF_IMAGE != 0 { it.iImage = I_IMAGENONE; } return; }
                            if it.mask & LVIF_IMAGE != 0 && thumbs && !drives {
                                if r.thumb == -2 {
                                    r.thumb = -1;
                                    thumb_want(pane, era, r.id, dir.join(&r.name));
                                }
                                it.iImage = if r.thumb >= 0 { r.thumb } else { I_IMAGENONE };
                            } else if it.mask & LVIF_IMAGE != 0 {
                                let ic = row_icon(r, dir, pane, era); // hdr rows return before this branch
                                it.iImage = if desk() { desktop_icon(ic) } else { ic };
                            }
                        });
                    }
                    LVN_ODCACHEHINT => {
                        // the list is about to paint a range (a scroll): the thumbnail wanted set becomes
                        // exactly those rows (+ margin) and requests that scrolled away are dropped, not decoded
                        let c = &*(lp as *const NMLVCACHEHINT);
                        let hit = ST.with_borrow(|st| st.pane_of(nm.hwndFrom).map(|pane| (pane, st.panes[pane].era, st.thumbs)));
                        if let Some((pane, era, true)) = hit {
                            thumb_visible(pane, era, usize::try_from(c.iFrom.max(0)).unwrap_or(0), usize::try_from(c.iTo.max(0)).unwrap_or(0));
                        }
                    }
                    LVN_ODFINDITEMW if nm.hwndFrom == list => {
                        // typing a name in the list selects the matching row (#130); -1 = no match, the selection stays
                        let f = &*(lp as *const NMLVFINDITEMW);
                        if f.lvfi.flags & LVFI_STRING == 0 || f.lvfi.psz.is_null() { return -1; }
                        let mut n = 0;
                        while *f.lvfi.psz.add(n) != 0 { n += 1; }
                        let typed = String::from_utf16_lossy(std::slice::from_raw_parts(f.lvfi.psz, n));
                        let start = usize::try_from(f.iStart).unwrap_or(0);
                        let hit = ST.with(|c| c.try_borrow().ok().and_then(|st| {
                            find_row(st.p().rows.len(), start, &typed, |i| st.p().rows.get(i).filter(|r| !r.hdr).map(|r| shown_name(&r.name, desk())))
                        }));
                        return hit.map_or(-1, |i| i as LRESULT);
                    }
                    LVN_ITEMACTIVATE => {
                        let a = &*(lp as *const NMITEMACTIVATE);
                        // single-click mode: Ctrl / Shift clicks (2 | 4) only extend the selection
                        if !desk() && a.uKeyFlags & 6 != 0 && single_click() { return 0; }
                        let i = a.iItem;
                        let hit = ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.p().rows.get(i)).filter(|r| !r.hdr).map(|r| (st.p().dir.join(&r.name), r.dir)));
                        if let Some((p, is_dir)) = hit { activate(h, p, is_dir); }
                    }
                    // a double click on empty space (a single one in single-click mode) goes up one folder, like QTTabBar
                    // (#139); not on the desktop
                    NM_CLICK | NM_DBLCLK if nm.hwndFrom == al && !desk() && (*(lp as *const NMITEMACTIVATE)).iItem < 0 && (nm.code == NM_CLICK) == single_click() => {
                        PostMessageW(h, WM_NAV, 4, 0);
                    }
                    NM_DBLCLK if nm.hwndFrom == list && desk() && (*(lp as *const NMITEMACTIVATE)).iItem < 0 => {
                        set_icons_hidden(!icons_hidden()); // double-click on empty wallpaper hides the icons
                    }
                    NM_RCLICK if nm.hwndFrom == al && !desk() => {
                        if showing_drives() {
                            let i = (*(lp as *const NMITEMACTIVATE)).iItem as isize;
                            if let Some(drive) = drive_at(i) {
                                let menu = CreatePopupMenu();
                                menu::item(menu, 1, "\u{E838}", t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기"), false);
                                menu::item(menu, 2, "\u{E946}", t!("Свойства", "Properties", ja: "プロパティ", pt: "Propriedades", zh: "属性", es: "Propiedades", de: "Eigenschaften", fr: "Propriétés", tr: "Özellikler", tw: "內容"), false);
                                match menu::track(h, menu) { 1 => load(h, drive), 2 => properties(&drive), _ => {} }
                            } else { bg_menu(h, None); }
                            return 1;
                        }
                        let (_, dir, paths) = selected();
                        if !paths.is_empty() {
                            let mut at = (*(lp as *const NMITEMACTIVATE)).ptAction;
                            windows_sys::Win32::Graphics::Gdi::ClientToScreen(list, &mut at);
                            item_menu(h, &dir, &paths, Some(at));
                        } else { bg_menu(h, None); }
                        return 1; // else WM_CONTEXTMENU opens a second menu (#262)
                    }
                    LVN_COLUMNCLICK => {
                        if showing_drives() || (*(lp as *const NMLISTVIEW)).iSubItem == 4 { return 0; } // volumes stay in drive-letter order; dimensions do not sort
                        let c = (*(lp as *const NMLISTVIEW)).iSubItem as usize;
                        let asc = if SORT_COL.load(Relaxed) == c { !SORT_ASC.load(Relaxed) } else { true };
                        SORT_COL.store(c, Relaxed);
                        SORT_ASC.store(asc, Relaxed);
                        resort(list, c, asc);
                        if !ui::searching() {
                            let dir = ST.with_borrow(|st| st.pane_of(list).map(|i| st.panes[i].dir.clone()));
                            if let Some(d) = dir { folderview::record(&folderview::file(), &d, folderview::View { col: c, asc }); } // the folder remembers
                        }
                    }
                    LVN_BEGINDRAG => {
                        let (_, _, paths) = selected();
                        let paths = match real_paths(&paths) { Ok(p) => p, Err(e) => { warn(h, &e); return 0; } }; // out of a zip: real files first
                        drag_log(&format!("BEGINDRAG desk={} selected={}", desk(), paths.len()));
                        if desk() && paths.is_empty() { // only the Recycle Bin: no file for OLE (#261)
                            let p = (*(lp as *const NMLISTVIEW)).ptAction;
                            desk::drag_start((p.x, p.y));
                            desk::drag_icon(h, list);
                        }
                        if !paths.is_empty() {
                            if desk() { let p = (*(lp as *const NMLISTVIEW)).ptAction; desk::drag_start((p.x, p.y)); }
                            let drag_bmp = if desk() {
                                let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                                let sys = ST.with_borrow_mut(|st| {
                                    let dir = st.p().dir.clone();
                                    let r = st.pm().rows.get_mut(usize::try_from(i).ok()?)?;
                                    if r.icon < 0 { r.icon = icon_of(&dir.join(&r.name), r.dir); }
                                    Some(r.icon)
                                }).unwrap_or(-1);
                                let px = ui::sc((32 * desktop_scale() as i32 + 50) / 100).max(1);
                                (sys >= 0).then(|| desk_icons::make_drag_hbitmap(sys, px, paths.len()))
                            } else { None };
                            let r = sh::drag(h, list as _, &paths, drag_bmp);
                            drag_log(&format!("drag finished: {r:?}"));
                            // dropped on the desktop itself: the icons were moved (or went into a folder icon), no reload needed
                            let handled = desk() && desk::drag_end(h, list);
                            drag_log(&format!("moved on the desktop: {handled}"));
                            if !handled { reload(h); }
                        }
                    }
                    LVN_KEYDOWN => {
                        let vk = (*(lp as *const NMLVKEYDOWN)).wVKey as u32;
                        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                        let shift = GetKeyState(0x10) < 0; // VK_SHIFT
                        if desk() && matches!(vk, 0x08 | 0x46 | 0x4D | 0x54 | 0x57 | 0x09 | 0x4C | 0x73) { return 0; } // browsing keys make no sense on the desktop
                        let (list, dir, paths) = selected();
                        match vk {
                            0x5A if ctrl => undo::undo_last(h), // Ctrl+Z: undo the trail of file operations (pastes, moves)
                            0x59 if ctrl => undo::redo_last(h), // Ctrl+Y
                            0x08 => if let Some(p) = up_target(&dir) { netpaths::open_path(h, p) },
                            0x1B if jobs::busy() => { jobs::cancel(); return 0; } // Esc stops packing / unpacking
                            0x1B if ERASE_TOTAL.load(Relaxed) > ERASE_DONE.load(Relaxed) => { ERASE_CANCEL.store(true, Relaxed); return 0; } // and a parallel erase
                            0x1B if ui::searching() => { SEARCH_SEQ.fetch_add(1, Relaxed); } // Esc cancels a hanging search
                            0x1B if !desk() && ST.with_borrow(|st| !st.p().filter.is_empty()) => { clear_local_filter(h); return 0; }
                            0x2E if !paths.is_empty() => delete_selection(h, &paths, &dir, shift),
                            // Space: QuickLook — photoview shows the picture (its viewer navigates the folder with
                            // Left/Right, Esc or Space closes). Only a folder opens with the default app, a picture always with the viewer.
                            0x20 if !desk() => if let Some(p) = paths.first().filter(|p| p.is_file() || p.is_dir()) {
                                if p.is_file() {
                                    let pv = winrust_common::program_files().join(r"photoview\photoview.exe");
                                    let beside = std::env::current_exe().ok().map(|e| e.with_file_name("photoview.exe"));
                                    if let Some(exe) = if pv.is_file() { Some(pv) } else { beside.filter(|x| x.is_file()) } {
                                        let _ = std::process::Command::new(exe).arg(p).spawn();
                                        return 0;
                                    }
                                }
                                activate(h, p.clone(), false);
                            },
                            0x71 if !this_pc(&dir) && !in_zip() => {
                                if paths.len() >= 2 {
                                    run_batch_rename(h, &paths);
                                    return 0;
                                }
                                let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                                if i >= 0 { put(list, LVM_EDITLABELW, i as usize, 0); }
                                return 0; // a reload would close the box
                            }
                            0x46 if ctrl && shift => { filter_focus(); return 0; } // Ctrl+Shift+F: quick-filter current folder
                            0x46 if ctrl => { search_focus(); return 0; } // Ctrl+F: address bar in search mode
                            0x73 | 0x4C if vk == 0x73 || ctrl => { // F4 / Ctrl+L: address bar
                                let edit = ST.with_borrow(|st| st.edit);
                                ShowWindow(edit, SW_SHOW);
                                SetFocus(edit);
                                put(edit, EM_SETSEL, 0, -1);
                                return 0;
                            }
                            0x5D if !desk() && !paths.is_empty() => item_menu(h, &dir, &paths, None),
                            0x43 if ctrl && shift => { // Ctrl+Shift+C: copy full path(s) to clipboard
                                let list_text = if paths.is_empty() {
                                    dir.to_string_lossy().into_owned()
                                } else {
                                    paths.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\r\n")
                                };
                                if extras::copy_text(h, &list_text) {
                                    let count = paths.len().max(1);
                                    extras::set_notice(tf!("Скопирован путь ({})", "Copied path ({})", ja: "パスをコピー ({})", pt: "Caminho copiado ({})", zh: "已复制路径（{} 项）", count));
                                    ui::status_dirty(h);
                                    SetTimer(h, 12, 6200, None);
                                }
                                return 0;
                            }
                            0x44 if ctrl && !paths.is_empty() && !in_zip() => { // Ctrl+D: duplicate selected items in-place
                                match extras::duplicate_items(&paths) {
                                    Ok(n) if n > 0 => {
                                        extras::set_notice(tf!("Создано копий: {}", "Duplicated {} item(s)", ja: "{} 件を複製しました", pt: "{} item(ns) duplicado(s)", zh: "已创建 {} 个副本", n));
                                        reload(h);
                                        ui::status_dirty(h);
                                        SetTimer(h, 12, 6200, None);
                                    }
                                    Ok(_) => {}
                                    Err(e) => warn(h, &e),
                                }
                                return 0;
                            }
                            0x43 | 0x58 if ctrl && !paths.is_empty() => { // from a zip: real files in the temp folder, and only a copy (nothing can be cut out of an archive)
                                match real_paths(&paths) { Ok(p) => { let _ = sh::clip_set(h, &p, vk == 0x58 && !in_zip()); } Err(e) => warn(h, &e) }
                                return 0;
                            }
                            0x41 if ctrl => { // Ctrl+A: select all (state mask LVIS_SELECTED, item -1 = every row)
                                let mut it: LVITEMW = std::mem::zeroed();
                                it.stateMask = LVIS_SELECTED;
                                it.state = LVIS_SELECTED;
                                put(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize);
                                return 0;
                            }
                            0x56 if ctrl && shift && !this_pc(&dir) => { paste_shortcuts(h, &dir); reload(h); return 0; } // Ctrl+Shift+V: paste shortcuts (#1332)
                            0x56 if ctrl && !this_pc(&dir) => paste(h, &dir),
                            // Ctrl+N: another tab, like the + button; Ctrl+Shift+N (and Ctrl+N on the desktop, which has no tabs): a new
                            // folder with its name box open, as in Explorer
                            0x4E if ctrl && !shift && !desk() && !this_pc(&dir) => tab_new(),
                            0x4E if ctrl && !this_pc(&dir) => {
                                let made = new_entry(&dir, t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹", es: "Nueva carpeta", de: "Neuer Ordner", fr: "Nouveau dossier", tr: "Yeni klasör", tw: "新增資料夾"), true);
                                reload(h);
                                rename_new(made);
                                return 0;
                            }
                            0x48 if ctrl => { SHOW_HIDDEN.fetch_xor(true, Relaxed); } // Ctrl+H: hidden files
                            0x09 if !ctrl && dual() => { switch_focus(h, ST.with_borrow(|st| st.other())); return 0; } // Tab: the other pane
                            0x42 if ctrl && !desk() => { toggle_dual(h); return 0; } // Ctrl+B: one pane <-> two
                            0x74 if dual() && !paths.is_empty() && !this_pc(&dir) => { to_other_pane(h, false); return 0; } // F5: copy across (the TC habit)
                            0x75 if dual() && !paths.is_empty() && !this_pc(&dir) => { to_other_pane(h, true); return 0; } // F6: move across
                            0x52 if ctrl => {} // Ctrl+R: reload below (F5's job when a second pane is up)
                            0x74 => if showing_drives() { ui::nav_refresh(); }, // F5: reload below
                            0x4D if ctrl => { toggle_view(h); return 0; } // Ctrl+M: details <-> thumbnails
                            0x31..=0x34 | 0x36 if ctrl && shift && !desk() && !this_pc(&dir) => { view_size_key(h, vk); return 0; } // Ctrl+Shift+1..4/6: the view sizes
                            0x47 if ctrl && shift => { toggle_grouped(h); return 0; } // Ctrl+Shift+G: the grouped icon view (the system folds the date groups)
                            0x54 if ctrl && shift => { tab_reopen(h); return 0; } // Ctrl+Shift+T: reopen closed tab
                            0x54 if ctrl => tab_new(),
                            0x09 if ctrl => {
                                let next = ST.with_borrow(|st| (st.p().active + 1) % st.p().tabs.len());
                                tab_select(h, next);
                                return 0;
                            }
                            _ => return 0,
                        }
                        reload(h);
                    }
                    LVN_BEGINLABELEDITW => {
                        if showing_drives() { return 1; }
                        let hdr = ST.with_borrow(|st| usize::try_from((*(lp as *const NMLVDISPINFOW)).item.iItem).ok().and_then(|i| st.p().rows.get(i)).is_some_and(|r| r.hdr));
                        if hdr || ST.with_borrow(|st| usize::try_from((*(lp as *const NMLVDISPINFOW)).item.iItem).ok().and_then(|i| st.p().rows.get(i)).is_some_and(|r| r.name == BIN)) { return 1; } // a heading or the Recycle Bin cannot be renamed
                        let e = SendMessageW(ST.with_borrow(|st| st.p().list), LVM_GETEDITCONTROL, 0, 0) as HWND;
                        if e != 0 as HWND { LABEL_OLD.store(SetWindowLongPtrW(e, GWLP_WNDPROC, label_proc as *const () as isize), std::sync::atomic::Ordering::Relaxed); }
                        if desk() { desk_alpha::request_render(list); }
                    }
                    LVN_ENDLABELEDITW => {
                        let it = &(*(lp as *const NMLVDISPINFOW)).item;
                        if !it.pszText.is_null() {
                            let new = wstr(it.pszText);
                            // reject separators and Windows' forbidden characters so a rename can never move the item (#683)
                            if !new.is_empty() && !has_invalid_name_chars(&new) {
                                let from = ST.with_borrow(|st| usize::try_from(it.iItem).ok().and_then(|i| st.p().rows.get(i)).map(|r| st.p().dir.join(&r.name)));
                                if let Some(from) = from {
                                    if let Some((arc, names)) = zip_names(std::slice::from_ref(&from)) {
                                        // inside a .zip: a rename is a rewrite — the entry (and everything under
                                        // it, for a folder) takes the new name, the data is copied verbatim
                                        if let Some(old) = names.into_iter().next() {
                                            let to = match old.rsplit_once('/') { Some((d, _)) => format!("{d}/{new}"), None => new.clone() };
                                            if !jobs::rewrite_zip(h as isize, arc, vec![zipx::Edit::Rename { from: old, to }]) {
                                                warn_job_busy(h);
                                            }
                                        }
                                    }
                                    // the shell reports its own clashes and "in use" boxes; a refused rename (invalid
                                    // name, denied) was silent before — now the status line says what failed
                                    else if let sh::Outcome::Failed(e) = sh::rename(h as _, &from, &keep_link_ext(&from, new)) {
                                        let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                        extras::set_notice(tf!("Не удалось переименовать «{name}»: {e}", "Could not rename \u{201C}{name}\u{201D}: {e}", ja: "「{name}」の名前を変更できませんでした: {e}", pt: "Não foi possível renomear \u{201C}{name}\u{201D}: {e}", zh: "无法重命名“{name}”：{e}", es: "No se pudo renombrar \u{201C}{name}\u{201D}: {e}", de: "\u{201E}{name}\u{201C} ließ sich nicht umbenennen: {e}", fr: "Impossible de renommer \u{00AB} {name} \u{00BB} : {e}", tr: "{name} yeniden adlanamadı: {e}", tw: "無法重新命名「{name}」：{e}"));
                                        ui::status_dirty(h);
                                        SetTimer(h, 12, 6200, None);
                                    }
                                }
                                PostMessageW(h, WM_APP, 0, 0); // reload after the edit control is gone
                            }
                        }
                        if desk() { desk_alpha::request_render(list); }
                    }
                    _ => {}
                }
                0
            }
            WM_SETFOCUS => { SetFocus(ST.with_borrow(|st| st.p().list)); 0 }
            WM_APP => { reload(h); 0 }
            WM_SELECT => { select_row(&Box::from_raw(wp as *mut String)); 0 }
            shellwin::WM_SHELL_SELECT => { shell_select(h as isize, *Box::from_raw(lp as *mut PathBuf)); 0 }
            WM_JOB => {
                let done = *Box::from_raw(wp as *mut jobs::JobDone);
                if done.invalidate_undo { undo::record_unsupported(); }
                else if let Some(undo) = done.undo { undo::record(undo); } // the finished job joins the Ctrl+Z trail
                reload(h);
                ui::status_dirty(h);
                if let Some(e) = done.err { MessageBoxW(h, w(&e).as_ptr(), w("WinRust Explorer").as_ptr(), MB_ICONWARNING); }
                drain_queued(h); // a paste that waited for this job (#985)
                0
            }
            WM_NAV => {
                match wp {
                    1 => nav(h, true),
                    2 => nav(h, false),
                    3 if showing_drives() => {
                        let list = ST.with_borrow(|s| s.p().list);
                        if let Some(drive) = drive_at(put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize)) { properties(&drive); }
                    }
                    3 => { let (_, dir, sel) = selected(); properties(&sel.first().cloned().unwrap_or(dir)); }
                    _ => if let Some(p) = up_target(&cur_dir()) { netpaths::open_path(h, p) },
                }
                0
            }
            WM_DIRSIZE => {
                let (pane, era, id, n) = *Box::from_raw(wp as *mut (usize, u32, u32, u64));
                if era == era_of(pane) {
                    let (list, i) = ST.with_borrow_mut(|st| {
                        let p = &mut st.panes[pane];
                        let i = p.position(id);
                        p.rows[i].size = n;
                        (p.list, i)
                    });
                    put(list, LVM_REDRAWITEMS, i, i as isize);
                }
                0
            }
            WM_NET => {
                let r = *Box::from_raw(wp as *mut netpaths::Reached);
                if ST.with_borrow(|st| st.panes.get(r.pane).is_some_and(|x| x.load_gen == r.seq)) { // the pane went elsewhere since: a late answer is dropped
                    NAV.store(r.how.trail, Relaxed); // a step of the back / forward trail is not recorded again
                    if r.ok { load_pane_impl(h, r.pane, r.path, r.how.reselect, r.how.restore) } else { load_failed(h, r.pane, r.path) }
                    NAV.store(false, Relaxed);
                }
                0
            }
            WM_DIR => {
                let r = *Box::from_raw(wp as *mut DirResult);
                dir_ready(h, r);
                0
            }
            WM_SEARCH => {
                let r = *Box::from_raw(wp as *mut SearchResult);
                if r.seq == SEARCH_SEQ.load(Relaxed) { search_done(h, r); } // stale: Esc or a newer query won
                0
            }
            WM_THUMB => {
                let (pane, era, id, bmp) = *Box::from_raw(wp as *mut (usize, u32, u32, isize));
                if era == era_of(pane) {
                    let (list, himl, row) = ST.with_borrow(|st| (st.panes[pane].al(), st.panes[pane].himl, st.panes[pane].position(id)));
                    let idx = ImageList_Add(himl as _, bmp as _, ptr::null_mut());
                    if idx >= 0 {
                        ST.with_borrow_mut(|st| st.panes[pane].rows[row].thumb = idx);
                        put(list, LVM_REDRAWITEMS, row, row as isize);
                    }
                }
                windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp as _);
                0
            }
            WM_ICON => {
                let (pane, era, id, idx) = *Box::from_raw(wp as *mut (usize, u32, u32, i32));
                if era == era_of(pane) {
                    // like WM_THUMB: the repaint goes out after the borrow is dropped (a nested GETDISPINFO re-enters)
                    let hit = ST.with_borrow_mut(|st| {
                        let p = &mut st.panes[pane];
                        if (id as usize) < p.positions.len() { let i = p.position(id); p.rows[i].icon = idx; Some((p.list, i)) } else { None }
                    });
                    if let Some((list, i)) = hit { put(list, LVM_REDRAWITEMS, i, i as isize); }
                }
                0
            }
            WM_GO => {
                let (edit, list) = ST.with_borrow(|st| (st.edit, st.p().list));
                if wp == 13 {
                    let mut buf = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
                    let n = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32) as usize;
                    let text = String::from_utf16_lossy(&buf[..n]);
                    if let Some(f) = text.trim().strip_prefix('/') {
                        apply_local_filter(h, f);
                        SetFocus(list);
                        return 0;
                    }
                    let text = text.trim().trim_matches('"');
                    let query = if ui::asking() { Some(text.trim_start_matches('?')) } else { text.strip_prefix('?') };
                    if let Some(q) = query {
                        if !q.trim().is_empty() { search(h, q.trim()); SetFocus(list); return 0; } // keep the query in the bar
                    } else if is_this_pc_address(text) || text.eq_ignore_ascii_case(pc_label()) {
                        load(h, THIS_PC.into());
                    } else {
                        let p = PathBuf::from(text);
                        if netpaths::unc_server(&p).is_some() || netpaths::unc_share(&p).is_some() {
                            netpaths::open_path(h, p); // \\server lists its shares, \\server\share logs on: the server and the login box wait on a worker (#23)
                        } else if p.is_dir() || zipx::split_zip(&p).is_some() {
                            load(h, p); // also a path inside a .zip
                        } else {
                            run_address_cmd(h, text, &cur_dir()); // `cmd`, `code .` … in the current folder (#1060)
                        }
                    }
                } else if wp == 27 && ST.with_borrow(|st| !st.p().filter.is_empty()) {
                    clear_local_filter(h);
                    SetFocus(list);
                    return 0;
                } else if wp == 27 && ui::searching() {
                    SEARCH_SEQ.fetch_add(1, Relaxed); // the worker's answer will not be installed
                }
                SetWindowTextW(edit, w(&address_text(&cur_dir())).as_ptr()); // also undoes a bad path / Esc
                SetFocus(list);
                0
            }
            WM_HASH => {
                let (name, res) = *Box::from_raw(wp as *mut (String, Result<String, String>));
                match res {
                    Ok(hex) => {
                        extras::copy_text(h, &hex);
                        let short = &hex[..16.min(hex.len())];
                        extras::set_notice(tf!("SHA-256 скопирован ({name}): {short}…", "SHA-256 copied ({name}): {short}…", ja: "SHA-256 をコピー ({name}): {short}…", pt: "SHA-256 copiado ({name}): {short}…", zh: "已复制 SHA-256（{name}）：{short}…"));
                    }
                    Err(e) => {
                        extras::set_notice(tf!("Ошибка SHA-256 ({name}): {e}", "SHA-256 failed ({name}): {e}", ja: "SHA-256 エラー ({name}): {e}", pt: "Erro SHA-256 ({name}): {e}", zh: "SHA-256 计算失败（{name}）：{e}"));
                    }
                }
                ui::status_dirty(h);
                SetTimer(h, 12, 6200, None);
                0
            }
            WM_TIMER if wp == 12 => {
                KillTimer(h, 12);
                ui::status_dirty(h);
                0
            }
            WM_CONTEXTMENU if desk() => {
                desk::context_menu(h, ST.with_borrow(|st| st.p().list), lp);
                0
            }
            WM_TIMER if !desk() && wp == 9 => {
                KillTimer(h, 9);
                jobs::clear_seek_cache();
                ui::nav_refresh();
                if showing_drives() { reload(h); }
                0
            }
            // double-click on empty wallpaper toggles the icons: hidden, this on the wallpaper brings them back
            WM_LBUTTONDBLCLK if desk() => { set_icons_hidden(!icons_hidden()); 0 }
            WM_DESKCHANGED => { SetTimer(h, 8, 300, None); 0 } // debounce
            WM_TIMER if !desk() && wp == 11 => { refresh_if_changed(h); 0 }
            // waits out a drag or an open name box
            WM_TIMER if desk() && wp == 8 => {
                if !desk::dragging() && put(ST.with_borrow(|st| st.p().list), LVM_GETEDITCONTROL, 0, 0) == 0 {
                    KillTimer(h, 8);
                    reload(h);
                }
                0
            }
            desk::SPAWN_WORKERW if desk() => { desk::spawn_workerw(h); 0 }
            WM_TIMER if desk() && wp == 9 => { KillTimer(h, 9); desk::check_live(h, ST.with_borrow(|st| st.p().list)); 0 }
            WM_TIMER if desk() && wp == 7 => {
                follow_wallpaper(h);
                let list = ST.with_borrow(|st| st.p().list);
                // the bar may have finished sliding in after its notification was read: follow its strip now
                let (x, y, w, hgt) = desk_list_rect();
                let (vx, vy, _, _) = virt(); // the desktop window's client px -> screen px
                let mut wr: RECT = std::mem::zeroed();
                if GetWindowRect(list, &mut wr) != 0
                    && (wr.left != x + vx || wr.top != y + vy || wr.right - wr.left != w || wr.bottom - wr.top != hgt)
                {
                    place_desk_list(list);
                }
                if set_desktop_spacing(list) { reload(h); }
                desk::check_live(h, list);
                desk::snap_when_filled(list); // a first fill flows from the virtual corner: pull it onto the primary
                if desk_cards::sync(h) { desk::relayout(list); } // the cards: made, placed, repainted; the icons dodge one that moved
                follow_bin(list);
                0
            }
            // Alt+F4 on the desktop or its icon list (Windows passes it up to us) ends up here. Like Explorer's desktop it
            // offers to shut down; DefWindowProcW would destroy the desktop, wallpaper and icons included (#189)
            WM_CLOSE if desk() => { power::ask(); 0 }
            WM_CLIPBOARDUPDATE => { PostMessageW(h, clipcue::WM_CLIPCUE, 0, 0); 0 } // the clipboard may still be busy: read it later
            clipcue::WM_CLIPCUE => { clipcue::refresh(); 0 }
            WM_DESTROY => { RemoveClipboardFormatListener(h); if !desk() { save_place(h); } shellwin::revoke(); PostQuitMessage(0); 0 }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

/// Named shell locations arrive as `::{GUID}` or `shell:...`, not file-system paths.
fn namespace_target_from(args: &[String]) -> Option<String> {
    args.iter().skip(1).find_map(|a| {
        let t = a.trim_matches('"').rsplit(',').next().unwrap_or("").to_string(); // `/e,::{...}`
        let l = t.to_lowercase();
        (l.starts_with("::{") || l.starts_with("shell:")).then_some(t)
    })
}

fn main() {
    winrust_common::crash::install("rust-explorer");
    UI_TID.store(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }, Relaxed);
    let args: Vec<String> = winrust_common::launch::args().collect();
    // dev-only: prove the instrumentation end to end — panic after install, then read %LOCALAPPDATA%\WinRust\crash\
    // (crash.log gains raw frame addresses, backtrace.log names file:line through the pdb beside the exe). Exits 101.
    if args.get(1).map(String::as_str) == Some("--panic-test") {
        panic!("--panic-test: deliberate panic so the hook's backtrace.log can be checked for file:line names");
    }
    if args.get(1).map(String::as_str) == Some("--settings") {
        if let Some(uri) = args.get(2).filter(|u| !u.trim().is_empty()) {
            winrust_common::settings::open_and_wait(uri);
        }
        return;
    }
    let ns = namespace_target_from(&args);
    let bin = args.iter().any(|a| a == "--bin")
        || ns.as_deref().is_some_and(|t| { let l = t.to_lowercase(); l.contains("645ff040-5081-101b-9f08-00aa002f954e") || l.ends_with("recyclebinfolder") });
    if let Some(t) = ns.filter(|t| !bin && !is_this_pc_address(t)) {
        // control.exe opens its own window; explorer.exe given a namespace address opens it directly (no folder verb involved)
        // Only the "open" verb of folders is ours: control.exe and explorer.exe <address> both come back here through it
        // (an endless control.exe <-> rust-explorer loop, flickering cursor). The "explore" verb still has Explorer's own
        // handler, so it shows the panel / Recycle Bin in a real Explorer window. The hop mark stops any loop that remains.
        if env::var_os("RX_NS_HOP").is_none() {
            let addr = if t.starts_with("::") { format!("shell:{t}") } else { t };
            unsafe { env::set_var("RX_NS_HOP", "1") }; // inherited by whatever the shell starts from here
            let (f, v) = (w(&addr), w("explore"));
            let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
            sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            sei.fMask = 0x0000_0100 | 0x0000_0400; // SEE_MASK_NOASYNC (we exit right after) | SEE_MASK_FLAG_NO_UI
            sei.lpVerb = v.as_ptr();
            sei.lpFile = f.as_ptr();
            sei.nShow = SW_SHOWNORMAL;
            unsafe { ShellExecuteExW(&mut sei) };
        }
        return;
    }
    let new_window = args.iter().skip(1).any(|arg| arg == "--new-window");
    if !bin && !new_window && args.get(1).map(String::as_str) != Some("--desktop") && single_marker().exists() && give_to_open_window() { return; }
    sh::init();
    if !bin { pins::import_explorer_once(&pins::known_folders()); }
    unsafe {
        // DPI awareness is declared in the manifest. The screen DPI is just the startup default.
        ui::init_scale();
        ui::gdiplus_start();
        ui::dark_mode();
        InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
        if bin { sh::init(); return recycle::run(); } // OLE: for dragging out
        let inst = GetModuleHandleW(ptr::null());
        let cls = w("RustExplorer");
        let desktop = args.get(1).map(String::as_str) == Some("--desktop");
        if desktop {
            // a Progman window of ours up before Explorer's kept a sign-in Explorer from becoming the shell (no Settings, no Win+I)
            winrust_common::settings::wait_for_explorer(std::time::Duration::from_secs(45));
        }
        // desktop without a wallpaper file shows black, not window white
        // desktop: COLOR_BACKGROUND, the user's solid colour when there is no picture, never black (#108, #111)
        let bg = if desktop { windows_sys::Win32::Graphics::Gdi::GetSysColorBrush(1) as _ } else { windows_sys::Win32::Graphics::Gdi::CreateSolidBrush(ui::pal().bg) };
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ui::proc), hInstance: inst, lpszClassName: w("RxChrome").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ui::nav_proc), hInstance: inst, lpszClassName: w("RxNav").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
        let browser = if desktop {
            DESKTOP.store(true, Relaxed);
            // the whole screen: it paints the wallpaper too; the icon list sits above the bar (desk_top / desk_bottom)
            // class "Progman" like explorer's desktop, so Wallpaper Engine & co. find it; title "rs-desktop" tells it apart
            // from explorer's ("Program Manager") for rs-shell
            let pm = w("Progman");
            // CS_DBLCLKS: double-click on empty wallpaper toggles the icons (place_desk_list's flow origin is this corner)
            RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: pm.as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk::workerw_proc), hInstance: inst, lpszClassName: w("WorkerW").as_ptr(), ..std::mem::zeroed() });
            // the desktop's cards (desk_cards): layered children above the icon list, alpha = their translucency
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk_cards::proc), hInstance: inst, lpszClassName: w("rs-card").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: inst, lpszClassName: w("SHELLDLL_DefView").as_ptr(), ..std::mem::zeroed() });
            let (vx, vy, vw, vh) = virt(); // every monitor: the wallpaper reaches the secondary ones too (#67)
            let d = CreateWindowExW(WS_EX_TOOLWINDOW, pm.as_ptr(), w("rs-desktop").as_ptr(), WS_POPUP, vx, vy, vw, vh, 0 as _, 0 as _, inst, ptr::null());
            SetWindowPos(d, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            ptr::null_mut()
        } else {
            if let Some((c, a)) = fs::read_to_string(sort_file()).ok().as_deref().and_then(parse_sort) {
                SORT_COL.store(c, Relaxed); // the order the last window had (#218)
                SORT_ASC.store(a, Relaxed);
            }
            // where it was last closed, maximized again if it was (#71); a first start gets the default size
            let win = CreateWindowExW(0, cls.as_ptr(), ptr::null(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, ui::sc(1000), ui::sc(660), 0 as _, 0 as _, inst, ptr::null());
            winrust_common::uia::attach_name(win, "WinRust Explorer");
            winrust_common::icons::apply_explorer(win);
            match saved_place() {
                // the same API that saved it: rcNormalPosition is in work-area coordinates, which CreateWindow does not use
                Some((max, r)) => {
                    let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
                    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
                    wp.showCmd = if max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL } as u32;
                    wp.rcNormalPosition = r;
                    SetWindowPlacement(win, &wp);
                }
                None => { ShowWindow(win, SW_SHOWNORMAL); }
            }
            win
        };
        let mut msg = std::mem::zeroed();
        while winrust_common::msg::next(&mut msg) {
            // Before translating or dispatching to the focused child: the list, address/search
            // edit and navigation all share this shortcut, but owned dialogs have their own root.
            if msg.message == WM_KEYDOWN && msg.wParam == b'W' as usize
                && !browser.is_null() && GetAncestor(msg.hwnd, GA_ROOT) == browser && IsWindowEnabled(browser) != 0
                && GetKeyState(VK_CONTROL as i32) < 0
                && [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().all(|vk| GetKeyState(vk as i32) >= 0)
            {
                if msg.lParam & (1 << 30) == 0 { tab_close(browser); } // only the first key-down, never auto-repeat
                continue;
            }
            // ` opens Terminal in the folder shown (#655); WM_CHAR already accounts for Shift and the layout, edit boxes are left alone
            if msg.message == WM_CHAR && msg.wParam == b'`' as usize && !msg.hwnd.is_null() && IsWindowEnabled(browser) != 0 {
                let list = ST.with_borrow(|st| st.p().al());
                let root = GetAncestor(list, GA_ROOT);
                let dir = cur_dir();
                if (msg.hwnd == list || desk() && msg.hwnd == root) && dir.is_absolute() && !this_pc(&dir) && !sh::is_portable(&dir) {
                    if msg.lParam & (1 << 30) == 0 { open_term(&dir); } // once per press
                    continue;
                }
            }
            if desk() && desk::context_key(&msg) { continue; }
            // Alt+Left / Right / Up / Enter arrive as WM_SYSKEYDOWN at the list, which never reports them: handle them here
            if msg.message == WM_SYSKEYDOWN && !desk() {
                let act = match msg.wParam { 0x25 => 1, 0x27 => 2, 0x0D => 3, 0x26 => 4, _ => 0 };
                if act != 0 { PostMessageW(GetAncestor(msg.hwnd, GA_ROOT), WM_NAV, act, 0); continue; }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}


#[cfg(test)]
mod tests {
    #[test]
    fn a_renamed_shortcut_stays_a_shortcut() {
        let f = |from: &str, new: &str| super::keep_link_ext(std::path::Path::new(from), new.into());
        assert_eq!(f(r"C:\d\a.lnk", "new"), "new.lnk");
        assert_eq!(f(r"C:\d\a.LNK", "new.lnk"), "new.lnk");
        assert_eq!(f(r"C:\d\a.url", "v1.2"), "v1.2.url");
        assert_eq!(f(r"C:\d\a.txt", "b"), "b");
    }

    #[test]
    fn splits_bare_commands_and_rejects_paths_and_urls() {
        assert_eq!(super::split_address_cmd("cmd"), Some(("cmd", "")));
        assert_eq!(super::split_address_cmd("  code .  "), Some(("code", ".")));
        assert_eq!(super::split_address_cmd("wt -d ."), Some(("wt", "-d .")));
        assert_eq!(super::split_address_cmd(""), None);
        assert_eq!(super::split_address_cmd("https://example.com"), None);
        assert_eq!(super::split_address_cmd("ms-settings:display"), None);
        assert_eq!(super::split_address_cmd(r"C:\missing\folder"), None);
        assert_eq!(super::split_address_cmd(r"\\server\share"), None);
    }

    #[test]
    fn start_args_selects_files_and_folders_from_any_explorer_syntax() {
        let parse = |items: &[&str]| super::parse_start_target(items.iter().map(|s| s.to_string()));
        assert_eq!(
            parse(&["/select,C:\\Users\\Alice\\file.txt"]),
            (PathBuf::from("C:\\Users\\Alice"), Some("file.txt".into()))
        );
        assert_eq!(
            parse(&["/select", "C:\\Users\\Alice\\My Folder"]),
            (PathBuf::from("C:\\Users\\Alice"), Some("My Folder".into()))
        );
        assert_eq!(
            parse(&["/n", "/select,\"D:\\Media\\clip.mp4\""]),
            (PathBuf::from("D:\\Media"), Some("clip.mp4".into()))
        );
        assert_eq!(
            parse(&["/e,/select,D:\\Projects\\WinRust\\"]),
            (PathBuf::from("D:\\Projects"), Some("WinRust".into()))
        );
        assert_eq!(
            parse(&["--select=C:\\Program", "Files\\App\\app.exe"]),
            (PathBuf::from("C:\\Program Files\\App"), Some("app.exe".into()))
        );
        assert_eq!(parse(&["D:\\Folder\\"]), (PathBuf::from("D:\\Folder"), None));
        assert_eq!(parse(&["C:\\"]), (PathBuf::from("C:\\"), None));
    }

    #[test]
    fn new_window_keeps_the_default_folder_and_file_selection() {
        use std::path::PathBuf;
        let parse = |args: &[&str]| super::parse_start_target(args.iter().map(|a| (*a).to_string()));
        assert_eq!(parse(&["--new-window"]), (PathBuf::from(r"C:\"), None));
        assert_eq!(parse(&[r"D:\my folder", "--new-window"]), (PathBuf::from(r"D:\my folder"), None));
        assert_eq!(parse(&["--select", "Cargo.toml", "--new-window"]),
            (PathBuf::new(), Some("Cargo.toml".into())));
    }
    #[test]
    fn a_tab_request_names_the_folder_and_the_file() {
        assert_eq!(super::parse_tab("C:\\a\0b.txt"), Some(("C:\\a".into(), Some("b.txt".into()))));
        assert_eq!(super::parse_tab("C:\\a\0"), Some(("C:\\a".into(), None)));
        assert_eq!(super::parse_tab("\0b"), None);
        assert_eq!(super::parse_tab("junk"), None);
    }

    #[test]
    fn desktop_grid_reaches_the_bottom_row() {
        let cy = super::desktop_row_spacing(1038, 82);
        assert_eq!(cy, 79);
        assert_eq!(1038 / cy, 13);
        assert_eq!(super::desktop_row_spacing(120, 96), 96); // do not squeeze short views excessively
    }

    #[test]
    fn desktop_icons_render_in_a_custom_size_list() {
        unsafe {
            let _ = super::InitCommonControlsEx(&super::INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<super::INITCOMMONCONTROLSEX>() as u32,
                dwICC: super::ICC_LISTVIEW_CLASSES,
            });
            let list = super::ImageList_Create(27, 27, super::ILC_COLOR32 | super::ILC_MASK, 1, 1);
            assert_ne!(list, 0);
            super::DESK_IL.set(list as isize);
            let index = super::desktop_icon(0);
            assert!(index >= 0);
            let icon = super::ImageList_GetIcon(list, index, super::ILD_NORMAL);
            assert!(!icon.is_null());
            super::DestroyIcon(icon);
            super::ImageList_Destroy(list);
            super::DESK_IL.set(0);
        }
    }

    #[test]
    fn desktop_follows_the_bars_current_edge() {
        use winrust_common::style::{Side, Style};
        let top = super::RECT { left: 0, top: 0, right: 1920, bottom: 34 };
        let bottom = super::RECT { left: 0, top: 1046, right: 1920, bottom: 1080 };
        assert_eq!(super::bar_strips(Side::Top, Style::Normal, false, top, 1080), (34, 0));
        assert_eq!(super::bar_strips(Side::Bottom, Style::Normal, false, bottom, 1080), (0, 34));
        assert_eq!(super::bar_strips(Side::Bottom, Style::Tiling, false, top, 1080), (34, 0));
        assert_eq!(super::bar_strips(Side::Top, Style::Normal, true, top, 1080), (0, 0));
    }

    #[test]
    fn a_bar_still_sliding_in_falls_back_to_the_work_area() {
        // at start place() sets the work area before the bar slides in, so its rect still reads off screen
        assert_eq!(super::bar_strip_or_work((0, 0), (48, 0)), (48, 0));
        assert_eq!(super::bar_strip_or_work((0, 0), (0, 40)), (0, 40));
        // once the bar is on its edge its rect is the truth, even if the work area is stale
        assert_eq!(super::bar_strip_or_work((48, 0), (0, 0)), (48, 0));
        assert_eq!(super::bar_strip_or_work((0, 40), (48, 0)), (0, 40));
        // no bar strip and no work-area strip: genuinely none
        assert_eq!(super::bar_strip_or_work((0, 0), (0, 0)), (0, 0));
    }

    #[test]
    fn typing_a_name_finds_the_row_not_the_first_one() {
        let rows = [None, Some("Apps"), Some("Documentos"), Some("docs.txt"), None, Some("Música"), Some("zip")];
        let at = |i: usize| rows[i].map(str::to_string);
        let find = |start, typed| super::find_row(rows.len(), start, typed, at);
        assert_eq!(find(0, "z"), Some(6)); // used to land on row 0
        assert_eq!(find(0, "DOC"), Some(2)); // case is ignored
        assert_eq!(find(3, "doc"), Some(3)); // the search starts at the given row ...
        assert_eq!(find(4, "doc"), Some(2)); // ... and wraps round to the top
        assert_eq!(find(0, "mú"), Some(5)); // accents are plain characters
        assert_eq!(find(0, "x"), None); // no match: the selection stays
        assert_eq!(find(0, ""), None);
        assert_eq!(find(99, "a"), Some(1)); // a stale start row is clamped
        assert_eq!(super::find_row(0, 0, "a", |_| None), None);
    }

    #[test]
    fn window_place_parses_and_rejects_junk() {
        let (max, r) = super::parse_place("max 10 20 1010 680").unwrap();
        assert!(max);
        assert_eq!((r.left, r.top, r.right, r.bottom), (10, 20, 1010, 680));
        assert!(!super::parse_place("normal -1900 5 -900 700").unwrap().0); // a monitor left of the primary
        assert!(super::parse_place("max 0 0 50 50").is_none()); // collapsed
        assert!(super::parse_place("max 0 0 800").is_none());
        assert!(super::parse_place("big 0 0 800 600").is_none());
        assert!(super::parse_place("").is_none());
        assert_eq!(super::parse_sort("1 0\n"), Some((1, false)));
        assert_eq!(super::parse_sort("3 1"), Some((3, true)));
        assert!(super::parse_sort("9 1").is_none() && super::parse_sort("").is_none());
    }

    #[test]
    fn a_zip_opens_like_a_folder_and_gives_real_files() {
        let d = std::env::temp_dir().join(format!("rx-zipview-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("f.txt"), "hello").unwrap();
        let z = d.join("a.zip");
        let mut w = zipx::Writer::new(fs::File::create(&z).unwrap());
        w.add_prepared(zipx::prepare("inner/f.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.add_prepared(zipx::prepare("top.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.finish().unwrap();
        let names = |dir: &PathBuf| rows_of(dir, 0, true).unwrap().into_iter().map(|r| format!("{}{}", r.name, if r.dir { "/" } else { "" })).collect::<Vec<_>>();
        assert_eq!(names(&z), ["inner/", "top.txt"]); // folders first
        assert_eq!(names(&z.join("inner")), ["f.txt"]);
        assert!(rows_of(&d.join("nothing.zip"), 0, true).is_none());
        let paths = [z.join("inner").join("f.txt"), z.join("top.txt")];
        let real = real_paths(&paths).unwrap();
        assert!(real.iter().all(|p| p.is_file() && fs::read_to_string(p).unwrap() == "hello"), "{real:?}");
        assert_eq!(real_paths(&[d.join("f.txt")]).unwrap(), [d.join("f.txt")], "ordinary files stay as they are");
        assert!(zip_names(&[z.join("top.txt"), d.join("f.txt")]).is_none(), "mixed selections are not archive selections");
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(real[0].parent().unwrap());
    }

    /// By hand (needs the real shell): `cargo test -p rust-explorer system_zip -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn system_zip_is_not_in_the_menu() {
        sh::init();
        let f = std::env::temp_dir().join("rx-menu-dump.txt");
        std::fs::write(&f, "x").unwrap();
        let menu = sh::menu_dump(std::slice::from_ref(&f));
        let _ = std::fs::remove_file(f);
        println!("{}", menu.join("
"));
        assert!(menu.iter().any(|l| l.contains("Se&nd to") || l.contains("Send to") || l.contains("&Delete") || l.contains("Delete")), "the menu is there");
        if let Some(n) = sh::system_zip_name() { assert!(!menu.iter().any(|l| l.trim().starts_with(&n)), "{n} should be gone"); }
    }

    use super::*;

    fn r(name: &str, dir: bool, size: u64, time: u64) -> Row { Row { name: name.into(), dir, size, time, id: 0, icon: -1, thumb: -2 , hdr: false } }
    fn names(v: &[Row]) -> Vec<&str> { v.iter().map(|r| r.name.as_str()).collect() }

    /// A folder name full of what cmd and PowerShell treat as code: both consoles must land in it and run nothing else.
    #[test]
    fn admin_consoles_take_any_folder_name_literally() {
        use std::os::windows::process::CommandExt;
        assert_eq!(ps_cd("a’b'c"), "Set-Location -LiteralPath 'a’’b''c'"); // the console output below is ASCII only
        // the long form: CI's temp folder is a short name (RUNNER~1), which PowerShell prints expanded
        let tmp = fs::canonicalize(env::temp_dir()).unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let d = PathBuf::from(tmp).join(format!("rx {} a&b'c;d%PATH%e (f)^g!h$i`j", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let sys = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
        let ds = d.to_string_lossy().into_owned();
        let out = std::process::Command::new(sys.join("cmd.exe")).raw_arg(format!("{} && cd", cmd_args(&ds))).stdin(std::process::Stdio::null()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).lines().find(|l| !l.trim().is_empty()).map(str::trim), Some(ds.as_str()));
        let out = std::process::Command::new(sys.join(r"WindowsPowerShell\v1.0\powershell.exe"))
            .raw_arg(format!("-NoProfile -Command \"{}; (Get-Location).Path\"", ps_cd(&ds)))
            .stdin(std::process::Stdio::null()).output().unwrap();
        let _ = fs::remove_dir(&d);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), ds);
        assert!(!console_dir(Path::new(r"Portable devices\Phone")) && !console_dir(&d.join(super::BIN)));
    }

    #[test]
    fn desktop_rows_show_file_names_without_shortcut_extensions() {
        assert_eq!(shown_name(r"C:\Users\Public\Desktop\Steam.lnk", true), "Steam");
        assert_eq!(shown_name("Notes.txt", true), "Notes.txt");
        assert_eq!(shown_name(super::BIN, true), "Корзина");
        assert_eq!(shown_name(r"C:\x\Game.URL", true), "Game");
        assert_eq!(shown_name("Legacy.pif", true), "Legacy");
        assert_eq!(shown_name(r"C:\x\Steam.lnk", false), r"C:\x\Steam.lnk");
    }

    #[test]
    fn sorting_keeps_selected_files_focus_and_shift_anchor() {
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
            let list = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_POPUP | LVS_REPORT | LVS_OWNERDATA,
                0, 0, 400, 300, ptr::null_mut(), ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
            assert!(!list.is_null());
            ST.with_borrow_mut(|st| {
                st.pm().list = list;
                st.pm().set_rows(vec![r(r"C:\one\a.txt", false, 2, 0), r(r"D:\two\a.txt", false, 1, 0), r("b.txt", false, 3, 0)]);
                st.pm().rows[0].thumb = 7;
            });
            put(list, LVM_SETITEMCOUNT, 3, 0);
            let mut it: LVITEMW = std::mem::zeroed();
            it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
            it.state = LVIS_SELECTED;
            put(list, LVM_SETITEMSTATE, 0, &it as *const _ as isize);
            it.state |= LVIS_FOCUSED;
            put(list, LVM_SETITEMSTATE, 1, &it as *const _ as isize);
            put(list, LVM_SETSELECTIONMARK, 0, 0);
            let before = selected().2;
            assert_eq!(before.len(), 2);
            resort(list, 3, false);
            assert_eq!(selected().2, before);
            assert_eq!(put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize), 2);
            assert_eq!(put(list, LVM_GETSELECTIONMARK, 0, 0), 1);
            ST.with_borrow(|st| assert_eq!(st.p().rows[1].thumb, 7));

            // A pending folder size follows its ID through a sort that removes a date header.
            ST.with_borrow_mut(|st| {
                let mut header = r("Today", false, 0, 0);
                header.hdr = true;
                st.pm().set_rows(vec![header, r("A", true, 0, 0), r("B", true, 0, 0)]);
                assert_eq!(st.p().positions.len(), 2);
            });
            let era = ST.with_borrow(|st| st.p().era);
            resort(list, 0, false);
            assert_eq!(put(list, LVM_GETITEMCOUNT, 0, 0), 2);
            let post_size = |size: u64| {
                let result = Box::new((0usize, era, 0u32, size));
                proc(list, WM_DIRSIZE, Box::into_raw(result) as usize, 0);
            };
            post_size(123);
            ST.with_borrow(|st| {
                assert_eq!(names(&st.p().rows), ["B", "A"]);
                assert_eq!((st.p().rows[0].size, st.p().rows[1].size), (0, 123));
            });
            ST.with_borrow_mut(|st| st.pm().set_rows(vec![r("Other", true, 0, 0)]));
            post_size(456);
            ST.with_borrow(|st| assert_eq!(st.p().rows[0].size, 0));
            DestroyWindow(list);
        }
    }

    #[test]
    #[ignore]
    fn bench_sort_50k_rows() {
        use std::time::{Duration, Instant};
        for col in [0, 2, 3, 1] {
            let mut times = [Duration::ZERO; 7];
            for elapsed in &mut times {
                let mut rows: Vec<_> = (0..50_000u64).map(|i| {
                    let n = i * 7919 % 50_000;
                    let ext = ["txt", "pdf", "JPG", "zip"][n as usize % 4];
                    r(&format!("Report_文档_{n}.{ext}"), i % 17 == 0, n % 128, n)
                }).collect();
                let start = Instant::now();
                sort_rows(&mut rows, col, true);
                *elapsed = start.elapsed();
                std::hint::black_box(&rows);
            }
            times.sort_unstable();
            eprintln!("50k rows, column {col}, median {:?}", times[3]);
        }
    }

    #[test]
    fn folders_first_then_by_the_chosen_column() {
        let mut v = vec![r("b.txt", false, 5, 1), r("A", true, 0, 2), r("a.txt", false, 9, 3)];
        sort_rows(&mut v, 0, true);
        assert_eq!(names(&v), ["A", "a.txt", "b.txt"]);
        sort_rows(&mut v, 3, false); // biggest first, the folder still on top
        assert_eq!(names(&v), ["A", "a.txt", "b.txt"]);
        sort_rows(&mut v, 1, true); // oldest first
        assert_eq!(names(&v), ["A", "b.txt", "a.txt"]);
    }

    #[test]
    fn descending_columns_keep_name_ties_ascending_and_stable() {
        for col in [1, 2, 3] {
            let mut v = vec![r("报告.TXT", false, 7, 8), r(r"D:\z\A.txt", false, 7, 8), r(r"C:\a\a.txt", false, 7, 8)];
            sort_rows(&mut v, col, false);
            assert_eq!(names(&v), [r"D:\z\A.txt", r"C:\a\a.txt", "报告.TXT"]);
        }
    }

    #[test]
    fn search_hit_paths_sort_by_file_name() {
        let mut v = vec![r("C:\\z\\b.txt", false, 1, 1), r("D:\\a\\a.txt", false, 1, 1)];
        sort_rows(&mut v, 0, true);
        assert_eq!(names(&v), ["D:\\a\\a.txt", "C:\\z\\b.txt"]);
    }

    #[test]
    fn history_goes_back_and_forward_and_a_new_visit_drops_the_forward_trail() {
        let mut h = Hist::default();
        for p in ["a", "b", "c"] { h.visit(p.into()); }
        assert_eq!(h.back(), Some("b".into()));
        assert_eq!(h.back(), Some("a".into()));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward(), Some("b".into()));
        h.visit("x".into()); // from b: c is no longer ahead
        assert_eq!(h.forward(), None);
        assert_eq!(h.back(), Some("b".into()));
        h.visit("x".into()); h.visit("x".into()); // same folder twice is one step
        assert_eq!(h.v.len(), 3);
    }

    #[test]
    fn type_and_size_read_like_explorers() {
        // the tests run in Russian (lang!() in a test build), like Explorer's own Type column
        assert_eq!(type_text("x", true), "Папка с файлами");
        assert_eq!(type_text("a.txt", false), "Файл TXT");
        assert_eq!(type_text("C:\\d\\b.tar.gz", false), "Файл GZ");
        assert_eq!(type_text(".gitignore", false), "Файл"); // a dot file has no extension
        assert_eq!(type_text("Makefile", false), "Файл");
        assert_eq!(size_text(1), "1 KB");
        assert_eq!(size_text(2048), "2 KB");
        assert_eq!(size_text(5 << 20), "5.0 MB");
        assert_eq!(size_text(3 << 30), "3.00 GB");
    }

    #[test]
    fn dates_are_formatted_and_zero_is_blank() {
        assert_eq!(date_text(0), "");
        let t = date_text(132_000_000_000_000_000); // some day in 2019, local time zone
        assert!(t.len() == 16 && t.starts_with("20"), "{t}");
    }
}

#[cfg(test)]
mod search_tests {
    #[test]
    fn local_search_finds_names_below_the_folder() {
        let d = std::env::temp_dir().join(format!("rx-search-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join(r"sub\deep")).unwrap();
        for f in [r"Report.txt", r"sub\notes.md", r"sub\deep\REPORT-2.pdf"] { std::fs::write(d.join(f), "x").unwrap(); }
        let (rows, cut, flipped) = super::local_search(&d, "report");
        let (wrong, _, was_flipped) = super::local_search(&d, "кузщке"); // "report" typed in the Russian layout
        let mut names: Vec<String> = rows.iter().map(|r| std::path::Path::new(&r.name).file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(names, ["REPORT-2.pdf", "Report.txt"]); // any case, any depth, absolute paths
        assert!(!cut && !flipped);
        assert!(was_flipped && wrong.len() == 2);
    }

    #[test]
    fn layout_flip_both_ways() {
        assert_eq!(super::flip_layout("сфкпщ"), "cargo");
        assert_eq!(super::flip_layout("ljrevtyns"), "документы");
        assert_eq!(super::flip_layout("Ыфму"), "Save");
    }
}

#[cfg(test)]
mod folder_change_tests {
    #[test]
    fn a_new_file_moves_the_folders_time() {
        let d = std::env::temp_dir().join(format!("winrust-changed-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let before = super::changed_at(&d);
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(d.join("new.txt"), "x").unwrap();
        let after = super::changed_at(&d);
        let _ = std::fs::remove_dir_all(&d);
        assert_ne!(before, after);
    }
}

#[cfg(test)]
mod zoom_tests {
    use super::wheel_steps;
    use super::{THUMB_SIZES, zoom_level};

    #[test]
    fn fine_wheels_accumulate_into_notches_and_reverse_starts_anew() {
        assert_eq!(wheel_steps(0, 120), (1, 0));
        assert_eq!(wheel_steps(80, 60), (1, 20)); // a touchpad's parts of a notch add up
        assert_eq!(wheel_steps(20, -60), (0, -60)); // the other way: from zero again
        assert_eq!(wheel_steps(-60, -120), (-1, -60)); // and the reverse parts accumulate too
        assert_eq!(wheel_steps(0, 40), (0, 40)); // less than a notch: nothing to do yet
    }

    #[test]
    fn zoom_level_sits_on_the_smallest_step_that_fits() {
        assert_eq!(zoom_level(48), 0);
        assert_eq!(zoom_level(96), 3); // the default edge
        assert_eq!(zoom_level(97), 4); // a step's inside counts as that step
        assert_eq!(zoom_level(1000), THUMB_SIZES.len() as i32 - 1); // above the table: the top step
    }
}
