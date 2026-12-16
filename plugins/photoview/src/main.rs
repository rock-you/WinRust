#![windows_subsystem = "windows"]
// photoview [picture]   Fast picture viewer (WIC decoder, GDI window). The other pictures of the folder are one key away.
// Left/Right, Space, Backspace, PgUp/PgDn: previous / next    Home/End: first / last    wheel: zoom    drag: pan
// double click, F: fit <-> 100%    1: 100%    R / Shift+R: turn right / left    H / V: flip    Ctrl+C: copy image
// F11: fullscreen    Del: to the Recycle Bin    Esc: exit fullscreen or close
// Files use Windows natural sort (StrCmpLogicalW) and adjacent neighbours are pre-decoded in the background.
mod decode;
mod quicklook;
use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        LibraryLoader::GetModuleHandleW,
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
    UI::{
        HiDpi::GetDpiForSystem,
        Input::KeyboardAndMouse::*,
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, FOF_ALLOWUNDO, FO_DELETE, HDROP, SHFileOperationW, SHFILEOPSTRUCTW},
        WindowsAndMessaging::*,
    },
};

pub const EXTS: [&str; 20] = [
    "jpg", "jpeg", "jfif", "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "avif",
    "svg", "tga", "qoi", "ico", "cr2", "nef", "arw", "dng", "raf",
];
const WM_IMG: u32 = WM_APP + 1; // lparam = Box<(u32, Result<Img, String>)>
const WM_PRELOAD: u32 = WM_APP + 2; // lparam = Box<(PathBuf, Img)>
const WM_ANIM: u32 = WM_APP + 3; // lparam = Box<(u32, Vec<decode::AnimFrame>)>
const BG: [u8; 3] = [24, 22, 22]; // BGR of rgb(22, 22, 24), the shared graphite

static GEN: AtomicU32 = AtomicU32::new(0); // newest load; older decodes that finish late are dropped

#[derive(Default)]
struct App {
    files: Vec<PathBuf>,
    idx: usize,
    img: Option<decode::Img>,
    file_size: Option<u64>,
    note: String,
    copied: bool,
    zoom: Option<f64>, // None = fit
    off: (f64, f64),
    drag: Option<(i32, i32)>,
    font: isize,
    dpi: i32,
    small: Option<(i32, i32, Vec<u8>)>, // the picture scaled down to the size it is shown at, kept until that changes
    cache: HashMap<PathBuf, decode::Img>, // pre-decoded neighbour pictures
    inflight: HashSet<PathBuf>,           // neighbour paths currently being decoded
    fullscreen: Option<(i32, WINDOWPLACEMENT)>, // saved window style + placement while in F11 fullscreen
    anim: Vec<decode::AnimFrame>,
    anim_idx: usize,
    anim_paused: bool,
    hover_filmstrip: bool,
    filmstrip_rects: Vec<(usize, RECT)>,
}
thread_local! { static APP: RefCell<App> = RefCell::new(App::default()) }

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn natural_cmp(a: &Path, b: &Path) -> Ordering {
    #[link(name = "shlwapi")]
    unsafe extern "system" {
        fn StrCmpLogicalW(psz1: *const u16, psz2: *const u16) -> i32;
    }
    let wa = wide(&a.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
    let wb = wide(&b.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
    unsafe { StrCmpLogicalW(wa.as_ptr(), wb.as_ptr()) }.cmp(&0)
}

fn fmt_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else if bytes as f64 >= KB {
        format!("{:.0} KB", bytes as f64 / KB)
    } else {
        format!("{bytes} B")
    }
}

fn is_pic(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

fn open(hwnd: HWND, path: &Path) {
    let Some(dir) = path.parent() else { return };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_pic(p)).collect();
    files.sort_by(|a, b| natural_cmp(a, b));
    let idx = files.iter().position(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str())).unwrap_or_else(|| {
        files.insert(0, path.to_path_buf());
        0
    });
    APP.with_borrow_mut(|a| {
        (a.files, a.idx) = (files, idx);
        a.cache.clear();
        a.inflight.clear();
    });
    load(hwnd);
}

fn neighbor_paths(a: &App) -> Vec<PathBuf> {
    let mut out = vec![];
    if a.idx + 1 < a.files.len() {
        out.push(a.files[a.idx + 1].clone());
    }
    if a.idx > 0 {
        out.push(a.files[a.idx - 1].clone());
    }
    out
}

