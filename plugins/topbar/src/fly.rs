// Own flyouts instead of the stock Windows ones: Start (search + all apps + lock/sleep), Wi-Fi, volume, battery
// (+ brightness), calendar. One popup window; what it shows depends on `Kind`.
use super::*;
mod bt; // the Bluetooth panel: the radio, paired devices and their connect / disconnect (#768)
use bt::*;
mod geom;
use geom::*;
mod paint;
use paint::*;
mod reads; // the flyouts' coalesced background reads (quick settings, Wi-Fi, brightness, Bluetooth), pure
use reads::ReadSlot;
mod wndproc;
use wndproc::*;
#[cfg(test)]
mod fly_tests;
use std::collections::{HashMap, HashSet, VecDeque};
use std::thread;
use std::sync::{
    Condvar, Mutex, OnceLock,
    atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering::{Acquire, Relaxed, Release}},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Quick,
    Wifi,
    Bt,
    Cal,
    Start,
    Menu, // right-click menu of the bar
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    VolSlide,
    Outputs,
    BrightSlide,
    Mute,
    WifiSwitch,
    WifiScan, // look for networks again
    Tile(u8),
    WifiMore,
    BtMore,   // the Bluetooth tile's corner button: the paired-devices panel
    BtSwitch, // the Bluetooth panel's switch
    BtScan,   // the Bluetooth panel's refresh button
    BtDev(usize),
    BtOff(usize), // the connected device's Disconnect button (shown on hover)
    Net(usize),
    NetOff(usize), // Disconnect of network i (shown on the connected row's hover)
    Ctx(u8), // an item of the Wi-Fi panel's right-click menu
    Settings(&'static str),
    Menu(u8),
    MenuClose(u8), // the × of a closable menu row
    CalPrev,
    CalNext,
    CalToday,
    CalDay(i32), // a day of the shown month: the reminders below are for it
    RemInput,
    RemAdd,
    RemDel(usize), // the picked day's reminder, by row
    Note(u32), // dismiss this notification
    NoteOpen(u32), // read it in full (#339)
    NoteClear,
    NoteGroup(u32), // fold / unfold an app group, by the app's stable key
    NoteClearApp(u32), // every notification of that app
    App(usize), // index into the filtered list
    Power(u8),  // 0 lock, 1 sleep (restart and shut down were removed)
    Media(u8),  // quick settings' player: 0 previous, 1 play / pause, 2 next
    Keyboard,   // the on-screen keyboard button in the Start search field
    Store,      // the mod store banner, always at the top of Start
}

/// Start's banner: the mod store lives in the search card (rs-launcher), opened on its "mods" page (hotkey id 3).
unsafe fn open_store() -> bool {
    let h = FindWindowW(wide("rs_launcher").as_ptr(), null());
    if h.is_null() {
        return false;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(h, &mut pid);
    AllowSetForegroundWindow(pid); // the card must take the keyboard
    PostMessageW(h, WM_HOTKEY, 3, 0);
    true
}

/// The touch keyboard (TabTip), else the classic on-screen keyboard. Windows opens it by itself only for the Explorer shell.
pub fn touch_keyboard() {
    let tip = std::env::var_os("CommonProgramFiles").map(|p| std::path::PathBuf::from(p).join(r"microsoft shared\ink\TabTip.exe"));
    let exe = tip.filter(|p| p.is_file()).unwrap_or_else(|| "osk.exe".into());
    let _ = std::process::Command::new(exe).spawn();
}

struct Net {
    ssid: String, // the label shown: unique per SSID, see ssid_label
    raw: Vec<u8>, // the SSID bytes themselves: identity, and what a new profile's SSID block needs
    q: i32,
    secure: bool,
    profile: Option<String>,
    connected: bool,
    auth: i32,
    g: windows_sys::core::GUID, // the adapter that sees it
}

/// The adapter to disconnect for the Disconnect action on network `i`: only that network's adapter,
/// never every Wi-Fi adapter (a second adapter may carry another connection, #1335).
fn disconnect_target(nets: &[Net], i: usize) -> Option<windows_sys::core::GUID> {
    nets.get(i).map(|n| n.g)
}

struct Conn {
    ssid: String,
    raw: Vec<u8>,
    auth: i32,
    q: i32,
    rx: u32, // Mbps
    tx: u32,
    phy: &'static str,
}

/// Hex of an SSID's bytes, as a WLAN profile's `<SSID><hex>` wants it.
fn ssid_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

/// The row label and profile key of an SSID. Plain UTF-8 normally; an SSID that is not valid UTF-8 carries its bytes
/// in brackets, so two different networks that both decode to the same replacement character never share one row or
/// one profile name (#1338).
fn ssid_label(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => format!("{} [{}]", String::from_utf8_lossy(b), ssid_hex(b)),
    }
}

fn auth_name(a: i32) -> &'static str {
    match a {
        1 => t!("Открытая", "Open", ja: "オープン", pt: "Aberta", zh: "开放", es: "Abrir", de: "Offen", tr: "Aç", tw: "開放"),
        2 => "WEP",
        3 => "WPA",
        4 => "WPA‑Personal",
        6 => "WPA2",
        7 => "WPA2‑Personal",
        8 => "WPA3",
        9 => "WPA3‑Personal",
        _ => t!("Защищено", "Secured", ja: "保護あり", pt: "Protegida", zh: "已加密", es: "Protegida", de: "Gesichert", fr: "Sécurisé", tr: "Güvenli", tw: "已加密"),
    }
}

fn phy_name(t: i32) -> &'static str {
    match t {
        7 => "Wi‑Fi 4",
        8 => "Wi‑Fi 5",
        10 => "Wi‑Fi 6",
        11 => "Wi‑Fi 7",
        4..=6 => "802.11a/b/g",
        _ => "Wi‑Fi",
    }
}

#[derive(Clone)]
struct AppEntry {
    name: String,
    lower: String,
    initials: String,
    pinyin: Vec<(String, String)>, // (full pinyin, initials) per reading of a name with Han characters: 音乐 -> yinle/yl, yinyue/yy
    path: Vec<u16>,
    path_str: String,
    is_store: bool,
    is_group: bool,
    loose: bool,
}

/// Pinyin search keys of a name with Han characters: (full pinyin, initials) per reading of every polyphonic character.
/// Empty when the name has no Han characters at all, so other names keep matching by their own letters only (#969).
fn pinyin_keys(name: &str) -> Vec<(String, String)> {
    use pinyin::ToPinyinMulti;
    const MAX: usize = 32; // readings multiply: a sane ceiling for names with many polyphonic characters
    let mut han = false;
    let mut keys: Vec<(String, String)> = vec![(String::new(), String::new())];
    for c in name.chars() {
        let parts: Vec<(String, String)> = if let Some(multi) = c.to_pinyin_multi() {
            han = true;
            let mut v: Vec<(String, String)> = Vec::new();
            for p in multi {
                let plain = p.plain();
                let full = plain.to_string();
                let first = plain.chars().next().map(String::from).unwrap_or_default();
                if !v.iter().any(|x| x.0 == full) {
                    v.push((full, first));
                }
            }
            v
        } else if c.is_ascii_alphanumeric() {
            let lower = c.to_ascii_lowercase().to_string();
            vec![(lower.clone(), lower)]
        } else {
            continue;
        };
        let mut next = Vec::with_capacity((keys.len() * parts.len()).min(MAX));
        'outer: for (full, ini) in &keys {
            for (f, i) in &parts {
                if next.len() >= MAX {
                    break 'outer;
                }
                next.push((format!("{full}{f}"), format!("{ini}{i}")));
            }
        }
        keys = next;
    }
    if han { keys } else { Vec::new() }
}

impl AppEntry {
    fn new(name: String, path: Vec<u16>, loose: bool) -> Self {
        let lower = name.to_lowercase();
        let initials: String = lower.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect();
        let pinyin = pinyin_keys(&name);
        let path_str = wstr(&path);
        let is_store = path_str.starts_with("shell:");
        let is_group = path_str.starts_with(GROUP);
        Self { name, lower, initials, pinyin, path, path_str, is_store, is_group, loose }
    }
}

static APPS: Mutex<Vec<AppEntry>> = Mutex::new(Vec::new()); // Start menu shortcuts + precomputed search keys
static APPS_GEN: AtomicU64 = AtomicU64::new(0);
pub(crate) static APP_NAMES: Mutex<Option<(HashMap<String, String>, HashMap<String, String>)>> = Mutex::new(None); // the dock's labels: names by store app id (exe targets are not resolved here)
static LAST_APPS_LOAD: AtomicU64 = AtomicU64::new(0);
static APPS_LOADING: AtomicBool = AtomicBool::new(false);
static START_HW: AtomicIsize = AtomicIsize::new(0); // current open Start HWND for background worker notifications
static ICON_PX_ATOM: AtomicI32 = AtomicI32::new(24);
pub static PREVIEW: AtomicBool = AtomicBool::new(false); // `--preview`: stays open without focus
const READS_READY: u32 = WM_APP + 1;
const WIFI_CHANGED: u32 = WM_APP + 2;
const BRIGHTNESS_CHANGED: u32 = WM_APP + 3;
const BT_CHANGED: u32 = WM_APP + 5;
static READ_TARGET: AtomicIsize = AtomicIsize::new(0);
static BT_NOTE: Mutex<Option<String>> = Mutex::new(None); // a connect/disconnect that found no driver filter: why
const ROWS: usize = 10;
const WM_APP_ICON: u32 = WM_APP + 20;
const WM_APP_APPS: u32 = WM_APP + 21;
const ICON_CACHE_CAP: usize = 256;

struct IconQueue {
    fifo: VecDeque<(Vec<u16>, i32)>,
    queued: HashSet<Vec<u16>>,
}

static ICON_WORK: OnceLock<(Mutex<IconQueue>, Condvar)> = OnceLock::new();
static ICON_DONE: Mutex<Vec<(Vec<u16>, isize)>> = Mutex::new(Vec::new());
static ICON_POSTED: AtomicBool = AtomicBool::new(false);

fn icon_worker() -> &'static (Mutex<IconQueue>, Condvar) {
    ICON_WORK.get_or_init(|| {
        let pair = (Mutex::new(IconQueue { fifo: VecDeque::new(), queued: HashSet::new() }), Condvar::new());
        std::thread::spawn(|| unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let (lock, cvar) = ICON_WORK.get().unwrap();
            loop {
                let item = {
                    let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while q.fifo.is_empty() {
                        q = cvar.wait(q).unwrap_or_else(|e| e.into_inner());
                    }
                    let it = q.fifo.pop_front().unwrap_or_default();
                    q.queued.remove(&it.0);
                    it
                };
                // one bad shortcut must not kill the only icon worker (it would never be re-spawned): the hook
                // logs the panic to crash.log, the loop goes on with the next icon
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let ic = lnk_icon_at(&item.0, item.1);
                    ICON_DONE.lock().unwrap_or_else(|e| e.into_inner()).push((item.0, ic as isize));
                    let hw = START_HW.load(Relaxed);
                    if hw != 0 && !ICON_POSTED.swap(true, Release) {
                        PostMessageW(hw as HWND, WM_APP_ICON, 0, 0);
                    }
                }));
            }
        });
        pair
    })
}

fn enqueue_icon(path: Vec<u16>, px: i32) {
    let (lock, cvar) = icon_worker();
    let mut q = lock.lock().unwrap();
    if q.queued.insert(path.clone()) {
        q.fifo.push_back((path, px));
        cvar.notify_one();
    }
}

/// Clears cached Start icons (e.g. when the user changes icon size) so they reload at the new size.
pub unsafe fn clear_icons() {
    ICONS.with_borrow_mut(|m| {
        for (_, ic) in m.drain() {
            if !ic.is_null() {
                DestroyIcon(ic);
            }
        }
    });
    for (_, ic) in ICON_DONE.lock().unwrap().drain(..) {
        if ic != 0 {
            DestroyIcon(ic as HICON);
        }
    }
}
/// The app list starts under the store banner, or in its place (#352).
fn list_y() -> i32 { if crate::opt(crate::Opt::NoStore) != 0 { 66 } else { 128 } }
/// Start's height below its app list: the gap and the power buttons.
const START_FOOT: i32 = 112;
/// Start's height in logical px: 640, less when that does not fit next to the bar. On 1600x1200 at 175 % (or a bigger
/// scale) the panel began above the top of the screen and the search field was gone (#474). Never under three rows.
fn start_h() -> i32 {
    let room = (unsafe { pop_room() } as f32 / SCALE.get()) as i32;
    room.min(640).max(list_y() + 40 * 3 + START_FOOT)
}
/// App rows that fit in Start.
fn start_rows() -> usize {
    rows_in(start_h(), list_y())
}
fn rows_in(h: i32, top: i32) -> usize {
    ((h - top - START_FOOT) / 40).clamp(0, ROWS as i32) as usize
}

