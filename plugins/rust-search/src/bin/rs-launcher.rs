// Alt+Space opens a search card; results come from the `rs --serve` services (one pipe per drive).
// Type to search, Up/Down (or mouse) to pick, Enter to open, Ctrl+Enter to show in Explorer, Esc to close.
// `rs-launcher --autostart` registers it to start at logon.
//
// Everything is drawn by hand into one back buffer (GDI+ for the anti-aliased shapes, GDI for ClearType
// text), so the window can animate: fade + slide on show, a selection highlight that glides between
// rows, and a height that eases as results come and go.
#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
#[path = "../common.rs"]
mod common;
#[path = "../bookmarks.rs"]
mod bookmarks;
#[path = "../expander.rs"]
mod expander;
#[path = "../regsweep.rs"]
mod regsweep;
#[path = "../run.rs"]
#[allow(unused_imports, dead_code)] // the typed-folder rows of run::suggest (Folder, read_folder, typed_folder) are not wired into this launcher
mod run;
#[path = "../quick.rs"]
mod quick;
#[path = "../script.rs"]
mod script;
#[path = "../signed.rs"]
mod signed;
#[path = "../store_win.rs"]
mod store_win;
#[path = "../script_host.rs"]
mod script_host;
#[path = "../mods_rt.rs"]
mod mods_rt;
#[path = "../recent.rs"]
mod recent;
#[path = "../launcher_actions.rs"]
mod launcher_actions;
use launcher_actions::*;
#[path = "../launcher_draw.rs"]
mod launcher_draw;
use launcher_draw::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Dwm::DwmSetWindowAttribute,
        Gdi::*,
        GdiPlus::{
            FillModeAlternate, GdipAddPathArc, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipFillPath,
            GdipSetSmoothingMode, GdiplusStartup, GdiplusStartupInput, GpBrush, GpGraphics, GpPath, GpSolidFill, SmoothingModeAntiAlias,
        },
    },
    Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::*,
        Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_SILENT, SHFILEINFOW, SHFILEOPSTRUCTW, SHFileOperationW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
            ShellExecuteW,
        },
        WindowsAndMessaging::*,
    },
};

type Rgb = (u8, u8, u8);
// Colours of the WinRust style the topbar gear picks (normal, terminal, dock, tiling): the same palette as the bar.
use winrust_common::content;
use winrust_common::style::{pal, style, ui_face};
fn cr(c: u32) -> Rgb {
    (c as u8, (c >> 8) as u8, (c >> 16) as u8)
}
fn mixc(a: u32, b: u32, t: f32) -> u32 {
    let ch = |sh: u32| (((a >> sh) & 255) as f32 + ((((b >> sh) & 255) as f32) - ((a >> sh) & 255) as f32) * t) as u32;
    ch(0) | ch(8) << 8 | ch(16) << 16
}
fn c_bg() -> Rgb {
    cr(pal().bg)
}
fn c_border() -> Rgb {
    cr(pal().line)
}
fn c_sel() -> Rgb {
    cr(pal().active)
}
fn c_accent() -> Rgb {
    cr(pal().accent)
}
fn c_text() -> Rgb {
    cr(pal().text)
}
fn c_dim() -> Rgb {
    cr(pal().dim)
}
fn c_faint() -> Rgb {
    cr(mixc(pal().dim, pal().bg, 0.4))
}
fn c_menu_bg() -> Rgb {
    cr(mixc(pal().bg, pal().line, 0.5))
}
fn c_menu_hot() -> Rgb {
    cr(pal().active)
}

// logical pixels; multiplied by the screen scale when used
const W: i32 = 680;
const INPUT_H: i32 = 64;
const ROW_H: i32 = 52;
const PAD: i32 = 8;
const FOOT_H: i32 = 34;
const MAX_ROWS: usize = 7;
const RADIUS: i32 = 14;

const T_DEBOUNCE: usize = 1;
const T_ANIM: usize = 2;
const T_CARET: usize = 3;
const T_SHORTCUTS: usize = 5;

const F_INPUT: usize = 0;
const F_NAME: usize = 1;
const F_PATH: usize = 2;
const F_ICON: usize = 3;
const F_HINT: usize = 4;

#[derive(Default)]
struct St {
    scale: f32,
    round_with_region: bool, // DWM could not round the corners (Windows 10): clip with a region instead
    fonts: [isize; 5],
    text: Vec<u16>,
    pending_input: Option<u16>,
    results: Vec<String>,
    recent: bool, // `results` is the search history (empty query), not an answer to a query
    top: usize, // first visible result
    sel: usize,
    sel_f: f32, // animated selection row, relative to `top`
    height: f32,
    th: f32, // target height
    alpha: f32,
    ta: f32, // target alpha
    slide: f32,
    x: i32,
    y: i32,
    last: Option<Instant>,
    caret: bool,
    all: bool, // Ctrl+A: the whole field is selected
    mouse: (i32, i32),
    icons: HashMap<String, isize>,
    rename: Option<String>, // full path being renamed in the input box
    saved: Vec<u16>,        // the search text to restore when the rename ends
    busy: bool,             // a dialog is up: losing focus must not close the card
    menu: Option<MenuSt>,
    purge: Option<Purge>,
    run: bool,              // Run mode (Win+R through the topbar): rows are commands, Enter starts the selected one
    browsing_list: bool,    // true after Up/Down navigation so Space can trigger QuickLook without breaking multi-word typing
    run_src: Vec<run::Src>, // where each row of `results` comes from, in Run mode
    programs: Vec<String>,  // what Run can start by name (PATH, App Paths): read when Run mode opens
    mods: Vec<winrust_common::mods::Mod>, // the user's mods, re-read on every open
    pins: Vec<String>,      // results pinned to the top of search (right-click menu), re-read on every open
    mod_keys: Vec<String>,  // command of each registered mod hotkey (hotkey id = MOD_KEY0 + index)
    scripts: Vec<(std::path::PathBuf, std::time::SystemTime, Option<std::sync::Arc<script::Script>>)>, // loaded script mods (None: failed)
    ime: Option<(i32, i32, i32)>, // (caret x, composition y, candidate y) for the TSF fallback, see `place_ime`
}
thread_local!(static ST: RefCell<St> = RefCell::new(St::default()));

// Keep borrows short: window messages re-enter the proc, so never call Win32 from inside `f`.
fn st<R>(f: impl FnOnce(&mut St) -> R) -> R {
    ST.with(|s| f(&mut s.borrow_mut()))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn rgb(c: Rgb) -> u32 {
    c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16
}
fn argb(c: Rgb) -> u32 {
    0xff00_0000 | (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32
}

/// Asks every drive's service, in drive order; a drive whose service is down or busy is skipped.
fn ask(q: &str) -> Vec<String> {
    winrust_common::search::ask_all(q)
}

fn is_app(path: &str) -> bool {
    let l = path.to_lowercase();
    l.ends_with(".lnk") && l.contains("\\start menu\\programs\\")
}

/// (title, subtitle) for a result row.
fn labels(path: &str) -> (String, String) {
    use winrust_common::{apps, t};
    if let Some((a, b, ..)) = quick::split(path) {
        return (a.into(), b.into());
    }
    let application = || t!("Приложение", "Application", ja: "アプリケーション", pt: "Aplicativo", zh: "应用", es: "Aplicación", de: "Anwendung", tr: "Uygulama", tw: "應用程式", ko: "앱").to_string();
    // an app found by its name in the Apps folder (a Store app has no file to show)
    if let Some(id) = apps::id_of(path) {
        return (apps::name_of(path).unwrap_or_else(|| id.to_string()), application());
    }
    let (dir, file) = path.rsplit_once('\\').unwrap_or(("", path));
    if is_app(path) {
        let stem = file.trim_end_matches(".lnk").trim_end_matches(".LNK");
        (winrust_common::tables::start_name(stem).to_owned(), application())
    } else {
        (file.to_string(), dir.to_string())
    }
}

/// (title, subtitle) for a Run mode row.
fn run_labels(line: &str, src: Option<run::Src>) -> (String, String) {
    use winrust_common::t;
    let desc = |i: usize| {
        winrust_common::tables::extra(run::KNOWN[i].2, t!(run::KNOWN[i].1, run::KNOWN[i].2, ja: run::KNOWN[i].3, pt: run::KNOWN[i].4, zh: run::KNOWN[i].5))
    };
    let known = run::describe(line).map(desc); // a typed or recent command we know gets its description too
    match src {
        Some(run::Src::Typed) => (line.to_string(), known.unwrap_or(t!("Выполнить", "Run", ja: "実行", pt: "Executar", zh: "运行", es: "Ejecutar", de: "Ausführen", fr: "Exécuter", tr: "Çalıştır", tw: "執行", ko: "실행")).into()),
        Some(run::Src::Folder) => {
            let (dir, name) = line.trim_end_matches('\\').rsplit_once('\\').unwrap_or(("", line));
            (format!("{name}{}", if line.ends_with('\\') { "\\" } else { "" }), dir.to_string())
        }
        Some(run::Src::Known(i)) => (line.to_string(), desc(i).into()),
        Some(run::Src::Program) => (line.to_string(), t!("Программа", "Program", ja: "プログラム", pt: "Programa", zh: "程序", es: "Programa", de: "Programm", fr: "Programme", tw: "程式", ko: "프로그램").into()),
        _ => (line.to_string(), known.map_or(t!("Недавнее", "Recent", ja: "最近", pt: "Recentes", zh: "最近", es: "Recientes", de: "Zuletzt verwendet", fr: "Récents", tr: "Son kullanılanlar", tw: "最近", ko: "최근 항목").into(), |d| format!("{}  \u{00B7}  {d}", t!("Недавнее", "Recent", ja: "最近", pt: "Recentes", zh: "最近", es: "Recientes", de: "Zuletzt verwendet", fr: "Récents", tr: "Son kullanılanlar", tw: "最近", ko: "최근 항목")))),
    }
}

fn target_height(s: &St) -> f32 {
    let p = |v: i32| v as f32 * s.scale;
    let rows = s.results.len().clamp(1, MAX_ROWS) as i32;
    let base = if s.text.is_empty() && s.results.is_empty() { p(INPUT_H) } else { p(INPUT_H + PAD + rows * ROW_H + if s.results.is_empty() { PAD } else { FOOT_H }) };
    if s.purge.is_some() {
        p(INPUT_H + PAD + PANEL_H)
    } else if let Some(m) = &s.menu {
        base.max(p(INPUT_H + PAD + MENU_PAD * 2 + m.len as i32 * MENU_ITEM_H + 6))
    } else {
        base
    }
}

unsafe fn start_anim(h: HWND) {
    if winrust_common::motion::enabled() {
        SetTimer(h, T_ANIM, 15, None);
    } else {
        step(h); // no easing: the new target applies right now, in this call
    }
}

const WM_PROGRAMS: u32 = WM_APP + 11;
static PROGRAMS: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);
const WM_GONE: u32 = WM_APP + 13;
static GONE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

// A slow directory on PATH must never delay opening Run. Reuse the previous list
// until the refresh finishes. At most one scan can be outstanding across reopens.
fn refresh_programs(h: HWND) {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Relaxed) { return; }
    let hw = h as isize;
    if std::thread::Builder::new().spawn(move || {
        let names = run::programs();
        *PROGRAMS.lock().unwrap() = Some(names);
        BUSY.store(false, Relaxed);
        unsafe { PostMessageW(hw as HWND, WM_PROGRAMS, 0, 0); }
    }).is_err() { BUSY.store(false, Relaxed); }
}

