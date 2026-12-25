//! topbar: shot (split out of main.rs; shares its items through `super::*`).
use super::*;

/// Clamps a window rectangle to the virtual screen bounds and returns `(x, y, w, h)` if non-empty.
fn clamp_rect(r: RECT, bounds: RECT) -> Option<(i32, i32, i32, i32)> {
    let left = r.left.max(bounds.left);
    let top = r.top.max(bounds.top);
    let right = r.right.min(bounds.right);
    let bottom = r.bottom.min(bounds.bottom);
    let (w, h) = (right - left, bottom - top);
    (w > 0 && h > 0).then_some((left, top, w, h))
}

unsafe fn capture_rect(x: i32, y: i32, w: i32, h: i32) -> Option<String> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let scr = GetDC(null_mut());
    if scr.is_null() {
        return None;
    }
    let mem = CreateCompatibleDC(scr);
    if mem.is_null() {
        ReleaseDC(null_mut(), scr);
        return None;
    }
    let bmp = CreateCompatibleBitmap(scr, w, h);
    if bmp.is_null() {
        DeleteDC(mem);
        ReleaseDC(null_mut(), scr);
        return None;
    }
    let old = SelectObject(mem, bmp);
    let ok = BitBlt(mem, 0, 0, w, h, scr, x, y, SRCCOPY | 0x4000_0000) != 0; // CAPTUREBLT: layered windows too
    SelectObject(mem, old);
    DeleteDC(mem);
    ReleaseDC(null_mut(), scr);
    if !ok {
        DeleteObject(bmp);
        return None;
    }
    save_bitmap(bmp, &window_name(GetForegroundWindow()))
}

/// PrtSc without explorer: the whole desktop (all monitors) to the clipboard and to Pictures\Screenshots\<date time>.png.
/// The system's own capture overlay (ms-screenclip:) does not come up without explorer as the shell. Returns the file's path.
/// `topbar --shot` does the same from a command line.
pub(crate) unsafe fn screenshot() -> Option<String> {
    let prev = windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _); // real pixels of every monitor (#77)
    let (x, y, w, h) = (GetSystemMetrics(76), GetSystemMetrics(77), GetSystemMetrics(78), GetSystemMetrics(79)); // virtual screen
    let res = capture_rect(x, y, w, h);
    windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(prev);
    res
}

/// Alt+PrtSc without explorer: captures the active foreground window using its DWM extended frame bounds
/// (excluding invisible drop-shadow borders), clamped to the virtual screen. Falls back to full-screen capture
/// if there is no suitable foreground window.
pub(crate) unsafe fn screenshot_window() -> Option<String> {
    let fg = GetForegroundWindow();
    if fg.is_null() || fg == BAR.load(Relaxed) as HWND || IsIconic(fg) != 0 {
        return screenshot();
    }
    let prev = windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _);
    let (vx, vy, vw, vh) = (GetSystemMetrics(76), GetSystemMetrics(77), GetSystemMetrics(78), GetSystemMetrics(79));
    let bounds = RECT { left: vx, top: vy, right: vx + vw, bottom: vy + vh };
    let mut r: RECT = zeroed();
    if DwmGetWindowAttribute(fg, 9, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32) != 0 {
        if GetWindowRect(fg, &mut r) == 0 {
            windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(prev);
            return screenshot();
        }
    }
    let res = match clamp_rect(r, bounds) {
        Some((x, y, w, h)) => capture_rect(x, y, w, h),
        None => capture_rect(vx, vy, vw, vh),
    };
    windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(prev);
    res
}

/// `%APPDATA%\topbar-shot.txt` parsed (the screenshot settings that are text; see `shotcfg`).
pub(crate) fn cfg() -> shotcfg::Cfg {
    shotcfg::parse(&std::fs::read_to_string(cfg_file()).unwrap_or_default())
}

/// The folder screenshots go to.
pub(crate) fn folder(c: &shotcfg::Cfg) -> PathBuf {
    if c.folder.is_empty() { PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(r"Pictures\Screenshots") } else { PathBuf::from(&c.folder) }
}