thread_local! {
    static FLY: Cell<Option<Kind>> = const { Cell::new(None) };
    static FH: Cell<HWND> = const { Cell::new(null_mut()) };
    static DEACT: Cell<(Option<Kind>, u64)> = const { Cell::new((None, 0)) }; // panel closed by losing focus, and when
    static CAL: Cell<(i32, i32)> = const { Cell::new((2026, 1)) };
    static SELDAY: Cell<(i32, i32, i32)> = const { Cell::new((0, 0, 0)) }; // the day clicked in the month; 0 = today
    static REM_TEXT: RefCell<String> = const { RefCell::new(String::new()) }; // the reminder being typed
    static REM_PAST: Cell<bool> = const { Cell::new(false) }; // the last Add was refused: that time has passed
    static REM_EDIT: Cell<HWND> = const { Cell::new(null_mut()) }; // native child EDIT for calendar reminders & IME
    static REM_EDIT_OLD: Cell<isize> = const { Cell::new(0) };
    static REM_FONT: Cell<HFONT> = const { Cell::new(null_mut()) };
    static REM_BRUSH: Cell<(u32, HBRUSH)> = const { Cell::new((0, null_mut())) };
    static NETS: RefCell<Vec<Net>> = const { RefCell::new(Vec::new()) };
    static CONN: RefCell<Option<Conn>> = const { RefCell::new(None) };
    static NO_ACCESS: Cell<bool> = const { Cell::new(false) };
    static NET_READY: Cell<bool> = const { Cell::new(false) };
    static BRIGHT: Cell<i32> = const { Cell::new(-1) }; // -1 = no controllable display
    static PASS: RefCell<Option<(usize, String)>> = const { RefCell::new(None) };
    static NOTE: RefCell<String> = const { RefCell::new(String::new()) };
    static BT_DEVS: RefCell<Vec<BtDev>> = const { RefCell::new(Vec::new()) };
    static BT_ON: Cell<Option<bool>> = const { Cell::new(None) };
    static BT_READY: Cell<bool> = const { Cell::new(false) };
    static BT_BUSY: RefCell<Option<(String, bool, u64)>> = const { RefCell::new(None) }; // the device being connected / disconnected and since when
    static BT_SCAN_SPIN: Cell<u64> = const { Cell::new(0) };
    static BT_READ: RefCell<ReadSlot<BtSnapshot>> = const { RefCell::new(ReadSlot::new()) };
    static CONNECTING: RefCell<Option<(String, u64)>> = const { RefCell::new(None) }; // the network being joined and since when: its row animates
    static CTX: RefCell<Option<(String, i32, i32, u64)>> = const { RefCell::new(None) }; // Wi-Fi right-click menu: network (by name: the list reorders), x, y (px), opened at
    static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    static QUERY_GEN: Cell<u64> = const { Cell::new(0) };
    static PINNED_GEN: Cell<u64> = const { Cell::new(0) };
    static OPEN_GROUP_GEN: Cell<u64> = const { Cell::new(0) };
    static FILTER_CACHE: RefCell<Option<((u64, u64, u64, u64), Vec<usize>)>> = const { RefCell::new(None) };
    static SCROLL: Cell<usize> = const { Cell::new(0) };
    static SELALL: Cell<bool> = const { Cell::new(false) }; // Ctrl+A in the search: the next key replaces the query
    static ICONS: RefCell<HashMap<Vec<u16>, HICON>> = RefCell::new(HashMap::new()); // by path: the app list is reloaded and reordered
    static SEL: Cell<usize> = const { Cell::new(0) }; // Start: the row Enter opens (arrow keys move it)
    static OVER: Cell<Option<Act>> = const { Cell::new(None) };
    static DRAG: Cell<u8> = const { Cell::new(0) }; // 0 none, 1 volume slider, 2 brightness slider
    static MENU_X: Cell<i32> = const { Cell::new(0) };
    static FIN: Cell<(i32, i32)> = const { Cell::new((0, 0)) }; // where the open flyout rests
    static FIN_TOP: Cell<bool> = const { Cell::new(false) }; // fixed top rather than fixed bottom on resize
    static T0: Cell<u64> = const { Cell::new(0) }; // when it started opening
    static JUST: RefCell<(String, u64)> = const { RefCell::new((String::new(), 0)) }; // the app pinned last and when: its row pulses
    static GHOST: Cell<(HWND, u64, (i32, i32))> = const { Cell::new((null_mut(), 0, (0, 0))) }; // the closing flyout: window, start, position
    static READ_GENERATION: Cell<u64> = const { Cell::new(0) };
    static SCAN_NETWORKS: Cell<bool> = const { Cell::new(false) };
    static SCAN_SPIN: Cell<u64> = const { Cell::new(0) }; // when the refresh button was pressed
    static NET_READ: RefCell<ReadSlot<NetworkSnapshot>> = const { RefCell::new(ReadSlot::new()) };
    static QUICK_READ: RefCell<ReadSlot<QuickState>> = const { RefCell::new(ReadSlot::new()) };
    static BRIGHT_READ: RefCell<ReadSlot<i32>> = const { RefCell::new(ReadSlot::new()) };
    static QUICK_CACHE: Cell<QuickState> = const { Cell::new(QuickState { access: false, saver: false, night_light: None }) };
}

fn wake_reads(msg: u32) {
    let hw = READ_TARGET.load(Relaxed) as HWND;
    if !hw.is_null() {
        unsafe { PostMessageW(hw, msg, 0, 0); }
    }
}

fn quick_changed() {
    QUICK_READ.with_borrow_mut(ReadSlot::refresh);
    wake_reads(READS_READY);
}

fn networks_changed() {
    NET_READ.with_borrow_mut(ReadSlot::refresh);
    wake_reads(READS_READY);
}

/// A radio operation has finished. Ask the current panel for a fresh list, never publish old data.
pub(crate) fn wifi_changed() { wake_reads(WIFI_CHANGED); }

fn bt_devices_changed() {
    BT_READ.with_borrow_mut(ReadSlot::refresh);
    wake_reads(READS_READY);
}

/// A Bluetooth connect/disconnect finished. Ask the current panel for a fresh list.
pub(crate) fn bt_changed() { wake_reads(BT_CHANGED); }

unsafe fn deliver_reads(hw: HWND, k: Kind) {
    let generation = READ_GENERATION.get();
    let quick = QUICK_READ.with_borrow_mut(|slot| slot.take(generation));
    let network = NET_READ.with_borrow_mut(|slot| slot.take(generation));
    let bright = BRIGHT_READ.with_borrow_mut(|slot| slot.take(generation));
    let bt_snap = BT_READ.with_borrow_mut(|slot| slot.take(generation));
    let mut redraw = false;
    if k == Kind::Quick {
        if let Some(s) = quick {
            QUICK_CACHE.set(s);
            redraw = true;
        }
        if let Some(v) = bright.filter(|_| DRAG.get() != 2) {
            BRIGHT.set(v);
            redraw = true;
        }
    }
    if matches!(k, Kind::Quick | Kind::Wifi) && PASS.with_borrow(|p| p.is_none()) {
        if let Some(n) = network {
            apply_networks(n);
            redraw = true;
        }
    }
    if k == Kind::Bt {
        if let Ok(mut n) = BT_NOTE.lock() {
            if let Some(msg) = n.take() {
                NOTE.set(msg);
                BT_BUSY.set(None);
                redraw = true;
            }
        }
        if let Some(snap) = bt_snap {
            let now = unsafe { now_ms() };
            if snap.on != Some(true) {
                BT_BUSY.set(None); // the radio went off: nothing can settle any more
            } else {
                BT_BUSY.with_borrow_mut(|busy| {
                    if let Some((id, want, started)) = busy.as_ref() {
                        let settled = snap.devs.iter().find(|d| d.id == *id).is_some_and(|d| d.connected == *want);
                        if settled || now.saturating_sub(*started) > 15_000 {
                            *busy = None;
                        }
                    }
                });
            }
            BT_ON.set(snap.on);
            BT_DEVS.set(snap.devs);
            BT_READY.set(true);
            redraw = true;
        }
    }
    if redraw {
        resize_state_panel(hw, k);
        InvalidateRect(hw, null(), 0);
    }

    let wake = || wake_reads(READS_READY);
    if k == Kind::Quick {
        QUICK_READ.with_borrow_mut(|slot| slot.start(generation, QuickState::read, wake));
        if DRAG.get() != 2 {
            BRIGHT_READ.with_borrow_mut(|slot| slot.start(generation, read_brightness, wake));
        }
    }
    if matches!(k, Kind::Quick | Kind::Wifi) && PASS.with_borrow(|p| p.is_none()) {
        let scan = SCAN_NETWORKS.get();
        if NET_READ.with_borrow_mut(|slot| slot.start(generation, move || unsafe { read_nets(scan) }, wake)) {
            SCAN_NETWORKS.set(false);
        }
    }
    if k == Kind::Bt {
        BT_READ.with_borrow_mut(|slot| slot.start(generation, read_bt, wake));
    }
}

/// January..December in the UI language; Japanese and Chinese name the month by its number (see `month_title`).
fn month_name(m: i32) -> &'static str {
    [
        t!("Январь", "January", ja: "1月", pt: "Janeiro", zh: "1月", es: "Enero", de: "Januar", fr: "Janvier", tr: "Ocak", tw: "1月"),
        t!("Февраль", "February", ja: "2月", pt: "Fevereiro", zh: "2月", es: "Febrero", de: "Februar", fr: "Février", tr: "Şubat", tw: "2月"),
        t!("Март", "March", ja: "3月", pt: "Março", zh: "3月", es: "Marzo", de: "März", fr: "Mars", tr: "Mart", tw: "3月"),
        t!("Апрель", "April", ja: "4月", pt: "Abril", zh: "4月", es: "Abril", fr: "Avril", tr: "Nisan", tw: "4月"),
        t!("Май", "May", ja: "5月", pt: "Maio", zh: "5月", es: "Mayo", de: "Mai", fr: "Mai", tr: "Mayıs", tw: "5月"),
        t!("Июнь", "June", ja: "6月", pt: "Junho", zh: "6月", es: "Junio", de: "Juni", fr: "Juin", tr: "Haziran", tw: "6月"),
        t!("Июль", "July", ja: "7月", pt: "Julho", zh: "7月", es: "Julio", de: "Juli", fr: "Juillet", tr: "Temmuz", tw: "7月"),
        t!("Август", "August", ja: "8月", pt: "Agosto", zh: "8月", es: "Agosto", fr: "Août", tr: "Ağustos", tw: "8月"),
        t!("Сентябрь", "September", ja: "9月", pt: "Setembro", zh: "9月", es: "Septiembre", fr: "Septembre", tr: "Eylül", tw: "9月"),
        t!("Октябрь", "October", ja: "10月", pt: "Outubro", zh: "10月", es: "Octubre", de: "Oktober", fr: "Octobre", tr: "Ekim", tw: "10月"),
        t!("Ноябрь", "November", ja: "11月", pt: "Novembro", zh: "11月", es: "Noviembre", fr: "Novembre", tr: "Kasım", tw: "11月"),
        t!("Декабрь", "December", ja: "12月", pt: "Dezembro", zh: "12月", es: "Diciembre", de: "Dezember", fr: "Décembre", tr: "Aralık", tw: "12月"),
    ][(m.clamp(1, 12) - 1) as usize]
}

/// The calendar header: "Сентябрь 2026", "2026年9月".
fn month_title(y: i32, m: i32) -> String {
    match winrust_common::lang!() {
        winrust_common::Lang::Ja | winrust_common::Lang::Zh | winrust_common::Lang::ZhTw => format!("{y}年{m}月"),
        _ => format!("{} {y}", month_name(m)),
    }
}

/// Weekday initials of the calendar's first row, Monday first.
fn weekday_initials() -> [&'static str; 7] {
    [
        t!("Пн", "Mo", ja: "月", pt: "seg", zh: "一", es: "Lu", fr: "Lu", tr: "Pt", tw: "一"),
        t!("Вт", "Tu", ja: "火", pt: "ter", zh: "二", es: "Ma", de: "Di", fr: "Ma", tr: "Sa", tw: "二"),
        t!("Ср", "We", ja: "水", pt: "qua", zh: "三", es: "Mi", de: "Mi", fr: "Me", tr: "Ça", tw: "三"),
        t!("Чт", "Th", ja: "木", pt: "qui", zh: "四", es: "Ju", de: "Do", fr: "Je", tr: "Pe", tw: "四"),
        t!("Пт", "Fr", ja: "金", pt: "sex", zh: "五", es: "Vi", fr: "Ve", tr: "Cu", tw: "五"),
        t!("Сб", "Sa", ja: "土", pt: "sáb", zh: "六", es: "Sá", tr: "Ct", tw: "六"),
        t!("Вс", "Su", ja: "日", pt: "dom", zh: "日", es: "Do", de: "So", fr: "Di", tr: "Pz", tw: "日"),
    ]
}