/// The recent files are shown at once; the ones that are gone leave the list when the disks have answered.
fn check_recent(h: HWND) {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    static BUSY: AtomicBool = AtomicBool::new(false);
    let paths = st(|s| if s.recent { s.results.clone() } else { vec![] });
    if paths.is_empty() || BUSY.swap(true, Relaxed) { return; }
    let hw = h as isize;
    if std::thread::Builder::new().spawn(move || {
        let gone = recent::gone(paths);
        BUSY.store(false, Relaxed);
        if gone.is_empty() { return; }
        *GONE.lock().unwrap() = gone;
        unsafe { PostMessageW(hw as HWND, WM_GONE, 0, 0); }
    }).is_err() { BUSY.store(false, Relaxed); }
}

unsafe fn drop_gone(h: HWND) {
    let gone = std::mem::take(&mut *GONE.lock().unwrap());
    let changed = st(|s| {
        // not under an open menu or a name box: they belong to a row
        if !s.recent || s.menu.is_some() || s.rename.is_some() || s.purge.is_some() { return false; }
        s.sel = recent::drop_gone(&mut s.results, s.sel, &gone);
        s.top = s.top.min(s.results.len().saturating_sub(MAX_ROWS)).min(s.sel);
        s.recent = !s.results.is_empty();
        s.th = target_height(s);
        true
    });
    if changed { start_anim(h); }
}

unsafe fn show(h: HWND, run: bool) {
    load_mods(h);
    let (x, y) = {
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let w = st(|s| (W as f32 * s.scale) as i32);
        (mi.rcWork.left + (mi.rcWork.right - mi.rcWork.left - w) / 2, mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top) / 5)
    };
    let pins = if run { Vec::new() } else { winrust_common::search::pins() };
    winrust_common::apps::refresh_if_older(std::time::Duration::from_secs(30)); // apps installed or removed since
    st(|s| {
        s.text.clear();
        s.pending_input = None;
        s.pins = pins;
        s.all = false;
        s.run = run;
        // Run mode opens on the recent history; search opens on the recently opened files
        (s.results, s.run_src) = if run { run::suggest("", &run::history(), &[], None).into_iter().unzip() } else { (recent::paths(), vec![]) };
        s.recent = !run && !s.results.is_empty();
        (s.rename, s.menu) = (None, None);
        if matches!(s.purge, Some(Purge::Confirm { .. })) {
            s.purge = None;
        }
        (s.top, s.sel, s.sel_f, s.caret) = (0, 0, 0.0, true);
        s.th = target_height(s);
        if winrust_common::motion::enabled() {
            (s.height, s.alpha, s.ta, s.slide, s.x, s.y, s.last) = (s.th, 0.0, 1.0, 16.0 * s.scale, x, y, None);
        } else {
            // animation effects off: no fade and no slide, the card is there at its size at once
            (s.height, s.alpha, s.ta, s.slide, s.x, s.y, s.last) = (s.th, 1.0, 1.0, 0.0, x, y, None);
        }
    });
    let (w, hgt, slide, alpha) = st(|s| ((W as f32 * s.scale) as i32, s.height as i32, s.slide as i32, s.alpha));
    SetLayeredWindowAttributes(h, 0, (alpha * 255.0).round() as u8, LWA_ALPHA);
    SetWindowPos(h, HWND_TOPMOST, x, y + slide, w, hgt, SWP_SHOWWINDOW);
    winrust_common::fg::force(h); // a plain SetForegroundWindow may be refused: the card shows, typing goes elsewhere (#72)
    place_ime(h); // before the first keystroke: an IME turned on inside the card must not fall back to (0, 0)
    SetTimer(h, T_CARET, 530, None);
    start_anim(h);
    if run { refresh_programs(h); }
    check_recent(h);
}

unsafe fn hide(h: HWND) {
    QUERY_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst); // stops a content search nobody waits for
    content::release(); // the cache is hundreds of MB: not kept while the card is hidden
    st(|s| s.ta = 0.0);
    start_anim(h);
}

fn ease(v: &mut f32, target: f32, k: f32, eps: f32, moving: &mut bool) {
    *v += (target - *v) * k;
    if (*v - target).abs() < eps {
        *v = target;
    } else {
        *moving = true;
    }
}

unsafe fn step(h: HWND) {
    let (alpha, x, y, w, hgt, moving, gone, region) = st(|s| {
        let now = Instant::now();
        let dt = s.last.map_or(0.016, |l| (now - l).as_secs_f32()).min(0.05);
        s.last = Some(now);
        let (k, ks) = (1.0 - (-dt * 20.0).exp(), 1.0 - (-dt * 32.0).exp());
        let mut moving = false;
        let want_row = (s.sel - s.top) as f32;
        if winrust_common::motion::enabled() {
            ease(&mut s.alpha, s.ta, k, 0.004, &mut moving);
            ease(&mut s.height, s.th, k, 0.6, &mut moving);
            ease(&mut s.slide, 0.0, k, 0.6, &mut moving);
            ease(&mut s.sel_f, want_row, ks, 0.01, &mut moving);
        } else {
            // no easing: everything is at its target; a hide still runs through here to hide the window and drop the timers
            (s.alpha, s.height, s.slide, s.sel_f) = (s.ta, s.th, 0.0, want_row);
        }
        let gone = s.ta == 0.0 && s.alpha == 0.0;
        (s.alpha, s.x, s.y + s.slide as i32, (W as f32 * s.scale) as i32, s.height.round() as i32, moving, gone, s.round_with_region)
    });
    SetLayeredWindowAttributes(h, 0, (alpha * 255.0).round() as u8, LWA_ALPHA);
    // no z-order change: show() put the card on top, and raising it every frame covered the IME candidate list (#138)
    SetWindowPos(h, null_mut(), x, y, w, hgt, SWP_NOACTIVATE | SWP_NOZORDER);
    if region {
        let r = (RADIUS as f32 * st(|s| s.scale)) as i32 * 2;
        SetWindowRgn(h, CreateRoundRectRgn(0, 0, w + 1, hgt + 1, r, r), 1);
    }
    InvalidateRect(h, null(), 0);
    if gone {
        ShowWindow(h, SW_HIDE);
        KillTimer(h, T_ANIM);
        KillTimer(h, T_CARET);
    } else if !moving {
        KillTimer(h, T_ANIM);
    }
}

// The pipe query runs on a worker thread: a service that is slow or stuck must never freeze the card
// (Windows killed the launcher once for exactly that). Only the newest query's answer is applied.
const WM_RESULTS: u32 = WM_APP + 8;
static QUERY_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static ANSWER: std::sync::Mutex<Option<(u64, Vec<String>)>> = std::sync::Mutex::new(None);

unsafe fn refresh(h: HWND) {
    use std::sync::atomic::Ordering::SeqCst;
    let q = st(|s| String::from_utf16_lossy(&s.text));
    let seq = QUERY_SEQ.fetch_add(1, SeqCst) + 1;
    if q.trim().is_empty() {
        return apply_recent(h);
    }
    let hw = h as isize;
    let mods = st(|s| s.mods.clone());
    let scripts: Vec<_> = st(|s| s.scripts.iter().map(|x| x.2.clone()).collect());
    if q.trim_start().starts_with(content::PREFIX) {
        return search_text(h, seq, q);
    }
    std::thread::spawn(move || {
        // pinned matches lead ask()'s answer; they go above the calculator, command and mod rows too, so Enter opens them
        let mut found = ask(&q);
        let pins = winrust_common::search::pins();
        let n = found.iter().take_while(|p| winrust_common::search::is_pinned(&pins, p)).count();
        let mut res: Vec<String> = found.drain(..n).collect();
        // apps next, Start Menu shortcuts and Apps folder entries ranked together: Store apps (the new Outlook, Settings,
        // Calculator) have no file whose name is the app's, so only the Apps folder finds them. Among equally good
        // matches the ones launched more often (here or from Start) lead. A pinned one leads them all.
        let catalog = winrust_common::apps::catalog(); // read before the counts are held: the first read takes a second
        let apps = winrust_common::usage::with(|used| winrust_common::apps::app_rows_by(&mut found, &catalog, &q, |n| used.get(n).copied().unwrap_or(0)));
        let (pinned_apps, apps): (Vec<String>, Vec<String>) = apps.into_iter().partition(|p| winrust_common::search::is_pinned(&pins, p));
        res.extend(pinned_apps);
        res.extend(apps);
        res.extend(quick::answers(&q, &mods, winrust_common::proc::list));
        res.extend(mods_rt::search_rows(&q, &scripts));
        if let Some(rest) = q.trim().strip_prefix("content:") {
            let cq_str = format!("CONTENT {rest}");
            for line in ask(&cq_str) {
                if let Some(hit) = line.strip_prefix("CONTENT_HIT\t") {
                    let mut p = hit.splitn(3, '\t');
                    if let (Some(path), Some(lno), Some(snip)) = (p.next(), p.next(), p.next()) {
                        let fname = path.rsplit('\\').next().unwrap_or(path);
                        res.push(quick::row(&format!("{fname}:{lno}"), snip, "\u{E8A5}", &format!("open_file:{path}")));
                    }
                }
            }
        } else {
            res.extend(found);
        }
        if QUERY_SEQ.load(SeqCst) == seq {
            *ANSWER.lock().unwrap() = Some((seq, res));
            unsafe { PostMessageW(hw as HWND, WM_RESULTS, 0, 0) };
        }
    });
}