/// Saves a screen bitmap as png or webp (`Opt::ShotFormat`, in `topbar-shot.txt` the folder can be moved and the name
/// is set by the template: `%Y %m %d %H %M %S`, `%window` — the program in front), puts it on the clipboard (which
/// then owns it) and, with `Opt::ShotUpload`, sends it to the target of `topbar-shot.txt` (`shotcfg::upload`).
/// Returns the file's path ("" when only the clipboard took it) when either worked. `app`: what `%window` stands for.
pub(crate) unsafe fn save_bitmap(bmp: HBITMAP, app: &str) -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let c = cfg();
    let (ext, mime) = [("png", "image/png"), ("webp", "image/webp")][opt(Opt::ShotFormat).min(1) as usize];
    let stem = shotcfg::file_name(&c.name, [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond], app);
    let dir = folder(&c);
    let _ = std::fs::create_dir_all(&dir);
    // a series within one second must not overwrite itself
    let path = (1..).map(|n| dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") })).find(|p| !p.exists()).unwrap_or_default();
    let mut saved = String::new();
    let mut sent = false;
    if encode(bmp, &path, ext) {
        saved = path.to_string_lossy().into_owned();
        if opt(Opt::ShotUpload) != 0 && let Ok(bytes) = std::fs::read(&path) {
            send(c, format!("{stem}.{ext}"), mime, bytes);
            sent = true;
        }
    }
    let mut clip = false;
    for attempt in 0..4 {
        if OpenClipboard(null_mut()) != 0 {
            EmptyClipboard();
            clip = !SetClipboardData(2, bmp as _).is_null(); // CF_BITMAP: the clipboard owns the bitmap from here on
            CloseClipboard();
            break;
        }
        if attempt < 3 {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
    if !clip {
        DeleteObject(bmp);
    }
    (!saved.is_empty() || clip || sent).then_some(saved)
}

/// png by GDI+; webp by image-webp (GDI+ has no encoder for it, and its own is lossless).
unsafe fn encode(bmp: HBITMAP, path: &std::path::Path, ext: &str) -> bool {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToFile, GpBitmap, GpImage};
    if ext == "webp" {
        return unsafe { webp(bmp, path) };
    }
    let mut gb: *mut GpBitmap = null_mut();
    if GdipCreateBitmapFromHBITMAP(bmp, null_mut(), &mut gb) != 0 || gb.is_null() {
        return false;
    }
    let png = windows_sys::core::GUID { data1: 0x557c_f406, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e] }; // PNG encoder
    let ok = GdipSaveImageToFile(gb as *mut GpImage, wide(&path.to_string_lossy()).as_ptr(), &png, null()) == 0;
    GdipDisposeImage(gb as *mut GpImage);
    ok
}

/// Lossless WebP (GDI+ has no encoder for it): the BGRA bits of the bitmap go out as RGB.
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

/// What the last upload gave: the picture's address, or what went wrong.
static UPLOADED: std::sync::Mutex<Option<Result<String, String>>> = std::sync::Mutex::new(None);

/// Uploads with Windows' own curl.exe on its own thread; `upload_notice` says how it went.
fn send(c: shotcfg::Cfg, name: String, mime: &'static str, bytes: Vec<u8>) {
    let run = move || {
        let result = curl(&c, &name, mime, &bytes);
        if let Ok(mut u) = UPLOADED.lock() {
            *u = Some(result);
        }
        // wp 8: the fork's 4 belongs to the repeat capture (upstream posts 4 there)
        unsafe { PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 8, 0) };
    };
    if BAR.load(Relaxed) == 0 {
        run(); // `--shot`: the process ends right after
    } else {
        std::thread::spawn(run);
    }
}

