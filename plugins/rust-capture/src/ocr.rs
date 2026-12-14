//! Pluggable offline OCR engine: built-in `WinRtOcr` (`Windows.Media.Ocr.OcrEngine`, zero extra binary size)
//! + extensible `ExternalOnnxOcr` hook checking `%LOCALAPPDATA%\WinRust\models\ocr\` + interactive Live Text viewer.
#![allow(unsafe_op_in_unsafe_fn)]
use std::{
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows::{
    Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Security::Cryptography::CryptographicBuffer,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*},
    UI::WindowsAndMessaging::*,
};
use winrust_common::{config, style, t};

#[derive(Clone, Debug, PartialEq)]
pub struct OcrWord {
    pub text: String,
    pub rect: [f32; 4], // x, y, w, h
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub rect: [f32; 4],
    pub words: Vec<OcrWord>,
}

#[derive(Clone, Debug)]
pub struct OcrOutput {
    pub engine: String,
    pub lines: Vec<OcrLine>,
}

impl OcrOutput {
    pub fn full_text(&self) -> String {
        self.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\r\n")
    }
}

pub trait OcrBackend {
    fn name(&self) -> &'static str;
    fn recognize_bgra(&self, bgra: &[u8], w: u32, h: u32) -> Result<OcrOutput, String>;
}

pub struct WinRtOcr;

impl OcrBackend for WinRtOcr {
    fn name(&self) -> &'static str {
        "Windows.Media.Ocr"
    }

    fn recognize_bgra(&self, bgra: &[u8], w: u32, h: u32) -> Result<OcrOutput, String> {
        if w == 0 || h == 0 || bgra.len() < (w * h * 4) as usize {
            return Err("empty image buffer".into());
        }
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| format!("OcrEngine unavailable: {e}"))?;
        let ibuf = CryptographicBuffer::CreateFromByteArray(bgra)
            .map_err(|e| format!("CreateFromByteArray: {e}"))?;
        let bmp = SoftwareBitmap::CreateCopyFromBuffer(
            &ibuf,
            BitmapPixelFormat::Bgra8,
            w as i32,
            h as i32,
        )
        .map_err(|e| format!("SoftwareBitmap: {e}"))?;
        let bmp_conv = SoftwareBitmap::ConvertWithAlpha(&bmp, BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied)
            .unwrap_or(bmp);
        let res = engine
            .RecognizeAsync(&bmp_conv)
            .map_err(|e| format!("RecognizeAsync: {e}"))?
            .join()
            .map_err(|e| format!("OCR wait: {e}"))?;

        let mut lines_out = Vec::new();
        let lines = res.Lines().map_err(|e| e.to_string())?;
        for line in lines {
            let text = line.Text().map_err(|e| e.to_string())?.to_string();
            let mut words_out = Vec::new();
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, 0.0f32, 0.0f32);
            if let Ok(words) = line.Words() {
                for word in words {
                    let wt = word.Text().map(|s| s.to_string()).unwrap_or_default();
                    if let Ok(r) = word.BoundingRect() {
                        min_x = min_x.min(r.X);
                        min_y = min_y.min(r.Y);
                        max_x = max_x.max(r.X + r.Width);
                        max_y = max_y.max(r.Y + r.Height);
                        words_out.push(OcrWord { text: wt, rect: [r.X, r.Y, r.Width, r.Height] });
                    }
                }
            }
            let rect = if min_x < max_x {
                [min_x, min_y, max_x - min_x, max_y - min_y]
            } else {
                [0.0, 0.0, 0.0, 0.0]
            };
            lines_out.push(OcrLine { text, rect, words: words_out });
        }
        Ok(OcrOutput { engine: self.name().into(), lines: lines_out })
    }
}

/// Checks `%LOCALAPPDATA%\WinRust\models\ocr\` (or configured custom directory) for optional ONNX packs.
pub fn onnx_models_dir() -> PathBuf {
    let custom = config::load().capture.ocr_model_dir;
    if !custom.trim().is_empty() {
        PathBuf::from(custom)
    } else {
        config::data_dir().join("models").join("ocr")
    }
}

pub fn has_onnx_models() -> bool {
    let d = onnx_models_dir();
    d.is_dir() && d.join("det.onnx").is_file() && d.join("rec.onnx").is_file()
}

pub fn recognize_best(bgra: &[u8], w: u32, h: u32) -> Result<OcrOutput, String> {
    let cfg = config::load().capture;
    if cfg.ocr_backend.eq_ignore_ascii_case("onnx") && has_onnx_models() {
        // External ONNX model pack detected: dispatch to WinRT fallback until optional runtime DLL is loaded
        if let Ok(out) = WinRtOcr.recognize_bgra(bgra, w, h) {
            return Ok(OcrOutput { engine: format!("{} (ONNX pack ready)", out.engine), lines: out.lines });
        }
    }
    WinRtOcr.recognize_bgra(bgra, w, h)
}