/// `text:phrase`: reading files takes seconds, so the card says so at once and the files replace that row.
unsafe fn search_text(h: HWND, seq: u64, q: String) {
    use std::sync::atomic::Ordering::SeqCst;
    let hint = |title: &str| quick::row(title, r"text:phrase *.rs C:\folder", "\u{E721}", "");
    let Some(query) = content::parse(&q) else {
        return apply_results(h, vec![hint(winrust_common::t!("Введите текст для поиска в файлах", "Type the text to find inside files", ja: "ファイル内で探すテキストを入力", pt: "Digite o texto a procurar nos arquivos", zh: "输入要在文件中查找的文字", es: "Escribe el texto que buscar en los archivos", de: "Text eingeben, der in Dateien gesucht wird", fr: "Saisissez le texte à chercher dans les fichiers", tr: "Dosyaların içinde aranacak metni yazın", tw: "輸入要在檔案中尋找的文字", ko: "파일에서 찾을 텍스트를 입력하세요"))]);
    };
    apply_results(h, vec![hint(winrust_common::t!("Читаю файлы…", "Reading files…", ja: "ファイルを読み取り中…", pt: "Lendo arquivos…", zh: "正在读取文件…", es: "Leyendo archivos…", de: "Dateien werden gelesen…", fr: "Lecture des fichiers…", tr: "Dosyalar okunuyor…", tw: "正在讀取檔案…", ko: "파일을 읽는 중…"))]);
    let hw = h as isize;
    std::thread::spawn(move || {
        let post = |res: Vec<String>| {
            if QUERY_SEQ.load(SeqCst) == seq {
                *ANSWER.lock().unwrap() = Some((seq, res));
                unsafe { PostMessageW(hw as HWND, WM_RESULTS, 0, 0) };
            }
        };
        // matches appear as they are found: a first search over cold files can take minutes
        let res = match content::search(&query, || QUERY_SEQ.load(SeqCst) == seq, |sofar| post(sofar.to_vec())) {
            Some(found) if !found.is_empty() => found,
            Some(_) => vec![hint(winrust_common::t!("Ничего не найдено", "Nothing found", ja: "見つかりません", pt: "Nada encontrado", zh: "未找到任何内容", es: "No se encontró nada", de: "Nichts gefunden", fr: "Aucun résultat", tr: "Hiçbir şey bulunamadı", tw: "找不到任何內容", ko: "결과 없음"))],
            None => vec![hint(winrust_common::t!("Служба поиска не отвечает", "The search service does not answer", ja: "検索サービスが応答しません", pt: "O serviço de busca não responde", zh: "搜索服务无响应", es: "El servicio de búsqueda no responde", de: "Der Suchdienst antwortet nicht", fr: "Le service de recherche ne répond pas", tr: "Arama hizmeti yanıt vermiyor", tw: "搜尋服務沒有回應", ko: "검색 서비스가 응답하지 않습니다"))],
        };
        post(res);
    });
}

unsafe fn apply_results(h: HWND, res: Vec<String>) {
    st(|s| {
        // a content search adds rows under the old ones: the selection must not jump back
        let grown = !s.results.is_empty() && res.starts_with(&s.results);
        s.results = res;
        s.recent = false;
        if !grown {
            s.menu = None;
            (s.top, s.sel, s.sel_f) = (0, 0, 0.0);
        }
        s.th = target_height(s);
    });
    start_anim(h);
}

/// Empty query: the files opened most recently, read again so the list is current.
unsafe fn apply_recent(h: HWND) {
    st(|s| {
        s.results = recent::paths();
        s.recent = !s.results.is_empty();
        s.menu = None;
        (s.top, s.sel, s.sel_f) = (0, 0, 0.0);
        s.th = target_height(s);
    });
    start_anim(h);
    check_recent(h);
}

unsafe fn open(h: HWND, reveal: bool) {
    if st(|s| s.run) {
        let Some(line) = st(|s| s.results.get(s.sel).cloned()) else { return };
        return run_selected(h, &line, reveal && GetKeyState(VK_SHIFT as i32) < 0); // Ctrl+Shift+Enter
    }
    let Some(p) = st(|s| if s.rename.is_some() { None } else { s.results.get(s.sel).cloned() }) else { return };
    AllowSetForegroundWindow(u32::MAX); // while we are still in front: what opens may come to the front (#272)
    hide(h);
    if let Some((.., act)) = quick::split(&p) {
        return quick_act(h, act);
    }
    if !reveal && let Some(name) = winrust_common::apps::usage_name(&p, winrust_common::apps::name_of) {
        // an app started from here counts like one started from Start: both rank by it
        std::thread::spawn(move || winrust_common::usage::bump(&name));
    }
    if winrust_common::apps::id_of(&p).is_some() {
        return open_path(p); // no file: nothing to show in a folder, nothing for the recent files
    }
    recent::remember(&p); // history of opened files, shown while the search box is empty
    if reveal {
        winrust_common::reveal(&p);
    } else {
        open_path(p);
    }
}

/// Opens a search result. Without Explorer as the shell its folder verb hung for 30 s and ended in "class not registered"
/// (#255): folders go to rust-explorer, the rest off the UI thread.
fn open_path(p: String) {
    std::thread::spawn(move || launch_row(p));
}

fn launch_row(mut p: String) -> bool {
    use windows_sys::Win32::{System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx}, UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW}};
    if let Some(id) = winrust_common::apps::id_of(&p) {
        if winrust_common::apps::activate(id) { return true; }
        p = winrust_common::apps::program_path(id).unwrap_or(p);
    }
    unsafe {
        if let Some(rx) = winrust_common::file_manager().filter(|_| std::path::Path::new(&p).is_dir())
            && std::process::Command::new(rx).arg(&p).spawn().is_ok()
        {
            return true;
        }
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let file = wide(&p);
        let mut ei: SHELLEXECUTEINFOW = zeroed();
        ei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        ei.fMask = SEE_MASK_NOASYNC; // this thread ends right after
        ei.lpFile = file.as_ptr();
        ei.nShow = SW_SHOWNORMAL;
        ShellExecuteExW(&mut ei) != 0
    }
}

/// Run mode: starts the selected row (the typed text unless another row was picked), from the user's folder
/// like the Windows Run box. Only what started goes into the history.
unsafe fn run_selected(h: HWND, line: &str, admin: bool) {
    let (file, args) = command_parts(line);
    if admin && !run::can_admin(&file) { return; }
    AllowSetForegroundWindow(u32::MAX);
    hide(h);
    if start_cmd(file, args, admin, Some(line)) {
        run::remember(line);
    }
}

fn command_parts(line: &str) -> (String, String) {
    run::split_cmd(&run::expand(line), |p| std::path::Path::new(p).exists())
}

/// Only interactive Run supplies a line to try as an app name if the shell cannot find the command.
unsafe fn start_cmd(file: String, args: String, admin: bool, line: Option<&str>) -> bool {
    use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW};
    if !admin && args.is_empty() && winrust_common::open_this_pc(&file) {
        return true;
    }
    let (file, args) = run::control_applet(file, args);
    let file = run::past_alias(&file);
    if !admin && let Some(rx) = winrust_common::replacement_file_manager() {
        use winrust_common::files::{Target, windows_explorer};
        // A bare Explorer command is still available for starting the Windows shell.
        let target = if windows_explorer(&file) && !args.is_empty() { Target::explorer_args(&args) }
            else if args.is_empty() { Target::directory(&file) }
            else { None };
        if let Some(target) = target {
            return target.launch(&rx, false);
        }
    }
    let (verb, file_w, args_w, dir_w) = (wide(if admin { "runas" } else { "open" }), wide(&file), wide(&args), wide(&std::env::var("USERPROFILE").unwrap_or_default()));
    let mut ei: SHELLEXECUTEINFOW = zeroed();
    ei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    ei.fMask = SEE_MASK_FLAG_NO_UI;
    ei.lpVerb = verb.as_ptr();
    ei.lpFile = file_w.as_ptr();
    ei.lpParameters = if args.is_empty() { null() } else { args_w.as_ptr() };
    ei.lpDirectory = dir_w.as_ptr();
    ei.nShow = SW_SHOWNORMAL;
    if ShellExecuteExW(&mut ei) != 0 {
        return true;
    }
    let error = GetLastError();
    if error != ERROR_CANCELLED && admin {
        note(&format!("{file}\n{}", std::io::Error::from_raw_os_error(error as i32)), MB_ICONERROR);
    } else if error != ERROR_CANCELLED {
        if let Some(line) = line.filter(|_| error == ERROR_FILE_NOT_FOUND) {
            let line = line.to_string();
            std::thread::spawn(move || {
                if run::app_row(&line, &winrust_common::apps::catalog()).is_some_and(launch_row) {
                    run::remember(&line);
                } else {
                    not_found(&file);
                }
            });
            return false;
        }
        not_found(&file);
    }
    false
}

fn not_found(file: &str) {
    note(&winrust_common::tf!("Не удалось найти «{}». Проверьте имя и попробуйте ещё раз.", "Windows cannot find '{}'. Make sure you typed the name correctly, and then try again.", ja: "Windows が '{}' を見つけられません。名前が正しいか確認して、もう一度お試しください。", pt: "O Windows não encontrou '{}'. Verifique se digitou o nome corretamente e tente novamente.", zh: "Windows 找不到“{}”。请检查名称拼写是否正确，然后重试。", es: "Windows no encuentra «{}». Asegúrate de que escribiste bien el nombre y vuelve a intentarlo.", de: "Windows kann „{}“ nicht finden. Stellen Sie sicher, dass Sie den Namen richtig eingegeben haben, und versuchen Sie es erneut.", fr: "Windows ne trouve pas « {} ». Vérifiez que le nom est correct, puis réessayez.", tr: "Windows '{}' öğesini bulamıyor. Adı doğru yazdığından emin olup tekrar dene.", tw: "Windows 找不到「{}」。請確定您輸入的名稱正確，然後再試一次。", file), MB_ICONERROR);
}

// What the moderator signed: file → SHA-256 of the checked copy (filled by store_catalog, read when installing).
static CHECKED: std::sync::Mutex<Option<HashMap<String, String>>> = std::sync::Mutex::new(None);

/// The store's catalog with each mod's "checked by a moderator" mark, downloaded at most every 10 minutes (each keystroke
/// asks again). Worker threads only. A missing or wrongly signed verified list just leaves every mod unchecked.
fn store_catalog() -> Option<Vec<(winrust_common::mods::Entry, bool)>> {
    use winrust_common::mods;
    static CACHE: std::sync::Mutex<Option<(Instant, Vec<mods::Entry>)>> = std::sync::Mutex::new(None);
    let cached = CACHE.lock().unwrap().as_ref().filter(|(at, _)| at.elapsed().as_secs() < 600).map(|(_, l)| l.clone());
    let list = match cached {
        Some(l) => l,
        None => {
            let l = mods::catalog()?;
            let signed = mods::fetch(&format!("{}verified.txt", mods::STORE))
                .zip(mods::fetch(&format!("{}verified.sig", mods::STORE)))
                .and_then(|(t, s)| signed::verified(t.as_bytes(), &s, signed::KEY))
                .unwrap_or_default();
            *CHECKED.lock().unwrap() = Some(signed.into_iter().map(|(h, f)| (f, h)).collect());
            *CACHE.lock().unwrap() = Some((Instant::now(), l.clone()));
            l
        }
    };
    let checked = CHECKED.lock().unwrap().clone().unwrap_or_default();
    let local = mods::local(&list); // mods put in the folder by hand: listed too, so they do not look uninstalled (#808)
    Some(list.into_iter().map(|e| { let ok = checked.contains_key(&e.file); (e, ok) }).chain(local.into_iter().map(|e| (e, false))).collect())
}

