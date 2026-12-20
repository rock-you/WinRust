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

/// Saves a screen bitmap as a PNG in the screenshot folder (`topbar-shot.txt` can move it), named by the template
/// (`%Y %m %d %H %M %S`, `%window` — the program in front), and puts it on the clipboard (which then owns it).
/// Returns the file's path ("" when only the clipboard took it) when either worked. `app`: what `%window` stands for.
pub(crate) unsafe fn save_bitmap(bmp: HBITMAP, app: &str) -> Option<String> {
    use windows_sys::Win32::{
        Graphics::GdiPlus::{GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToFile, GpBitmap, GpImage},
        System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
    };
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let c = shotcfg::parse(&std::fs::read_to_string(cfg_file()).unwrap_or_default());
    let stem = shotcfg::file_name(&c.name, [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond], app);
    let dir = if c.folder.is_empty() { PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(r"Pictures\Screenshots") } else { PathBuf::from(&c.folder) };
    let _ = std::fs::create_dir_all(&dir);
    // a series within one second must not overwrite itself
    let path = (1..).map(|n| dir.join(if n == 1 { format!("{stem}.png") } else { format!("{stem} ({n}).png") })).find(|p| !p.exists()).unwrap_or_default();
    let mut gb: *mut GpBitmap = null_mut();
    let mut saved = String::new();
    if GdipCreateBitmapFromHBITMAP(bmp, null_mut(), &mut gb) == 0 && !gb.is_null() {
        let png = windows_sys::core::GUID { data1: 0x557c_f406, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e] }; // PNG encoder
        if GdipSaveImageToFile(gb as *mut GpImage, wide(&path.to_string_lossy()).as_ptr(), &png, null()) == 0 {
            saved = path.to_string_lossy().into_owned();
        }
        GdipDisposeImage(gb as *mut GpImage);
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
    (!saved.is_empty() || clip).then_some(saved)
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