/// curl to the target of `topbar-shot.txt` (`shotcfg::upload` builds the command line): the picture's address, or why not.
fn curl(c: &shotcfg::Cfg, name: &str, mime: &str, bytes: &[u8]) -> Result<String, String> {
    use std::{io::Write, os::windows::process::CommandExt, process::{Command, Stdio}};
    let (args, input) = shotcfg::upload(c, name, mime, bytes).map_err(|what| format!("topbar-shot.txt: {what}"))?;
    let mut dir = [0u16; 260];
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(dir.as_mut_ptr(), 260) } as usize;
    let exe = PathBuf::from(String::from_utf16_lossy(&dir[..n.min(260)])).join("curl.exe"); // not by PATH: the bar runs elevated
    let mut child = Command::new(exe).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000).spawn().map_err(|e| e.to_string())?;
    let mut pipe = child.stdin.take();
    let writer = std::thread::spawn(move || pipe.take().map(|mut p| p.write_all(&input)));
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    let body = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{} {}", err.trim(), body).chars().take(200).collect());
    }
    let link = if c.link.is_empty() { Some(body.clone()) } else { json_at(&body, &c.link) };
    link.filter(|l| l.starts_with("http") && !l.contains(char::is_whitespace)).ok_or_else(|| body.chars().take(200).collect())
}

/// The string at `path` ("attachments.0.url") of a JSON answer.
fn json_at(body: &str, path: &str) -> Option<String> {
    use windows::{Data::Json::JsonValue, core::HSTRING};
    let mut v = JsonValue::Parse(&HSTRING::from(body)).ok()?;
    for key in path.split('.') {
        v = match key.parse::<u32>() {
            Ok(i) => windows::core::Interface::cast(&v.GetArray().ok()?.GetAt(i).ok()?).ok()?,
            Err(_) => windows::core::Interface::cast(&v.GetObject().ok()?.GetNamedValue(&HSTRING::from(key)).ok()?).ok()?,
        };
    }
    Some(v.GetString().ok()?.to_string())
}

/// The upload is over (SNIP 8): the address goes to the clipboard, and either way the bar says so.
pub(crate) unsafe fn upload_notice(bar: HWND) {
    let Some(result) = UPLOADED.lock().ok().and_then(|mut u| u.take()) else { return };
    let msg = match result {
        Ok(link) => {
            hist::set_text_clipboard(bar, &link);
            tf!("Загружено, ссылка в буфере обмена:\n{link}", "Uploaded, the link is on the clipboard:\n{link}", tw: "已上傳，連結已複製到剪貼簿：\n{link}")
        }
        Err(e) => tf!("Не удалось загрузить скриншот:\n{e}", "Could not upload the screenshot:\n{e}", tw: "無法上傳截圖：\n{e}", zh: "截图上传失败：\n{e}"),
    };
    say(bar, msg);
}

/// `%APPDATA%\topbar-shot.txt`: the screenshot settings that are text (see `shotcfg`).
pub(crate) fn cfg_file() -> PathBuf {
    appdata_file("topbar-shot.txt")
}