// A mod file downloaded by a worker thread: lParam = Box<(file name, checked mark of its row, text or None)>.
const WM_MODGOT: u32 = WM_APP + 10;

/// Store: shows what the downloaded mod is and does and saves it when the user agrees. A mod marked as checked must be
/// byte for byte the copy the moderator signed; scripts must compile. Startup programs and the script's top level run at once.
unsafe fn mod_got(h: HWND, file: &str, checked: bool, text: Option<String>) {
    use winrust_common::{mods::{self, Mod}, t, tf};
    store_win::refresh(); // the download is over: the store's button stops saying "Downloading"
    let Some(text) = text else {
        return note(&tf!("Не удалось скачать мод {file}. Проверьте подключение к интернету.", "Could not download the mod {file}. Check the internet connection.", ja: "MOD {file} をダウンロードできませんでした。インターネット接続を確認してください。", pt: "Não foi possível baixar o mod {file}. Verifique a conexão com a internet.", zh: "无法下载模组 {file}。请检查网络连接。", es: "No se pudo descargar el mod {file}. Revisa la conexión a internet.", de: "Der Mod {file} konnte nicht heruntergeladen werden. Prüfen Sie die Internetverbindung.", fr: "Impossible de télécharger le mod {file}. Vérifiez votre connexion Internet.", tr: "{file} modu indirilemedi. İnternet bağlantını kontrol et.", tw: "無法下載模組 {file}。請檢查網路連線。"), MB_ICONERROR);
    };
    if checked && CHECKED.lock().unwrap().as_ref().and_then(|c| c.get(file).cloned()) != Some(signed::sha256_hex(text.as_bytes())) {
        return note(&tf!("Мод {file} изменён после проверки модератором и не будет установлен.", "The mod {file} changed after the moderator checked it and will not be installed.", ja: "MOD {file} はモデレーターの確認後に変更されているため、インストールしません。", pt: "O mod {file} mudou depois da verificação do moderador e não será instalado.", zh: "模组 {file} 在审核后被修改过，不会安装。", es: "El mod {file} cambió después de que el moderador lo revisara y no se instalará.", de: "Der Mod {file} wurde nach der Prüfung durch den Moderator geändert und wird nicht installiert.", fr: "Le mod {file} a été modifié après sa vérification par un modérateur et ne sera pas installé.", tr: "{file} modu, moderatörün incelemesinden sonra değişmiş; yüklenmeyecek.", tw: "模組 {file} 在審核人員檢查後已遭修改，因此不會安裝。"), MB_ICONERROR);
    }
    let mark = if checked {
        t!("✓ Проверено модератором WinRust", "✓ Checked by a WinRust moderator", ja: "✓ WinRust モデレーターが確認済み", pt: "✓ Verificado por um moderador da WinRust", zh: "✓ 已由 WinRust 审核员审核", es: "✓ Revisado por un moderador de WinRust", de: "✓ Von einem WinRust-Moderator geprüft", fr: "✓ Vérifié par un modérateur WinRust", tr: "✓ WinRust moderatörü tarafından kontrol edildi", tw: "✓ 已由 WinRust 審核人員檢查")
    } else {
        t!("⚠ Не проверено модератором: ставьте, только если доверяете автору", "⚠ Not checked by a moderator: install only if you trust the author", ja: "⚠ モデレーター未確認: 作者を信頼できる場合のみインストールしてください", pt: "⚠ Não verificado por um moderador: instale só se confiar no autor", zh: "⚠ 未经审核：仅在信任作者时安装", es: "⚠ Sin revisar por un moderador: instálalo solo si confías en el autor", de: "⚠ Nicht von einem Moderator geprüft: Installieren Sie ihn nur, wenn Sie dem Autor vertrauen", fr: "⚠ Non vérifié par un modérateur : installez-le uniquement si vous faites confiance à son auteur", tr: "⚠ Moderatör kontrolünden geçmedi: yalnızca yazara güveniyorsan yükle", tw: "⚠ 未經審核人員檢查：僅在信任作者時安裝")
    };
    let body = if file.ends_with(".rhai") {
        let perms = match script::check(&text) {
            Ok(sc) => sc.perms.describe(),
            Err(e) => return note(&tf!("Мод {file} содержит ошибку:\n{e}", "The mod {file} has an error:\n{e}", ja: "MOD {file} にエラーがあります:\n{e}", pt: "O mod {file} tem um erro:\n{e}", zh: "模组 {file} 有错误：\n{e}", es: "El mod {file} tiene un error:\n{e}", de: "Der Mod {file} enthält einen Fehler:\n{e}", fr: "Le mod {file} contient une erreur :\n{e}", tr: "{file} modunda hata var:\n{e}", tw: "模組 {file} 發生錯誤：\n{e}"), MB_ICONERROR),
        };
        let head = |k| script::header(&text, k).unwrap_or("").to_string();
        let can = if perms.is_empty() {
            t!("Разрешений не просит: только свои хоткеи, команды и уведомления.", "Asks for no permissions: only its own hotkeys, commands and messages.", ja: "権限は不要です: 自分のホットキー、コマンド、通知のみ。", pt: "Não pede permissões: só os próprios atalhos, comandos e mensagens.", zh: "不需要任何权限：只有自己的快捷键、命令和提示。", es: "No pide permisos: solo sus propios atajos, comandos y mensajes.", de: "Verlangt keine Berechtigungen: nur eigene Hotkeys, Befehle und Meldungen.", fr: "Ne demande aucune autorisation : uniquement ses propres raccourcis clavier, commandes et messages.", tr: "İzin istemiyor: yalnızca kendi kısayolları, komutları ve mesajları.", tw: "不需要任何權限：僅使用自身的快速鍵、命令與訊息。").to_string()
        } else {
            tf!("Просит разрешения:\n• {}", "Asks for:\n• {}", ja: "必要な権限:\n• {}", pt: "Pede permissão para:\n• {}", zh: "需要的权限：\n• {}", es: "Pide:\n• {}", de: "Verlangt:\n• {}", fr: "Demande les autorisations suivantes :\n• {}", tr: "İstenen izinler:\n · {}", tw: "要求權限：\n• {}", perms.join("\n• "))
        };
        let kb_warn = perms.iter().any(|p| p.contains("клавиатура") || p.contains("keyboard") || p.contains("キーボード") || p.contains("键盘") || p.contains("鍵盤"));
        let sandbox_note = if kb_warn {
            t!("Внимание: разрешение «клавиатура» позволяет моду вводить любые сочетания (включая Win+R) и запускать программы от вашего имени.", "Warning: the keyboard permission lets this mod send any keystrokes (including Win+R) and launch programs as you.", ja: "警告: キーボード権限により、この MOD は任意のキー入力（Win+R など）を送信してプログラムを起動できます。", pt: "Aviso: a permissão de teclado permite que este mod envie teclas (incluindo Win+R) e inicie programas como você.", zh: "警告：键盘权限允许此模组发送任意按键（包括 Win+R）并以你的身份启动程序。", es: "Advertencia: el permiso de teclado permite enviar pulsaciones (incluido Win+R) y abrir programas.", de: "Warnung: Die Tastatur-Berechtigung erlaubt Tastatureingaben (auch Win+R) und das Starten von Programmen.", fr: "Attention : l’autorisation clavier permet d’envoyer des frappes (dont Win+R) et de lancer des programmes.", tr: "Uyarı: klavye izni bu modun Win+R dahil tuşlar gönderip program başlatmasına izin verir.", tw: "警告：鍵盤權限允許此模組傳送任意按鍵（含 Win+R）並啟動程式。")
        } else {
            t!("Скрипт-мод работает в песочнице WinRust: не запускает программы и не трогает ваши файлы.", "Script mods run in the WinRust sandbox: they cannot start programs or touch your files.", ja: "スクリプト MOD は WinRust のサンドボックスで動作し、プログラムの起動やファイルへのアクセスはできません。", pt: "Mods de script rodam na sandbox da WinRust: não iniciam programas nem mexem nos seus arquivos.", zh: "脚本模组在 WinRust 沙盒中运行：不能启动程序，也碰不到你的文件。", es: "Los mods de script se ejecutan en el entorno aislado de WinRust: no pueden abrir programas ni tocar tus archivos.", de: "Skript-Mods laufen in der WinRust-Sandbox: Sie können keine Programme starten und Ihre Dateien nicht anfassen.", fr: "Les mods scriptés s’exécutent dans l’environnement isolé de WinRust : ils ne peuvent ni lancer de programmes ni accéder à vos fichiers.", tr: "Betik modları WinRust sandbox'ında çalışır: program başlatamaz veya dosyalarına dokunamaz.", tw: "指令碼模組在 WinRust 沙箱中執行：無法啟動程式，也無法存取您的檔案。")
        };
        tf!("{}\nАвтор: {}\n{}\n\n{can}\n\n{sandbox_note}", "{}\nAuthor: {}\n{}\n\n{can}\n\n{sandbox_note}", ja: "{}\n作者: {}\n{}\n\n{can}\n\n{sandbox_note}", pt: "{}\nAutor: {}\n{}\n\n{can}\n\n{sandbox_note}", zh: "{}\n作者：{}\n{}\n\n{can}\n\n{sandbox_note}", es: "{}\nAutor: {}\n{}\n\n{can}\n\n{sandbox_note}", de: "{}\nAutor: {}\n{}\n\n{can}\n\n{sandbox_note}", fr: "{}\nAuteur : {}\n{}\n\n{can}\n\n{sandbox_note}", tr: "{}\nYazar: {}\n{}\n\n{can}\n\n{sandbox_note}", tw: "{}\n作者：{}\n{}\n\n{can}\n\n{sandbox_note}", head("name"), head("author"), head("description"))
    } else {
        let what: Vec<String> = mods::parse(&text).iter().map(|m| match m {
            Mod::Hotkey { cmd, .. } => format!("{}  {cmd}", t!("клавиши:", "hotkey:", ja: "ホットキー:", pt: "atalho:", zh: "快捷键：", es: "atajo:", de: "Hotkey:", fr: "raccourci clavier :", tr: "kısayol:", tw: "快速鍵：")),
            Mod::Command { name, cmd } => format!("{} {name}  →  {cmd}", t!("команда:", "command:", ja: "コマンド:", pt: "comando:", zh: "命令：", es: "comando:", de: "Befehl:", fr: "commande :", tr: "komut:", tw: "命令：")),
            Mod::Startup { name, cmd } => format!("{} {name}  →  {cmd}", t!("при входе:", "at logon:", ja: "ログオン時:", pt: "ao entrar:", zh: "登录时：", es: "al iniciar sesión:", de: "bei der Anmeldung:", fr: "à l’ouverture de session :", tr: "oturum açınca:", tw: "登入時：")),
        }).collect();
        tf!("Он запускает с вашими обычными правами:\n{}", "It runs, with your normal rights:\n{}", ja: "通常の権限で次を実行します:\n{}", pt: "Ele executa, com seus direitos normais:\n{}", zh: "它会以你的普通权限运行：\n{}", es: "Ejecuta, con tus permisos normales:\n{}", de: "Er führt mit Ihren normalen Rechten aus:\n{}", fr: "Il s’exécute avec vos droits habituels :\n{}", tr: "Normal kullanıcı izninle çalışır:\n{}", tw: "它將以您的一般權限執行：\n{}", what.join("\n"))
    };
    let ask = tf!("Установить мод {file}?\n\n{mark}\n\n{body}", "Install the mod {file}?\n\n{mark}\n\n{body}", ja: "MOD {file} をインストールしますか?\n\n{mark}\n\n{body}", pt: "Instalar o mod {file}?\n\n{mark}\n\n{body}", zh: "安装模组 {file}？\n\n{mark}\n\n{body}", es: "¿Instalar el mod {file}?\n\n{mark}\n\n{body}", de: "Mod {file} installieren?\n\n{mark}\n\n{body}", fr: "Installer le mod {file} ?\n\n{mark}\n\n{body}", tr: "{file} modu yüklensin mi?\n\n{mark}\n\n{body}", tw: "安裝模組 {file}？\n\n{mark}\n\n{body}");
    if ask_box(h, &ask, MB_YESNO | if checked { MB_ICONQUESTION } else { MB_ICONWARNING }) != IDYES {
        return;
    }
    match mods::install(file, &text) {
        Ok(new) => {
            load_mods(h);
            run_startups(&new);
        }
        Err(e) => note(&e, MB_ICONERROR),
    }
    store_win::refresh();
}

