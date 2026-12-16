//! Spacebar QuickLook (`photoview.exe --quicklook <path>`): single-instance Named Pipe (`SWITCH`/`TOGGLE`/`CLOSE`),
//! exits to 0 RAM on close/Esc/Space, and previews Images/SVG/Animated GIF·WebP, Syntax-Highlighted Code/Text,
//! Markdown (`pulldown-cmark`), PDF (`Windows.Data.Pdf`), ZIP archives (`winrust_common::zipx`),
//! TTF/OTF Font Waterfalls, and Media metadata/playback.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::decode;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::{
    cell::RefCell,
    ffi::c_void,
    fs,
    io::{Read, Write},
    os::windows::io::FromRawHandle,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
use windows::{
    Data::Pdf::PdfDocument,
    Storage::{FileAccessMode, StorageFile, Streams::{DataReader, InMemoryRandomAccessStream}},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    Storage::FileSystem::*,
    System::{LibraryLoader::GetModuleHandleW, Pipes::*, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use winrust_common::{style, t, zipx};

const QL_W: i32 = 880;
const QL_H: i32 = 640;
const WM_QL_CMD: u32 = WM_APP + 50;
static MAIN_TID: AtomicU32 = AtomicU32::new(0);

enum Content {
    Image { img: decode::Img, anim: Option<Vec<decode::AnimFrame>>, frame: usize },
    Lines { lines: Vec<(String, u32)> }, // (text, COLORREF)
    Pdf { pages: Vec<decode::Img>, page: usize },
    Font { family: String, path_w: Vec<u16> },
    Info { title: String, details: Vec<String> },
}

struct QlState {
    path: PathBuf,
    content: Content,
    scroll: i32,
    font_ui: HFONT,
    font_mono: HFONT,
}

thread_local! {
    static QL: RefCell<Option<QlState>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn pipe_name() -> String {
    let mut sid = 0u32;
    unsafe {
        windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut sid);
    }
    format!(r"\\.\pipe\WinRust.QuickLook.{sid}")
}

pub fn send_to_existing(cmd: &str) -> bool {
    let wn = wide(&pipe_name());
    unsafe {
        let h = CreateFileW(wn.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return false;
        }
        let mut f = fs::File::from_raw_handle(h as *mut c_void);
        let ok = f.write_all(cmd.as_bytes()).is_ok();
        let _ = f.flush();
        ok
    }
}

fn spawn_pipe_server() {
    std::thread::spawn(|| {
        let wn = wide(&pipe_name());
        // other local users could read the pipe's answers (file contents): DACL = SYSTEM + admins + us
        let sa = winrust_common::pipesec::for_current_user();
        loop {
            unsafe {
                let p = CreateNamedPipeW(
                    wn.as_ptr(),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_WAIT,
                    1,
                    4096,
                    4096,
                    0,
                    sa.as_ref().map_or(null(), |s| s as *const windows_sys::Win32::Security::SECURITY_ATTRIBUTES),
                );
                if p == INVALID_HANDLE_VALUE || p.is_null() {
                    break;
                }
                if ConnectNamedPipe(p, null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED {
                    let mut f = fs::File::from_raw_handle(p as *mut c_void);
                    let mut buf = String::new();
                    let _ = f.read_to_string(&mut buf);
                    let tid = MAIN_TID.load(Relaxed);
                    if tid != 0 && !buf.trim().is_empty() {
                        PostThreadMessageW(tid, WM_QL_CMD, 0, Box::into_raw(Box::new(buf)) as isize);
                    }
                } else {
                    CloseHandle(p);
                }
            }
        }
    });
}

fn render_markdown_lines(md: &str, text_col: u32, acc_col: u32, dim_col: u32) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_heading = false;
    let mut in_code = false;
    for ev in Parser::new(md) {
        match ev {
            Event::Start(Tag::Heading { .. }) => in_heading = true,
            Event::End(TagEnd::Heading(_)) => {
                if !cur.is_empty() {
                    out.push((format!("◆ {cur}"), acc_col));
                    cur.clear();
                }
                in_heading = false;
            }
            Event::Start(Tag::CodeBlock(_)) => in_code = true,
            Event::End(TagEnd::CodeBlock) => in_code = false,
            Event::Text(t) | Event::Code(t) => {
                for l in t.lines() {
                    if in_heading {
                        cur.push_str(l);
                    } else if in_code {
                        out.push((format!("  {l}"), dim_col));
                    } else {
                        out.push((l.to_string(), text_col));
                    }
                }
            }
            Event::SoftBreak | Event::HardBreak | Event::End(TagEnd::Paragraph) | Event::End(TagEnd::Item) => {
                if !cur.is_empty() {
                    out.push((std::mem::take(&mut cur), text_col));
                }
            }
            _ => {}
        }
    }
    if !cur.is_empty() {
        out.push((cur, text_col));
    }
    out
}

fn highlight_code_lines(src: &str, text_col: u32, kw_col: u32, com_col: u32) -> Vec<(String, u32)> {
    src.lines()
        .take(400)
        .enumerate()
        .map(|(i, line)| {
            let t = line.trim_start();
            let col = if t.starts_with("//") || t.starts_with('#') || t.starts_with("--") {
                com_col
            } else if ["fn ", "pub ", "struct ", "enum ", "impl ", "def ", "class ", "function ", "import ", "use "]
                .iter()
                .any(|k| t.starts_with(k))
            {
                kw_col
            } else {
                text_col
            };
            (format!("{:>4} │ {}", i + 1, line), col)
        })
        .collect()
}

fn render_pdf_pages(path: &Path, bg: [u8; 3]) -> Vec<decode::Img> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let Ok(file) = StorageFile::GetFileFromPathAsync(&windows::core::HSTRING::from(abs.to_string_lossy().as_ref())).and_then(|a| a.join()) else {
        return Vec::new();
    };
    let Ok(doc) = PdfDocument::LoadFromFileAsync(&file).and_then(|a| a.join()) else {
        return Vec::new();
    };
    let count = doc.PageCount().unwrap_or(0).min(8);
    let mut out = Vec::new();
    for idx in 0..count {
        let Ok(page) = doc.GetPage(idx) else { continue };
        let Ok(stream) = InMemoryRandomAccessStream::new() else { continue };
        if page.RenderToStreamAsync(&stream).and_then(|a| a.join()).is_err() {
            continue;
        }
        let Ok(sz) = stream.Size() else { continue };
        if sz == 0 || sz > 32 * 1024 * 1024 {
            continue;
        }
        let Ok(inp) = stream.GetInputStreamAt(0) else { continue };
        let Ok(reader) = DataReader::CreateDataReader(&inp) else { continue };
        if reader.LoadAsync(sz as u32).and_then(|a| a.join()).is_err() {
            continue;
        }
        let mut png_bytes = vec![0u8; sz as usize];
        if reader.ReadBytes(&mut png_bytes).is_ok() {
            if let Ok(dyn_img) = image::load_from_memory(&png_bytes) {
                let rgba = dyn_img.to_rgba8();
                let mut bgra = Vec::with_capacity(rgba.len());
                for p in rgba.as_raw().chunks_exact(4) {
                    let a = p[3] as u32;
                    let inv = 255 - a;
                    bgra.push(((p[2] as u32 * a + bg[0] as u32 * inv) / 255) as u8);
                    bgra.push(((p[1] as u32 * a + bg[1] as u32 * inv) / 255) as u8);
                    bgra.push(((p[0] as u32 * a + bg[2] as u32 * inv) / 255) as u8);
                    bgra.push(255);
                }
                out.push(decode::Img { w: rgba.width() as i32, h: rgba.height() as i32, bgra });
            }
        }
    }
    let _ = FileAccessMode::Read;
    out
}

fn load_content(path: &Path) -> Content {
    let pal = style::pal();
    let bg_bgr = [(pal.bg >> 16) as u8, (pal.bg >> 8) as u8, pal.bg as u8];
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();

    if matches!(
        ext.as_str(),
        "jpg" | "jpeg" | "jfif" | "png" | "bmp" | "gif" | "tif" | "tiff" | "webp" | "heic" | "avif" | "svg" | "tga" | "qoi" | "ico" | "cr2" | "nef" | "arw" | "dng" | "raf"
    ) {
        let anim = decode::decode_animation(&path.to_string_lossy(), bg_bgr);
        if let Some(ref frames) = anim {
            return Content::Image { img: frames[0].img.clone(), anim: Some(frames.clone()), frame: 0 };
        }
        if let Ok(img) = decode::decode(&path.to_string_lossy(), bg_bgr) {
            return Content::Image { img, anim: None, frame: 0 };
        }
    }

    if ext == "pdf" {
        let pages = render_pdf_pages(path, bg_bgr);
        if !pages.is_empty() {
            return Content::Pdf { pages, page: 0 };
        }
    }

    if ext == "zip" {
        if let Ok(entries) = zipx::list_all_entries(path) {
            let mut lines = vec![(format!("ZIP Archive ({} entries)", entries.len()), pal.accent)];
            for e in entries.into_iter().take(400) {
                let sz = if e.dir { "<DIR>".into() } else { format!("{} B", e.uncompressed_size) };
                lines.push((format!("{:<56} {:>10}", e.name, sz), pal.text));
            }
            return Content::Lines { lines };
        }
    }

    if matches!(ext.as_str(), "ttf" | "otf") {
        let w = wide(&path.to_string_lossy());
        unsafe {
            AddFontResourceExW(w.as_ptr(), 0x10 /* FR_PRIVATE */, null_mut());
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        return Content::Font { family: stem, path_w: w };
    }

    if ext == "md" {
        if let Ok(raw) = fs::read_to_string(path) {
            return Content::Lines {
                lines: render_markdown_lines(&raw, pal.text, pal.accent, pal.dim),
            };
        }
    }

    if matches!(
        ext.as_str(),
        "txt" | "rs" | "toml" | "json" | "yaml" | "yml" | "xml" | "html" | "css" | "js" | "ts" | "tsx" | "jsx" | "py" | "c" | "cpp" | "h" | "hpp" | "cs" | "go" | "java" | "ps1" | "sh" | "bat" | "ini" | "cfg" | "log" | "csv" | "sql" | "rhai"
    ) {
        if let Ok(bytes) = fs::read(path) {
            let text = String::from_utf8_lossy(&bytes[..bytes.len().min(256 * 1024)]).into_owned();
            return Content::Lines {
                lines: highlight_code_lines(&text, pal.text, pal.accent, pal.dim),
            };
        }
    }

    let meta = fs::metadata(path).ok();
    let sz = meta.as_ref().map_or(0, |m| m.len());
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let kind = if path.is_dir() {
        t!("Папка", "Folder", zh: "文件夹")
    } else if matches!(ext.as_str(), "mp3" | "wav" | "flac" | "ogg" | "m4a" | "mp4" | "mkv" | "webm" | "mov" | "avi") {
        t!("Медиафайл (Enter для открытия)", "Media file (Press Enter to play)", zh: "媒体文件（按 Enter 用默认播放器打开）")
    } else {
        t!("Файл", "File", zh: "文件")
    };
    Content::Info {
        title: name,
        details: vec![
            format!("{}: {}", t!("Тип", "Type", zh: "类型"), kind),
            format!("{}: {} B", t!("Размер", "Size", zh: "大小"), sz),
            format!("{}: {}", t!("Путь", "Path", zh: "路径"), path.display()),
        ],
    }
}

unsafe fn switch_file(hw: HWND, path: PathBuf) {
    let next_content = load_content(&path);
    KillTimer(hw, 1);
    if let Content::Image { anim: Some(ref frames), .. } = next_content {
        SetTimer(hw, 1, frames[0].delay_ms.max(25), None);
    }
    QL.with_borrow_mut(|slot| {
        if let Some(st) = slot.as_mut() {
            if let Content::Font { ref path_w, .. } = st.content {
                RemoveFontResourceExW(path_w.as_ptr(), 0x10, null_mut());
            }
            st.path = path.clone();
            st.content = next_content;
            st.scroll = 0;
        }
    });
    let title = format!("QuickLook — {}", path.file_name().unwrap_or_default().to_string_lossy());
    SetWindowTextW(hw, wide(&title).as_ptr());
    InvalidateRect(hw, null(), 0);
}

unsafe fn paint(hw: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hw, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hw, &mut cr);
    let (w, h) = (cr.right.max(1), cr.bottom.max(1));
    let dc = CreateCompatibleDC(wdc);
    let bmp = CreateCompatibleBitmap(wdc, w, h);
    let old = SelectObject(dc, bmp);

    let pal = style::pal();
    let bg_b = CreateSolidBrush(pal.bg);
    FillRect(dc, &cr, bg_b);
    DeleteObject(bg_b);
    let brd = CreateSolidBrush(pal.line);
    FrameRect(dc, &cr, brd);
    DeleteObject(brd);
    SetBkMode(dc, TRANSPARENT as i32);

    QL.with_borrow_mut(|slot| {
        let Some(st) = slot.as_mut() else { return };
        match &mut st.content {
            Content::Image { img, anim, frame } => {
                let cur = anim.as_ref().and_then(|f| f.get(*frame).map(|x| &x.img)).unwrap_or(img);
                draw_bgra_fit(dc, cur, 16, 16, w - 32, h - 44);
            }
            Content::Pdf { pages, page } => {
                if let Some(img) = pages.get(*page) {
                    draw_bgra_fit(dc, img, 16, 16, w - 32, h - 52);
                }
                SelectObject(dc, st.font_ui as _);
                SetTextColor(dc, pal.dim);
                let mut fr = RECT { left: 16, top: h - 32, right: w - 16, bottom: h - 6 };
                let mut txt = wide(&format!("PDF Page {}/{} (PgUp / PgDn)", *page + 1, pages.len()));
                DrawTextW(dc, txt.as_mut_ptr(), -1, &mut fr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            Content::Lines { lines, .. } => {
                SelectObject(dc, st.font_mono as _);
                let mut y = 14 - st.scroll;
                for (line, col) in lines.iter() {
                    if y > h - 28 {
                        break;
                    }
                    if y + 20 >= 10 {
                        SetTextColor(dc, *col);
                        let mut r = RECT { left: 16, top: y, right: w - 16, bottom: y + 20 };
                        let mut wt = wide(line);
                        DrawTextW(dc, wt.as_mut_ptr(), -1, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                    }
                    y += 20;
                }
            }
            Content::Font { family, .. } => {
                let mut y = 24;
                for sz in [16, 22, 32, 46] {
                    let f = CreateFontW(-sz, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(family).as_ptr());
                    let of = SelectObject(dc, f as _);
                    SetTextColor(dc, pal.text);
                    let mut r = RECT { left: 24, top: y, right: w - 24, bottom: y + sz + 14 };
                    let mut sample = wide("AaBbCc 0123456789 快速预览 WinRust");
                    DrawTextW(dc, sample.as_mut_ptr(), -1, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                    SelectObject(dc, of);
                    DeleteObject(f as _);
                    y += sz + 24;
                }
            }
            Content::Info { title, details } => {
                SelectObject(dc, st.font_ui as _);
                SetTextColor(dc, pal.accent);
                let mut r = RECT { left: 28, top: 40, right: w - 28, bottom: 76 };
                DrawTextW(dc, wide(title).as_mut_ptr(), -1, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                SetTextColor(dc, pal.text);
                for (i, d) in details.iter().enumerate() {
                    let mut dr = RECT { left: 28, top: 96 + i as i32 * 30, right: w - 28, bottom: 124 + i as i32 * 30 };
                    DrawTextW(dc, wide(d).as_mut_ptr(), -1, &mut dr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                }
            }
        }
    });

    BitBlt(wdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hw, &mut ps);
}

unsafe fn draw_bgra_fit(dc: HDC, img: &decode::Img, x: i32, y: i32, max_w: i32, max_h: i32) {
    if img.w <= 0 || img.h <= 0 || max_w <= 0 || max_h <= 0 {
        return;
    }
    let s = (max_w as f64 / img.w as f64).min(max_h as f64 / img.h as f64).min(1.0);
    let dw = ((img.w as f64) * s).round().max(1.0) as i32;
    let dh = ((img.h as f64) * s).round().max(1.0) as i32;
    let dx = x + (max_w - dw) / 2;
    let dy = y + (max_h - dh) / 2;
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = img.w;
    bi.bmiHeader.biHeight = -img.h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    SetStretchBltMode(dc, HALFTONE as i32);
    StretchDIBits(dc, dx, dy, dw, dh, 0, 0, img.w, img.h, img.bgra.as_ptr().cast(), &bi, DIB_RGB_COLORS, SRCCOPY);
}

unsafe extern "system" fn wnd_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hw);
            0
        }
        WM_TIMER if wp == 1 => {
            let delay = QL.with_borrow_mut(|slot| {
                let st = slot.as_mut()?;
                if let Content::Image { anim: Some(frames), frame, .. } = &mut st.content {
                    *frame = (*frame + 1) % frames.len();
                    return Some(frames[*frame].delay_ms.max(25));
                }
                None
            });
            if let Some(d) = delay {
                SetTimer(hw, 1, d, None);
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            QL.with_borrow_mut(|slot| {
                if let Some(st) = slot.as_mut() {
                    st.scroll = (st.scroll - delta / 2).max(0);
                }
            });
            InvalidateRect(hw, null(), 0);
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u16;
            if vk == VK_ESCAPE || vk == VK_SPACE {
                DestroyWindow(hw);
            } else if vk == VK_RETURN {
                let p = QL.with_borrow(|s| s.as_ref().map(|u| u.path.clone()));
                DestroyWindow(hw);
                if let Some(path) = p {
                    let wp_str = wide(&path.to_string_lossy());
                    windows_sys::Win32::UI::Shell::ShellExecuteW(null_mut(), wide("open").as_ptr(), wp_str.as_ptr(), null(), null(), SW_SHOWNORMAL);
                }
            } else if vk == VK_NEXT || vk == VK_DOWN {
                QL.with_borrow_mut(|s| {
                    if let Some(st) = s.as_mut() {
                        match &mut st.content {
                            Content::Pdf { pages, page } => *page = (*page + 1).min(pages.len().saturating_sub(1)),
                            Content::Lines { .. } => st.scroll += 60,
                            _ => {}
                        }
                    }
                });
                InvalidateRect(hw, null(), 0);
            } else if vk == VK_PRIOR || vk == VK_UP {
                QL.with_borrow_mut(|s| {
                    if let Some(st) = s.as_mut() {
                        match &mut st.content {
                            Content::Pdf { page, .. } => *page = page.saturating_sub(1),
                            Content::Lines { .. } => st.scroll = (st.scroll - 60).max(0),
                            _ => {}
                        }
                    }
                });
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hw);
            0
        }
        WM_DESTROY => {
            KillTimer(hw, 1);
            QL.with_borrow_mut(|slot| {
                if let Some(st) = slot.take() {
                    if let Content::Font { path_w, .. } = st.content {
                        RemoveFontResourceExW(path_w.as_ptr(), 0x10, null_mut());
                    }
                    DeleteObject(st.font_ui as _);
                    DeleteObject(st.font_mono as _);
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

pub fn run(path: PathBuf) {
    if send_to_existing(&format!("TOGGLE\n{}", path.display())) {
        return;
    }
    decode::com_init();
    unsafe {
        let hi = GetModuleHandleW(null());
        let cls = wide("WinRustQuickLook");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = hi;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.lpszClassName = cls.as_ptr();
        RegisterClassW(&wc);

        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let title = format!("QuickLook — {}", path.file_name().unwrap_or_default().to_string_lossy());
        let hw = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            wide(&title).as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            (sw - QL_W) / 2,
            (sh - QL_H) / 2,
            QL_W,
            QL_H,
            null_mut(),
            null_mut(),
            hi,
            null(),
        );
        if hw.is_null() {
            return;
        }
        let dark: i32 = (!style::style().light()) as i32;
        let _ = DwmSetWindowAttribute(hw, 20, &dark as *const _ as *const _, 4);
        let font_ui = CreateFontW(-15, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
        let font_mono = CreateFontW(-14, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Consolas").as_ptr());

        MAIN_TID.store(GetCurrentThreadId(), Relaxed);
        spawn_pipe_server();

        let content = load_content(&path);
        if let Content::Image { anim: Some(ref frames), .. } = content {
            SetTimer(hw, 1, frames[0].delay_ms.max(25), None);
        }
        QL.with_borrow_mut(|slot| {
            *slot = Some(QlState { path, content, scroll: 0, font_ui, font_mono });
        });
        InvalidateRect(hw, null(), 0);
        winrust_common::fg::force(hw);

        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if m.message == WM_QL_CMD && m.lParam != 0 {
                let raw = Box::from_raw(m.lParam as *mut String);
                let mut parts = raw.splitn(2, '\n');
                let cmd = parts.next().unwrap_or("").trim();
                let arg = parts.next().unwrap_or("").trim();
                let cur_p = QL.with_borrow(|s| s.as_ref().map(|u| u.path.clone()));
                if cmd == "CLOSE" || (cmd == "TOGGLE" && cur_p.as_ref().is_some_and(|p| p == Path::new(arg))) {
                    DestroyWindow(hw);
                } else if !arg.is_empty() {
                    switch_file(hw, PathBuf::from(arg));
                }
                continue;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_and_code_render_cleanly() {
        let md = render_markdown_lines("# WinRust\nHello **world**\n```rust\nlet x = 1;\n```", 1, 2, 3);
        assert!(md.iter().any(|(t, c)| t.contains("WinRust") && *c == 2));
        assert!(md.iter().any(|(t, c)| t.contains("let x = 1") && *c == 3));

        let code = highlight_code_lines("// comment\nfn main() {}", 1, 2, 3);
        assert_eq!(code[0].1, 3);
        assert_eq!(code[1].1, 2);
    }
}