/// The program a window belongs to, as %window names it ("Discord").
pub(crate) unsafe fn window_name(win: HWND) -> String {
    std::path::Path::new(&exe_of(win)).file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Puts `bmp` directly on the clipboard (`CF_BITMAP`, which takes ownership on success; frees it on failure).
pub(crate) unsafe fn copy_bitmap(bmp: HBITMAP) -> bool {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    let mut ok = false;
    if OpenClipboard(null_mut()) != 0 {
        EmptyClipboard();
        ok = !SetClipboardData(2, bmp as _).is_null();
        CloseClipboard();
    }
    if !ok {
        DeleteObject(bmp);
    }
    ok
}

/// The name a notice shows: `save_bitmap` and `clip::DONE` carry the file's path, the tips show just the file.
fn saved_name(path: String) -> String {
    std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(path)
}

/// The clipper saved a region (its file's path is left in `clip::DONE`): say so above the bar for a moment.
pub(crate) unsafe fn clip_notice(bar: HWND) {
    let name = saved_name(clip::DONE.lock().ok().and_then(|mut d| d.take()).unwrap_or_default());
    KillTimer(bar, 2);
    show_tip(tf!("Фрагмент сохранён: {name}\nи скопирован в буфер обмена", "Snip saved: {name}\nand copied to the clipboard", ja: "スニップを保存しました: {name}\nクリップボードにもコピーしました", pt: "Recorte salvo: {name}\ne copiado para a área de transferência", zh: "截图已保存：{name}\n并已复制到剪贴板", es: "Recorte guardado: {name}\ny copiado al portapapeles", de: "Ausschnitt gespeichert: {name}\nund in die Zwischenablage kopiert", fr: "Capture enregistrée : {name}\\net copiée dans le presse-papiers", tr: "Ekran kesiti kaydedildi: {name}\nPanoya da kopyalandı", tw: "螢幕擷取畫面已儲存：{name}\n並已複製到剪貼簿"), GetSystemMetrics(SM_CXSCREEN) / 2);
    SetTimer(bar, 6, 2500, None);
}

/// PrtSc pressed: take the screenshot, then say so above the bar for a moment.
pub(crate) unsafe fn screenshot_notice(bar: HWND) {
    let msg = match screenshot() {
        Some(p) => {
            let n = saved_name(p);
            tf!("Скриншот сохранён: {n}\nи скопирован в буфер обмена", "Screenshot saved: {n}\nand copied to the clipboard", ja: "スクリーンショットを保存しました: {n}\nクリップボードにもコピーしました", pt: "Captura de tela salva: {n}\ne copiada para a área de transferência", zh: "截图已保存：{n}\n并已复制到剪贴板", es: "Captura guardada: {n}\ny copiada al portapapeles", de: "Screenshot gespeichert: {n}\nund in die Zwischenablage kopiert", fr: "Capture d’écran enregistrée : {n}\\net copiée dans le presse-papiers", tr: "Ekran görüntüsü kaydedildi: {n}\nPanoya da kopyalandı", tw: "截圖已儲存：{n}\n並已複製到剪貼簿")
        }
        None => t!("Не удалось сделать скриншот", "Could not take a screenshot", ja: "スクリーンショットを撮影できませんでした", pt: "Não foi possível capturar a tela", zh: "无法截图", es: "No se pudo hacer la captura de pantalla", de: "Screenshot konnte nicht erstellt werden", fr: "Impossible de prendre une capture d’écran", tr: "Ekran görüntüsü alınamadı", tw: "無法擷取螢幕畫面").to_string(),
    };
    KillTimer(bar, 2);
    show_tip(msg, GetSystemMetrics(SM_CXSCREEN) / 2);
    SetTimer(bar, 6, 2500, None); // timer 6 hides the tip
}

/// Alt+PrtSc pressed: capture the foreground window and show the same confirmation toast.
pub(crate) unsafe fn screenshot_window_notice(bar: HWND) {
    let msg = match screenshot_window() {
        Some(p) => {
            let n = saved_name(p);
            tf!("Скриншот окна сохранён: {n}\nи скопирован в буфер обмена", "Window screenshot saved: {n}\nand copied to the clipboard", ja: "ウィンドウのスクリーンショットを保存しました: {n}\nクリップボードにもコピーしました", pt: "Captura da janela salva: {n}\ne copiada para a área de transferência", zh: "窗口截图已保存：{n}\n并已复制到剪贴板")
        }
        None => t!("Не удалось сделать скриншот", "Could not take a screenshot", ja: "スクリーンショットを撮影できませんでした", pt: "Não foi possível capturar a tela", zh: "无法截图").to_string(),
    };
    KillTimer(bar, 2);
    show_tip(msg, GetSystemMetrics(SM_CXSCREEN) / 2);
    SetTimer(bar, 6, 2500, None);
}

/// Says `msg` above the bar for a moment (the tip the screenshot notices use; the OCR result arrives this way).
pub(crate) unsafe fn say(bar: HWND, msg: String) {
    KillTimer(bar, 2);
    show_tip(msg, GetSystemMetrics(SM_CXSCREEN) / 2);
    SetTimer(bar, 6, 2500, None); // timer 6 hides the tip
}

/// Opens a saved screenshot in the user's session via `--edit` (falls back to direct `edit`).
pub(crate) unsafe fn open_editor(file: &std::path::Path) {
    // The bar runs with admin rights and the editors are store apps, which belong to the user's own session:
    // the bar starts itself again there (`--edit`), with the user's normal token, and that one opens the picture.
    let own = std::env::current_exe().map(|exe| i18n::launch::executable_args(&exe, &["--edit", &file.to_string_lossy()])).unwrap_or(false);
    if !own {
        edit(file);
    }
}

/// Opens a picture for editing: in Snipping Tool (its window is made for marking a screenshot up, copying and sharing
/// it), else in Paint, else in whatever edits or opens such a file. `topbar --edit <file>` does the same.
pub(crate) unsafe fn edit(file: &std::path::Path) -> bool {
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
    let path = wide(&file.to_string_lossy());
    if let Some(class) = editor_class(&png_apps()) {
        let (class, verb) = (wide(&class), wide("open"));
        let mut i: SHELLEXECUTEINFOW = zeroed();
        i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        i.fMask = 0x1 | 0x400; // SEE_MASK_CLASSNAME, and no message box of its own when it fails
        i.lpVerb = verb.as_ptr();
        i.lpFile = path.as_ptr();
        i.lpClass = class.as_ptr();
        i.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut i) != 0 {
            return true;
        }
    }
    ["edit", "open"].iter().any(|verb| ShellExecuteW(null_mut(), wide(verb).as_ptr(), path.as_ptr(), null(), null(), SW_SHOWNORMAL) as isize > 32)
}