/// The `startup` lines: at the card's own start (logon) and when their mod is installed.
unsafe fn run_startups(mods: &[winrust_common::mods::Mod]) {
    for m in mods {
        if let winrust_common::mods::Mod::Startup { cmd, .. } = m {
            run_mod_cmd(cmd);
        }
    }
}

/// A mod's command: a script mod's closure (on a worker thread, so a slow script never freezes the card), else a command line.
unsafe fn run_mod_cmd(cmd: &str) {
    let Some(rest) = cmd.strip_prefix(quick::SCRIPT) else {
        let (file, args) = command_parts(cmd);
        start_cmd(file, args, false, None);
        return;
    };
    let Some((si, which)) = rest.split_once(':') else { return };
    let Some(sc) = si.parse::<usize>().ok().and_then(|i| st(|s| s.scripts.get(i).and_then(|x| x.2.clone()))) else { return };
    let (hot, idx) = (which.starts_with('h'), which[1..].parse::<usize>().unwrap_or(usize::MAX));
    std::thread::spawn(move || {
        let f = if hot { sc.hotkeys.get(idx).map(|x| &x.1) } else { sc.commands.get(idx).map(|x| &x.1) };
        if let Some(Err(e)) = f.map(|f| sc.call(f, ())) {
            note(&winrust_common::tf!("Ошибка в моде: {e}", "Mod error: {e}", ja: "MOD のエラー: {e}", pt: "Erro no mod: {e}", zh: "模组错误：{e}", es: "Error del mod: {e}", de: "Mod-Fehler: {e}", fr: "Erreur du mod : {e}", tr: "Mod hatası: {e}", tw: "模組錯誤：{e}"), MB_ICONERROR);
        }
    });
}

/// What Enter does on an instant row (quick.rs).
unsafe fn quick_act(h: HWND, act: &str) {
    if let Some((add, checked, file)) = quick::store_act(act) {
        let file = file.to_string();
        if add {
            let hw = h as isize;
            std::thread::spawn(move || {
                let text = winrust_common::mods::fetch(&format!("{}{file}", winrust_common::mods::STORE));
                unsafe { PostMessageW(hw as HWND, WM_MODGOT, 0, Box::into_raw(Box::new((file, checked, text))) as isize) };
            });
        } else {
            let ask = winrust_common::tf!("Удалить мод {file}?", "Remove the mod {file}?", ja: "MOD {file} を削除しますか?", pt: "Remover o mod {file}?", zh: "移除模组 {file}？", es: "¿Quitar el mod {file}?", de: "Mod {file} entfernen?", fr: "Supprimer le mod {file} ?", tr: "{file} modu kaldırılsın mı?", tw: "移除模組 {file}？");
            if ask_box(h, &ask, MB_YESNO | MB_ICONQUESTION) == IDYES {
                if let Err(e) = winrust_common::mods::remove(&file) {
                    note(&e, MB_ICONERROR);
                }
                load_mods(h);
                store_win::refresh();
            }
        }
        return;
    }
    if let Some(text) = act.strip_prefix("copy:") {
        set_clip(text);
    } else if let Some(url) = act.strip_prefix("url:") {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL);
    } else if let Some(ws) = act.strip_prefix("ws:") {
        let bar = winrust_common::program_files().join(r"topbar\topbar.exe");
        if bar.is_file() {
            let _ = std::process::Command::new(bar).args(["--restore-workspace", ws]).spawn();
        }
    } else if let Some(path) = act.strip_prefix("open_file:") {
        open_path(path.to_string());
    } else if let Some(url) = act.strip_prefix("sopen:") {
        if script::may_open(url) {
            ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL); // a mod's search row: sandbox rules
        }
    } else if let Some(cmd) = act.strip_prefix("run:") {
        run_mod_cmd(cmd);
    } else if let Some(pid) = act.strip_prefix("kill:").and_then(|p| p.parse().ok()) {
        winrust_common::proc::kill(pid);
    } else if let Some(raw) = act.strip_prefix("focus:").and_then(|p| p.parse::<usize>().ok()) {
        let target = raw as HWND;
        if IsWindow(target) != 0 {
            if IsIconic(target) != 0 {
                ShowWindow(target, SW_RESTORE);
            }
            SetForegroundWindow(target);
        }
    } else if act == "store" {
        store_win::open(h);
    } else if act == "mods" {
        if let Some(d) = winrust_common::mods::dir() {
            let _ = fs::create_dir_all(&d);
            open_path(d.to_string_lossy().into_owned());
        }
    }
}

unsafe fn get_clip() -> String {
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};
    if OpenClipboard(null_mut()) == 0 {
        return String::new();
    }
    let g = GetClipboardData(13); // CF_UNICODETEXT
    let mut s = String::new();
    if !g.is_null() {
        let p = GlobalLock(g as _) as *const u16;
        if !p.is_null() {
            let max_u16 = GlobalSize(g as _) / 2;
            let n = (0..max_u16).take_while(|&i| *p.add(i) != 0).count();
            s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            GlobalUnlock(g as _);
        }
    }
    CloseClipboard();
    s
}

unsafe fn set_clip(text: &str) {
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};
    let w = wide(text);
    if OpenClipboard(null_mut()) == 0 {
        return;
    }
    EmptyClipboard();
    let g = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
    if !g.is_null() {
        std::ptr::copy_nonoverlapping(w.as_ptr(), GlobalLock(g) as *mut u16, w.len());
        GlobalUnlock(g);
        if SetClipboardData(13, g as _).is_null() {
            GlobalFree(g); // CF_UNICODETEXT refused: the memory is still ours
        }
    }
    CloseClipboard();
}

// Mod hotkeys: ids from MOD_KEY0 up, re-registered on every open so an edited mod file takes effect without a restart.
const MOD_KEY0: i32 = 100;

static LAST_HOTKEY_SIG: std::sync::Mutex<Option<([u32; 3], bool)>> = std::sync::Mutex::new(None);

fn launcher_hotkey_sig(table: &winrust_common::shortcuts::Table, bar: bool) -> ([u32; 3], bool) {
    use winrust_common::shortcuts::Action;
    ([table[Action::SearchOpen as usize].pack(), table[Action::SearchRun as usize].pack(), table[Action::SearchWinS as usize].pack()], bar)
}

/// (Re)registers the configurable hotkeys (winrust_common::shortcuts): 1 search, 2 Run, 4 search again. Win+key ones are
/// left to topbar's keyboard hook while it runs (it posts the same WM_HOTKEY).
/// Returns `None` when the relevant shortcuts and topbar state are unchanged (unless `force`), else `Some(search_open_ok)`.
unsafe fn sync_hotkeys(h: HWND, force: bool) -> Option<bool> {
    use winrust_common::shortcuts::{self as sc, Action};
    let bar = !FindWindowW(wide("topbar").as_ptr(), null()).is_null();
    let table = sc::snapshot();
    let sig = launcher_hotkey_sig(&table, bar);
    {
        let mut last = LAST_HOTKEY_SIG.lock().unwrap();
        if !force && *last == Some(sig) {
            return None;
        }
        *last = Some(sig);
    }
    let mut ok = true;
    for (id, a) in [(1, Action::SearchOpen), (2, Action::SearchRun), (4, Action::SearchWinS)] {
        UnregisterHotKey(h, id);
        let s = table[a as usize];
        if s.is_none() || (id != 1 && bar && s.mods & sc::MOD_WIN != 0) {
            continue;
        }
        if RegisterHotKey(h, id, s.mods | MOD_NOREPEAT, s.vk) == 0 && id == 1 {
            ok = false;
        }
    }
    Some(ok)
}

unsafe fn reload_hotkeys(h: HWND) {
    winrust_common::shortcuts::reload();
    if let Some(ok) = sync_hotkeys(h, false) {
        if !ok {
            let key = winrust_common::shortcuts::get(winrust_common::shortcuts::Action::SearchOpen).display();
            std::thread::spawn(move || {
                let text = winrust_common::tf!("Горячая клавиша {} занята другой программой", "Shortcut {} is already in use by another program", ja: "ショートカット {} は他のプログラムで使用中です", pt: "O atalho {} já está em uso por outro programa", zh: "快捷键 {} 已被其他程序占用", tw: "快速鍵 {} 已被其他程式使用", key);
                MessageBoxW(null_mut(), wide(&text).as_ptr(), wide("rs launcher").as_ptr(), MB_ICONERROR);
            });
        }
        InvalidateRect(h, null(), 0);
    }
}
unsafe fn load_mods(h: HWND) {
    use winrust_common::mods::Mod;
    // an elevated card would run a user-writable file as admin: mods only with normal rights
    if winrust_common::proc::elevated() {
        return;
    }
    let mut mods = winrust_common::mods::load();
    load_scripts();
    // a script's hotkeys and commands join the list as "rhai:<script>:<h|c><n>" commands
    let scripts = st(|s| s.scripts.iter().map(|x| x.2.clone()).collect::<Vec<_>>());
    for (si, sc) in scripts.iter().enumerate() {
        let Some(sc) = sc else { continue };
        for (i, (combo, _)) in sc.hotkeys.iter().enumerate() {
            if let Some((m, vk)) = winrust_common::mods::combo(combo) {
                mods.push(Mod::Hotkey { mods: m, vk, cmd: format!("{}{si}:h{i}", quick::SCRIPT) });
            }
        }
        for (i, (name, _)) in sc.commands.iter().enumerate() {
            mods.push(Mod::Command { name: name.clone(), cmd: format!("{}{si}:c{i}", quick::SCRIPT) });
        }
    }
    let old = st(|s| s.mod_keys.len());
    for i in 0..old {
        UnregisterHotKey(h, MOD_KEY0 + i as i32);
    }
    let mut keys = vec![];
    for m in &mods {
        if let Mod::Hotkey { mods, vk, cmd } = m {
            if RegisterHotKey(h, MOD_KEY0 + keys.len() as i32, mods | MOD_NOREPEAT, *vk) != 0 {
                keys.push(cmd.clone());
            } // taken by another program: skipped
        }
    }
    st(|s| (s.mods, s.mod_keys) = (mods, keys));
    mods_rt::reset(h);
}

