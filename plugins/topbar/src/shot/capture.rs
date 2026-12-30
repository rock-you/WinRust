use super::*;

use super::upload::{send};
use windows::Win32::UI::Shell::FOLDERID_Pictures;

/// PrtSc: the whole desktop (all monitors), saved and copied as the settings say. The system's own capture overlay
/// (ms-screenclip:) does not come up without explorer as the shell. Returns the saved file's path ("": clipboard only).
/// `topbar --shot` does the same from a command line.
pub(crate) unsafe fn screenshot() -> Option<String> {
    let prev = windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _); // real pixels of every monitor (#77)
    let (x, y, w, h) = (GetSystemMetrics(76), GetSystemMetrics(77), GetSystemMetrics(78), GetSystemMetrics(79)); // virtual screen
    let bmp = copy_screen(x, y, w, h);
    windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(prev);
    save_bitmap(bmp?, &window_name(GetForegroundWindow()), false)
}

/// Alt+PrtSc: only the window in front, without its shadow. The whole screen when there is no such window (the desktop).
pub(super) unsafe fn window_shot() -> Option<String> {
    let win = GetForegroundWindow();
    let mut class = [0u16; 32];
    let n = GetClassNameW(win, class.as_mut_ptr(), 32).max(0) as usize;
    if win.is_null() || ["Progman", "WorkerW"].contains(&String::from_utf16_lossy(&class[..n]).as_str()) {
        return screenshot();
    }
    let prev = windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _);
    let mut r: RECT = zeroed();
    if DwmGetWindowAttribute(win, 9, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32) != 0 {
        GetWindowRect(win, &mut r); // DWMWA_EXTENDED_FRAME_BOUNDS failed
    }
    // a maximized window sticks out of its monitor: keep to what is on a screen
    r.left = r.left.max(GetSystemMetrics(76));
    r.top = r.top.max(GetSystemMetrics(77));
    r.right = r.right.min(GetSystemMetrics(76) + GetSystemMetrics(78));
    r.bottom = r.bottom.min(GetSystemMetrics(77) + GetSystemMetrics(79));
    let bmp = copy_screen(r.left, r.top, r.right - r.left, r.bottom - r.top);
    windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(prev);
    save_bitmap(bmp?, &window_name(win), false)
}

unsafe fn copy_screen(x: i32, y: i32, w: i32, h: i32) -> Option<HBITMAP> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let scr = GetDC(null_mut());
    if scr.is_null() {
        return None;
    }
    let mem = CreateCompatibleDC(scr);
    let bmp = CreateCompatibleBitmap(scr, w, h);
    if mem.is_null() || bmp.is_null() {
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        if !mem.is_null() {
            DeleteDC(mem);
        }
        ReleaseDC(null_mut(), scr);
        return None;
    }
    let old = SelectObject(mem, bmp);
    BitBlt(mem, 0, 0, w, h, scr, x, y, SRCCOPY | 0x4000_0000); // CAPTUREBLT: layered windows (the wallpaper, overlays) too
    SelectObject(mem, old);
    DeleteDC(mem);
    ReleaseDC(null_mut(), scr);
    Some(bmp)
}

/// The program a window belongs to, as %window names it ("Discord").
pub(crate) unsafe fn window_name(win: HWND) -> String {
    std::path::Path::new(&crate::apps::exe_raw(win)).file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub(crate) fn cfg_file() -> PathBuf {
    appdata_file("topbar-shot.txt")
}

pub(crate) fn cfg() -> shotcfg::Cfg {
    shotcfg::parse(&shotcfg::decode(&std::fs::read(cfg_file()).unwrap_or_default(), ansi))
}

/// Text in the system's ANSI code page.
fn ansi(data: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
    let mut wide = vec![0u16; data.len()]; // one unit per byte at most
    let n = unsafe { MultiByteToWideChar(CP_ACP, 0, data.as_ptr(), data.len() as i32, wide.as_mut_ptr(), wide.len() as i32) };
    String::from_utf16_lossy(&wide[..n.max(0) as usize])
}

/// The user's own folder `id`, wherever it was moved to; `name` in the profile when Windows does not say.
pub(crate) fn user_folder(id: &windows::core::GUID, name: &str) -> PathBuf {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath}};
    let moved = unsafe {
        SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let path = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            path
        })
    };
    moved.map_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(name), PathBuf::from)
}