// ---------- data ----------

// Search results include folders and documents. The last four bytes may start inside a UTF-8 character.
fn has_exe_suffix(path: &str) -> bool {
    path.as_bytes().last_chunk::<4>().is_some_and(|tail| tail.eq_ignore_ascii_case(b".exe"))
}

/// Background: collects the Start menu shortcuts and precomputes search keys.
pub fn load_apps() {
    if APPS_LOADING.swap(true, Acquire) {
        return;
    }
    fn walk(dir: &std::path::Path, depth: u8, out: &mut Vec<AppEntry>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() && depth < 4 {
                walk(&p, depth + 1, out);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
                let entry = AppEntry::new(name, wide(&p.to_string_lossy()), false);
                if !entry.lower.contains("uninstall") {
                    out.push(entry);
                }
            }
        }
    }
    let mut v = Vec::new();
    for (var, sub) in [("ProgramData", r"Microsoft\Windows\Start Menu\Programs"), ("APPDATA", r"Microsoft\Windows\Start Menu\Programs")] {
        if let Some(b) = std::env::var_os(var) {
            walk(&PathBuf::from(b).join(sub), 0, &mut v);
        }
    }
    // Store apps (Settings, Calculator, Terminal, Photos...) have no .lnk: the shell's Apps folder lists them
    let have: HashSet<String> = v.iter().map(|a| a.lower.clone()).collect();
    let mut ids: Vec<(String, String)> = Vec::new(); // (app id, name): the dock's labels ask for these
    for (name, id) in apps_folder() {
        let ok = id.contains('!') || has_exe_suffix(&id) || id.starts_with("Microsoft.Windows."); // apps, not docs / web links
        if ok {
            ids.push((id.to_lowercase(), name.clone()));
            let entry = AppEntry::new(name, wide(&format!(r"shell:AppsFolder\{id}")), false);
            if !have.contains(&entry.lower) && !entry.lower.contains("uninstall") {
                v.push(entry);
            }
        }
    }
    // the classic panels Windows' own search finds and neither list above has (#307)
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    for (name, file) in [
        (t!("Программы и компоненты", "Programs and Features", ja: "プログラムと機能", pt: "Programas e Recursos", zh: "程序和功能", es: "Programas y características", de: "Programme und Features", fr: "Programmes et fonctionnalités", tr: "Programlar ve Özellikler", tw: "程式和功能"), "appwiz.cpl"),
        (t!("Диспетчер устройств", "Device Manager", ja: "デバイス マネージャー", pt: "Gerenciador de Dispositivos", zh: "设备管理器", es: "Administrador de dispositivos", de: "Geräte-Manager", fr: "Gestionnaire de périphériques", tr: "Aygıt Yöneticisi", tw: "裝置管理員"), "devmgmt.msc"),
        (t!("Управление дисками", "Disk Management", ja: "ディスクの管理", pt: "Gerenciamento de Disco", zh: "磁盘管理", es: "Administración de discos", de: "Datenträgerverwaltung", fr: "Gestion des disques", tr: "Disk Yönetimi", tw: "磁碟管理"), "diskmgmt.msc"),
        (t!("Сетевые подключения", "Network Connections", ja: "ネットワーク接続", pt: "Conexões de Rede", zh: "网络连接", es: "Conexiones de red", de: "Netzwerkverbindungen", fr: "Connexions réseau", tr: "Ağ Bağlantıları", tw: "網路連線"), "ncpa.cpl"),
        (t!("Свойства системы", "System Properties", ja: "システムのプロパティ", pt: "Propriedades do Sistema", zh: "系统属性", es: "Propiedades del sistema", de: "Systemeigenschaften", fr: "Propriétés système", tr: "Sistem Özellikleri", tw: "系統內容"), "sysdm.cpl"),
    ] {
        v.push(AppEntry::new(name.to_string(), wide(&format!(r"{sys}\System32\{file}")), false));
    }
    // with wintools installed, list its programs instead of the ones it replaces
    if std::env::var_os("ProgramFiles").is_some_and(|p| PathBuf::from(p).join(r"wintools\wintools.exe").is_file()) {
        v.retain(|a| !replaced_by_wintools(&a.path_str));
    }
    v.sort_unstable_by(|a, b| a.lower.cmp(&b.lower));
    v.dedup_by(|a, b| a.lower == b.lower);
    // a row for every Start menu folder with several apps in it (#273): "group:<folder>" opens and closes it
    let mut count = std::collections::BTreeMap::<String, u32>::new();
    v.iter().filter_map(|a| group_of(&a.path_str).map(str::to_string)).for_each(|g| *count.entry(g).or_default() += 1);
    v.extend(count.into_iter().filter(|c| c.1 > 1).map(|(g, _)| { let id = wide(&format!("{GROUP}{g}")); AppEntry::new(g, id, false) }));
    v.sort_unstable_by(|a, b| a.lower.cmp(&b.lower));
    // Pre-warm icons for the first visible rows so opening Start shows icons immediately with zero UI stutter.
    let px = ICON_PX_ATOM.load(Relaxed).max(16);
    let warm: Vec<Vec<u16>> = {
        let pinned = PINNED.lock().unwrap();
        if pinned.is_empty() {
            v.iter().filter(|a| !a.is_group).take(ROWS).map(|a| a.path.clone()).collect()
        } else {
            pinned.iter().take(ROWS).map(|p| wide(p)).collect()
        }
    };
    *APPS.lock().unwrap() = v;
    *APP_NAMES.lock().unwrap() = Some((HashMap::new(), ids.into_iter().collect()));
    APPS_GEN.fetch_add(1, Release);
    LAST_APPS_LOAD.store(unsafe { now_ms() }, Relaxed);
    APPS_LOADING.store(false, Release);
    for path in warm {
        enqueue_icon(path, px);
    }
    let hw = START_HW.load(Relaxed);
    if hw != 0 {
        unsafe { PostMessageW(hw as HWND, WM_APP_APPS, 0, 0) };
    }
}

/// A Start entry of a Microsoft program that wintools stands in for.
fn replaced_by_wintools(path: &str) -> bool {
    let p = path.to_lowercase();
    ["microsoft.windowscalculator_", "microsoft.windowsnotepad_", "microsoft.zunemusic_", r"\devmgmt.msc", r"\diskmgmt.msc", r"\notepad.lnk", r"\calculator.lnk", r"\registry editor.lnk", r"\event viewer.lnk", r"\windows media player legacy.lnk"]
        .iter()
        .any(|x| p.contains(x))
}

const GROUP: &str = "group:";
static OPEN_GROUP: Mutex<String> = Mutex::new(String::new());

/// The Start menu folder a shortcut sits in (the first one below "Programs").
fn group_of(path: &str) -> Option<&str> {
    path.split_once(r"\Start Menu\Programs\")?.1.split_once('\\').map(|p| p.0)
}

/// The list with nothing typed: `first` (the pinned apps), then loose apps and folders A to Z; the open folder's apps under it.
fn grouped(paths: &[String], first: Vec<usize>, open: &str) -> Vec<usize> {
    let has_row = |g: &str| paths.iter().any(|p| p.strip_prefix(GROUP) == Some(g));
    let mut v = first;
    let pinned = v.len();
    for i in 0..paths.len() {
        if v[..pinned].contains(&i) || group_of(&paths[i]).is_some_and(has_row) {
            continue;
        }
        v.push(i);
        if let Some(g) = paths[i].strip_prefix(GROUP).filter(|g| *g == open) {
            let own: Vec<usize> = (0..paths.len()).filter(|&k| group_of(&paths[k]) == Some(g) && !v[..pinned].contains(&k)).collect();
            v.extend(own);
        }
    }
    v
}

/// (display name, app id) of everything in the shell's Apps folder (what the Windows Start menu lists).
pub fn apps_folder() -> Vec<(String, String)> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING},
    };
    let mut out = vec![];
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // this runs on its own thread
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else { return out };
        let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut items = [None];
            let mut got = 0u32;
            if en.Next(&mut items, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(it) = items[0].take() else { break };
            let name = |k: SIGDN| {
                it.GetDisplayName(k).ok().map(|p| {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as *const _));
                    s
                })
            };
            if let (Some(n), Some(id)) = (name(SIGDN_NORMALDISPLAY), name(SIGDN_PARENTRELATIVEPARSING)) {
                out.push((n, id));
            }
        }
    }
    out
}

const EN_CHARS: [char; 33] = [
    'q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p', '[', ']', 'a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l', ';', '\'', 'z', 'x', 'c', 'v', 'b', 'n', 'm', ',', '.', '`',
];
const RU_CHARS: [char; 33] = [
    'й', 'ц', 'у', 'к', 'е', 'н', 'г', 'ш', 'щ', 'з', 'х', 'ъ', 'ф', 'ы', 'в', 'а', 'п', 'р', 'о', 'л', 'д', 'ж', 'э', 'я', 'ч', 'с', 'м', 'и', 'т', 'ь', 'б', 'ю', 'ё',
];

/// The same keys typed in the other layout: "сркщьу" -> "chrome", "ntktuhfv" -> "телеграм".
fn flip_layout(q: &str) -> String {
    q.chars()
        .map(|c| EN_CHARS.iter().position(|&x| x == c).map(|i| RU_CHARS[i]).or_else(|| RU_CHARS.iter().position(|&x| x == c).map(|i| EN_CHARS[i])).unwrap_or(c))
        .collect()
}

/// Zero-allocation scorer on precomputed lowercase name and word initials.
fn score_pre(lower: &str, initials: &str, q: &str, q_chars: usize) -> Option<u8> {
    if q.is_empty() {
        return None;
    }
    if lower.starts_with(q) {
        Some(0)
    } else if lower.split(|c: char| !c.is_alphanumeric()).any(|w| !w.is_empty() && w.starts_with(q)) {
        Some(1)
    } else if q_chars >= 2 && initials.starts_with(q) {
        Some(2)
    } else if lower.contains(q) {
        Some(3)
    } else {
        None
    }
}

/// How well an app name matches the query (both lower-case): 0 the name starts with it, 1 a word does, 2 the word
/// initials do ("vsc" = Visual Studio Code), 3 it is somewhere inside; None = no match.
#[cfg_attr(not(test), allow(dead_code))]
fn score(name: &str, q: &str) -> Option<u8> {
    let initials: String = name.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect();
    score_pre(name, &initials, q, q.chars().count())
}

// ---------- apps pinned to the Start panel (empty at first; added from right-click menus) ----------

static PINNED: Mutex<Vec<String>> = Mutex::new(Vec::new()); // paths of .lnk / .exe files, in the order they were added

fn pin_file() -> PathBuf {
    appdata_file("topbar-start.txt")
}

fn pinned_load() {
    let next: Vec<String> = std::fs::read_to_string(pin_file()).map(|s| s.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default();
    let mut g = PINNED.lock().unwrap();
    if *g != next {
        *g = next;
        PINNED_GEN.set(PINNED_GEN.get().wrapping_add(1));
    }
}

fn wstr(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())])
}

pub fn start_pinned(path: &str) -> bool {
    PINNED.lock().unwrap().iter().any(|p| p.eq_ignore_ascii_case(path))
}

/// Files dropped on the open Start panel are added to it; the panel stays open and the new row pulses.
unsafe fn on_files(hw: HWND, hd: HDROP) {
    let n = DragQueryFileW(hd, u32::MAX, null_mut(), 0);
    let mut added = vec![];
    for i in 0..n {
        let len = DragQueryFileW(hd, i, null_mut(), 0) as usize;
        let mut b = vec![0u16; len + 1];
        DragQueryFileW(hd, i, b.as_mut_ptr(), b.len() as u32);
        let path = String::from_utf16_lossy(&b[..len]);
        if start_pin(&path) {
            added.push(std::path::Path::new(&path).file_stem().unwrap_or_default().to_string_lossy().to_string());
        }
    }
    DragFinish(hd);
    note(&match added.len() {
        0 => t!("Уже в Пуске", "Already in Start", ja: "すでにスタートにあります", pt: "Já está no Iniciar", zh: "已在开始菜单中", es: "Ya está en Inicio", de: "Bereits im Start", fr: "Déjà dans Démarrer", tr: "Zaten Başlat'ta", tw: "已在開始功能表中").to_string(),
        1 => format!("Added to Start: {}", added[0]),
        n => format!("Added {n} items to Start"),
    });
    KillTimer(hw, 6);
    InvalidateRect(hw, null(), 0);
    force_fg(hw); // active again, so a later click elsewhere closes it as usual
}