/// The script mods, loaded again only when a file is new or changed (loading runs the script's top level). A script that
/// fails to load says why once, and stays out until it is edited.
unsafe fn load_scripts() {
    let Some(d) = winrust_common::mods::dir() else { return };
    let mut files: Vec<(std::path::PathBuf, std::time::SystemTime)> = fs::read_dir(&d).into_iter().flatten().flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("rhai")))
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?)))
        .collect();
    files.sort();
    let old = st(|s| std::mem::take(&mut s.scripts));
    let mut out = vec![];
    for (p, t) in files {
        if let Some(keep) = old.iter().find(|o| o.0 == p && o.1 == t) {
            out.push(keep.clone());
            continue;
        }
        let ctx = script::Ctx { name: p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), dir: d.clone() };
        let loaded = fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|src| script::load(&src, std::sync::Arc::new(script_host::WinHost), ctx));
        match loaded {
            Ok(sc) => out.push((p, t, Some(std::sync::Arc::new(sc)))),
            Err(e) => {
                note(&winrust_common::tf!("Мод {} не загружен:\n{e}", "The mod {} did not load:\n{e}", ja: "MOD {} を読み込めませんでした:\n{e}", pt: "O mod {} não carregou:\n{e}", zh: "模组 {} 加载失败：\n{e}", es: "El mod {} no se cargó:\n{e}", de: "Der Mod {} wurde nicht geladen:\n{e}", fr: "Le mod {} ne s’est pas chargé :\n{e}", tr: "{} modu yüklenemedi:\n{e}", tw: "模組 {} 載入失敗：\n{e}", p.display()), MB_ICONERROR);
                out.push((p, t, None));
            }
        }
    }
    st(|s| s.scripts = out);
}

fn move_sel(delta: isize) {
    st(|s| {
        if s.results.is_empty() || s.rename.is_some() {
            return;
        }
        s.sel = (s.sel as isize + delta).clamp(0, s.results.len() as isize - 1) as usize;
        if s.sel >= s.top + MAX_ROWS {
            s.top = s.sel + 1 - MAX_ROWS;
        }
        if s.sel < s.top {
            s.top = s.sel;
        }
    });
}

fn row_at(y: i32) -> Option<usize> {
    st(|s| {
        let rel = y as f32 - (INPUT_H + PAD) as f32 * s.scale;
        let row = (rel / (ROW_H as f32 * s.scale)).floor();
        (s.purge.is_none() && rel >= 0.0 && (row as usize) < MAX_ROWS && s.top + (row as usize) < s.results.len()).then(|| s.top + row as usize)
    })
}

/// Win32 delivers a supplementary character as two WM_CHAR UTF-16 units. Insert both or neither.
fn append_input(s: &mut St, c: u16) -> bool {
    const MAX_UNITS: usize = 200;
    if (0xd800..0xdc00).contains(&c) {
        s.pending_input = Some(c);
        return false;
    }
    let prior = s.pending_input.take();
    let mut units = [c, 0];
    let len = if (0xdc00..0xe000).contains(&c) {
        let Some(high) = prior else { return false };
        units = [high, c];
        2
    } else {
        1
    };
    let used = if s.all { 0 } else { s.text.len() };
    if used + len > MAX_UNITS {
        return false;
    }
    if std::mem::take(&mut s.all) {
        s.text.clear();
    }
    s.text.extend_from_slice(&units[..len]);
    true
}

unsafe fn on_char(h: HWND, c: u16) {
    if c >= 0x20 && c != 0x7f && st(|s| s.menu.is_none() && s.purge.is_none()) {
        if c == 0x20 && st(|s| s.browsing_list && !s.run && s.rename.is_none()) {
            trigger_quicklook();
            return;
        }
        if !st(|s| {
            s.browsing_list = false; // typing replaces the selection
            append_input(s, c)
        }) {
            return;
        }
        text_changed(h);
    }
}

unsafe fn trigger_quicklook() {
    if !winrust_common::config::load().quicklook.enabled {
        return;
    }
    let sel = st(|s| s.results.get(s.sel).cloned());
    let Some(raw) = sel else { return };
    let path = if let Some((.., act)) = quick::split(&raw) {
        act.strip_prefix("open_file:").map(str::to_string)
    } else {
        Some(raw)
    };
    let Some(p) = path else { return };
    if !std::path::Path::new(&p).exists() {
        return;
    }
    let pv = winrust_common::program_files().join(r"photoview\photoview.exe");
    let beside = std::env::current_exe().ok().map(|e| e.with_file_name("photoview.exe"));
    if let Some(exe) = if pv.is_file() { Some(pv) } else { beside.filter(|x| x.is_file()) } {
        let _ = std::process::Command::new(exe).args(["--quicklook", &p]).spawn();
    }
}

unsafe fn backspace(h: HWND, word: bool) {
    st(|s| {
        let drop_one = |t: &mut Vec<u16>| {
            if let Some(c) = t.pop() {
                if (0xDC00..0xE000).contains(&c) {
                    t.pop(); // second half of a surrogate pair
                }
            }
        };
        if std::mem::take(&mut s.all) {
            s.text.clear();
        } else {
            drop_one(&mut s.text);
        }
        if word {
            while s.text.last().is_some_and(|c| *c != 0x20) {
                drop_one(&mut s.text);
            }
        }
        s.caret = true;
    });
    text_changed(h);
}

unsafe fn text_changed(h: HWND) {
    st(|s| { s.all = false; s.pending_input = None; });
    QUERY_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst); // any answer still in flight is for older text
    if st(|s| s.rename.is_some()) {
        // editing a file name: the results must stay put
    } else if st(|s| s.run) {
        // Run mode: history and folder entries are local and quick, no service to ask
        let (res, src): (Vec<_>, Vec<_>) = st(|s| run::suggest(&String::from_utf16_lossy(&s.text), &run::history(), &s.programs, None)).into_iter().unzip();
        apply_results(h, res);
        st(|s| s.run_src = src);
    } else if st(|s| s.text.is_empty()) {
        KillTimer(h, T_DEBOUNCE);
        apply_recent(h);
    } else {
        SetTimer(h, T_DEBOUNCE, 70, None); // wait for a pause in typing before asking
    }
    ime_follow(h); // the caret moved with the text: keep the candidate list under it
    InvalidateRect(h, null(), 0);
}