fn preload_neighbors(hwnd: HWND) {
    let to_load: Vec<PathBuf> = APP.with_borrow_mut(|a| {
        let keep = neighbor_paths(a);
        a.cache.retain(|k, _| keep.contains(k));
        a.inflight.retain(|k| keep.contains(k));
        let mut jobs = vec![];
        for p in keep {
            if !a.cache.contains_key(&p) && a.inflight.insert(p.clone()) {
                jobs.push(p);
            }
        }
        jobs
    });
    let h = hwnd as isize;
    for path in to_load {
        std::thread::spawn(move || {
            decode::com_init();
            if let Ok(img) = decode::decode(&path.to_string_lossy(), BG) {
                unsafe { PostMessageW(h as HWND, WM_PRELOAD, 0, Box::into_raw(Box::new((path, img))) as isize) };
            }
        });
    }
}

fn load(hwnd: HWND) {
    enum Next {
        Empty,
        Cached,
        Decode(PathBuf),
    }
    let next = APP.with_borrow_mut(|a| {
        (a.zoom, a.off) = (None, (0.0, 0.0));
        a.small = None;
        a.copied = false;
        a.anim.clear();
        a.anim_idx = 0;
        a.anim_paused = false;
        unsafe { KillTimer(hwnd, 2) };
        let Some(path) = a.files.get(a.idx).cloned() else {
            a.img = None;
            a.file_size = None;
            return Next::Empty;
        };
        a.file_size = std::fs::metadata(&path).ok().map(|m| m.len());
        if let Some(cached) = a.cache.remove(&path) {
            a.img = Some(cached);
            a.note.clear();
            return Next::Cached;
        }
        a.note = "...".into();
        Next::Decode(path)
    });
    let g = GEN.fetch_add(1, Relaxed) + 1;
    match next {
        Next::Empty => {}
        Next::Cached => preload_neighbors(hwnd),
        Next::Decode(path) => {
            let h = hwnd as isize;
            std::thread::spawn(move || {
                decode::com_init();
                let r = decode::decode(&path.to_string_lossy(), BG).map_err(|e| e.message());
                unsafe { PostMessageW(h as HWND, WM_IMG, 0, Box::into_raw(Box::new((g, r))) as isize) };
                if let Some(frames) = decode::decode_animation(&path.to_string_lossy(), BG) {
                    unsafe { PostMessageW(h as HWND, WM_ANIM, 0, Box::into_raw(Box::new((g, frames))) as isize) };
                }
            });
        }
    }
    unsafe { InvalidateRect(hwnd, null(), 0) };
    title(hwnd);
}

fn go(hwnd: HWND, to: impl FnOnce(usize, usize) -> usize) {
    let moved = APP.with_borrow_mut(|a| {
        let n = to(a.idx, a.files.len());
        (!a.files.is_empty() && n != a.idx).then(|| a.idx = n).is_some()
    });
    if moved {
        load(hwnd);
    }
}

/// Copies the current BGRA image to the Windows clipboard as CF_DIB (32-bit top-down bitmap).
unsafe fn copy_current(hwnd: HWND) {
    let payload: Option<(i32, i32, Vec<u8>)> = APP.with_borrow(|a| a.img.as_ref().map(|i| (i.w, i.h, i.bgra.clone())));
    let Some((w, h, bgra)) = payload else { return };
    unsafe {
        let hdr_sz = size_of::<BITMAPINFOHEADER>();
        let total = hdr_sz + bgra.len();
        let g = GlobalAlloc(GMEM_MOVEABLE, total);
        if g.is_null() {
            return;
        }
        let ptr = GlobalLock(g) as *mut u8;
        if ptr.is_null() {
            GlobalFree(g);
            return;
        }
        let hdr = BITMAPINFOHEADER {
            biSize: hdr_sz as u32,
            biWidth: w,
            biHeight: -h, // top-down DIB matching `bgra` row order
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: bgra.len() as u32,
            ..std::mem::zeroed()
        };
        std::ptr::copy_nonoverlapping(&hdr as *const _ as *const u8, ptr, hdr_sz);
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), ptr.add(hdr_sz), bgra.len());
        GlobalUnlock(g);
        let mut ok = false;
        if OpenClipboard(hwnd) != 0 {
            EmptyClipboard();
            ok = !SetClipboardData(8 /* CF_DIB */, g as _).is_null();
            CloseClipboard();
        }
        if !ok {
            GlobalFree(g);
        } else {
            APP.with_borrow_mut(|a| a.copied = true);
            title(hwnd);
        }
    }
}

