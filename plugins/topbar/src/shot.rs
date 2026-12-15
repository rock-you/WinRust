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
    save_bitmap(bmp)
}

/// PrtSc without explorer: the whole desktop (all monitors) to the clipboard and to Pictures\Screenshots\<date time>.png.
/// The system's own capture overlay (ms-screenclip:) does not come up without explorer as the shell. Returns the file name.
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

/// Saves a screen bitmap as Pictures\Screenshots\Screenshot <date time>.png and puts it on the clipboard (which then owns it).
/// Returns the file name when either worked.
pub(crate) unsafe fn save_bitmap(bmp: HBITMAP) -> Option<String> {
    use windows_sys::Win32::{
        Graphics::GdiPlus::{GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToFile, GpBitmap, GpImage},
        System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
    };
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let name = format!("Screenshot {:04}-{:02}-{:02} {:02}-{:02}-{:02}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    let dir = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(r"Pictures\Screenshots");
    let _ = std::fs::create_dir_all(&dir);
    let mut gb: *mut GpBitmap = null_mut();
    let mut saved = false;
    if GdipCreateBitmapFromHBITMAP(bmp, null_mut(), &mut gb) == 0 && !gb.is_null() {
        let png = windows_sys::core::GUID { data1: 0x557c_f406, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e] }; // PNG encoder
        saved = GdipSaveImageToFile(gb as *mut GpImage, wide(&dir.join(&name).to_string_lossy()).as_ptr(), &png, null()) == 0;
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
    (saved || clip).then_some(name)
}

/// The clipper saved a region (its file name is left in `clip::DONE`): say so above the bar for a moment.
pub(crate) unsafe fn clip_notice(bar: HWND) {
    let name = clip::DONE.lock().ok().and_then(|mut d| d.take()).unwrap_or_default();
    KillTimer(bar, 2);
    show_tip(tf!("Фрагмент сохранён: {name}\nи скопирован в буфер обмена", "Snip saved: {name}\nand copied to the clipboard", ja: "スニップを保存しました: {name}\nクリップボードにもコピーしました", pt: "Recorte salvo: {name}\ne copiado para a área de transferência", zh: "截图已保存：{name}\n并已复制到剪贴板", es: "Recorte guardado: {name}\ny copiado al portapapeles", de: "Ausschnitt gespeichert: {name}\nund in die Zwischenablage kopiert", fr: "Capture enregistrée : {name}\\net copiée dans le presse-papiers", tr: "Ekran kesiti kaydedildi: {name}\nPanoya da kopyalandı", tw: "螢幕擷取畫面已儲存：{name}\n並已複製到剪貼簿"), GetSystemMetrics(SM_CXSCREEN) / 2);
    SetTimer(bar, 6, 2500, None);
}

/// PrtSc pressed: take the screenshot, then say so above the bar for a moment.
pub(crate) unsafe fn screenshot_notice(bar: HWND) {
    let msg = match screenshot() {
        Some(n) => tf!("Скриншот сохранён: {n}\nи скопирован в буфер обмена", "Screenshot saved: {n}\nand copied to the clipboard", ja: "スクリーンショットを保存しました: {n}\nクリップボードにもコピーしました", pt: "Captura de tela salva: {n}\ne copiada para a área de transferência", zh: "截图已保存：{n}\n并已复制到剪贴板", es: "Captura guardada: {n}\ny copiada al portapapeles", de: "Screenshot gespeichert: {n}\nund in die Zwischenablage kopiert", fr: "Capture d’écran enregistrée : {n}\\net copiée dans le presse-papiers", tr: "Ekran görüntüsü kaydedildi: {n}\nPanoya da kopyalandı", tw: "截圖已儲存：{n}\n並已複製到剪貼簿"),
        None => t!("Не удалось сделать скриншот", "Could not take a screenshot", ja: "スクリーンショットを撮影できませんでした", pt: "Não foi possível capturar a tela", zh: "无法截图", es: "No se pudo hacer la captura de pantalla", de: "Screenshot konnte nicht erstellt werden", fr: "Impossible de prendre une capture d’écran", tr: "Ekran görüntüsü alınamadı", tw: "無法擷取螢幕畫面").to_string(),
    };
    KillTimer(bar, 2);
    show_tip(msg, GetSystemMetrics(SM_CXSCREEN) / 2);
    SetTimer(bar, 6, 2500, None); // timer 6 hides the tip
}

/// Alt+PrtSc pressed: capture the foreground window and show the same confirmation toast.
pub(crate) unsafe fn screenshot_window_notice(bar: HWND) {
    let msg = match screenshot_window() {
        Some(n) => tf!("Скриншот окна сохранён: {n}\nи скопирован в буфер обмена", "Window screenshot saved: {n}\nand copied to the clipboard", ja: "ウィンドウのスクリーンショットを保存しました: {n}\nクリップボードにもコピーしました", pt: "Captura da janela salva: {n}\ne copiada para a área de transferência", zh: "窗口截图已保存：{n}\n并已复制到剪贴板"),
        None => t!("Не удалось сделать скриншот", "Could not take a screenshot", ja: "スクリーンショットを撮影できませんでした", pt: "Não foi possível capturar a tela", zh: "无法截图").to_string(),
    };
    KillTimer(bar, 2);
    show_tip(msg, GetSystemMetrics(SM_CXSCREEN) / 2);
    SetTimer(bar, 6, 2500, None);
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