/// Fonts and frame of the current WinRust style: at start, and again when the topbar broadcasts a style change.
unsafe fn apply_style(main: HWND) {
    let scale = st(|s| s.scale);
    let font = |px: i32, weight: i32, face: &str| {
        CreateFontW(-((px as f32 * scale).round() as i32), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as _, 0, 0, CLEARTYPE_QUALITY as _, 0, wide(face).as_ptr()) as isize
    };
    let face = ui_face();
    let fonts = [font(22, 400, face), font(16, 600, face), font(13, 400, face), font(20, 400, winrust_common::style::icon_face()), font(12, 400, face)];
    for f in st(|s| std::mem::replace(&mut s.fonts, fonts)) {
        if f != 0 {
            DeleteObject(f as _);
        }
    }
    // Windows 11: rounded corners (square in the terminal and tiling styles), dark frame, border colour. Windows 10 rejects the corner attribute.
    let square = style().square();
    let (round, dark, border) = (if square { 1i32 } else { 2i32 }, !style().light() as i32, rgb(c_border()) as i32);
    let hr = DwmSetWindowAttribute(main, 33, &round as *const _ as _, 4);
    DwmSetWindowAttribute(main, 20, &dark as *const _ as _, 4);
    DwmSetWindowAttribute(main, 34, &border as *const _ as _, 4);
    st(|s| s.round_with_region = hr != 0 && !square);
    if square {
        SetWindowRgn(main, null_mut(), 1);
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // the net: the launcher is the Alt+Space surface — a TLS re-entry panic unwinding out of this extern fn
    // aborts the process and Alt+Space dies until the bar's search button restarts it. Caught here, the
    // crash::install hook has logged the trace and the window keeps living.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { wndproc_body(h, m, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(h, m, wp, lp) })
}

unsafe fn wndproc_body(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == windows_sys::Win32::UI::WindowsAndMessaging::WM_GETOBJECT {
        let r = winrust_common::uia::handle_getobject(h, wp, lp);
        if r != 0 {
            return r;
        }
    }
    if m == winrust_common::uia::invoke_msg() {
        // a UIA Invoke on a search result row: the word is the visible row index, the lParam is the row's
        // center in client px — select that result and open it, the same path Enter would run
        let idx = st(|s| s.top + wp);
        st(|s| s.sel = idx.min(s.results.len().saturating_sub(1)));
        open(h, false);
        return 0;
    }
    if m == winrust_common::style::msg() {
        winrust_common::style::reload();
        apply_style(h);
        InvalidateRect(h, null(), 0);
        return 0;
    }
    if m == winrust_common::config::msg() {
        winrust_common::config::reload();
        mods_rt::reset(h);
        return 0;
    }
    if m == winrust_common::shortcuts::msg() {
        reload_hotkeys(h);
        return 0;
    }
    match m {
        WM_HOTKEY if wp >= MOD_KEY0 as usize => {
            if let Some(cmd) = st(|s| s.mod_keys.get(wp - MOD_KEY0 as usize).cloned()) {
                run_mod_cmd(&cmd);
            }
            0
        }
        WM_HOTKEY if wp == 3 => {
            store_win::open(h); // id 3: the topbar's Start banner opens the mod store window
            0
        }
        WM_HOTKEY => {
            // id 1 / 4: our search (Alt+Space, Win+S); 2: the topbar asks for Run mode (Win+R). The same key again closes, the other switches.
            let run = wp == 2;
            if IsWindowVisible(h) != 0 && st(|s| s.ta > 0.0 && s.run == run) { hide(h) } else { show(h, run) }
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xffff) as u32 == WA_INACTIVE && st(|s| s.ta > 0.0 && !s.busy && !matches!(s.purge, Some(Purge::Scanning(_) | Purge::Working(_)))) {
                hide(h);
            }
            0
        }
        WM_TIMER => {
            match wp {
                T_DEBOUNCE => {
                    KillTimer(h, T_DEBOUNCE);
                    refresh(h);
                }
                T_ANIM => step(h),
                mods_rt::T_MODS => mods_rt::tick(),
                T_CARET => {
                    st(|s| s.caret = !s.caret);
                    InvalidateRect(h, null(), 0);
                }
                T_SHORTCUTS => reload_hotkeys(h),
                _ => {}
            }
            0
        }
        WM_CHAR => {
            on_char(h, wp as u16);
            0
        }
        mods_rt::WM_EXPAND => {
            mods_rt::expand(wp);
            0
        }
        0x031D => {
            mods_rt::clipboard_changed(); // WM_CLIPBOARDUPDATE: a mod listens to `on clipboard`
            0
        }
        WM_MODGOT => {
            let (file, checked, text) = *Box::from_raw(lp as *mut (String, bool, Option<String>));
            mod_got(h, &file, checked, text);
            0
        }
        WM_PURGE => {
            let p = *Box::from_raw(lp as *mut Purge);
            set_purge(h, Some(p));
            0
        }
        WM_KEYDOWN => {
            // A held Enter must not open another prompt or retry a cancelled launch.
            if wp == VK_RETURN as usize && lp & (1 << 30) != 0 && st(|s| s.run) { return 0; }
            if st(|s| s.purge.is_some()) {
                let idle = st(|s| matches!(s.purge, Some(Purge::Confirm { .. } | Purge::Done { .. })));
                match wp as u16 {
                    VK_ESCAPE if idle => close_purge(h),
                    VK_ESCAPE => hide(h), // the work goes on; its result is shown on the next open
                    VK_RETURN => purge_press(h, st(|s| match &s.purge {
                        Some(Purge::Confirm { hot, .. } | Purge::Done { hot, .. }) => *hot,
                        _ => 0,
                    })),
                    VK_LEFT | VK_RIGHT | VK_TAB => {
                        let n = st(|s| purge_buttons(s).len());
                        st(|s| {
                            if let Some(Purge::Confirm { hot, .. } | Purge::Done { hot, .. }) = s.purge.as_mut() {
                                *hot = if n > 1 { 1 - *hot } else { 0 };
                            }
                        });
                        InvalidateRect(h, null(), 0);
                    }
                    _ => {}
                }
                return 0;
            }
            if st(|s| s.menu.is_some()) {
                match wp as u16 {
                    VK_ESCAPE => close_menu(h),
                    VK_RETURN => {
                        let admin = st(|s| s.run) && GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_SHIFT as i32) < 0;
                        run_menu(h, if admin { 1 } else { st(|s| s.menu.as_ref().map_or(0, |m| m.hot)) });
                    }
                    k @ (VK_UP | VK_DOWN) => {
                        st(|s| {
                            if let Some(m) = s.menu.as_mut() {
                                m.hot = if k == VK_DOWN { (m.hot + 1) % m.len } else { (m.hot + m.len - 1) % m.len };
                            }
                        });
                        InvalidateRect(h, null(), 0);
                    }
                    _ => {}
                }
                return 0;
            }
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            match wp as u16 {
                VK_ESCAPE => {
                    if st(|s| s.rename.is_some()) { end_rename(h, None) } else { hide(h) }
                }
                VK_RETURN => {
                    if st(|s| s.rename.is_some()) { finish_rename(h) } else { open(h, ctrl) }
                }
                VK_DOWN => { st(|s| s.browsing_list = true); move_sel(1); }
                VK_UP => { st(|s| s.browsing_list = true); move_sel(-1); }
                VK_NEXT => { st(|s| s.browsing_list = true); move_sel(MAX_ROWS as isize); }
                VK_PRIOR => { st(|s| s.browsing_list = true); move_sel(-(MAX_ROWS as isize)); }
                0x50 if GetKeyState(VK_MENU as i32) < 0 => trigger_quicklook(), // Alt+P QuickLook
                VK_BACK => { st(|s| s.browsing_list = false); backspace(h, ctrl); }
                // shortcut: no partial selection: copy/cut take the whole field (#289)
                0x41 if ctrl => {
                    st(|s| s.all = !s.text.is_empty());
                    InvalidateRect(h, null(), 0);
                }
                VK_DELETE if st(|s| s.all) => backspace(h, false),
                0x43 if ctrl => set_clip(&st(|s| String::from_utf16_lossy(&s.text))),
                0x58 if ctrl => {
                    set_clip(&st(|s| String::from_utf16_lossy(&std::mem::take(&mut s.text))));
                    text_changed(h);
                }
                0x56 if ctrl => {
                    st(|s| s.pending_input = None);
                    get_clip().lines().next().unwrap_or("").encode_utf16().for_each(|c| on_char(h, c));
                }
                VK_TAB if st(|s| s.run) => {
                    // completes the input with the selected row (a folder row ends in \, so its entries show next)
                    if let Some(r) = st(|s| s.results.get(s.sel).cloned()) {
                        st(|s| (s.text, s.caret) = (r.encode_utf16().collect(), true));
                        text_changed(h);
                    }
                }
                _ => return 0,
            }
            start_anim(h);
            0
        }
        WM_MOUSEMOVE => {
            // Windows also sends this when the content under a *still* cursor changes (window appears,
            // rows move), and a resting hand jitters: only a real movement (>= 8 px) may take the
            // selection away from the keyboard.
            let pos = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
            if st(|s| s.purge.is_some()) {
                if let Some(i) = purge_hit(pos.0, pos.1) {
                    let changed = st(|s| match s.purge.as_mut() {
                        Some(Purge::Confirm { hot, .. } | Purge::Done { hot, .. }) => std::mem::replace(hot, i) != i,
                        _ => false,
                    });
                    if changed {
                        InvalidateRect(h, null(), 0);
                    }
                }
                return 0;
            }
            if let Some(hit) = menu_hit(pos.0, pos.1) {
                if let Some(i) = hit {
                    if st(|s| s.menu.as_mut().is_some_and(|m| std::mem::replace(&mut m.hot, i) != i)) {
                        InvalidateRect(h, null(), 0);
                    }
                }
                return 0;
            }
            let moved = st(|s| {
                let far = (pos.0 - s.mouse.0).abs() + (pos.1 - s.mouse.1).abs() >= 8;
                if far {
                    s.mouse = pos;
                }
                far
            });
            if let Some(i) = moved.then(|| row_at(pos.1)).flatten() {
                if st(|s| std::mem::replace(&mut s.sel, i)) != i {
                    start_anim(h);
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            if st(|s| s.menu.is_some() || s.purge.is_some()) {
                return 0;
            }
            move_sel(if ((wp >> 16) as i16) > 0 { -1 } else { 1 });
            start_anim(h);
            0
        }
        winrust_common::touch::WM_GESTURENOTIFY => {
            winrust_common::touch::allow_vertical_pan(h);
            DefWindowProcW(h, m, wp, lp)
        }
        winrust_common::touch::WM_GESTURE => {
            if let Some(steps) = winrust_common::touch::vertical_pan_steps(h, lp, 28) {
                if steps != 0 && !st(|s| s.menu.is_some() || s.purge.is_some()) {
                    move_sel(steps as isize);
                    start_anim(h);
                }
                0
            } else {
                DefWindowProcW(h, m, wp, lp)
            }
        }
        WM_LBUTTONUP => {
            if st(|s| s.purge.is_some()) {
                if let Some(i) = purge_hit((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32) {
                    purge_press(h, i);
                }
                return 0;
            }
            match menu_hit((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32) {
                Some(Some(i)) => return { run_menu(h, i); 0 },
                Some(None) => return { close_menu(h); 0 },
                None => {}
            }
            if let Some(i) = row_at(((lp >> 16) & 0xffff) as i16 as i32) {
                st(|s| s.sel = i);
                open(h, false);
            }
            0
        }
        WM_RBUTTONUP => {
            let (x, y) = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
            match row_at(y) {
                Some(i) if st(|s| s.rename.is_none() && s.purge.is_none() && s.results.get(i).is_some_and(|r| s.run || quick::split(r).is_none())) => open_menu(h, i, x, y),
                _ => close_menu(h),
            }
            0
        }
        WM_GONE => {
            drop_gone(h);
            0
        }
        WM_PROGRAMS => {
            let names = PROGRAMS.lock().unwrap().take();
            if let Some(names) = names {
                let update = st(|s| {
                    s.programs = names;
                    // Never move a selection or change the command under an open menu.
                    s.run && s.ta > 0.0 && s.menu.is_none() && s.sel == 0 && !s.all && !s.text.is_empty()
                });
                if update { text_changed(h); }
            }
            0
        }
        WM_RESULTS => {
            let a = ANSWER.lock().unwrap().take();
            // drop answers to queries the user has typed past, or that arrive after the card closed
            if let Some((seq, res)) = a {
                if seq == QUERY_SEQ.load(std::sync::atomic::Ordering::SeqCst) && st(|s| s.ta > 0.0 && s.rename.is_none()) {
                    apply_results(h, res);
                }
            }
            0
        }
        WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION => {
            place_ime(h);
            DefWindowProcW(h, m, wp, lp)
        }
        // the input method changed (a different IME, a different keyboard layout, or the IME was switched on again): the old
        // position is gone with it, so state it once more. Without this the candidate list of the newly picked IME opened at
        // the screen's top-left corner, because a popup with no child controls has nothing for the IME to anchor to.
        WM_INPUTLANGCHANGE | WM_IME_SETCONTEXT | WM_SETFOCUS => {
            ime_follow(h);
            DefWindowProcW(h, m, wp, lp)
        }
        // TSF input methods ask the window where the composition and the candidate list go instead of being told
        WM_IME_REQUEST => {
            let r = ime_request(h, wp, lp);
            if r != 0 { r } else { DefWindowProcW(h, m, wp, lp) }
        }
        WM_ICONS => {
            let done = std::mem::take(&mut *ICONS_DONE.lock().unwrap());
            st(|s| {
                for (p, i) in done {
                    if let Some(old) = s.icons.insert(p, i).filter(|o| *o != 0 && *o != i) {
                        DestroyIcon(old as _);
                    }
                }
            });
            InvalidateRect(h, null(), 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(h);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

fn kill_search_host() {
    winrust_common::proc::pids("SearchHost.exe").into_iter().for_each(winrust_common::proc::kill);
}

/// Ends SearchHost the moment it opens a window (a WinEvent, no polling: a process snapshot costs ~9 ms, every 2 s that was
/// the launcher's whole idle CPU). A full look every 30 s catches one that never makes a window.
fn search_host_guard() {
    use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
        unsafe extern "system" fn created(_: HWINEVENTHOOK, _: u32, w: HWND, id: i32, child: i32, _: u32, _: u32) {
            // the net: a dropped window event self-heals on the next one, an aborted launcher does not
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { created_body(w, id, child) }));
        }
        unsafe fn created_body(w: HWND, id: i32, child: i32) {
            thread_local! { static LAST: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; } // one app opens many windows in a row
            let mut pid = 0u32;
            if id != 0 || child != 0 || unsafe { GetWindowThreadProcessId(w, &mut pid) } == 0 || pid == 0 || LAST.replace(pid) == pid {
                return;
            }
            if winrust_common::proc::exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case("SearchHost.exe")) {
                winrust_common::proc::kill(pid);
            }
        }
    kill_search_host();
    unsafe {
        // EVENT_OBJECT_CREATE, out of context (delivered in this thread's GetMessageW), not for our own windows
        SetWinEventHook(0x8000, 0x8000, null_mut(), Some(created), 0, 0, 0x0002);
        SetTimer(null_mut(), 0, 30_000, None);
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if m.message == WM_TIMER {
                kill_search_host();
            }
        }
    }
}

fn main() {
    winrust_common::crash::install("rs-launcher");
    if winrust_common::extract::serve_filter() {
        return;
    }
    let args: Vec<String> = winrust_common::launch::args().collect();
    if args.get(1).map(String::as_str) == Some("--check") {
        std::process::exit(mods_rt::check_cli(args.get(2).map(String::as_str).unwrap_or_default()));
    }
    if args.get(1).map(String::as_str) == Some("--autostart") {
        let exe = std::env::current_exe().unwrap();
        let ok = std::process::Command::new(winrust_common::sys_exe("reg"))
            .args(winrust_common::reg::user_args(&["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "rs-launcher", "/t", "REG_SZ", "/d", &format!("\"{}\"", exe.display()), "/f"]))
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        std::process::exit(if ok { 0 } else { 1 });
    }
    unsafe {
        SetProcessDPIAware();
        let dc = GetDC(null_mut());
        let scale = GetDeviceCaps(dc, LOGPIXELSX as i32) as f32 / 96.0;
        ReleaseDC(null_mut(), dc);

        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, zeroed());
        input.GdiplusVersion = 1;
        GdiplusStartup(&mut token, &input, null_mut());

        let hi = GetModuleHandleW(null());
        let cls = wide("rs_launcher");
        RegisterClassW(&WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hi,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: cls.as_ptr(),
        });
        let main = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, cls.as_ptr(), wide("rs launcher").as_ptr(), WS_POPUP, 0, 0, 10, 10, null_mut(), null_mut(), hi, null());
        if main.is_null() {
            let msg = wide(&winrust_common::tf!("cannot create window (error {})", "cannot create window (error {})", tw: "無法建立視窗（錯誤 {}）", GetLastError()));
            MessageBoxW(null_mut(), msg.as_ptr(), wide("rs launcher").as_ptr(), MB_ICONERROR);
            return;
        }

        winrust_common::shortcuts::allow_broadcast(main as _);
        SetTimer(main, T_SHORTCUTS, 30_000, None);
        st(|s| s.scale = scale);
        winrust_common::apps::refresh_if_older(std::time::Duration::ZERO); // read once now: the first search must not wait
        apply_style(main);
        winrust_common::uia::attach_tree(main, "WinRust Search");

        if sync_hotkeys(main, true) == Some(false) {
            let key = winrust_common::shortcuts::get(winrust_common::shortcuts::Action::SearchOpen).display();
            let text = winrust_common::tf!("{} занят (запускатель уже работает?)", "{} is taken (is the launcher already running?)", ja: "{} は使用中です（ランチャーが既に実行中では？）", pt: "{} está em uso (o iniciador já está em execução?)", zh: "{} 已被占用（启动器是否已在运行？）", tw: "{} 已被佔用（啟動器是否已在執行中？）", key);
            MessageBoxW(null_mut(), wide(&text).as_ptr(), wide("rs launcher").as_ptr(), MB_ICONERROR);
            return;
        }
        load_mods(main);
        run_startups(&st(|s| s.mods.clone()));
        // SearchHost is started by svchost as a packaged app, which ignores the IFEO block the installer sets: end it whenever it appears.
        // Only when the installer's block is present (an uninstalled / unblocked setup must get its search back).
        let blocked = winrust_common::reg::exists(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\SearchHost.exe", Some("Debugger"));
        if blocked {
            std::thread::spawn(search_host_guard);
        }
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn purge_working_hint(open: winrust_common::shortcuts::Shortcut, alt: winrust_common::shortcuts::Shortcut) -> String {
    let sc = if !open.is_none() { open } else { alt };
    if sc.is_none() {
        winrust_common::t!("Esc скроет карточку; результат появится при следующем открытии поиска.", "Esc hides this card; the result waits until you open search again.", ja: "Esc でこのカードを閉じます。結果は次回検索を開いたときに表示されます。", pt: "Esc oculta este cartão; o resultado aparece na próxima vez que abrir a pesquisa.", zh: "按 Esc 隐藏此卡片，结果会在下次打开搜索时显示。", es: "Esc oculta esta tarjeta; el resultado espera hasta la próxima vez que abras la búsqueda.", de: "Esc blendet diese Karte aus; das Ergebnis erscheint beim nächsten Öffnen der Suche.", fr: "Échap masque cette fenêtre\u{00A0}; le résultat s’affichera à la prochaine ouverture de la recherche.", tr: "Esc bu kartı gizler; sonuç aramayı bir sonraki açışında görünür.", tw: "按 Esc 隱藏此卡片；結果將在下次開啟搜尋時顯示。").into()
    } else {
        winrust_common::tf!("Esc скроет карточку; результат появится при следующем {}.", "Esc hides this card; the result waits for the next {}.", ja: "Esc でこのカードを閉じます。結果は次回の {} で表示されます。", pt: "Esc oculta este cartão; o resultado aparece no próximo {}.", zh: "按 Esc 隐藏此卡片，结果会在下次 {} 时显示。", es: "Esc oculta esta tarjeta; el resultado espera al próximo {}.", de: "Esc blendet diese Karte aus; das Ergebnis wartet bis zum nächsten {}.", fr: "Échap masque cette fenêtre\u{00A0}; le résultat s’affichera au prochain {}.", tr: "Esc bu kartı gizler; sonucu sonraki {} açılışında görürsün.", tw: "按 Esc 隱藏此卡片；結果將在下次按下 {} 時顯示。", sc.format())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

    #[test]
    fn profile_folders_are_protected_but_not_their_files() {
        let home = std::env::var("USERPROFILE").unwrap();
        for f in ["AppData", r"AppData\Roaming", "Documents", "Desktop"] {
            assert!(protected(&format!("{home}\\{f}")), "{f}");
        }
        assert!(protected(&std::env::var("CommonProgramFiles").unwrap()));
        assert!(!protected(&format!(r"{home}\Documents\a.txt")) && !protected(&format!(r"{home}\Projects")));
    }

    #[test]
    fn wipe_unlocks_read_only_and_never_follows_junctions() {
        let base = std::env::temp_dir().join("rs-wipe-test-7c1d");
        let _ = fs::remove_dir_all(&base);
        let (doomed, outside) = (base.join("doomed"), base.join("outside"));
        fs::create_dir_all(doomed.join("sub")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let ro = doomed.join("sub").join("ro.txt");
        fs::write(&ro, "x").unwrap();
        let mut perm = fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&ro, perm).unwrap();
        fs::write(outside.join("keep.txt"), "keep").unwrap();
        let link = doomed.join("link");
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&outside).creation_flags(0x0800_0000).output().unwrap().status.success());

        assert_eq!(measure(&doomed), (2, 1), "ro.txt + the junction itself, target not counted");
        let mut failed = Vec::new();
        wipe(&doomed, &mut failed);
        assert!(failed.is_empty(), "{failed:?}");
        assert!(!doomed.exists());
        assert!(outside.join("keep.txt").exists(), "junction target must survive");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn sizes() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(size_text(5 * 1_048_576), "5.0 MB");
    }

    #[test]
    fn purge_working_hint_follows_search_shortcuts() {
        use winrust_common::shortcuts::{Action, MOD_CONTROL, NONE, Shortcut};
        assert!(purge_working_hint(Action::SearchOpen.default(), Action::SearchWinS.default()).contains("Alt+Space"));
        assert!(purge_working_hint(Shortcut::new(MOD_CONTROL, 0x20), Action::SearchWinS.default()).contains("Ctrl+Space"));
        assert!(purge_working_hint(NONE, Action::SearchWinS.default()).contains("Win+S"));
        let off = purge_working_hint(NONE, NONE);
        assert!(!off.contains("Alt+Space") && !off.contains("Win+S") && !off.contains("none"), "{off}");
    }

    #[test]
    fn launcher_hotkey_sig_tracks_only_search_hotkeys_and_bar() {
        use winrust_common::shortcuts::{defaults, Action, MOD_CONTROL, Shortcut};
        let t = defaults();
        let mut other_tool = t;
        other_tool[Action::ExplorerRefresh as usize] = Shortcut::new(MOD_CONTROL, 0x52);
        assert_eq!(launcher_hotkey_sig(&t, false), launcher_hotkey_sig(&other_tool, false));

        let mut search_changed = t;
        search_changed[Action::SearchOpen as usize] = Shortcut::new(MOD_CONTROL, 0x20);
        assert_ne!(launcher_hotkey_sig(&t, false), launcher_hotkey_sig(&search_changed, false));
        assert_ne!(launcher_hotkey_sig(&t, false), launcher_hotkey_sig(&t, true));
    }
}

#[cfg(test)]
mod query_utf16_tests {
    use super::*;

    #[test]
    fn rejects_split_han_pair_at_limit_but_accepts_it_when_room_exists() {
        let c = '\u{20000}';
        let mut pair = [0u16; 2];
        c.encode_utf16(&mut pair);
        let mut state = St { text: vec![0x4e2d; 199], ..St::default() };
        assert!(!append_input(&mut state, pair[0]));
        assert_eq!(state.text.len(), 199);
        assert!(!append_input(&mut state, pair[1]));
        assert_eq!(String::from_utf16(&state.text).unwrap(), "\u{4e2d}".repeat(199));
        state.text.pop();
        assert!(!append_input(&mut state, pair[0]));
        assert!(append_input(&mut state, pair[1]));
        assert_eq!(String::from_utf16(&state.text).unwrap(), "\u{4e2d}".repeat(198) + "\u{20000}");
    }

    #[test]
    fn waits_for_valid_input_before_replacing_selection() {
        let mut state = St { text: vec![65, 66], all: true, ..St::default() };
        assert!(!append_input(&mut state, 0xdc00));
        assert!(!append_input(&mut state, 0xd840));
        assert!(state.all);
        assert_eq!(state.text, [65, 66]);
        assert!(append_input(&mut state, 0xdc00));
        assert!(!state.all);
        assert_eq!(String::from_utf16(&state.text).unwrap(), "\u{20000}");
    }
}