/// The folder screenshots go to.
pub(crate) fn folder(c: &shotcfg::Cfg) -> PathBuf {
    if c.folder.is_empty() { user_folder(&FOLDERID_Pictures, "Pictures").join("Screenshots") } else { PathBuf::from(&c.folder) }
}

/// Saves a screen bitmap to the folder and puts it on the clipboard (which then owns it), each as the settings say.
/// Returns the file's path ("": none wanted) when anything worked; None also when a wanted file was not written: the bar is
/// told that itself. `app`: what %window stands for. `file`: the user asked for one, whatever the settings say.
pub(crate) unsafe fn save_bitmap(bmp: HBITMAP, app: &str, file: bool) -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, SetClipboardData};
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let c = cfg();
    let ext = ["png", "jpg", "webp"][opt(Opt::ShotFormat).min(2) as usize];
    let disk = file || opt(Opt::ShotNoFile) == 0;
    let mut saved = String::new();
    if disk {
        let dir = folder(&c);
        let _ = winrust_common::user_fs::create_dir_all(&dir);
        let stem = shotcfg::file_name(&c.name, [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond], app);
        let path = unique_path(&dir, &stem, ext);
        if encode(bmp, &path, ext) {
            winrust_common::files::add_to_recent(&path);
            saved = path.to_string_lossy().into_owned();
        }
    }
    let mut clip = false;
    if (opt(Opt::ShotNoClip) == 0 || !disk) && crate::hist::open_clipboard(BAR.load(Relaxed) as HWND) {
        EmptyClipboard();
        clip = !SetClipboardData(2, bmp as _).is_null(); // CF_BITMAP: the clipboard owns the bitmap from here on
        CloseClipboard();
    }
    if !clip {
        DeleteObject(bmp);
    }
    // posted: the bar says it after whatever the caller says about a None
    shotcfg::outcome(disk, saved, clip, false).unwrap_or_else(|on_clipboard| {
        PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 12, on_clipboard as isize);
        None
    })
}

/// A path in `dir` that does not exist yet: a series within one second must not overwrite itself.
fn unique_path(dir: &std::path::Path, stem: &str, ext: &str) -> PathBuf {
    (1..).map(|n| dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") })).find(|p| !p.exists()).unwrap_or_default()
}

/// Uploads a selection (`bmp` is freed) to litterbox, keeping it for `expiry`; `upload_notice` says how it went.
pub(crate) unsafe fn upload_bitmap(bmp: HBITMAP, app: &str, expiry: shotup::Expiry) {
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let c = cfg();
    let (ext, mime) = [("png", "image/png"), ("jpg", "image/jpeg"), ("webp", "image/webp")][opt(Opt::ShotFormat).min(2) as usize];
    let stem = shotcfg::file_name(&c.name, [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond], app);
    let name = shotup::safe_name(&format!("{stem}.{ext}"));
    let dir = std::env::temp_dir();
    let _ = winrust_common::user_fs::create_dir_all(&dir);
    let path = unique_path(&dir, &format!("winrust-upload-{}-{stem}", std::process::id()), ext);
    let bytes = if encode(bmp, &path, ext) { std::fs::read(&path).ok() } else { None };
    let _ = winrust_common::user_fs::remove_file(&path);
    DeleteObject(bmp);
    match bytes {
        Some(bytes) => {
            if BAR.load(Relaxed) != 0 {
                PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 15, 0);
            }
            send(expiry, name, mime, bytes);
        }
        None => {
            if let Ok(mut u) = super::upload::UPLOADED.lock() {
                *u = Some(Err(t!("Не удалось подготовить скриншот", "Could not prepare the screenshot", ar: "تعذّر تجهيز لقطة الشاشة", tw: "無法準備截圖", de: "Bildschirmfoto konnte nicht vorbereitet werden", pl: "Nie udało się przygotować zrzutu ekranu").to_string()));
            }
            if BAR.load(Relaxed) != 0 {
                PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 4, 0);
            }
        }
    }
}

/// Puts `bmp` directly on the clipboard (`CF_BITMAP`, which takes ownership on success; frees it on failure).
pub(crate) unsafe fn copy_bitmap(bmp: HBITMAP) -> bool {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, SetClipboardData};
    let mut ok = false;
    if crate::hist::open_clipboard(BAR.load(Relaxed) as HWND) {
        EmptyClipboard();
        ok = !SetClipboardData(2, bmp as _).is_null();
        CloseClipboard();
    }
    if !ok {
        DeleteObject(bmp);
    }
    ok
}