unsafe fn toggle_fullscreen(hwnd: HWND) {
    let prev = APP.with_borrow_mut(|a| a.fullscreen.take());
    unsafe {
        if let Some((style, wp)) = prev {
            SetWindowLongW(hwnd, GWL_STYLE, style);
            SetWindowPlacement(hwnd, &wp);
            SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
        } else {
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
            wp.length = size_of::<WINDOWPLACEMENT>() as u32;
            GetWindowPlacement(hwnd, &mut wp);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                APP.with_borrow_mut(|a| a.fullscreen = Some((style, wp)));
                SetWindowLongW(hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW as i32));
                let r = mi.rcMonitor;
                SetWindowPos(hwnd, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
            }
        }
    }
}

/// (scale, x, y) of the picture inside a client area of cw x ch.
fn view(a: &App, cw: f64, ch: f64) -> Option<(f64, f64, f64)> {
    let i = a.img.as_ref()?;
    let z = a.zoom.unwrap_or_else(|| (cw / i.w as f64).min(ch / i.h as f64).min(1.0));
    Some((z, (cw - i.w as f64 * z) / 2.0 + a.off.0, (ch - i.h as f64 * z) / 2.0 + a.off.1))
}

/// File, place in the folder, dimensions, file size and the zoom it is shown at.
fn title(hwnd: HWND) {
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut rc) };
    let t = APP.with_borrow(|a| match (a.files.get(a.idx), &a.img) {
        (Some(p), img) => {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let size = img.as_ref().map_or(String::new(), |i| format!("  {}x{}", i.w, i.h));
            let fsize = a.file_size.map_or(String::new(), |b| format!("  {}", fmt_size(b)));
            let zoom = view(a, rc.right as f64, rc.bottom as f64).map_or(String::new(), |(z, _, _)| format!("  {} %", (z * 100.0).round()));
            let copied = if a.copied { format!("  [{}]", winrust_common::t!("Скопировано", "Copied", ja: "コピーしました", pt: "Copiado", zh: "已复制")) } else { String::new() };
            format!("{name}  ({}/{}){size}{fsize}{zoom}{copied}  - {}", a.idx + 1, a.files.len(), winrust_common::t!("Просмотр фото", "Photo viewer", ja: "フォト ビューアー", pt: "Visualizador de fotos", zh: "图片查看器", es: "Visor de fotos", de: "Fotoanzeige", fr: "Visionneuse de photos", tr: "Fotoğraf görüntüleyici", tw: "相片檢視器"))
        }
        _ => winrust_common::t!("Просмотр фото", "Photo viewer", ja: "フォト ビューアー", pt: "Visualizador de fotos", zh: "图片查看器", es: "Visor de fotos", de: "Fotoanzeige", fr: "Visionneuse de photos", tr: "Fotoğraf görüntüleyici", tw: "相片檢視器").into(),
    });
    unsafe { SetWindowTextW(hwnd, wide(&t).as_ptr()) };
}