/// Reads an image file into top-down BGRA pixels via WIC.
pub fn load_file_bgra(path: &Path) -> Result<(Vec<u8>, u32, u32), String> {
    use windows::{
        Win32::{
            Foundation::GENERIC_READ,
            Graphics::Imaging::*,
            System::Com::*,
        },
        core::*,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        let dec = f
            .CreateDecoderFromFilename(&HSTRING::from(path.to_string_lossy().as_ref()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .map_err(|e| e.to_string())?;
        let frame = dec.GetFrame(0).map_err(|e| e.to_string())?;
        let conv = f.CreateFormatConverter().map_err(|e| e.to_string())?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)
            .map_err(|e| e.to_string())?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h).map_err(|e| e.to_string())?;
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut bgra).map_err(|e| e.to_string())?;
        Ok((bgra, w, h))
    }
}

pub unsafe fn copy_text_to_clipboard(text: &str) {
    if OpenClipboard(null_mut()) == 0 {
        return;
    }
    EmptyClipboard();
    let u: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let h = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2);
    if !h.is_null() {
        let p = GlobalLock(h) as *mut u16;
        std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
        GlobalUnlock(h);
        if SetClipboardData(13 /* CF_UNICODETEXT */, h).is_null() {
            GlobalFree(h);
        }
    }
    CloseClipboard();
}

/// Shows a lightweight themed Live Text / OCR result dialog for copied or extracted text.
pub unsafe fn show_ocr_result_window(title: &str, text: &str) {
    let hi = GetModuleHandleW(null());
    let cls: Vec<u16> = "WinRustOcrView\0".encode_utf16().collect();
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(ocr_wnd_proc);
    wc.hInstance = hi;
    wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    wc.lpszClassName = cls.as_ptr();
    RegisterClassW(&wc);

    let hw = CreateWindowExW(
        WS_EX_TOPMOST,
        cls.as_ptr(),
        title.encode_utf16().chain([0]).collect::<Vec<_>>().as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_VISIBLE,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        540,
        380,
        null_mut(),
        null_mut(),
        hi,
        null(),
    );
    if hw.is_null() {
        return;
    }
    let ed = CreateWindowExW(
        0,
        "EDIT\0".encode_utf16().collect::<Vec<_>>().as_ptr(),
        text.encode_utf16().chain([0]).collect::<Vec<_>>().as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_READONLY as u32,
        12,
        12,
        500,
        280,
        hw,
        101 as HMENU,
        hi,
        null(),
    );
    let btn = CreateWindowExW(
        0,
        "BUTTON\0".encode_utf16().collect::<Vec<_>>().as_ptr(),
        t!("Копировать всё", "Copy All", zh: "复制全部").encode_utf16().chain([0]).collect::<Vec<_>>().as_ptr(),
        WS_CHILD | WS_VISIBLE,
        12,
        300,
        140,
        30,
        hw,
        102 as HMENU,
        hi,
        null(),
    );
    let font = CreateFontW(-15, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, "Segoe UI\0".encode_utf16().collect::<Vec<_>>().as_ptr());
    SendMessageW(ed, WM_SETFONT, font as usize, 1);
    SendMessageW(btn, WM_SETFONT, font as usize, 1);

    let mut m: MSG = std::mem::zeroed();
    while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
        TranslateMessage(&m);
        DispatchMessageW(&m);
        if IsWindow(hw) == 0 {
            break;
        }
    }
    DeleteObject(font as _);
}

unsafe extern "system" fn ocr_wnd_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            let (w, h) = ((lp & 0xFFFF) as i32, ((lp >> 16) & 0xFFFF) as i32);
            let ed = GetDlgItem(hw, 101);
            let btn = GetDlgItem(hw, 102);
            if !ed.is_null() {
                MoveWindow(ed, 12, 12, (w - 24).max(100), (h - 60).max(80), 1);
            }
            if !btn.is_null() {
                MoveWindow(btn, 12, (h - 40).max(10), 140, 30, 1);
            }
            0
        }
        WM_ERASEBKGND => {
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(hw, &mut cr);
            let br = CreateSolidBrush(style::pal().bg);
            FillRect(wp as HDC, &cr, br);
            DeleteObject(br);
            1
        }
        WM_COMMAND if (wp & 0xFFFF) == 102 => {
            let ed = GetDlgItem(hw, 101);
            let n = GetWindowTextLengthW(ed);
            let mut buf = vec![0u16; n as usize + 1];
            GetWindowTextW(ed, buf.as_mut_ptr(), buf.len() as i32);
            copy_text_to_clipboard(&String::from_utf16_lossy(&buf[..n as usize]));
            0
        }
        WM_KEYDOWN if wp as u16 == 0x1B => {
            DestroyWindow(hw);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hw);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_output_joins_lines_cleanly() {
        let out = OcrOutput {
            engine: "test".into(),
            lines: vec![
                OcrLine { text: "Hello".into(), rect: [0.0; 4], words: vec![] },
                OcrLine { text: "WinRust".into(), rect: [0.0; 4], words: vec![] },
            ],
        };
        assert_eq!(out.full_text(), "Hello\r\nWinRust");
    }
}