/// The apps that offer to open PNG files: the class each is registered under, and its app id.
unsafe fn png_apps() -> Vec<(String, String)> {
    use windows_sys::Win32::System::Registry::*;
    let mut k = null_mut();
    if RegOpenKeyExW(HKEY_CLASSES_ROOT, wide(r".png\OpenWithProgids").as_ptr(), 0, KEY_READ, &mut k) != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0..64 {
        let (mut name, mut n) = ([0u16; 128], 128u32);
        if RegEnumValueW(k, i, name.as_mut_ptr(), &mut n, null(), null_mut(), null_mut(), null_mut()) != 0 {
            break;
        }
        let class = String::from_utf16_lossy(&name[..n as usize]);
        let (mut app, mut len) = ([0u16; 200], 400u32);
        let key = wide(&format!(r"{class}\Application"));
        if RegGetValueW(HKEY_CLASSES_ROOT, key.as_ptr(), wide("AppUserModelID").as_ptr(), RRF_RT_REG_SZ, null_mut(), app.as_mut_ptr().cast(), &mut len) == 0 {
            let app = String::from_utf16_lossy(&app[..(len as usize / 2).min(200)]);
            out.push((class, app.trim_end_matches('\0').to_string()));
        }
    }
    RegCloseKey(k);
    out
}

/// Which of them edits a screenshot: Snipping Tool before Paint.
pub(crate) fn editor_class(apps: &[(String, String)]) -> Option<String> {
    ["microsoft.screensketch_", "microsoft.paint_"].iter().find_map(|want| apps.iter().find(|(_, app)| app.to_lowercase().starts_with(want)).map(|(class, _)| class.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_rect_clips_to_virtual_screen_and_rejects_empty() {
        let bounds = RECT { left: -1920, top: 0, right: 1920, bottom: 1080 };
        assert_eq!(clamp_rect(RECT { left: -100, top: -20, right: 500, bottom: 400 }, bounds), Some((-100, 0, 600, 400)));
        assert_eq!(clamp_rect(RECT { left: 2000, top: 0, right: 2400, bottom: 400 }, bounds), None);
        assert_eq!(clamp_rect(RECT { left: 100, top: 100, right: 100, bottom: 200 }, bounds), None);
    }
}