unsafe fn paint(hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (cw, ch) = (rc.right, rc.bottom);
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, cw, ch);
        let old = SelectObject(mem, bmp);
        let b = CreateSolidBrush(BG[2] as u32 | (BG[1] as u32) << 8 | (BG[0] as u32) << 16);
        FillRect(mem, &rc, b);
        DeleteObject(b as _);
        APP.with_borrow_mut(|a| {
            if let Some((z, x, y)) = view(a, cw as f64, ch as f64) {
                let (iw, ih) = a.img.as_ref().map_or((1, 1), |i| (i.w, i.h));
                let (dw, dh) = ((iw as f64 * z).round() as i32, (ih as f64 * z).round() as i32);
                // smaller than it is: the high-quality copy for this size (made once), drawn 1:1
                if z < 1.0 && dw > 0 && dh > 0 && a.small.as_ref().is_none_or(|s| (s.0, s.1) != (dw, dh)) {
                    a.small = a.img.as_ref().and_then(|i| decode::scaled(i, dw, dh)).map(|p| (dw, dh, p));
                }
                let Some(i) = a.img.as_ref() else { return };
                let (sw, sh, px) = match &a.small {
                    Some((w, h, p)) if z < 1.0 && (*w, *h) == (dw, dh) => (*w, *h, p.as_slice()),
                    _ => (i.w, i.h, i.bgra.as_slice()),
                };
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: sw, biHeight: -sh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
                SetStretchBltMode(mem, if z < 1.0 { HALFTONE } else { COLORONCOLOR } as _);
                SetBrushOrgEx(mem, 0, 0, null_mut());
                StretchDIBits(mem, x as i32, y as i32, dw, dh, 0, 0, sw, sh, px.as_ptr() as _, &bi, DIB_RGB_COLORS, SRCCOPY);
                // Bottom hover filmstrip bar (shows +-4 neighbors when cursor is near bottom)
                a.filmstrip_rects.clear();
                if a.hover_filmstrip && a.files.len() > 1 && ch > 140 {
                    let bar_top = ch - 78;
                    let bg_strip = CreateSolidBrush(0x0012_1212);
                    FillRect(mem, &RECT { left: 0, top: bar_top, right: cw, bottom: ch }, bg_strip);
                    DeleteObject(bg_strip as _);
                    let start = a.idx.saturating_sub(4);
                    let end = (a.idx + 5).min(a.files.len());
                    let count = (end - start) as i32;
                    let tw = 74;
                    let th = 56;
                    let gap = 8;
                    let mut tx = (cw - (count * (tw + gap) - gap)) / 2;
                    for fi in start..end {
                        let r = RECT { left: tx, top: bar_top + 10, right: tx + tw, bottom: bar_top + 10 + th };
                        if fi == a.idx {
                            let ab = CreateSolidBrush(0x00FF_9900);
                            FrameRect(mem, &RECT { left: r.left - 2, top: r.top - 2, right: r.right + 2, bottom: r.bottom + 2 }, ab);
                            DeleteObject(ab as _);
                        }
                        if let Some(thumb) = if fi == a.idx { a.img.as_ref() } else { a.cache.get(&a.files[fi]) } {
                            let mut tbi: BITMAPINFO = std::mem::zeroed();
                            tbi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: thumb.w, biHeight: -thumb.h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
                            StretchDIBits(mem, r.left, r.top, tw, th, 0, 0, thumb.w, thumb.h, thumb.bgra.as_ptr() as _, &tbi, DIB_RGB_COLORS, SRCCOPY);
                        } else {
                            let ph = CreateSolidBrush(0x0026_2626);
                            FillRect(mem, &r, ph);
                            DeleteObject(ph as _);
                        }
                        a.filmstrip_rects.push((fi, r));
                        tx += tw + gap;
                    }
                }
            } else {
                SelectObject(mem, a.font as _);
                SetBkMode(mem, TRANSPARENT as _);
                SetTextColor(mem, 0x93_8e_8e);
                let mut r = rc;
                let t = wide(if a.files.is_empty() { winrust_common::t!("Откройте фото этой программой или перетащите его сюда", "Open a picture with this program, or drop one here", ja: "このプログラムで画像を開くか、ここにドロップしてください", pt: "Abra uma imagem com este programa ou solte uma aqui", zh: "用它打开一张图片，或把图片拖到这里", es: "Abre una imagen con este programa o suéltala aquí", de: "Öffnen Sie ein Bild mit diesem Programm oder ziehen Sie eines hierher", fr: "Ouvrez une image avec ce programme ou déposez-la ici", tr: "Bu programla bir resim aç veya buraya sürükle", tw: "使用此程式開啟圖片，或將圖片拖曳至此") } else { &a.note });
                DrawTextW(mem, t.as_ptr(), -1, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
        });
        BitBlt(dc, 0, 0, cw, ch, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        EndPaint(hwnd, &ps);
    }
}

/// Moves the current file to the Recycle Bin (Explorer asks first) and shows the next picture.
fn delete_current(hwnd: HWND) {
    let Some(p) = APP.with_borrow(|a| a.files.get(a.idx).cloned()) else { return };
    let mut from = wide(&p.to_string_lossy());
    from.push(0); // the list ends with a double NUL
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    (op.hwnd, op.wFunc, op.pFrom, op.fFlags) = (hwnd, FO_DELETE, from.as_ptr(), FOF_ALLOWUNDO as u16);
    if unsafe { SHFileOperationW(&mut op) } == 0 && op.fAnyOperationsAborted == 0 {
        APP.with_borrow_mut(|a| {
            let removed = a.files.remove(a.idx);
            a.cache.remove(&removed);
            a.inflight.remove(&removed);
            a.idx = a.idx.min(a.files.len().saturating_sub(1));
            a.img = None;
        });
        load(hwnd);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let client = || {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            (rc.right as f64, rc.bottom as f64)
        };
        match msg {
            WM_CREATE => {
                let dpi = GetDpiForSystem() as i32;
                let f = CreateFontW(-(18 * dpi / 96), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(winrust_common::style::sans_face()).as_ptr());
                APP.with_borrow_mut(|a| (a.dpi, a.font) = (dpi, f as isize));
                DragAcceptFiles(hwnd, 1);
                0
            }
            WM_PAINT => {
                paint(hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            WM_SIZE => {
                InvalidateRect(hwnd, null(), 0);
                title(hwnd); // a fitted picture changes its zoom with the window
                0
            }
            WM_DROPFILES => {
                let d = wp as HDROP;
                let mut buf = [0u16; 1024];
                let n = DragQueryFileW(d, 0, buf.as_mut_ptr(), buf.len() as u32) as usize;
                DragFinish(d);
                open(hwnd, Path::new(&String::from_utf16_lossy(&buf[..n])));
                0
            }
            WM_IMG => {
                let (g, r) = *Box::from_raw(lp as *mut (u32, Result<decode::Img, String>));
                if g == GEN.load(Relaxed) {
                    APP.with_borrow_mut(|a| match r {
                        Ok(i) => (a.img, a.note) = (Some(i), String::new()),
                        Err(e) => (a.img, a.note) = (None, winrust_common::tf!("Не удалось открыть это изображение: {}", "Cannot open this picture: {}", ja: "この画像を開けません: {}", pt: "Não foi possível abrir esta imagem: {}", zh: "无法打开这张图片：{}", es: "No se puede abrir esta imagen: {}", de: "Dieses Bild kann nicht geöffnet werden: {}", fr: "Impossible d’ouvrir cette image : {}", tr: "Bu resim açılamadı: {}", tw: "無法開啟此圖片：{}", e)),
                    });
                    InvalidateRect(hwnd, null(), 0);
                    title(hwnd);
                    preload_neighbors(hwnd);
                }
                0
            }
            WM_ANIM => {
                let (g, frames) = *Box::from_raw(lp as *mut (u32, Vec<decode::AnimFrame>));
                if g == GEN.load(Relaxed) && !frames.is_empty() {
                    let delay = frames[0].delay_ms.max(25);
                    APP.with_borrow_mut(|a| {
                        a.anim = frames;
                        a.anim_idx = 0;
                        a.anim_paused = false;
                    });
                    SetTimer(hwnd, 2, delay, None);
                }
                0
            }
            WM_TIMER if wp == 2 => {
                let next_delay = APP.with_borrow_mut(|a| {
                    if a.anim.len() <= 1 || a.anim_paused {
                        return None;
                    }
                    a.anim_idx = (a.anim_idx + 1) % a.anim.len();
                    a.img = Some(a.anim[a.anim_idx].img.clone());
                    a.small = None;
                    Some(a.anim[a.anim_idx].delay_ms.max(25))
                });
                if let Some(d) = next_delay {
                    SetTimer(hwnd, 2, d, None);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_PRELOAD => {
                let (path, img) = *Box::from_raw(lp as *mut (PathBuf, decode::Img));
                APP.with_borrow_mut(|a| {
                    a.inflight.remove(&path);
                    if neighbor_paths(a).contains(&path) {
                        a.cache.insert(path, img);
                    }
                });
                0
            }
            WM_MOUSEWHEEL => {
                let mut p = POINT { x: (lp & 0xFFFF) as i16 as i32, y: (lp >> 16) as i16 as i32 };
                ScreenToClient(hwnd, &mut p);
                let (cw, ch) = client();
                let k = if (wp >> 16) as i16 > 0 { 1.15 } else { 1.0 / 1.15 };
                APP.with_borrow_mut(|a| {
                    if let (Some(i), Some((z, x, y))) = (&a.img, view(a, cw, ch)) {
                        let z2 = (z * k).clamp(0.02, 32.0);
                        // keep the image point under the cursor where it is
                        let (u, v) = ((p.x as f64 - x) / z, (p.y as f64 - y) / z);
                        a.off = (p.x as f64 - u * z2 - (cw - i.w as f64 * z2) / 2.0, p.y as f64 - v * z2 - (ch - i.h as f64 * z2) / 2.0);
                        a.zoom = Some(z2);
                    }
                });
                InvalidateRect(hwnd, null(), 0);
                title(hwnd);
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                let film_hit = APP.with_borrow(|a| a.filmstrip_rects.iter().find(|(_, r)| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom).map(|(i, _)| *i));
                if let Some(target_idx) = film_hit {
                    go(hwnd, |_, _| target_idx);
                    return 0;
                }
                SetCapture(hwnd);
                APP.with_borrow_mut(|a| a.drag = Some((x, y)));
                0
            }
            WM_MOUSEMOVE => {
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                let (_, ch) = client();
                let show_strip = y >= (ch as i32 - 90);
                let mut need_paint = false;
                APP.with_borrow_mut(|a| {
                    if a.hover_filmstrip != show_strip {
                        a.hover_filmstrip = show_strip;
                        need_paint = true;
                    }
                    if let Some((px, py)) = a.drag {
                        a.off = (a.off.0 + (x - px) as f64, a.off.1 + (y - py) as f64);
                        a.drag = Some((x, y));
                        need_paint = true;
                    }
                });
                if need_paint {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                ReleaseCapture();
                APP.with_borrow_mut(|a| a.drag = None);
                0
            }
            WM_LBUTTONDBLCLK => {
                APP.with_borrow_mut(|a| (a.zoom, a.off) = (a.zoom.is_none().then_some(1.0), (0.0, 0.0)));
                InvalidateRect(hwnd, null(), 0);
                title(hwnd);
                0
            }
            WM_KEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                match wp as u16 {
                    VK_ESCAPE => {
                        if APP.with_borrow(|a| a.fullscreen.is_some()) {
                            toggle_fullscreen(hwnd);
                        } else {
                            DestroyWindow(hwnd);
                        }
                    }
                    VK_F11 => toggle_fullscreen(hwnd),
                    k if ctrl && k == b'C' as u16 => copy_current(hwnd),
                    VK_RIGHT | VK_SPACE | VK_NEXT => go(hwnd, |i, n| (i + 1).min(n.saturating_sub(1))),
                    VK_LEFT | VK_BACK | VK_PRIOR => go(hwnd, |i, _| i.saturating_sub(1)),
                    VK_HOME => go(hwnd, |_, _| 0),
                    VK_END => go(hwnd, |_, n| n.saturating_sub(1)),
                    VK_DELETE => delete_current(hwnd),
                    0x52 => {
                        // R: a quarter turn right (Shift: left); the view fits again
                        let cw = GetKeyState(VK_SHIFT as i32) >= 0;
                        APP.with_borrow_mut(|a| {
                            if let Some(i) = a.img.as_ref() {
                                a.img = Some(decode::turned(i, cw));
                                (a.zoom, a.off, a.small, a.copied) = (None, (0.0, 0.0), None, false);
                            }
                        });
                        InvalidateRect(hwnd, null(), 0);
                        title(hwnd);
                    }
                    k if k == b'H' as u16 || k == b'V' as u16 => {
                        let horiz = k == b'H' as u16;
                        APP.with_borrow_mut(|a| {
                            if let Some(i) = a.img.as_ref() {
                                a.img = Some(decode::flipped(i, horiz));
                                (a.small, a.copied) = (None, false);
                            }
                        });
                        InvalidateRect(hwnd, null(), 0);
                        title(hwnd);
                    }
                    k if k == b'1' as u16 || k == b'F' as u16 || k == b'0' as u16 => {
                        APP.with_borrow_mut(|a| (a.zoom, a.off) = (if k == b'1' as u16 { Some(1.0) } else { None }, (0.0, 0.0)));
                        InvalidateRect(hwnd, null(), 0);
                        title(hwnd);
                    }
                    k if k == b'P' as u16 => {
                        APP.with_borrow_mut(|a| a.anim_paused = !a.anim_paused);
                    }
                    0xBC /* , */ | 0xBE /* . */ => {
                        let fwd = wp as u16 == 0xBE;
                        APP.with_borrow_mut(|a| {
                            if !a.anim.is_empty() {
                                a.anim_paused = true;
                                a.anim_idx = if fwd { (a.anim_idx + 1) % a.anim.len() } else { (a.anim_idx + a.anim.len() - 1) % a.anim.len() };
                                a.img = Some(a.anim[a.anim_idx].img.clone());
                                a.small = None;
                            }
                        });
                        InvalidateRect(hwnd, null(), 0);
                    }
                    k if k == b'A' as u16 => {
                        toggle_format_associations(hwnd);
                    }
                    _ => {}
                }
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn assoc_backup_path() -> PathBuf {
    winrust_common::config::data_dir().join("photoview-assoc-bak.json")
}

/// Reversible HKCU file association manager (toggles associating EXTS with WinRust PhotoView and restores previous ProgIDs on off).
unsafe fn toggle_format_associations(hwnd: HWND) {
    let bak_path = assoc_backup_path();
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return,
    };
    if bak_path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&bak_path) {
            for line in raw.lines() {
                if let Some((ext, prev)) = line.split_once('=') {
                    let key = format!(r"HKCU\Software\Classes\.{ext}");
                    if prev.is_empty() {
                        let _ = winrust_common::reg::delete_value(&key, "");
                    } else {
                        let _ = winrust_common::reg::set_text(&key, "", prev);
                    }
                }
            }
            let _ = winrust_common::reg::delete_tree(r"HKCU\Software\Classes\WinRust.PhotoView");
            let _ = std::fs::remove_file(&bak_path);
            let msg = wide(winrust_common::t!("Ассоциации форматов восстановлены.", "Previous image file associations restored.", zh: "已恢复原有的图片格式关联。"));
            unsafe { MessageBoxW(hwnd, msg.as_ptr(), wide("WinRust PhotoView").as_ptr(), MB_OK) };
            return;
        }
    }
    let mut bak_lines = Vec::new();
    winrust_common::reg::set_text(r"HKCU\Software\Classes\WinRust.PhotoView\shell\open\command", "", &format!("\"{}\" \"%1\"", exe.display()));
    for ext in EXTS {
        let key = format!(r"HKCU\Software\Classes\.{ext}");
        let prev = winrust_common::reg::get_text(&key, "").unwrap_or_default();
        bak_lines.push(format!("{ext}={prev}"));
        let _ = winrust_common::reg::set_text(&key, "", "WinRust.PhotoView");
    }
    if let Some(p) = bak_path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let _ = std::fs::write(&bak_path, bak_lines.join("\n"));
    let msg = wide(winrust_common::t!(
        "Все 20 форматов привязаны к WinRust PhotoView (повторное нажатие A отменит).",
        "Associated all 20 image formats with WinRust PhotoView (press A again to revert).",
        zh: "已将全部 20 种图片格式关联到 WinRust PhotoView（再按一次 A 可一键还原）。"
    ));
    unsafe { MessageBoxW(hwnd, msg.as_ptr(), wide("WinRust PhotoView").as_ptr(), MB_OK) };
}

fn main() {
    winrust_common::crash::install("photoview");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--quicklook") {
        if let Some(p) = args.get(1) {
            quicklook::run(PathBuf::from(p));
        }
        return;
    }
    unsafe {
        decode::com_init();
        SetProcessDPIAware();
        let (inst, class) = (GetModuleHandleW(null()), wide("WinRustPhoto"));
        let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: inst, hIcon: null_mut(), hCursor: LoadCursorW(null_mut(), IDC_ARROW), hbrBackground: null_mut(), lpszMenuName: null(), lpszClassName: class.as_ptr() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide(winrust_common::t!("Просмотр фото", "Photo viewer", ja: "フォト ビューアー", pt: "Visualizador de fotos", zh: "图片查看器", es: "Visor de fotos", de: "Fotoanzeige", fr: "Visionneuse de photos", tr: "Fotoğraf görüntüleyici", tw: "相片檢視器")).as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT, 1280, 800, null_mut(), null_mut(), inst, null());
        if let Some(p) = std::env::args_os().nth(1) {
            open(hwnd, Path::new(&p));
        }
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sort_orders_numbers_logically() {
        let mut files: Vec<PathBuf> = ["img10.jpg", "img2.jpg", "img1.jpg", "a.png", "img20.jpg"].into_iter().map(PathBuf::from).collect();
        files.sort_by(|a, b| natural_cmp(a, b));
        let names: Vec<_> = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["a.png", "img1.jpg", "img2.jpg", "img10.jpg", "img20.jpg"]);
    }

    #[test]
    fn formats_file_sizes() {
        assert_eq!(fmt_size(512), "512 B");
        assert_eq!(fmt_size(2048), "2 KB");
        assert_eq!(fmt_size(3 * 1024 * 1024 / 2), "1.5 MB");
    }
}