/// Adds the app to the Start panel unless it is already there (a drop on the Start button). true = it was added.
pub fn start_pin(path: &str) -> bool {
    if start_pinned(path) {
        return false;
    }
    start_toggle(path);
    JUST.set((path.to_string(), unsafe { now_ms() }));
    true
}

/// The calendar is open as the month alone (the island's mini month: the fork's calendar always opens in full).
pub fn month_only() -> bool {
    false
}

pub fn is_open(k: Kind) -> bool {
    FLY.get() == Some(k)
}

pub fn has_text_input() -> bool {
    matches!(FLY.get(), Some(Kind::Start)) || FLY.get() == Some(Kind::Wifi) && PASS.with_borrow(|pass| pass.is_some())
}

pub fn any_open() -> bool {
    FLY.get().is_some()
}

pub(super) unsafe fn invalidate() {
    let h = FH.get();
    if !h.is_null() { InvalidateRect(h, null(), 0); }
}

/// Short status line shown at the bottom of the open panel (Start: "Added to Start: ...").
pub fn note(s: &str) {
    NOTE.set(s.to_string());
}

/// Adds the app to the Start panel, or removes it when it is already there.
pub fn start_toggle(path: &str) {
    let mut p = PINNED.lock().unwrap();
    match p.iter().position(|x| x.eq_ignore_ascii_case(path)) {
        Some(i) => drop(p.remove(i)),
        None => p.push(path.to_string()),
    }
    PINNED_GEN.set(PINNED_GEN.get().wrapping_add(1));
    let _ = std::fs::write(pin_file(), p.join("\n"));
}

static EXE_GEN: AtomicU64 = AtomicU64::new(0);
static LOOSE_WORK: OnceLock<(Mutex<Option<(u64, String, isize)>>, Condvar)> = OnceLock::new();

fn loose_worker() -> &'static (Mutex<Option<(u64, String, isize)>>, Condvar) {
    LOOSE_WORK.get_or_init(|| {
        let pair = (Mutex::new(None), Condvar::new());
        std::thread::spawn(|| {
            let rs = PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_default()).join(r"rs-search\rs.exe");
            let (lock, cvar) = LOOSE_WORK.get().unwrap();
            let mut last_done = 0u64;
            loop {
                let (gen_, q, hw) = {
                    let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if let Some((gn, ref qs, h)) = *g {
                            if gn != last_done {
                                break (gn, qs.clone(), h);
                            }
                        }
                        g = cvar.wait(g).unwrap_or_else(|e| e.into_inner());
                    }
                };
                // Debounce 150ms: if another keystroke arrives during the wait, wake up and restart on the newer query.
                let (g, _) = cvar.wait_timeout_while(lock.lock().unwrap_or_else(|e| e.into_inner()), std::time::Duration::from_millis(150), |req| {
                    req.as_ref().is_none_or(|(gn, ..)| *gn == gen_)
                }).unwrap_or_else(|e| e.into_inner());
                if g.as_ref().is_some_and(|(gn, ..)| *gn != gen_) {
                    continue;
                }
                drop(g);
                last_done = gen_;
                // one failed query must not kill the only loose-exe worker (never re-spawned): the hook logs it,
                // the loop waits for the next keystroke
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if q.chars().count() < 2 || !rs.is_file() {
                        return;
                    }
                    // straight to the service's pipe: no rs.exe process per query (and no full disk scan when the service is down)
                    let found = winrust_common::search::ask_all(&q);
                    if EXE_GEN.load(Relaxed) != gen_ {
                        return;
                    }
                    let mut apps = APPS.lock().unwrap_or_else(|e| e.into_inner());
                    apps.retain(|a| !a.loose);
                    let mut added = false;
                    for line in found.iter().filter(|l| has_exe_suffix(l)).take(12) {
                        let w = wide(line);
                        if apps.iter().any(|a| a.path == w) {
                            continue;
                        }
                        let name = std::path::Path::new(line).file_stem().unwrap_or_default().to_string_lossy().to_string();
                        apps.push(AppEntry::new(name, w, true));
                        added = true;
                    }
                    drop(apps);
                    if added {
                        APPS_GEN.fetch_add(1, Release);
                        if START_HW.load(Relaxed) == hw {
                            unsafe { PostMessageW(hw as HWND, WM_APP_APPS, 0, 0) };
                        }
                    }
                }));
            }
        });
        pair
    })
}

/// Programs that have no Start menu shortcut (a loose loliland.exe): asks rust-search for .exe files matching what is typed
/// and adds them to the app list, where the normal ranking picks them up. Debounced on a single worker thread; never blocks UI.
fn find_loose_exes(hw: HWND) {
    let q = QUERY.with_borrow(|q| q.trim().to_string());
    let gen_ = EXE_GEN.fetch_add(1, Relaxed) + 1;
    let rs = winrust_common::program_files().join(r"rs-search\rs.exe");
    if q.chars().count() < 2 || !rs.is_file() {
        return;
    }
    let (lock, cvar) = loose_worker();
    *lock.lock().unwrap() = Some((gen_, q, hw as isize));
    cvar.notify_one();
}

fn filtered() -> Vec<usize> {
    let key = (QUERY_GEN.get(), APPS_GEN.load(Acquire), PINNED_GEN.get(), OPEN_GROUP_GEN.get());
    if let Some(cached) = FILTER_CACHE.with_borrow(|c| c.as_ref().filter(|(k, _)| *k == key).map(|(_, v)| v.clone())) {
        return cached;
    }
    let q = QUERY.with_borrow(|q| q.to_lowercase());
    let mut apps = APPS.lock().unwrap();
    let res: Vec<usize> = if q.is_empty() {
        let pinned = PINNED.lock().unwrap();
        // nothing typed: what the user pinned (an app that is not a Start menu shortcut joins the list on demand), then the
        // rest, so one pinned app does not hide all the others (#273)
        let v: Vec<usize> = pinned
            .iter()
            .map(|p| {
                let w = wide(p);
                apps.iter().position(|a| a.path == w).unwrap_or_else(|| {
                    let stem = std::path::Path::new(p).file_stem().unwrap_or_default().to_string_lossy().to_string();
                    let name: String = stem.chars().take(1).flat_map(char::to_uppercase).chain(stem.chars().skip(1)).collect();
                    apps.push(AppEntry::new(name, w, false));
                    apps.len() - 1
                })
            })
            .collect();
        let paths: Vec<String> = apps.iter().map(|a| a.path_str.clone()).collect();
        grouped(&paths, v, &OPEN_GROUP.lock().unwrap())
    } else {
        // typed in the wrong layout: those matches come after the direct ones
        let fq = flip_layout(&q);
        let q_chars = q.chars().count();
        let fq_chars = fq.chars().count();
        let same_layout = fq == q;
        let mut usage_guard = USAGE.lock().unwrap();
        let usage_map = usage_guard.get_or_insert_with(|| {
            std::fs::read_to_string(appdata_file("topbar-usage.txt"))
                .unwrap_or_default()
                .lines()
                .filter_map(|l| l.rsplit_once('\t'))
                .filter_map(|(k, n)| Some((k.to_string(), n.parse().ok()?)))
                .collect()
        });
        let mut v: Vec<(u8, u32, usize)> = apps
            .iter()
            .enumerate()
            .filter(|(_, a)| !a.is_group)
            .filter_map(|(i, a)| {
                // a Chinese name's pinyin (full and initials) matches after its own letters (#969)
                let s = score_pre(&a.lower, &a.initials, &q, q_chars)
                    .or_else(|| a.pinyin.iter().filter_map(|(full, ini)| score_pre(full, ini, &q, q_chars)).min().map(|s| s + 4))
                    .or_else(|| if same_layout { None } else { score_pre(&a.lower, &a.initials, &fq, fq_chars).map(|s| s + 4) })?;
                let u = usage_map.get(&a.lower).copied().unwrap_or(0);
                Some((s, u32::MAX - u, i))
            })
            .collect();
        drop(usage_guard);
        v.sort_unstable(); // best match, then most launched, then alphabetical (the list is sorted by name)
        v.into_iter().map(|x| x.2).collect()
    };
    FILTER_CACHE.set(Some((key, res.clone())));
    res
}