/// Writes the picture to `path`, with the user's rights only: the folder may be anywhere they chose.
pub(crate) unsafe fn encode(bmp: HBITMAP, path: &std::path::Path, ext: &str) -> bool {
    winrust_common::user_fs::write_by(path, |p| encode_to(bmp, p, ext))
}

unsafe fn encode_to(bmp: HBITMAP, path: &std::path::Path, ext: &str) -> bool {
    use windows_sys::Win32::Graphics::GdiPlus::{EncoderParameter, EncoderParameters, GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToFile, GpBitmap, GpImage};
    if ext == "webp" {
        return webp(bmp, path);
    }
    let mut gb: *mut GpBitmap = null_mut();
    if GdipCreateBitmapFromHBITMAP(bmp, null_mut(), &mut gb) != 0 || gb.is_null() {
        return false;
    }
    let jpg = ext == "jpg";
    let codec = windows_sys::core::GUID { data1: if jpg { 0x557c_f401 } else { 0x557c_f406 }, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e] };
    let mut quality: u32 = match opt(Opt::ShotQuality) { 0 => 90, q => q };
    let params = EncoderParameters {
        Count: 1,
        Parameter: [EncoderParameter {
            Guid: windows_sys::core::GUID { data1: 0x1d5b_e4b5, data2: 0xfa4a, data3: 0x452d, data4: [0x9c, 0xdd, 0x5d, 0xb3, 0x51, 0x05, 0xe7, 0xeb] }, // quality
            NumberOfValues: 1,
            Type: 4, // a long
            Value: &mut quality as *mut u32 as _,
        }],
    };
    let ok = GdipSaveImageToFile(gb as *mut GpImage, wide(&path.to_string_lossy()).as_ptr(), &codec, if jpg { &params } else { null() }) == 0;
    GdipDisposeImage(gb as *mut GpImage);
    ok
}

/// Lossless WebP (GDI+ has no encoder for it).
unsafe fn webp(bmp: HBITMAP, path: &std::path::Path) -> bool {
    let mut b: BITMAP = zeroed();
    if GetObjectW(bmp as _, size_of::<BITMAP>() as i32, &mut b as *mut _ as *mut _) == 0 {
        return false;
    }
    let (w, h) = (b.bmWidth, b.bmHeight);
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..zeroed() };
    let mut px = vec![0u8; w as usize * h as usize * 4];
    let dc = GetDC(null_mut());
    let lines = GetDIBits(dc, bmp, 0, h as u32, px.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
    ReleaseDC(null_mut(), dc);
    let rgb: Vec<u8> = px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let Ok(file) = std::fs::File::create(path) else { return false };
    lines == h && image_webp::WebPEncoder::new(std::io::BufWriter::new(file)).encode(&rgb, w as u32, h as u32, image_webp::ColorType::Rgb8).is_ok()
}

#[cfg(test)]
#[test]
fn a_picture_is_written_in_every_format_and_replaces_the_old_one() {
    use windows_sys::Win32::Graphics::{Gdi::CreateBitmap, GdiPlus::{GdiplusShutdown, GdiplusStartup, GdiplusStartupInput}};
    let dir = std::env::temp_dir().join(format!("winrust-shot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    unsafe {
        let (mut token, input) = (0, GdiplusStartupInput { GdiplusVersion: 1, ..zeroed() });
        assert_eq!(GdiplusStartup(&mut token, &input, null_mut()), 0);
        let bmp = CreateBitmap(4, 4, 1, 32, [0xFF20_40FFu32; 16].as_ptr().cast());
        for (ext, start) in [("png", &b"\x89PNG"[..]), ("jpg", b"\xFF\xD8\xFF"), ("webp", b"RIFF")] {
            let f = dir.join(format!("a.{ext}"));
            std::fs::write(&f, "old").unwrap();
            assert!(encode(bmp, &f, ext), "{ext}");
            assert!(std::fs::read(&f).unwrap().starts_with(start), "{ext}");
        }
        DeleteObject(bmp as _);
        GdiplusShutdown(token);
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3, "nothing is left beside them");
    std::fs::remove_dir_all(dir).unwrap();
}