/// The built-in panel through the video driver (`\\.\LCD`, what Windows' own slider talks to): needs no admin rights and no
/// PowerShell. IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS 0x230498 answers (policy, AC %, DC %); IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS
/// 0x23049C takes the same three bytes (policy 3: both). No panel (a desktop PC) = the open fails.
fn lcd_io(code: u32, input: Option<[u8; 3]>) -> Option<[u8; 3]> {
    use windows_sys::Win32::{
        Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
        System::IO::DeviceIoControl,
    };
    unsafe {
        let h = CreateFileW(wide(r"\\.\LCD").as_ptr(), 0xC000_0000, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let (mut out, mut n) = ([0u8; 3], 0u32);
        let ok = match input {
            Some(i) => DeviceIoControl(h, code, i.as_ptr().cast(), 3, null_mut(), 0, &mut n, null_mut()),
            None => DeviceIoControl(h, code, null(), 0, out.as_mut_ptr().cast(), 3, &mut n, null_mut()),
        } != 0;
        CloseHandle(h);
        ok.then_some(out)
    }
}

fn read_brightness() -> i32 {
    let ac = unsafe {
        let mut s: windows_sys::Win32::System::Power::SYSTEM_POWER_STATUS = zeroed();
        windows_sys::Win32::System::Power::GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 1
    };
    lcd_io(0x23_0498, None).map(|b| if ac { b[1] } else { b[2] } as i32).filter(|v| *v <= 100).or_else(|| {
        // no answer from the driver: WMI (some panels only show up there)
        crate::wmi::int(r"root\WMI", "SELECT CurrentBrightness FROM WmiMonitorBrightness", "CurrentBrightness")
    }).unwrap_or(-1)
}

fn set_brightness(v: i32) {
    std::thread::spawn(move || {
        let b = v.clamp(0, 100) as u8;
        if lcd_io(0x23_049C, Some([3, b, b])).is_none() {
            crate::wmi::set_brightness(b);
        }
        wake_reads(BRIGHTNESS_CHANGED);
    });
}

/// Runs `f` for every Wi-Fi adapter with one open WLAN handle.
unsafe fn for_each_wlan(mut f: impl FnMut(HANDLE, &windows_sys::core::GUID)) {
    let (mut h, mut ver) = (null_mut(), 0u32);
    if !winrust_common::wlan_api() || WlanOpenHandle(2, null(), &mut ver, &mut h) != 0 {
        return;
    }
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
    if WlanEnumInterfaces(h, null(), &mut list) == 0 {
        let l = &*list;
        for i in 0..l.dwNumberOfItems as usize {
            f(h, &(*l.InterfaceInfo.as_ptr().add(i)).InterfaceGuid);
        }
        WlanFreeMemory(list as *const _);
    }
    WlanCloseHandle(h, null());
}

/// Runs `f` with an open WLAN handle for the adapter `g`.
unsafe fn with_iface<T>(g: &windows_sys::core::GUID, f: impl FnOnce(HANDLE, &windows_sys::core::GUID) -> T) -> Option<T> {
    let (mut h, mut ver) = (null_mut(), 0u32);
    if !winrust_common::wlan_api() || WlanOpenHandle(2, null(), &mut ver, &mut h) != 0 {
        return None;
    }
    let r = f(h, g);
    WlanCloseHandle(h, null());
    Some(r)
}

/// The visible networks, current connection and location permission of one adapter (#279).
unsafe fn read_one(h: HANDLE, g: &windows_sys::core::GUID) -> (Vec<Net>, Option<Conn>, bool) {
    {
        let mut out: Vec<Net> = Vec::new();
        let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = null_mut();
        let err = WlanGetAvailableNetworkList(h, g, 0, null(), &mut list);
        if err == 0 {
            let l = &*list;
            for i in 0..l.dwNumberOfItems as usize {
                let n = &*l.Network.as_ptr().add(i);
                let raw = n.dot11Ssid.ucSSID[..n.dot11Ssid.uSSIDLength as usize].to_vec();
                let ssid = ssid_label(&raw);
                if ssid.is_empty() {
                    continue;
                }
                let pn = String::from_utf16_lossy(&n.strProfileName[..n.strProfileName.iter().position(|&c| c == 0).unwrap_or(0)]);
                let net = Net { ssid, raw, q: n.wlanSignalQuality as i32, secure: n.bSecurityEnabled != 0, profile: (n.dwFlags & 2 != 0 && !pn.is_empty()).then_some(pn), connected: n.dwFlags & 1 != 0, auth: n.dot11DefaultAuthAlgorithm as i32, g: *g };
                match out.iter_mut().find(|o| o.ssid == net.ssid) {
                    Some(o) if o.q < net.q => *o = net,
                    Some(_) => {}
                    None => out.push(net),
                }
            }
            WlanFreeMemory(list as *const _);
        }
        out.sort_by_key(|n| (!n.connected, -n.q));
        let (mut size, mut data) = (0u32, null_mut());
        let conn = (WlanQueryInterface(h, g, wlan_intf_opcode_current_connection, null(), &mut size, &mut data, null_mut()) == 0).then(|| {
            let at = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
            let a = &at.wlanAssociationAttributes;
            let raw = a.dot11Ssid.ucSSID[..a.dot11Ssid.uSSIDLength as usize].to_vec();
            let ssid = ssid_label(&raw);
            let c = Conn { ssid, raw, auth: at.wlanSecurityAttributes.dot11AuthAlgorithm, q: a.wlanSignalQuality as i32, rx: a.ulRxRate / 1000, tx: a.ulTxRate / 1000, phy: phy_name(a.dot11PhyType) };
            WlanFreeMemory(data);
            c
        });
        // the network we are on can be missing from the scan list (hidden / not rescanned yet): show it anyway
        if let Some(c) = &conn {
            match out.iter().position(|n| n.ssid == c.ssid) {
                Some(i) => {
                    out[i].connected = true;
                    out.swap(0, i);
                }
                None => out.insert(0, Net { ssid: c.ssid.clone(), raw: c.raw.clone(), q: c.q, secure: c.auth != 1, profile: Some(c.ssid.clone()), connected: true, auth: c.auth, g: *g }),
            }
        }
        (out, conn, err == ERROR_ACCESS_DENIED)
    }
}

struct NetworkSnapshot {
    nets: Vec<Net>,
    conn: Option<Conn>,
    denied: bool,
}

unsafe fn read_nets(scan: bool) -> NetworkSnapshot {
    let mut nets: Vec<Net> = vec![];
    let mut conn: Option<Conn> = None;
    let mut denied = false;
    for_each_wlan(|h, g| {
        if scan { WlanScan(h, g, null(), null(), null()); }
        let (o, c, blocked) = read_one(h, g);
        denied |= blocked;
        for n in o {
            // one entry per network: the adapter that is connected to it, else the one with the better signal
            match nets.iter_mut().find(|x| x.ssid == n.ssid) {
                Some(x) if (n.connected && !x.connected) || (!x.connected && x.q < n.q) => *x = n,
                Some(_) => {}
                None => nets.push(n),
            }
        }
        if conn.is_none() {
            conn = c;
        }
    });
    nets.sort_by_key(|n| (!n.connected, -n.q));
    nets.truncate(7);
    NetworkSnapshot { nets, conn, denied }
}

unsafe fn apply_networks(n: NetworkSnapshot) {
    NETS.set(n.nets);
    CONN.set(n.conn);
    NO_ACCESS.set(n.denied);
    NET_READY.set(true);
    // the joining animation ends when the network shows up as connected, or gives up after 25 s
    let on = NETS.with_borrow(|n| n.iter().find(|n| n.connected).map(|n| n.ssid.clone()));
    if let Some((ssid, t0)) = CONNECTING.with_borrow(|c| c.clone()) {
        if on.as_deref() == Some(ssid.as_str()) {
            CONNECTING.set(None);
            NOTE.set(String::new());
        } else if now_ms().saturating_sub(t0) > 25_000 {
            CONNECTING.set(None);
            NOTE.set(tf!("Не удалось подключиться к «{ssid}»", "Could not connect to “{ssid}”", ja: "「{ssid}」に接続できませんでした", pt: "Não foi possível conectar a “{ssid}”", zh: "无法连接到“{ssid}”", es: "No se pudo conectar a «{ssid}»", de: "Verbindung mit „{ssid}“ nicht möglich", fr: "Impossible de se connecter à « {ssid} »", tr: "\"{ssid}\" ağına bağlanılamadı", tw: "無法連線至「{ssid}」"));
        }
    }
}

unsafe fn start_connecting(ssid: &str) {
    CONNECTING.set(Some((ssid.to_string(), now_ms())));
    NOTE.set(String::new());
    networks_changed();
}

/// Deletes the saved profile of `ssid` (Windows drops the connection if it is the current one).
unsafe fn forget(ssid: &str) {
    let Some(p) = NETS.with_borrow(|n| n.iter().find(|n| n.ssid == ssid).and_then(|n| n.profile.clone())) else { return };
    let w = wide(&p);
    let mut ok = false;
    for_each_wlan(|h, g| ok |= WlanDeleteProfile(h, g, w.as_ptr(), null()) == 0);
    NOTE.set(if ok { tf!("Сеть «{ssid}» забыта", "Forgot “{ssid}”", ja: "「{ssid}」を削除しました", pt: "“{ssid}” esquecida", zh: "已忘记“{ssid}”", es: "Se olvidó «{ssid}»", de: "„{ssid}“ vergessen", fr: "Réseau « {ssid} » oublié", tr: "\"{ssid}\" unutuldu", tw: "已忘記「{ssid}」") } else { tf!("Не удалось забыть «{ssid}»", "Could not forget “{ssid}”", ja: "「{ssid}」を削除できませんでした", pt: "Não foi possível esquecer “{ssid}”", zh: "无法忘记“{ssid}”", es: "No se pudo olvidar «{ssid}»", de: "„{ssid}“ konnte nicht vergessen werden", fr: "Impossible d’oublier le réseau « {ssid} »", tr: "\"{ssid}\" unutulamadı", tw: "無法忘記「{ssid}」") });
    networks_changed();
}

unsafe fn wifi_connect(profile: &str, g: &windows_sys::core::GUID) {
    let p = wide(profile);
    with_iface(g, |h, g| {
        let params = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: p.as_ptr(), pDot11Ssid: null_mut(), pDesiredBssidList: null_mut(), dot11BssType: dot11_BSS_type_any, dwFlags: 0 };
        WlanConnect(h, g, &params, null());
    });
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Saves a profile for a new network and connects. shortcut: only open and WPA/WPA2/WPA3 personal (password) networks; enterprise ones go to Windows settings.
unsafe fn wifi_join(n: &Net, pass: &str) {
    let (auth, key) = match n.auth {
        1 => ("open", String::new()),
        4 => ("WPAPSK", pass.into()),
        7 => ("WPA2PSK", pass.into()),
        _ => ("WPA3SAE", pass.into()),
    };
    let sec = if auth == "open" {
        "<authEncryption><authentication>open</authentication><encryption>none</encryption><useOneX>false</useOneX></authEncryption>".to_string()
    } else {
        format!("<authEncryption><authentication>{auth}</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", esc(&key))
    };
    let name = esc(&n.ssid);
    // the profile name is our label; the SSID itself must stay the exact bytes, so a non-UTF-8 one goes as hex (#1338)
    let ssid_xml = if std::str::from_utf8(&n.raw).is_ok() { format!("<name>{name}</name>") } else { format!("<hex>{}</hex>", ssid_hex(&n.raw)) };
    let xml = format!("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID>{ssid_xml}</SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security>{sec}</security></MSM></WLANProfile>");
    let x = wide(&xml);
    let mut reason = 0u32;
    let ok = with_iface(&n.g, |h, g| WlanSetProfile(h, g, 0, x.as_ptr(), null(), 1, null_mut(), &mut reason) == 0).unwrap_or(false);
    if ok {
        wifi_connect(&n.ssid, &n.g);
        start_connecting(&n.ssid);
    } else {
        NOTE.set(t!("Не удалось сохранить сеть (неверный формат пароля?)", "Could not save the network (wrong password format?)", ja: "ネットワークを保存できませんでした (パスワードの形式が違いませんか?)", pt: "Não foi possível salvar a rede (formato de senha errado?)", zh: "无法保存网络（密码格式有误？）", es: "No se pudo guardar la red (¿formato de contraseña incorrecto?)", de: "Das Netzwerk konnte nicht gespeichert werden (falsches Kennwortformat?)", fr: "Impossible d’enregistrer le réseau (format de mot de passe incorrect ?)", tr: "Ağ kaydedilemedi (parola biçimi yanlış olabilir mi?)", tw: "無法儲存網路（密碼格式錯誤？）").into());
    }
}

// ---------- open / close ----------

pub fn init(hi: HINSTANCE) {
    pinned_load();
    unsafe {
        let class = wide("topbar_fly");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() };
        RegisterClassW(&wc);
    }
}

/// One row of a menu flyout: a label (with a window's icon when it stands for a window), a dim keyboard hint on the right,
/// a dot when it is the current choice, red when it destroys something, a separator line above it when `sep`.
pub struct MItem {
    pub icon: HICON,
    pub label: String,
    pub hint: std::borrow::Cow<'static, str>,
    pub on: bool,
    pub danger: bool,
    pub sep: bool,
    pub close: bool, // a window's row: a × on hover (and a middle click) closes that window only (#401)
}

impl MItem {
    pub fn new(label: impl Into<String>) -> Self {
        MItem { icon: null_mut(), label: label.into(), hint: "".into(), on: false, danger: false, sep: false, close: false }
    }
    pub fn closable(mut self) -> Self {
        self.close = true;
        self
    }
    pub fn hint(mut self, h: impl Into<std::borrow::Cow<'static, str>>) -> Self {
        self.hint = h.into();
        self
    }
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn sep(mut self) -> Self {
        self.sep = true;
        self
    }
}

type Pick = Box<dyn FnOnce(usize)>;
thread_local! {
    static MITEMS: RefCell<Vec<MItem>> = const { RefCell::new(Vec::new()) };
    static MHEAD: RefCell<Option<(HICON, &'static str, String, String)>> = const { RefCell::new(None) }; // icon (or a glyph when null), title, subtitle
    static MPICK: RefCell<Option<Pick>> = const { RefCell::new(None) };
    static MCLOSE: RefCell<Option<Pick>> = const { RefCell::new(None) }; // gets the index of a closable row whose × was clicked
    static MKEYS: RefCell<(String, Vec<&'static str>)> = const { RefCell::new((String::new(), Vec::new())) };
}
const MW: i32 = 272; // menu width
const MROW: i32 = 38;
const MHEAD_H: i32 = 58;

/// Menu flyout above the bar, centered on screen x `cx`. `pick` gets the index of the chosen item (not called on cancel).
/// A right click while a menu is open replaces it.
pub fn menu(cx: i32, head: Option<(HICON, &'static str, String, String)>, items: Vec<MItem>, pick: impl FnOnce(usize) + 'static) {
    if is_open(Kind::Menu) {
        close_now();
    }
    MITEMS.set(items);
    MHEAD.set(head);
    MPICK.set(Some(Box::new(pick)));
    MCLOSE.set(None);
    MKEYS.set((String::new(), Vec::new()));
    MENU_X.set(if vert() { cx } else { cx - sc(MW) / 2 }); // along a side bar it holds the anchor y
    toggle(Kind::Menu);
}

/// What the × of a closable row of the menu just opened does: gets that row's index. The menu closes, nothing is picked.
pub fn menu_closer(close: impl FnOnce(usize) + 'static) {
    MCLOSE.set(Some(Box::new(close)));
}

/// The × of a closable menu row, at its right end (logical px; the row runs from `t` to `b`).
fn close_box(w: i32, t: i32, b: i32) -> RECT {
    let s = (b - t - 8).clamp(14, 28);
    r(w - 12 - s, (t + b - s) / 2, w - 12, (t + b + s) / 2)
}

/// Letters that pick an item of the menu just opened, by its index ("" = none, two letters = typed one after the other).
pub fn menu_keys(keys: Vec<&'static str>) {
    // shown after the name: the letters were there but nothing told which (#321)
    MITEMS.with_borrow_mut(|items| {
        for (it, k) in items.iter_mut().zip(&keys).filter(|(_, k)| !k.is_empty()) {
            it.label += &format!(" ({})", k.to_uppercase());
        }
    });
    MKEYS.set((String::new(), keys));
}

/// (top, bottom) of each menu item in logical px, and the panel height.
fn menu_rows() -> (Vec<(i32, i32)>, i32) {
    let mut y = if MHEAD.with_borrow(|h| h.is_some()) { MHEAD_H + 9 } else { 6 };
    // a long menu on a small or scaled screen gets lower rows instead of running off it
    let row = MITEMS.with_borrow(|m| {
        let seps = m.iter().filter(|i| i.sep).count() as i32;
        let room = (unsafe { GetSystemMetrics(SM_CYSCREEN) } - bar_h() - sc(24)) * 100 / sc(100).max(1);
        ((room - y - 6 - 9 * seps) / (m.len() as i32).max(1)).clamp(22, MROW)
    });
    let rows = MITEMS.with_borrow(|m| {
        m.iter()
            .map(|it| {
                if it.sep {
                    y += 9;
                }
                y += row;
                (y - row, y)
            })
            .collect()
    });
    (rows, y + 6)
}

/// Right-click menu of an empty spot of the bar.
pub fn context_menu(x: i32) {
    let pu = crate::purge_installed();
    let mut items = vec![
        MItem::new(t!("Параметры Windows", "Windows Settings", ja: "Windows の設定", pt: "Configurações do Windows", zh: "Windows 设置", es: "Configuración de Windows", de: "Windows-Einstellungen", fr: "Paramètres Windows", tr: "Windows Ayarları", tw: "Windows 設定")).hint("Win+I"),
        MItem::new(t!("Персонализация", "Personalization", ja: "個人用設定", pt: "Personalização", zh: "个性化", es: "Personalización", de: "Personalisierung", fr: "Personnalisation", tr: "Kişiselleştirme", tw: "個人化", ko: "개인 설정")),
        MItem::new(t!("Диспетчер задач", "Task Manager", ja: "タスク マネージャー", pt: "Gerenciador de Tarefas", zh: "任务管理器", es: "Administrador de tareas", de: "Task-Manager", fr: "Gestionnaire des tâches", tr: "Görev Yöneticisi", tw: "工作管理員")).hint("Ctrl+Shift+Esc").sep(),
        MItem::new(t!("Чистильщик диска", "Disk Cleaner", ja: "ディスク クリーナー", pt: "Limpador de Disco", zh: "磁盘清理", es: "Limpiador de disco", de: "Datenträgerbereinigung", fr: "Nettoyage de disque", tr: "Disk Temizleyici", tw: "磁碟清理工具")),
        MItem::new(t!("Безопасное извлечение устройств", "Safely remove hardware", ja: "ハードウェアの安全な取り外し", pt: "Remover hardware com segurança", zh: "安全删除硬件", es: "Quitar hardware de forma segura", de: "Hardware sicher entfernen", fr: "Retirer le périphérique en toute sécurité", tr: "Donanımı güvenle kaldır", tw: "安全地移除硬體")),
        MItem::new(t!("Настройки панели", "Bar settings", ja: "バーの設定", pt: "Configurações da barra", zh: "任务栏设置", es: "Configuración de la barra", de: "Leisteneinstellungen", fr: "Paramètres de la barre", tr: "Çubuk ayarları", tw: "工作列設定", ko: "작업 표시줄 설정")),
    ];
    // one click steps the bar through 100 / 85 / 70 / 55 / 40 %, no need to open the settings
    let op = i18n::style::bar_opacity();
    items.insert(6, MItem::new(tf!("Прозрачность панели: {} % (сменить)", "Bar opacity: {} % (next)", ja: "バーの不透明度: {} % (次へ)", pt: "Opacidade da barra: {} % (próxima)", zh: "任务栏不透明度：{} %（切换）", op)));
    if pu {
        items.insert(7, MItem::new(t!("Удалить мусор Windows (необратимо)", "Remove Windows junk (irreversible)", ja: "Windows の不要なものを削除 (元に戻せません)", pt: "Remover lixo do Windows (irreversível)", zh: "删除 Windows 垃圾文件（不可恢复）", es: "Quitar la basura de Windows (irreversible)", de: "Windows-Ballast entfernen (nicht umkehrbar)", fr: "Supprimer les éléments superflus de Windows (irréversible)", tr: "Windows kalıntılarını sil (geri alınamaz)", tw: "清除 Windows 垃圾檔案（無法復原）")).danger());
    }
    menu(x, None, items, move |i| unsafe {
        let i = if pu && i == 7 { 99 } else { i };
        match i {
            6 => {
                let steps = [100u8, 85, 70, 55, 40];
                let next = steps.iter().position(|&v| v == op).map_or(0, |k| (k + 1) % steps.len());
                i18n::style::set_bar_opacity(steps[next]);
                crate::settings::relook(false);
            }
            0 => open(&wide("ms-settings:")),
            1 => open(&wide("ms-settings:personalization")),
            // with rtaskmgr-win32 installed this is our task manager; a full path because explorer.exe does not search PATH
            2 => open(&wide(&format!(r"{}\System32\taskmgr.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())))),
            3 => open_cleaner(),
            99 => crate::open_purge(),
            // Explorer's tray icon is gone with its taskbar; this is the dialog behind it (#303)
            4 => _ = Command::new(winrust_common::sys_exe("rundll32.exe")).args(["shell32.dll,Control_RunDLL", "hotplug.dll"]).spawn(),
            5 => crate::bar_settings(),
            _ => {}
        }
    });
}

/// Starts the fade-out of the open flyout (it stays as a ghost window until the fade ends).
pub fn close() {
    let h = FH.replace(null_mut());
    if FLY.replace(None) == Some(Kind::Start) {
        start_changed();
    }
    START_HW.store(0, Relaxed);
    READ_TARGET.store(0, Relaxed);
    if h.is_null() {
        return;
    }
    unsafe {
        destroy_rem_edit();
        repaint_bar(); // the search pill drops the typed text
        kill_ghost();
        if winrust_common::motion::enabled() {
            GHOST.set((h, now_ms(), FIN.get()));
            KillTimer(h, 1);
            KillTimer(h, 2);
            SetTimer(h, 3, 15, None);
        } else {
            DestroyWindow(h); // with Windows' animation effects off there is no fade-out
        }
    }
}

/// Closes without the fade (another flyout replaces it, or a fullscreen app needs the screen).
pub fn close_now() {
    close();
    unsafe { kill_ghost() };
}

unsafe fn kill_ghost() {
    let (g, _, _) = GHOST.replace((null_mut(), 0, (0, 0)));
    if !g.is_null() {
        DestroyWindow(g);
    }
}

fn opening_opacity(now: u64) -> f32 {
    if !winrust_common::motion::enabled() {
        return 1.0; // there at once with Windows' animation effects off
    }
    let t = (now.saturating_sub(T0.get()) as f32 / 220.0).min(1.0);
    1.0 - (1.0 - t).powi(3)
}

/// One frame of a flyout fade: opening rises up from the bar while fading in, closing fades out while sinking back down.
unsafe fn anim_step(hw: HWND) {
    let now = now_ms();
    let (g, gt0, gpos) = GHOST.get();
    if hw == g {
        let t = (now.saturating_sub(gt0) as f32 / 150.0).min(1.0);
        let q = t * t;
        SetLayeredWindowAttributes(hw, 0, ((1.0 - q) * 255.0) as u8, LWA_ALPHA);
        SetWindowPos(hw, null_mut(), gpos.0, gpos.1 + (q * sc(10) as f32) as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        if t >= 1.0 {
            kill_ghost();
        }
    } else if hw == FH.get() {
        let p = opening_opacity(now);
        SetLayeredWindowAttributes(hw, 0, (p * 255.0) as u8, LWA_ALPHA);
        let (x, y) = FIN.get();
        SetWindowPos(hw, null_mut(), x, y + ((1.0 - p) * sc(14) as f32) as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        if now.saturating_sub(T0.get()) >= 220 {
            KillTimer(hw, 3);
        }
    } else {
        KillTimer(hw, 3);
    }
}

/// toggle() for a click on the panel's own bar button. The click can deactivate the panel first (closing it), and a
/// plain toggle then opened it again with its animation (#140): a panel of this kind closed that way just now stays closed.
pub fn toggle_click(k: Kind) {
    let (dk, t) = DEACT.replace((None, 0));
    if dk == Some(k) && unsafe { now_ms() }.saturating_sub(t) < 400 {
        return;
    }
    toggle(k);
}

/// What is typed into Start's search while it is open: the bar's search pill shows it (#228).
pub(crate) fn typed() -> Option<String> {
    (FLY.get() == Some(Kind::Start)).then(|| QUERY.with_borrow(|q| q.clone()))
}

/// Puts the just opened Start panel over the bar's search pill, its left edge at screen `x` (#228).
pub(crate) fn move_over_pill(x: i32) {
    let x = x.min(unsafe { GetSystemMetrics(SM_CXSCREEN) } - sc(size(Kind::Start).0) - sc(8)).max(sc(8));
    let y = FIN.get().1;
    FIN.set((x, y));
    unsafe { SetWindowPos(FH.get(), null_mut(), x, y + sc(14), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
}

// Re-evaluate visibility after the flyout transition, even if the fullscreen poll is asleep.
fn start_changed() {
    let bar = BAR.load(Relaxed) as HWND;
    if !bar.is_null() {
        unsafe { PostMessageW(bar, START_CHANGED, 0, 0) };
    }
}

unsafe fn repaint_bar() {
    InvalidateRect(crate::BAR.load(Relaxed) as HWND, null(), 0);
}

/// Moves the just opened panel next to another monitor's bar (`bar`, screen coordinates).
pub(crate) fn move_to_bar(k: Kind, bar: RECT, top: bool) {
    if !is_open(k) {
        return;
    }
    let (w, h) = (sc(size(k).0), sc(size(k).1));
    let x = if k == Kind::Start { (bar.left + bar.right - w) / 2 } else { bar.right - w - sc(8) };
    let y = if top { bar.bottom + sc(8) } else { bar.top - sc(8) - h };
    // a shorter monitor than the main one: keep the top (Start's search field) on it, the bar may cover the bottom (#474)
    let mut mi: MONITORINFO = unsafe { zeroed() };
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let y = if unsafe { GetMonitorInfoW(MonitorFromRect(&bar, MONITOR_DEFAULTTONEAREST), &mut mi) } != 0 { y.max(mi.rcMonitor.top + sc(8)) } else { y };
    FIN.set((x, y));
    FIN_TOP.set(top);
    unsafe { SetWindowPos(FH.get(), null_mut(), x, y + sc(14), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
}

/// A menu opened from a second bar: centered on the click's screen x like the primary bar's, clamped into
/// that click's own monitor (`SM_CXSCREEN` in toggle() only knows the primary one) and above/below `bar`.
pub(crate) fn menu_at(cx: i32, bar: RECT, top: bool) {
    if !is_open(Kind::Menu) {
        return;
    }
    let (w, h) = (sc(size(Kind::Menu).0), sc(size(Kind::Menu).1));
    let x = (cx - w / 2).min(bar.right - w - sc(8)).max(bar.left + sc(8));
    let y = if top { bar.bottom + sc(8) } else { bar.top - sc(8) - h };
    MENU_X.set(x);
    FIN.set((x, y));
    FIN_TOP.set(top);
    unsafe { SetWindowPos(FH.get(), null_mut(), x, y + sc(14), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
}

/// Preserve the monitor and the edge the flyout was attached to, including during its slide-in.
unsafe fn resize_state_panel(hw: HWND, k: Kind) {
    let (w, h) = (sc(size(k).0), sc(size(k).1));
    let mut r: RECT = zeroed();
    if GetClientRect(hw, &mut r) == 0 || (r.right, r.bottom) == (w, h) { return; }
    let (x, y) = FIN.get();
    let y = if FIN_TOP.get() { y } else { y + r.bottom - h };
    FIN.set((x, y));
    let offset = ((1.0 - opening_opacity(now_ms())) * sc(14) as f32) as i32;
    SetWindowPos(hw, null_mut(), x, y + offset, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    SetWindowRgn(hw, CreateRoundRectRgn(0, 0, w + 1, h + 1, rr(16), rr(16)), 1);
}

unsafe fn begin_state_reads(hw: HWND, k: Kind) {
    if !matches!(k, Kind::Quick | Kind::Wifi | Kind::Bt) {
        return;
    }
    READ_GENERATION.set(READ_GENERATION.get() + 1);
    READ_TARGET.store(hw as isize, Relaxed);
    SCAN_NETWORKS.set(k == Kind::Wifi);
    NET_READ.with_borrow_mut(|slot| slot.set_requested(matches!(k, Kind::Quick | Kind::Wifi)));
    QUICK_READ.with_borrow_mut(|slot| slot.set_requested(k == Kind::Quick));
    BRIGHT_READ.with_borrow_mut(|slot| slot.set_requested(k == Kind::Quick));
    BT_READ.with_borrow_mut(|slot| slot.set_requested(k == Kind::Bt));
    deliver_reads(hw, k);
}

pub fn toggle(k: Kind) {
    // The panel counts as open only while its window is alive: Alt+F4 (or anything else destroying the window behind our
    // back) leaves the state saying "open", and then every Win press would only "close" a dead window and never open a new
    // one — the button looks dead until the bar restarts.
    if FLY.get() == Some(k) && unsafe { IsWindow(FH.get()) } != 0 {
        return close();
    }
    // No debounce here: a Win press right after the panel closed (or while it is still fading out) must open it. The bar is
    // WS_EX_NOACTIVATE, so the click that closes the panel never comes back as a second toggle of its own.
    close();
    unsafe {
        HV.with_borrow_mut(|m| m.retain(|k, _| *k < 1_000_000)); // flyout keys are >= 1_000_000: no stale glow from the last panel
        CTX.set(None);
        QUERY.set(String::new());
        QUERY_GEN.set(QUERY_GEN.get().wrapping_add(1));
        SELALL.set(false);
        SCROLL.set(0);
        SEL.set(0);
        PASS.set(None);
        NOTE.set(String::new());
        OVER.set(None);
        ICON_PX_ATOM.store(icon_px(), Relaxed);
        let mut t: SYSTEMTIME = zeroed();
        GetLocalTime(&mut t);
        CAL.set((t.wYear as i32, t.wMonth as i32));
        SELDAY.set((0, 0, 0)); // each opening starts on today
        REM_TEXT.set(String::new());
        REM_PAST.set(false);
        match k {
            Kind::Wifi => {
                // Until the first reply, do not offer an adapter/network from a previous opening.
                NETS.set(Vec::new());
                CONN.set(None);
                NO_ACCESS.set(false);
                NET_READY.set(false);
            }
            Kind::Quick => {
                read_volume();
                crate::quick::refresh();
            }
            Kind::Bt => {
                BT_DEVS.set(Vec::new());
                BT_READY.set(false);
                BT_BUSY.set(None);
                BT_ON.set(crate::quick::bluetooth());
                if let Ok(mut n) = BT_NOTE.lock() {
                    *n = None;
                }
            }
            Kind::Cal => crate::notif::refresh(),
            Kind::Start => {
                pinned_load(); // the search card (rs-launcher) can add to this list from another process
                let empty = APPS.lock().unwrap().is_empty();
                let stale = now_ms().saturating_sub(LAST_APPS_LOAD.load(Relaxed)) >= 60_000;
                if empty || stale {
                    std::thread::spawn(load_apps); // refresh at most once a minute, never blocking Start open
                }
            }
            _ => {}
        }
        let (w, h) = (sc(size(k).0), sc(size(k).1));
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let x = if vert() { side_x(w) } else { match k {
            Kind::Start => if i18n::style::start_left() || i18n::style::align_left() { sc(8) } else { (sw - w) / 2 },
            Kind::Menu => MENU_X.get().min(sw - w - sc(8)).max(sc(8)),
            _ => sw - w - sc(8),
        } };
        let class = wide("topbar_fly");
        // min/max, not clamp: a page taller than the screen (the bar page at 150 %) made clamp panic and the menu never
        // showed on a side bar (#271)
        let fy = if vert() && k == Kind::Menu { (MENU_X.get() - h / 2).min(GetSystemMetrics(SM_CYSCREEN) - h - sc(8)).max(sc(8)) } else { pop_y(h) }; // above the bar (below it at the top of the screen)
        let hw = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED, class.as_ptr(), null(), WS_POPUP | WS_CLIPCHILDREN, x, fy + sc(14), w, h, null_mut(), null_mut(), GetModuleHandleW(null()), null());
        if hw.is_null() { return; }
        SetLayeredWindowAttributes(hw, 0, 0, LWA_ALPHA); // starts invisible, anim_step fades it in
        if k == Kind::Start {
            // accept file drops (an app dragged onto the panel is added to Start); the bar may be elevated, so lift UIPI for them
            DragAcceptFiles(hw, 1);
            for m in [WM_DROPFILES, 0x49 /* WM_COPYGLOBALDATA */, WM_COPYDATA] {
                ChangeWindowMessageFilterEx(hw, m, MSGFLT_ALLOW, null_mut());
            }
            START_HW.store(hw as isize, Relaxed);
            drain_ready_icons(); // absorb any icons pre-warmed at startup before the first paint
        }
        FIN.set((x, fy));
        FIN_TOP.set(at_top());
        T0.set(now_ms());
        SetWindowRgn(hw, CreateRoundRectRgn(0, 0, w + 1, h + 1, rr(16), rr(16)), 1);
        FH.set(hw);
        FLY.set(Some(k));
        if k == Kind::Cal {
            create_rem_edit(hw);
        }
        if k == Kind::Start {
            start_changed();
        }
        begin_state_reads(hw, k);
        ShowWindow(hw, SW_SHOW);
        if k == Kind::Start {
            // The fade changes only opacity and position. Draw Start before it begins.
            RedrawWindow(hw, null(), null_mut(), RDW_INVALIDATE | RDW_UPDATENOW);
        }
        force_fg(hw);
        PostMessageW(hw, winrust_common::fg::WM_FORCE, 0, 0);
        if k == Kind::Cal {
            focus_rem_edit();
        }
        if matches!(k, Kind::Quick | Kind::Wifi | Kind::Bt | Kind::Cal) {
            SetTimer(hw, 1, 1000, None);
        }
        SetTimer(hw, 3, 15, None); // anim_step fades it in; with motion off the first frame is already the final one
    }
}

// ---------- actions ----------

unsafe fn slide(a: Act, x: i32, rect: RECT) {
    let span = crate::slider::Span::track(rect.left, rect.right, sc(8), sc(8));
    if a == Act::VolSlide {
        // write only when the level changes: fast drags skip redundant audio endpoint COM calls (#1128)
        if let Some(v) = crate::slider::volume_at(VOL.get().0, x, span).1 {
            set_volume(v);
        }
    } else if let Some(v) = crate::slider::brightness_at(BRIGHT.get(), x, span).1 {
        BRIGHT.set(v); // the drag takes effect as it moves, without rewriting the same level (#558)
    }
}

/// Wi-Fi radio on/off (the Wi-Fi tile), software radio of every adapter (first PHY of each).
unsafe fn wifi_radio(on: bool) {
    NET_READ.with_borrow_mut(ReadSlot::invalidate);
    crate::quick::set_wifi(on, move || unsafe { wifi_radio_wlan(on) });
}

/// The adapter's own software radio switch (the fallback): it cannot undo what Windows' radio manager switched off.
unsafe fn wifi_radio_wlan(on: bool) {
    for_each_wlan(|h, g| {
        let s = WLAN_PHY_RADIO_STATE { dwPhyIndex: 0, dot11SoftwareRadioState: if on { dot11_radio_state_on } else { dot11_radio_state_off }, dot11HardwareRadioState: dot11_radio_state_on };
        WlanSetInterface(h, g, wlan_intf_opcode_radio_state, size_of::<WLAN_PHY_RADIO_STATE>() as u32, &s as *const _ as *const _, null());
    });
}

/// Starts the i-th app of the filtered Start list and counts the launch (search ranks by it). false = no such row.
unsafe fn launch(i: usize) -> bool {
    let Some(app) = filtered().get(i).and_then(|&ai| APPS.lock().unwrap().get(ai).cloned()) else { return false };
    if let Some(g) = app.path_str.strip_prefix(GROUP) {
        let mut open = OPEN_GROUP.lock().unwrap();
        *open = if *open == g { String::new() } else { g.to_string() };
        OPEN_GROUP_GEN.set(OPEN_GROUP_GEN.get().wrapping_add(1));
        InvalidateRect(FH.get(), null(), 0);
        return false; // the panel stays
    }
    if app.is_store {
        bump_name(&app.name); // open() counts only .lnk files
    }
    open(&app.path);
    true
}

/// Right-click menu of a Start app: open, open as administrator, show the shortcut's folder.
unsafe fn app_menu(hw: HWND, i: usize, x: i32, y: i32) {
    let Some(lnk) = filtered().get(i).and_then(|&ai| APPS.lock().unwrap().get(ai).map(|a| a.path.clone())) else { return };
    let m = CreatePopupMenu();
    let path = wstr(&lnk);
    if path.starts_with(GROUP) {
        DestroyMenu(m);
        return;
    }
    let file = !path.starts_with("shell:"); // Store apps have no file to run elevated or to show in a folder
    let pin_label = if start_pinned(&path) { t!("Убрать из Пуска", "Remove from Start", ja: "スタートから削除", pt: "Remover do Iniciar", zh: "从开始菜单移除", es: "Quitar de Inicio", de: "Aus Start entfernen", fr: "Retirer de Démarrer", tr: "Başlat'tan kaldır", tw: "從開始功能表移除") } else { t!("Добавить в Пуск", "Add to Start", ja: "スタートに追加", pt: "Adicionar ao Iniciar", zh: "添加到开始菜单", es: "Agregar a Inicio", de: "Zu Start hinzufügen", fr: "Ajouter à Démarrer", tr: "Başlat'a ekle", tw: "新增至開始功能表", ko: "시작 메뉴에 추가") };
    let menu = [
        (1, t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기")),
        (2, t!("Запуск от имени администратора", "Run as administrator", ja: "管理者として実行", pt: "Executar como administrador", zh: "以管理员身份运行", es: "Ejecutar como administrador", de: "Als Administrator ausführen", fr: "Exécuter en tant qu’administrateur", tr: "Yönetici olarak çalıştır", tw: "以系統管理員身分執行", ko: "관리자 권한으로 실행")),
        (3, t!("Расположение файла", "Open file location", ja: "ファイルの場所を開く", pt: "Abrir local do arquivo", zh: "打开文件所在位置", es: "Abrir ubicación del archivo", de: "Dateispeicherort öffnen", fr: "Ouvrir l’emplacement du fichier", tr: "Dosya konumunu aç", tw: "開啟檔案位置")),
        (4, pin_label),
    ];
    for (id, label) in menu {
        if file || id == 1 || id == 4 {
            AppendMenuW(m, MF_STRING, id, wide(label).as_ptr());
        }
    }
    let mut pt = POINT { x, y };
    ClientToScreen(hw, &mut pt);
    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hw, null());
    DestroyMenu(m);
    match cmd {
        1 => _ = launch(i),
        2 => {
            ShellExecuteW(null_mut(), wide("runas").as_ptr(), lnk.as_ptr(), null(), null(), SW_SHOWNORMAL);
        }
        3 => {
            let p = String::from_utf16_lossy(&lnk[..lnk.len().saturating_sub(1)]);
            winrust_common::reveal(&p);
        }
        4 => {
            start_toggle(&path);
            return; // stay open, the list just changed
        }
        _ => return,
    }
    close();
}

fn output_title() -> &'static str {
    t!("Вывод звука", "Audio output", ja: "音声出力", pt: "Saída de áudio", zh: "音频输出")
}

fn output_items(devices: &[winrust_common::audio::Dev]) -> Vec<MItem> {
    devices.iter().enumerate().map(|(i, dev)| {
        // Prefix duplicates so the number survives truncation on a narrow menu.
        let same = |d: &&winrust_common::audio::Dev| d.name == dev.name;
        let label = if devices.iter().filter(same).nth(1).is_some() {
            format!("{}. {}", devices[..i].iter().filter(same).count() + 1, dev.name)
        } else {
            dev.name.clone()
        };
        MItem::new(label).on(dev.default)
    }).collect()
}

unsafe fn output_menu() {
    use winrust_common::audio;
    let devices = audio::devices(false);
    if devices.is_empty() {
        let msg = t!("Нет доступных устройств вывода", "No audio outputs available", ja: "使用可能な出力デバイスがありません", pt: "Nenhuma saída disponível", zh: "没有可用的音频输出设备");
        MessageBoxW(FH.get(), wide(msg).as_ptr(), wide(output_title()).as_ptr(), MB_OK | MB_ICONINFORMATION);
        return;
    }
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let head = (null_mut(), "\u{E767}", output_title().into(), String::new());
    // Keep the original IDs even if a headset disconnects while the menu is open.
    menu(if vert() { pt.y } else { pt.x }, Some(head), output_items(&devices), move |i| {
        let Some(dev) = devices.get(i) else { return };
        let current = audio::default_device(false).and_then(|d| audio::dev_id(&d));
        if current.as_ref() != Some(&dev.id) && !audio::set_default(&dev.id) {
            let msg = t!("Не удалось сменить устройство вывода", "Could not switch audio output", ja: "音声出力を切り替えられませんでした", pt: "Não foi possível trocar a saída de áudio", zh: "切换音频输出失败，请检查设备连接");
            MessageBoxW(null_mut(), wide(msg).as_ptr(), wide(output_title()).as_ptr(), MB_OK | MB_ICONWARNING);
        }
        toggle(Kind::Quick);
    });
}

unsafe fn run_act(a: Act, rect: RECT, x: i32) {
    match a {
        Act::VolSlide | Act::BrightSlide => {
            if a == Act::BrightSlide {
                BRIGHT_READ.with_borrow_mut(ReadSlot::invalidate);
            } else {
                read_volume();
            }
            DRAG.set(if a == Act::VolSlide { 1 } else { 2 });
            SetCapture(FH.get());
            slide(a, x, rect);
        }
        Act::WifiMore => toggle(Kind::Wifi),
        Act::BtMore => toggle(Kind::Bt),
        Act::BtSwitch => match BT_ON.get().or_else(crate::quick::bluetooth) {
            Some(on) => {
                let next = !on;
                BT_ON.set(Some(next));
                NOTE.set(String::new());
                if next {
                    BT_READY.set(false);
                } else {
                    BT_DEVS.set(Vec::new());
                    BT_BUSY.set(None);
                }
                crate::quick::set(false, next);
                resize_state_panel(FH.get(), Kind::Bt);
                InvalidateRect(FH.get(), null(), 0);
            }
            None => {
                crate::quick::refresh();
                open(&wide("ms-settings:bluetooth"));
                close();
            }
        },
        Act::BtScan => {
            BT_SCAN_SPIN.set(now_ms());
            bt_devices_changed();
            InvalidateRect(FH.get(), null(), 0);
        }
        Act::BtDev(i) => {
            let dev = BT_DEVS.with_borrow(|d| d.get(i).cloned());
            if let Some(d) = dev.filter(|d| !d.connected) && BT_BUSY.with_borrow(|b| b.as_ref().is_none_or(|(id, _, _)| *id != d.id)) {
                bt_toggle_conn(d, true);
                InvalidateRect(FH.get(), null(), 0);
            }
        }
        Act::BtOff(i) => {
            let dev = BT_DEVS.with_borrow(|d| d.get(i).cloned());
            if let Some(d) = dev.filter(|d| d.connected) && BT_BUSY.with_borrow(|b| b.as_ref().is_none_or(|(id, _, _)| *id != d.id)) {
                bt_toggle_conn(d, false);
                InvalidateRect(FH.get(), null(), 0);
            }
        }
        Act::WifiScan => {
            SCAN_SPIN.set(now_ms());
            SCAN_NETWORKS.set(true);
            NET_READ.with_borrow_mut(ReadSlot::request);
            deliver_reads(FH.get(), Kind::Wifi); // the 1 s timer then shows what the scan finds
            InvalidateRect(FH.get(), null(), 0);
        }
        Act::WifiSwitch => wifi_radio(WIFI.get() < 0 && NETS.with_borrow(|n| n.is_empty())),
        Act::Tile(i) => match i {
            0 => wifi_radio(WIFI.get() < 0),
            5 => {
                close();
                keys(&[VK_LWIN, VK_CONTROL, b'L' as u16]); // live captions
            }
            1 => match crate::quick::bluetooth() {
                Some(on) => crate::quick::set(false, !on),
                None => {
                    // no answer from the radio list (still reading, or Windows hides it from us): do not sit silent, show Windows' page
                    crate::quick::refresh();
                    NOTE.set(t!("Нет данных о Bluetooth, открываю параметры", "No Bluetooth state, opening Settings", ja: "Bluetooth の状態を取得できません。設定を開きます", pt: "Sem estado do Bluetooth, abrindo as Configurações", zh: "无法获取蓝牙状态，正在打开设置", es: "Sin estado de Bluetooth; abriendo Configuración", de: "Kein Bluetooth-Status, Einstellungen werden geöffnet", fr: "État Bluetooth indisponible, ouverture des Paramètres", tr: "Bluetooth durumu alınamadı, Ayarlar açılıyor", tw: "無法取得藍牙狀態，正在開啟設定").into());
                    open(&wide("ms-settings:bluetooth"));
                    close();
                }
            },
            2 => {
                NET_READ.with_borrow_mut(ReadSlot::invalidate);
                crate::quick::set(true, !crate::quick::airplane().unwrap_or(false));
            }
            3 => {
                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                let (nar, mag) = (crate::quick::running("Narrator.exe"), crate::quick::running("Magnify.exe"));
                let (sticky, filter) = (crate::quick::sticky_keys(), crate::quick::filter_keys());
                let items = vec![
                    MItem::new(t!("Экранный диктор", "Narrator", ja: "ナレーター", pt: "Narrador", zh: "讲述人", es: "Narrador", de: "Sprachausgabe", fr: "Narrateur", tr: "Ekran Okuyucusu", tw: "朗讀程式")).hint("Win+Ctrl+Enter").on(nar),
                    MItem::new(t!("Экранная лупа", "Magnifier", ja: "拡大鏡", pt: "Lupa", zh: "放大镜", es: "Lupa", de: "Bildschirmlupe", fr: "Loupe", tr: "Büyüteç", tw: "放大鏡")).hint("Win +/Esc").on(mag),
                    MItem::new(t!("Залипание клавиш", "Sticky keys", ja: "固定キー機能", pt: "Teclas de Aderência", zh: "粘滞键", es: "Teclas especiales", de: "Einrastfunktion", fr: "Touches rémanentes", tr: "Yapışkan Tuşlar", tw: "相黏鍵")).on(sticky).sep(),
                    MItem::new(t!("Фильтрация ввода", "Filter keys", ja: "フィルター キー機能", pt: "Teclas de Filtro", zh: "筛选键", es: "Teclas filtro", de: "Anschlagverzögerung", fr: "Touches filtres", tr: "Filtre Tuşları", tw: "篩選鍵")).on(filter),
                ];
                menu(pt.x, None, items, move |i| match i {
                    0 => keys(&[VK_LWIN, VK_CONTROL, VK_RETURN]),
                    1 => keys(if mag { &[VK_LWIN, VK_ESCAPE] } else { &[VK_LWIN, VK_OEM_PLUS] }),
                    2 => crate::quick::set_keys(false, !sticky),
                    _ => crate::quick::set_keys(true, !filter),
                });
            }
            4 => {
                crate::quick::set_energy_saver(!crate::quick::energy_saver());
                quick_changed();
            }
            6 => match crate::quick::hotspot() {
                Some(on) => crate::quick::set_hotspot(!on),
                None => {
                    NOTE.set(t!("Нет подключения к интернету для раздачи, открываю параметры", "No internet connection to share, opening Settings", ja: "共有できるインターネット接続がありません。設定を開きます", pt: "Sem conexão com a internet para compartilhar, abrindo as Configurações", zh: "没有可共享的互联网连接，正在打开设置", es: "No hay conexión a internet para compartir, abriendo Configuración", de: "Keine Internetverbindung zum Teilen, Einstellungen werden geöffnet", fr: "Aucune connexion Internet à partager, ouverture des Paramètres", tr: "Paylaşılacak internet bağlantısı yok, Ayarlar açılıyor", tw: "沒有可分享的網際網路連線，正在開啟設定").into());
                    open(&wide("ms-settings:network-mobilehotspot"));
                    close();
                }
            },
            7 => {
                if !crate::quick::set_night_light(!crate::quick::night_light().unwrap_or(false)) {
                    open(&wide("ms-settings:nightlight")); // no state of its own yet (never set up) or an unknown layout
                    close();
                } else {
                    quick_changed();
                }
            }
            8 => {
                close();
                let _ = std::process::Command::new("DisplaySwitch.exe").spawn(); // Win+P's own panel; it needs no Explorer
            }
            _ => {}
        },
        Act::Media(j) => {
            if crate::quick::MEDIA.lock().unwrap().is_some() {
                crate::quick::media(j);
            }
        }
        Act::Mute => toggle_mute(),
        Act::Outputs => output_menu(),
        Act::Menu(i) => {
            close();
            if let Some(pick) = MPICK.take() {
                pick(i as usize);
            }
        }
        Act::MenuClose(i) => {
            close();
            MPICK.take();
            if let Some(shut) = MCLOSE.take() {
                shut(i as usize);
            }
        }
        Act::Settings(u) => {
            open(&wide(u));
            close();
        }
        Act::Keyboard => touch_keyboard(), // the panel stays open: the keys go to its search field
        Act::Store => {
            if open_store() {
                close();
            } else {
                note(t!("Магазин модов работает вместе с поиском rust-search: установите его в WinRust", "The mod store comes with rust-search: install it from WinRust", ja: "MOD ストアは rust-search と一緒に動作します: WinRust でインストールしてください", pt: "A loja de mods vem com o rust-search: instale-o pela WinRust", zh: "模组商店需要 rust-search：请在 WinRust 中安装", es: "La tienda de mods viene con rust-search: instálalo desde WinRust", de: "Der Mod-Store gehört zu rust-search: Installieren Sie es über WinRust", fr: "La boutique de mods est fournie avec rust-search : installez-le depuis WinRust", tr: "Mod mağazası rust-search ile gelir; WinRust üzerinden yükle", tw: "模組商店隨附於 rust-search：請從 WinRust 安裝"));
            }
        }
        Act::CalPrev | Act::CalNext => {
            let (mut y, mut m) = CAL.get();
            m += if a == Act::CalNext { 1 } else { -1 };
            (y, m) = if m < 1 { (y - 1, 12) } else if m > 12 { (y + 1, 1) } else { (y, m) };
            CAL.set((y, m));
        }
        Act::Note(id) => crate::notif::dismiss(id),
        Act::NoteOpen(id) => crate::notif::open(id),
        Act::NoteClear => crate::notif::clear(),
        Act::NoteGroup(key) => crate::notif::toggle_collapsed(key),
        Act::NoteClearApp(key) => crate::notif::dismiss_app(key),
        Act::CalToday => {
            let mut t: SYSTEMTIME = zeroed();
            GetLocalTime(&mut t);
            CAL.set((t.wYear as i32, t.wMonth as i32));
            SELDAY.set((0, 0, 0));
            focus_rem_edit();
        }
        Act::CalDay(d) => {
            let (y, m) = CAL.get();
            SELDAY.set((y, m, d));
            focus_rem_edit();
        }
        Act::RemInput => {
            force_fg(FH.get());
            focus_rem_edit();
        }
        Act::RemAdd => {
            REM_PAST.set(false);
            rem_commit();
            focus_rem_edit();
        }
        Act::RemDel(i) => {
            if let Some(r) = crate::rem::on_day(pick_day()).get(i) {
                crate::rem::remove(r);
            }
        }
        Act::Net(i) => {
            let n = NETS.with_borrow(|n| n.get(i).map(|n| (n.connected, n.profile.clone(), n.auth, n.secure, n.ssid.clone(), n.g)));
            let Some((connected, profile, auth, secure, ssid, iface)) = n else { return };
            if connected {
                // the card is information; its Disconnect button is the action
            } else if let Some(p) = profile {
                wifi_connect(&p, &iface);
                start_connecting(&ssid);
            } else if !secure {
                NETS.with_borrow(|l| wifi_join(&l[i], ""));
            } else if matches!(auth, 4 | 7 | 8 | 9) {
                PASS.set(Some((i, String::new())));
            } else {
                open(&wide("ms-settings:network-wifi"));
                close();
            }
        }
        Act::NetOff(i) => {
            // only the clicked network's adapter: a second adapter keeps its connection (#1335)
            if let Some(g) = NETS.with_borrow(|n| disconnect_target(n, i)) {
                with_iface(&g, |h, g| _ = WlanDisconnect(h, g, null()));
            }
            CONNECTING.set(None);
            NOTE.set(t!("Отключено", "Disconnected", ja: "切断", pt: "Desconectado", zh: "已断开", es: "Desconectado", de: "Getrennt", fr: "Déconnecté", tr: "Bağlı değil", tw: "已中斷連線").into());
            networks_changed();
        }
        Act::Ctx(j) => {
            let Some((ssid, ..)) = CTX.take() else { return };
            match ctx_items(&ssid).get(j as usize).map(|i| i.1) {
                Some(0) => {
                    if let Some(i) = NETS.with_borrow(|n| n.iter().position(|n| n.ssid == ssid)) {
                        run_act(Act::Net(i), rect, x);
                    }
                }
                Some(1) => {
                    if let Some(i) = NETS.with_borrow(|n| n.iter().position(|n| n.ssid == ssid)) {
                        run_act(Act::NetOff(i), rect, x);
                    }
                }
                Some(2) => forget(&ssid),
                Some(3) => {
                    open(&wide("ms-settings:network-wifisettings"));
                    close();
                }
                _ => {}
            }
        }
        Act::App(i) => {
            if launch(i) {
                close();
            }
        }
        Act::Power(p) => {
            close();
            if p == 0 {
                let _ = Command::new(winrust_common::sys_exe("rundll32.exe")).args(["user32.dll,LockWorkStation"]).creation_flags(NO_WINDOW).spawn();
            } else {
                // on its own thread: the call returns only after wake-up
                std::thread::spawn(sleep_now);
            }
        }
    }
}

pub use winrust_common::power::sleep_now;

