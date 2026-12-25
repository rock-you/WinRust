//! Persistent rich clipboard history (`Alt+V` everywhere, `Win+V` when Explorer is replaced or takeover is enabled).
//! Stores checked binary index (`%LOCALAPPDATA%\WinRust\clipboard\history.bin`) + SHA-256 deduplicated media blobs
//! (`blobs\`), respects Windows privacy formats & excluded password-manager processes, and opens a fast themed
//! Win32 floating panel (`<20ms`) with live search + Pinyin, tabs, `Alt+1..9`, ordered multi-select merge-paste,
//! inline editing (`F2`), drag-to-paste (`DoDragDrop`), color swatches, and OCR / `F3` Pin shortcuts.
#![allow(unsafe_op_in_unsafe_fn)]
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{Mutex, OnceLock, atomic::{AtomicBool, Ordering::SeqCst}},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Dwm::DwmSetWindowAttribute,
        Gdi::*,
        GdiPlus::{GdipCreateBitmapFromFile, GdipCreateBitmapFromHBITMAP, GdipCreateHBITMAPFromBitmap, GdipDisposeImage, GdipSaveImageToFile, GpBitmap, GpImage},
    },
    System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*},
    UI::{
        Input::KeyboardAndMouse::*,
        Shell::{DragQueryFileW, HDROP},
        WindowsAndMessaging::*,
    },
};
use winrust_common::{binstore, config, pinyin, proc as winproc, style, t};

const STORE_VERSION: u32 = 1;
const CF_UNICODETEXT: u32 = 13;
const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;
const MAX_DEFAULT: usize = 25;

static PRIVATE_FORMATS: OnceLock<[u32; 5]> = OnceLock::new();
static EXTRA_FORMATS: OnceLock<[u32; 2]> = OnceLock::new(); // [HTML Format, Rich Text Format]
static STORE: OnceLock<Mutex<ClipStore>> = OnceLock::new();
static SAVE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ClipKind {
    Text,
    Image,
    RichText,
    FileDrop,
    Color,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipEntry {
    pub id: u64,
    pub ts: u64,
    pub kind: ClipKind,
    pub text: String,
    pub preview: String,
    pub blob_hash: String,
    pub rich_hash: String,
    pub rich_format: String, // "html" | "rtf" | ""
    pub files: Vec<String>,
    pub color_rgb: Option<u32>,
    pub byte_size: usize,
    pub source_exe: String,
    pub source_title: String,
    pub pinned: bool,
    pub group: u8,
}

impl ClipEntry {
    #[cfg(test)]
    pub fn text_only(text: String) -> Self {
        let color_rgb = detect_color(&text);
        let kind = if color_rgb.is_some() { ClipKind::Color } else { ClipKind::Text };
        let preview = label(&text);
        let byte_size = text.len();
        Self {
            id: 0,
            ts: now_secs(),
            kind,
            text,
            preview,
            blob_hash: String::new(),
            rich_hash: String::new(),
            rich_format: String::new(),
            files: Vec::new(),
            color_rgb,
            byte_size,
            source_exe: String::new(),
            source_title: String::new(),
            pinned: false,
            group: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClipTab {
    All,
    Text,
    Images,
    RichColor,
    Pinned,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClipStore {
    pub next_id: u64,
    pub items: Vec<ClipEntry>,
    #[serde(skip)]
    pub dir: PathBuf,
}

impl ClipStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { next_id: 1, items: Vec::new(), dir }
    }

    pub fn index_path(&self) -> PathBuf {
        self.dir.join("history.bin")
    }

    pub fn blobs_dir(&self) -> PathBuf {
        self.dir.join("blobs")
    }

    pub fn blob_path(&self, hash: &str, ext: &str) -> PathBuf {
        self.blobs_dir().join(format!("{hash}.{ext}"))
    }

    pub fn load_from(dir: PathBuf) -> Self {
        let idx = dir.join("history.bin");
        if let Ok(bytes) = binstore::read_checked(&idx, STORE_VERSION) {
            if let Ok(mut s) = serde_json::from_slice::<ClipStore>(&bytes) {
                s.dir = dir;
                if s.next_id == 0 {
                    s.next_id = s.items.iter().map(|e| e.id).max().unwrap_or(0) + 1;
                }
                return s;
            }
        }
        Self::new(dir)
    }

    pub fn save(&self, dpapi: bool) -> Result<(), String> {
        let _g = SAVE_LOCK.lock().unwrap();
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let payload = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        binstore::write_checked(&self.index_path(), STORE_VERSION, &payload, dpapi)
    }

    /// Inserts `entry` at top of pinned or unpinned section, deduplicates, and trims excess unpinned/expired entries.
    pub fn push(&mut self, mut entry: ClipEntry, max_unpinned: usize, max_blob_bytes: usize, retention_days: u32) {
        if matches!(entry.kind, ClipKind::Text | ClipKind::Color) && entry.text.trim().is_empty() {
            return;
        }
        if entry.preview.is_empty() {
            entry.preview = label(&entry.text);
        }
        if let Some(pos) = self.items.iter().position(|e| {
            e.kind == entry.kind
                && e.text == entry.text
                && e.blob_hash == entry.blob_hash
                && e.files == entry.files
        }) {
            if self.items[pos].pinned {
                return;
            }
            let prev = self.items.remove(pos);
            entry.id = prev.id;
            entry.group = prev.group;
        }
        if entry.id == 0 {
            self.next_id = self.next_id.max(1);
            entry.id = self.next_id;
            self.next_id += 1;
        }
        let first_unpinned = self.items.iter().position(|e| !e.pinned).unwrap_or(self.items.len());
        self.items.insert(first_unpinned, entry);
        self.evict(max_unpinned, max_blob_bytes, retention_days);
    }

    pub fn evict(&mut self, max_unpinned: usize, max_blob_bytes: usize, retention_days: u32) {
        let cutoff = if retention_days > 0 {
            now_secs().saturating_sub(retention_days as u64 * 86_400)
        } else {
            0
        };
        if cutoff > 0 {
            self.items.retain(|e| e.pinned || e.ts >= cutoff);
        }
        let mut unpinned = 0usize;
        self.items.retain(|e| {
            if e.pinned {
                true
            } else {
                unpinned += 1;
                unpinned <= max_unpinned
            }
        });
        // Enforce blob storage cap by dropping oldest unpinned items holding blobs
        if max_blob_bytes > 0 {
            let mut blob_bytes: usize = self.items.iter().filter(|e| !e.blob_hash.is_empty() || !e.rich_hash.is_empty()).map(|e| e.byte_size).sum();
            while blob_bytes > max_blob_bytes {
                if let Some(idx) = self.items.iter().rposition(|e| !e.pinned && (!e.blob_hash.is_empty() || !e.rich_hash.is_empty())) {
                    let removed = self.items.remove(idx);
                    blob_bytes = blob_bytes.saturating_sub(removed.byte_size);
                } else {
                    break;
                }
            }
        }
        self.sort_pinned_first();
    }

    pub fn sort_pinned_first(&mut self) {
        let mut pinned = Vec::new();
        let mut rest = Vec::new();
        for e in self.items.drain(..) {
            if e.pinned {
                pinned.push(e);
            } else {
                rest.push(e);
            }
        }
        self.items = pinned;
        self.items.extend(rest);
    }

    pub fn toggle_pin(&mut self, idx: usize) {
        if let Some(e) = self.items.get_mut(idx) {
            e.pinned = !e.pinned;
            self.sort_pinned_first();
        }
    }

    pub fn clear_unpinned(&mut self) {
        self.items.retain(|e| e.pinned);
    }

    pub fn filter(&self, query: &str, tab: ClipTab) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, e)| match tab {
                ClipTab::All => true,
                ClipTab::Text => matches!(e.kind, ClipKind::Text | ClipKind::FileDrop),
                ClipTab::Images => e.kind == ClipKind::Image,
                ClipTab::RichColor => matches!(e.kind, ClipKind::RichText | ClipKind::Color),
                ClipTab::Pinned => e.pinned,
            })
            .filter(|(_, e)| {
                if query.trim().is_empty() {
                    return true;
                }
                pinyin::matches_pinyin(&e.text, query)
                    || pinyin::matches_pinyin(&e.preview, query)
                    || pinyin::matches_pinyin(&e.source_exe, query)
                    || e.files.iter().any(|f| pinyin::matches_pinyin(f, query))
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn merge_text(&self, indices: &[usize], sep: &str) -> String {
        indices
            .iter()
            .filter_map(|&i| self.items.get(i))
            .map(|e| match e.kind {
                ClipKind::FileDrop => e.files.join("\n"),
                _ => e.text.clone(),
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(sep)
    }

    pub fn prune_orphan_blobs(&self) {
        let blobs = self.blobs_dir();
        let Ok(rd) = fs::read_dir(&blobs) else { return };
        for entry in rd.flatten() {
            let p = entry.path();
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
            let used = self.items.iter().any(|e| e.blob_hash == stem || e.rich_hash == stem);
            if !used {
                let _ = fs::remove_file(&p);
            }
        }
    }
}

fn default_clip_dir() -> PathBuf {
    config::data_dir().join("clipboard")
}

fn store() -> &'static Mutex<ClipStore> {
    STORE.get_or_init(|| Mutex::new(ClipStore::load_from(default_clip_dir())))
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Detects `#RGB`, `#RRGGBB`, or `rgb(r, g, b)` strings and returns `0x00BBGGRR` (Win32 COLORREF).
pub fn detect_color(s: &str) -> Option<u32> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix('#') {
        if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            return Some((r as u32) | ((g as u32) << 8) | ((b as u32) << 16));
        }
        if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            return Some((r as u32) | ((g as u32) << 8) | ((b as u32) << 16));
        }
    }
    if let Some(inner) = t.strip_prefix("rgb(").and_then(|x| x.strip_suffix(')')) {
        let nums: Vec<u8> = inner.split(',').filter_map(|p| p.trim().parse::<u8>().ok()).collect();
        if nums.len() == 3 {
            return Some((nums[0] as u32) | ((nums[1] as u32) << 8) | ((nums[2] as u32) << 16));
        }
    }
    None
}

/// Starts listening (`WM_CLIPBOARDUPDATE` comes to `bar`) and warms the persistent store.
pub unsafe fn init(bar: HWND) {
    let _ = store();
    AddClipboardFormatListener(bar);
}

fn format_id(name: &str) -> u32 {
    let w: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe { RegisterClipboardFormatW(w.as_ptr()) }
}

fn private_formats() -> &'static [u32; 5] {
    PRIVATE_FORMATS.get_or_init(|| [
        format_id("ExcludeClipboardContentFromMonitorProcessing"),
        format_id("CanIncludeInClipboardHistory"),
        format_id("Clipboard Viewer Ignore"),
        format_id("WinRustInternalClipboard"),
        format_id("AutoHotkey"),
    ])
}

fn extra_formats() -> &'static [u32; 2] {
    EXTRA_FORMATS.get_or_init(|| [format_id("HTML Format"), format_id("Rich Text Format")])
}

unsafe fn open_clipboard_retry(bar: HWND) -> bool {
    for attempt in 0..4 {
        if OpenClipboard(bar) != 0 {
            return true;
        }
        if attempt < 3 {
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    false
}

unsafe fn source_process_info() -> (String, String, String) {
    let mut owner = GetClipboardOwner();
    if owner.is_null() {
        owner = GetForegroundWindow();
    }
    if owner.is_null() {
        return (String::new(), String::new(), String::new());
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(owner, &mut pid);
    let exe_path = winproc::exe_path(pid).unwrap_or_default();
    let exe = exe_path.rsplit('\\').next().unwrap_or("").to_string();
    let mut buf = [0u16; 128];
    let n = GetWindowTextW(owner, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    let title = String::from_utf16_lossy(&buf[..n]);
    (exe, exe_path, title)
}

pub fn is_process_excluded(exe: &str, excluded: &[String]) -> bool {
    let e = exe.trim().to_ascii_lowercase();
    !e.is_empty() && excluded.iter().any(|x| x.trim().eq_ignore_ascii_case(&e))
}

unsafe fn read_cf_unicode(h: HANDLE) -> Option<String> {
    if h.is_null() {
        return None;
    }
    let p = GlobalLock(h as _) as *const u16;
    if p.is_null() {
        return None;
    }
    let cap = GlobalSize(h as _) / 2;
    let n = (0..cap).take_while(|&i| *p.add(i) != 0).count();
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
    GlobalUnlock(h as _);
    Some(s)
}

unsafe fn read_cf_bytes(h: HANDLE) -> Option<Vec<u8>> {
    if h.is_null() {
        return None;
    }
    let p = GlobalLock(h as _) as *const u8;
    if p.is_null() {
        return None;
    }
    let n = GlobalSize(h as _);
    let b = std::slice::from_raw_parts(p, n).to_vec();
    GlobalUnlock(h as _);
    Some(b)
}

/// `WM_CLIPBOARDUPDATE`: a copy came in. Asking for the data can wait for the app that copied it (it may render it
/// only when asked), and a busy one held the bar meanwhile (#1201): the clipboard is read on a thread of its own,
/// one copy after the other, and each capture lands in the store there.
pub unsafe fn on_update(bar: HWND) {
    if !config::load().clipboard.enabled {
        return;
    }
    let _ = bar; // reading needs no owner window; it happens on the reader thread
    AGAIN.store(true, SeqCst);
    if READING.swap(true, SeqCst) {
        return; // the reader looks again when it is done
    }
    let started = std::thread::Builder::new().name("clipboard".into()).spawn(move || loop {
        while AGAIN.swap(false, SeqCst) {
            unsafe { read_and_store() };
        }
        READING.store(false, SeqCst);
        // a copy that came in between the last look and now
        if !AGAIN.load(SeqCst) || READING.swap(true, SeqCst) {
            break;
        }
    });
    if started.is_err() {
        READING.store(false, SeqCst);
    }
}

static READING: AtomicBool = AtomicBool::new(false);
static AGAIN: AtomicBool = AtomicBool::new(false);

/// Captures text, rich text, file drop, color, or DIB image unless marked private or excluded, and puts it in the
/// store. Runs on the clipboard reader thread, never on the bar's (#1201).
unsafe fn read_and_store() {
    let cfg = config::load().clipboard;
    let private = private_formats().iter().any(|&f| f != 0 && IsClipboardFormatAvailable(f) != 0);
    if private {
        return;
    }
    let (source_exe, _exe_path, source_title) = source_process_info();
    if is_process_excluded(&source_exe, &cfg.excluded_processes) {
        return;
    }
    if !open_clipboard_retry(null_mut()) {
        return;
    }

    let [cf_html, cf_rtf] = *extra_formats();
    let has_text = IsClipboardFormatAvailable(CF_UNICODETEXT) != 0;
    let has_hdrop = IsClipboardFormatAvailable(CF_HDROP) != 0;
    let has_dib = IsClipboardFormatAvailable(CF_DIB) != 0;

    let mut text_val = None;
    let mut rich_bytes: Option<(String, Vec<u8>)> = None;
    let mut files_val: Vec<String> = Vec::new();
    let mut dib_val: Option<Vec<u8>> = None;

    if has_hdrop {
        let h = GetClipboardData(CF_HDROP);
        if !h.is_null() {
            let drop = h as HDROP;
            let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            for idx in 0..count.min(64) {
                let len = DragQueryFileW(drop, idx, null_mut(), 0);
                let mut buf = vec![0u16; len as usize + 1];
                DragQueryFileW(drop, idx, buf.as_mut_ptr(), buf.len() as u32);
                files_val.push(String::from_utf16_lossy(&buf[..len as usize]));
            }
        }
    } else if has_text {
        text_val = read_cf_unicode(GetClipboardData(CF_UNICODETEXT));
        if cf_html != 0 && IsClipboardFormatAvailable(cf_html) != 0 {
            if let Some(b) = read_cf_bytes(GetClipboardData(cf_html)) {
                rich_bytes = Some(("html".into(), b));
            }
        } else if cf_rtf != 0 && IsClipboardFormatAvailable(cf_rtf) != 0 {
            if let Some(b) = read_cf_bytes(GetClipboardData(cf_rtf)) {
                rich_bytes = Some(("rtf".into(), b));
            }
        }
    } else if has_dib {
        dib_val = read_cf_bytes(GetClipboardData(CF_DIB));
    }

    CloseClipboard();

    // Handle DIB image encoding off the UI thread so large 4K screenshots never stall topbar
    if let Some(dib) = dib_val {
        let cfg_clone = cfg.clone();
        let exe = source_exe.clone();
        let title = source_title.clone();
        std::thread::spawn(move || {
            let Ok((png_bytes, w, h)) = dib_to_png(&dib) else { return };
            let hash = binstore::sha256_hex(&png_bytes);
            let mut st = store().lock().unwrap();
            let _ = fs::create_dir_all(st.blobs_dir());
            let blob_p = st.blob_path(&hash, "png");
            if !blob_p.exists() {
                let _ = fs::write(&blob_p, &png_bytes);
            }
            let entry = ClipEntry {
                id: 0,
                ts: now_secs(),
                kind: ClipKind::Image,
                text: format!("[Image {w}×{h}]"),
                preview: format!("🖼 {w}×{h} PNG ({} KB)", png_bytes.len().div_ceil(1024)),
                blob_hash: hash,
                rich_hash: String::new(),
                rich_format: String::new(),
                files: Vec::new(),
                color_rgb: None,
                byte_size: png_bytes.len(),
                source_exe: exe,
                source_title: title,
                pinned: false,
                group: 0,
            };
            st.push(entry, cfg_clone.max_items.max(MAX_DEFAULT), cfg_clone.max_blob_mb * 1024 * 1024, cfg_clone.retention_days);
            let _ = st.save(cfg_clone.dpapi_encrypt);
            st.prune_orphan_blobs();
        });
        return;
    }

    let entry = if !files_val.is_empty() {
        let summary = files_val
            .iter()
            .take(3)
            .map(|f| f.rsplit('\\').next().unwrap_or(f))
            .collect::<Vec<_>>()
            .join(", ");
        let preview = if files_val.len() > 3 {
            format!("📁 {} (+{})", summary, files_val.len() - 3)
        } else {
            format!("📁 {summary}")
        };
        Some(ClipEntry {
            id: 0,
            ts: now_secs(),
            kind: ClipKind::FileDrop,
            text: files_val.join("\n"),
            preview,
            blob_hash: String::new(),
            rich_hash: String::new(),
            rich_format: String::new(),
            files: files_val,
            color_rgb: None,
            byte_size: 0,
            source_exe,
            source_title,
            pinned: false,
            group: 0,
        })
    } else if let Some(s) = text_val {
        if s.trim().is_empty() {
            return;
        }
        let color_rgb = detect_color(&s);
        let (kind, rich_hash, rich_format, extra_sz) = if let Some((fmt, bytes)) = rich_bytes {
            let h = binstore::sha256_hex(&bytes);
            let st_dir = default_clip_dir().join("blobs");
            let _ = fs::create_dir_all(&st_dir);
            let p = st_dir.join(format!("{h}.{fmt}"));
            if !p.exists() {
                let _ = fs::write(p, &bytes);
            }
            (ClipKind::RichText, h, fmt, bytes.len())
        } else if color_rgb.is_some() {
            (ClipKind::Color, String::new(), String::new(), 0)
        } else {
            (ClipKind::Text, String::new(), String::new(), 0)
        };
        let preview = label(&s);
        let byte_size = s.len() + extra_sz;
        Some(ClipEntry {
            id: 0,
            ts: now_secs(),
            kind,
            text: s,
            preview,
            blob_hash: String::new(),
            rich_hash,
            rich_format,
            files: Vec::new(),
            color_rgb,
            byte_size,
            source_exe,
            source_title,
            pinned: false,
            group: 0,
        })
    } else {
        None
    };

    if let Some(e) = entry {
        let mut st = store().lock().unwrap();
        st.push(e, cfg.max_items.max(MAX_DEFAULT), cfg.max_blob_mb * 1024 * 1024, cfg.retention_days);
        let _ = st.save(cfg.dpapi_encrypt);
        st.prune_orphan_blobs();
    }
}

unsafe fn dib_to_png(dib: &[u8]) -> Result<(Vec<u8>, i32, i32), String> {
    if dib.len() < 40 {
        return Err("truncated DIB".into());
    }
    let header_sz = u32::from_le_bytes(dib[0..4].try_into().unwrap()) as usize;
    let w = i32::from_le_bytes(dib[4..8].try_into().unwrap());
    let h = i32::from_le_bytes(dib[8..12].try_into().unwrap()).abs();
    let bpp = u16::from_le_bytes(dib[14..16].try_into().unwrap());
    let compression = u32::from_le_bytes(dib[16..20].try_into().unwrap());
    let clr_used = u32::from_le_bytes(dib[32..36].try_into().unwrap()) as usize;
    if header_sz < 40 || dib.len() < header_sz {
        return Err("invalid BITMAPINFOHEADER".into());
    }
    let palette_entries = if clr_used > 0 {
        clr_used
    } else if bpp <= 8 {
        1usize << bpp
    } else if compression == 3 {
        3
    } else {
        0
    };
    let bits_off = header_sz + palette_entries * 4;
    if bits_off > dib.len() {
        return Err("DIB bits offset out of range".into());
    }
    let sdc = GetDC(null_mut());
    let hbmp = CreateDIBitmap(sdc, dib.as_ptr().cast(), CBM_INIT as u32, dib[bits_off..].as_ptr().cast(), dib.as_ptr().cast(), DIB_RGB_COLORS);
    ReleaseDC(null_mut(), sdc);
    if hbmp.is_null() {
        return Err("CreateDIBitmap failed".into());
    }

    let mut gb: *mut GpBitmap = null_mut();
    let ok_bmp = GdipCreateBitmapFromHBITMAP(hbmp, null_mut(), &mut gb);
    if ok_bmp != 0 || gb.is_null() {
        DeleteObject(hbmp);
        return Err("GdipCreateBitmapFromHBITMAP failed".into());
    }
    let tmp = std::env::temp_dir().join(format!("winrust-clip-{}-{}.png", std::process::id(), now_secs()));
    let png_guid = windows_sys::core::GUID { data1: 0x557c_f406, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e] };
    let wpath: Vec<u16> = tmp.to_string_lossy().encode_utf16().chain([0]).collect();
    let saved = GdipSaveImageToFile(gb as *mut GpImage, wpath.as_ptr(), &png_guid, null()) == 0;
    GdipDisposeImage(gb as *mut GpImage);
    DeleteObject(hbmp);
    if !saved {
        let _ = fs::remove_file(&tmp);
        return Err("GdipSaveImageToFile failed".into());
    }
    let bytes = fs::read(&tmp).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&tmp);
    Ok((bytes, w, h))
}

pub(crate) unsafe fn set_text_clipboard(bar: HWND, text: &str) -> bool {
    if !open_clipboard_retry(bar) {
        return false;
    }
    EmptyClipboard();
    let u: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let h = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2);
    if h.is_null() {
        CloseClipboard();
        return false;
    }
    let p = GlobalLock(h) as *mut u16;
    std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
    GlobalUnlock(h);
    let ok = !SetClipboardData(CF_UNICODETEXT, h).is_null();
    if !ok {
        GlobalFree(h);
    }
    CloseClipboard();
    ok
}

unsafe fn put_entry_on_clipboard(bar: HWND, e: &ClipEntry, plain_only: bool, dir: &Path) -> bool {
    if e.kind == ClipKind::Image && !plain_only {
        let p = dir.join("blobs").join(format!("{}.png", e.blob_hash));
        let wpath: Vec<u16> = p.to_string_lossy().encode_utf16().chain([0]).collect();
        let mut gb: *mut GpBitmap = null_mut();
        if GdipCreateBitmapFromFile(wpath.as_ptr(), &mut gb) == 0 && !gb.is_null() {
            let mut hbmp: HBITMAP = null_mut();
            let rc = GdipCreateHBITMAPFromBitmap(gb, &mut hbmp, 0xFF00_0000);
            GdipDisposeImage(gb as *mut GpImage);
            if rc == 0 && !hbmp.is_null() && open_clipboard_retry(bar) {
                EmptyClipboard();
                let ok = !SetClipboardData(2 /* CF_BITMAP */, hbmp as _).is_null();
                CloseClipboard();
                if !ok {
                    DeleteObject(hbmp);
                }
                return ok;
            }
        }
    }
    if !plain_only && e.kind == ClipKind::RichText && !e.rich_hash.is_empty() {
        let p = dir.join("blobs").join(format!("{}.{}", e.rich_hash, e.rich_format));
        if let Ok(raw) = fs::read(&p) {
            if open_clipboard_retry(bar) {
                EmptyClipboard();
                let u: Vec<u16> = e.text.encode_utf16().chain([0]).collect();
                let ht = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2);
                if !ht.is_null() {
                    std::ptr::copy_nonoverlapping(u.as_ptr(), GlobalLock(ht) as *mut u16, u.len());
                    GlobalUnlock(ht);
                    if SetClipboardData(CF_UNICODETEXT, ht).is_null() {
                        GlobalFree(ht);
                    }
                }
                let cf = if e.rich_format == "html" { extra_formats()[0] } else { extra_formats()[1] };
                if cf != 0 {
                    let hr = GlobalAlloc(GMEM_MOVEABLE, raw.len());
                    if !hr.is_null() {
                        std::ptr::copy_nonoverlapping(raw.as_ptr(), GlobalLock(hr) as *mut u8, raw.len());
                        GlobalUnlock(hr);
                        if SetClipboardData(cf, hr).is_null() {
                            GlobalFree(hr);
                        }
                    }
                }
                CloseClipboard();
                return true;
            }
        }
    }
    set_text_clipboard(bar, &e.text)
}

/// One-line label for menus & cards.
pub fn label(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 68 {
        format!("{}…", one.chars().take(68).collect::<String>())
    } else {
        one
    }
}

// =========================================================================
// Fast Theme-Aware Floating Clipboard Panel (Win32 + GDI/GDI+ double-buffered)
// =========================================================================

const PANEL_W: i32 = 430;
const PANEL_H: i32 = 480;
const ROW_H: i32 = 54;
const HDR_H: i32 = 82;
const FTR_H: i32 = 28;
const ID_EDIT: usize = 101;
const ID_INLINE_EDIT: usize = 102;
const WM_CLIP_REBUILD: u32 = WM_APP + 77;

struct ClipUi {
    hwnd: HWND,
    bar: HWND,
    target: HWND,
    edit: HWND,
    inline_edit: Option<(HWND, usize)>,
    query: String,
    tab: ClipTab,
    filtered: Vec<usize>,
    cursor: usize,
    selected: Vec<usize>, // ordered multi-selection (store indices)
    scroll: i32,
    hot: Option<usize>,
    hot_close: Option<usize>,
    tab_rects: Vec<(ClipTab, RECT)>,
    row_rects: Vec<(usize, RECT, RECT)>, // (store_idx, row_rect, close_rect)
    thumbs: HashMap<String, HBITMAP>,
    font_ui: HFONT,
    font_sm: HFONT,
}

thread_local! {
    static UI: RefCell<Option<ClipUi>> = const { RefCell::new(None) };
    static EDIT_PROC: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

unsafe fn mk_font(size: i32, bold: bool) -> HFONT {
    let face = if style::style().mono() { "Consolas" } else { "Segoe UI" };
    CreateFontW(
        size, 0, 0, 0,
        if bold { 600 } else { 400 },
        0, 0, 0, 1, 0, 0, 5, 0,
        wide(face).as_ptr(),
    )
}

unsafe fn load_thumb(path: &Path) -> Option<HBITMAP> {
    let wpath = wide(&path.to_string_lossy());
    let mut gb: *mut GpBitmap = null_mut();
    if GdipCreateBitmapFromFile(wpath.as_ptr(), &mut gb) != 0 || gb.is_null() {
        return None;
    }
    let mut hbmp: HBITMAP = null_mut();
    let rc = GdipCreateHBITMAPFromBitmap(gb, &mut hbmp, 0x0000_0000);
    GdipDisposeImage(gb as *mut GpImage);
    (rc == 0 && !hbmp.is_null()).then_some(hbmp)
}

unsafe fn paste_indices(indices: &[usize], plain: bool) {
    let (hwnd, bar, target) = UI.with_borrow(|u| {
        let Some(ui) = u.as_ref() else { return (null_mut(), null_mut(), null_mut()) };
        (ui.hwnd, ui.bar, ui.target)
    });
    if hwnd.is_null() {
        return;
    }
    let ok = {
        let st = store().lock().unwrap();
        if indices.len() > 1 {
            let merged = st.merge_text(indices, "\r\n");
            !merged.is_empty() && set_text_clipboard(bar, &merged)
        } else if let Some(&i) = indices.first() {
            if let Some(e) = st.items.get(i) {
                put_entry_on_clipboard(bar, e, plain, &st.dir)
            } else {
                false
            }
        } else {
            false
        }
    };
    DestroyWindow(hwnd);
    if ok && !target.is_null() && IsWindow(target) != 0 {
        crate::force_fg(target);
        std::thread::sleep(Duration::from_millis(25));
        crate::keys(&[VK_CONTROL, b'V' as u16]);
    }
}

unsafe fn refresh_list(hw: HWND) {
    let st = store().lock().unwrap();
    UI.with_borrow_mut(|slot| {
        let Some(ui) = slot.as_mut() else { return };
        ui.filtered = st.filter(&ui.query, ui.tab);
        if ui.filtered.is_empty() {
            ui.cursor = 0;
        } else {
            ui.cursor = ui.cursor.min(ui.filtered.len() - 1);
        }
        ui.selected.retain(|idx| ui.filtered.contains(idx));
        let max_scroll = ((ui.filtered.len() as i32 * ROW_H) - (PANEL_H - HDR_H - FTR_H)).max(0);
        ui.scroll = ui.scroll.clamp(0, max_scroll);
        // Preload visible PNG thumbnails lazily
        for &si in ui.filtered.iter().take(16) {
            if let Some(e) = st.items.get(si) {
                if e.kind == ClipKind::Image && !e.blob_hash.is_empty() && !ui.thumbs.contains_key(&e.blob_hash) {
                    if let Some(hb) = load_thumb(&st.blob_path(&e.blob_hash, "png")) {
                        ui.thumbs.insert(e.blob_hash.clone(), hb);
                    }
                }
            }
        }
    });
    InvalidateRect(hw, null(), 0);
}

unsafe extern "system" fn edit_sub(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { edit_sub_body(hw, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hw, msg, wp, lp) })
}

unsafe fn edit_sub_body(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN {
        let vk = wp as u16;
        if vk == VK_ESCAPE {
            PostMessageW(GetParent(hw), WM_CLOSE, 0, 0);
            return 0;
        }
        if vk == VK_RETURN {
            let plain = GetKeyState(VK_SHIFT as i32) < 0;
            let picked = UI.with_borrow(|slot| {
                let ui = slot.as_ref()?;
                if !ui.selected.is_empty() {
                    Some(ui.selected.clone())
                } else {
                    ui.filtered.get(ui.cursor).map(|&idx| vec![idx])
                }
            });
            if let Some(indices) = picked {
                paste_indices(&indices, plain);
            }
            return 0;
        }
        if matches!(vk, VK_UP | VK_DOWN) {
            UI.with_borrow_mut(|slot| {
                if let Some(ui) = slot.as_mut() {
                    if !ui.filtered.is_empty() {
                        if vk == VK_UP {
                            ui.cursor = ui.cursor.saturating_sub(1);
                        } else {
                            ui.cursor = (ui.cursor + 1).min(ui.filtered.len() - 1);
                        }
                        let y = ui.cursor as i32 * ROW_H;
                        let body_h = PANEL_H - HDR_H - FTR_H;
                        if y < ui.scroll {
                            ui.scroll = y;
                        } else if y + ROW_H > ui.scroll + body_h {
                            ui.scroll = y + ROW_H - body_h;
                        }
                    }
                }
            });
            InvalidateRect(GetParent(hw), null(), 0);
            return 0;
        }
        if (GetKeyState(VK_MENU as i32) < 0) && (0x31..=0x39).contains(&(vk as u32)) {
            let pos = (vk as u32 - 0x31) as usize;
            let idx = UI.with_borrow(|slot| slot.as_ref().and_then(|u| u.filtered.get(pos).copied()));
            if let Some(i) = idx {
                paste_indices(&[i], false);
                return 0;
            }
        }
        if vk == VK_F2 {
            start_inline_edit(GetParent(hw));
            return 0;
        }
        if vk == VK_DELETE {
            delete_selected(GetParent(hw));
            return 0;
        }
    }
    let old = EDIT_PROC.get();
    if old != 0 {
        CallWindowProcW(Some(std::mem::transmute(old)), hw, msg, wp, lp)
    } else {
        DefWindowProcW(hw, msg, wp, lp)
    }
}

unsafe fn delete_selected(hw: HWND) {
    let mut to_del = UI.with_borrow(|slot| {
        let Some(ui) = slot.as_ref() else { return Vec::new() };
        if !ui.selected.is_empty() {
            ui.selected.clone()
        } else if let Some(&i) = ui.filtered.get(ui.cursor) {
            vec![i]
        } else {
            Vec::new()
        }
    });
    if to_del.is_empty() {
        return;
    }
    to_del.sort_unstable();
    to_del.dedup();
    {
        let cfg = config::load().clipboard;
        let mut st = store().lock().unwrap();
        for idx in to_del.into_iter().rev() {
            if idx < st.items.len() {
                st.items.remove(idx);
            }
        }
        let _ = st.save(cfg.dpapi_encrypt);
        st.prune_orphan_blobs();
    }
    UI.with_borrow_mut(|slot| {
        if let Some(ui) = slot.as_mut() {
            ui.selected.clear();
        }
    });
    refresh_list(hw);
}

unsafe fn start_inline_edit(hw: HWND) {
    let target_idx = UI.with_borrow(|slot| {
        let ui = slot.as_ref()?;
        ui.filtered.get(ui.cursor).copied()
    });
    let Some(idx) = target_idx else { return };
    let text = {
        let st = store().lock().unwrap();
        let Some(e) = st.items.get(idx) else { return };
        if !matches!(e.kind, ClipKind::Text | ClipKind::RichText | ClipKind::Color) {
            return;
        }
        e.text.clone()
    };
    let ed = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        wide(&text).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_BORDER | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32,
        14,
        HDR_H + 10,
        PANEL_W - 28,
        PANEL_H - HDR_H - FTR_H - 56,
        hw,
        ID_INLINE_EDIT as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    UI.with_borrow_mut(|slot| {
        if let Some(ui) = slot.as_mut() {
            SendMessageW(ed, WM_SETFONT, ui.font_ui as usize, 1);
            ui.inline_edit = Some((ed, idx));
        }
    });
    SetFocus(ed);
}

unsafe fn finish_inline_edit(hw: HWND, save: bool) {
    let info = UI.with_borrow_mut(|slot| slot.as_mut().and_then(|u| u.inline_edit.take()));
    let Some((ed, idx)) = info else { return };
    if save {
        let len = GetWindowTextLengthW(ed);
        let mut buf = vec![0u16; len as usize + 1];
        GetWindowTextW(ed, buf.as_mut_ptr(), buf.len() as i32);
        let new_text = String::from_utf16_lossy(&buf[..len as usize]);
        let cfg = config::load().clipboard;
        let mut st = store().lock().unwrap();
        if let Some(e) = st.items.get_mut(idx) {
            e.text = new_text.clone();
            e.preview = label(&new_text);
            e.color_rgb = detect_color(&new_text);
            if e.color_rgb.is_some() {
                e.kind = ClipKind::Color;
            } else if e.kind == ClipKind::Color {
                e.kind = ClipKind::Text;
            }
            let _ = st.save(cfg.dpapi_encrypt);
        }
    }
    DestroyWindow(ed);
    UI.with_borrow(|slot| {
        if let Some(ui) = slot.as_ref() {
            SetFocus(ui.edit);
        }
    });
    refresh_list(hw);
}

unsafe fn launch_capture_action(arg: &str) {
    let bar_dir = winrust_common::program_files().join("topbar").join("rust-capture.exe");
    let beside = std::env::current_exe().ok().map(|e| e.with_file_name("rust-capture.exe"));
    let exe = if bar_dir.is_file() {
        Some(bar_dir)
    } else {
        beside.filter(|p| p.is_file())
    };
    if let Some(p) = exe {
        let _ = std::process::Command::new(p).arg(arg).spawn();
    }
}

unsafe fn show_item_context_menu(hw: HWND, idx: usize, x: i32, y: i32) {
    let mut pt = POINT { x, y };
    ClientToScreen(hw, &mut pt);
    let (is_pinned, is_img, has_blob, blob_path) = {
        let st = store().lock().unwrap();
        let Some(e) = st.items.get(idx) else { return };
        let bp = if e.kind == ClipKind::Image && !e.blob_hash.is_empty() {
            st.blob_path(&e.blob_hash, "png").to_string_lossy().into_owned()
        } else {
            String::new()
        };
        (e.pinned, e.kind == ClipKind::Image, !bp.is_empty(), bp)
    };
    let m = CreatePopupMenu();
    let add = |id: usize, txt: &str| {
        AppendMenuW(m, MF_STRING, id, wide(txt).as_ptr());
    };
    add(1, t!("Вставить (Enter)", "Paste (Enter)", zh: "粘贴 (Enter)"));
    add(2, t!("Вставить как обычный текст (Shift+Enter)", "Paste as plain text (Shift+Enter)", zh: "纯文本粘贴 (Shift+Enter)"));
    add(3, if is_pinned { t!("Открепить", "Unpin", zh: "取消固定") } else { t!("Закрепить", "Pin", zh: "置顶固定") });
    if !is_img {
        add(4, t!("Редактировать (F2)", "Edit text (F2)", zh: "内联编辑 (F2)"));
    }
    if has_blob {
        add(5, t!("Распознать текст (OCR)", "Extract text (OCR)", zh: "识别图中文字 (OCR)"));
        add(6, t!("Закрепить поверх окон (F3)", "Pin to desktop (F3)", zh: "桌面置顶贴图 (F3)"));
    }
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    add(7, t!("Удалить (Del)", "Delete (Del)", zh: "删除 (Del)"));
    add(8, t!("Очистить незакреплённые", "Clear unpinned", zh: "清空未固定项"));

    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, pt.x, pt.y, 0, hw, null());
    DestroyMenu(m);
    match cmd {
        1 => paste_indices(&[idx], false),
        2 => paste_indices(&[idx], true),
        3 => {
            let cfg = config::load().clipboard;
            let mut st = store().lock().unwrap();
            st.toggle_pin(idx);
            let _ = st.save(cfg.dpapi_encrypt);
            drop(st);
            refresh_list(hw);
        }
        4 => {
            UI.with_borrow_mut(|slot| {
                if let Some(ui) = slot.as_mut() {
                    if let Some(pos) = ui.filtered.iter().position(|&x| x == idx) {
                        ui.cursor = pos;
                    }
                }
            });
            start_inline_edit(hw);
        }
        5 if has_blob => {
            DestroyWindow(hw);
            let bar_dir = winrust_common::program_files().join("topbar").join("rust-capture.exe");
            let beside = std::env::current_exe().ok().map(|e| e.with_file_name("rust-capture.exe"));
            if let Some(exe) = if bar_dir.is_file() { Some(bar_dir) } else { beside.filter(|p| p.is_file()) } {
                let _ = std::process::Command::new(exe).args(["--ocr-file", &blob_path]).spawn();
            }
        }
        6 => {
            let bar = UI.with_borrow(|s| s.as_ref().map(|u| u.bar).unwrap_or(null_mut()));
            let st = store().lock().unwrap();
            if let Some(e) = st.items.get(idx) {
                put_entry_on_clipboard(bar, e, false, &st.dir);
            }
            drop(st);
            DestroyWindow(hw);
            launch_capture_action("--pin-clipboard");
        }
        7 => {
            UI.with_borrow_mut(|slot| {
                if let Some(ui) = slot.as_mut() {
                    ui.selected = vec![idx];
                }
            });
            delete_selected(hw);
        }
        8 => {
            let cfg = config::load().clipboard;
            let mut st = store().lock().unwrap();
            st.clear_unpinned();
            let _ = st.save(cfg.dpapi_encrypt);
            st.prune_orphan_blobs();
            drop(st);
            refresh_list(hw);
        }
        _ => {}
    }
}

/// One text of the frame: the string, its rect, the px of its font (12 = `font_sm`, 15 = `font_ui`) and its color.
type TDraw = (String, RECT, i32, u32);

/// The texts sit centered in their row (tabs, badges, the close '×') or leading with an ellipsis (titles, sublines,
/// the footer hint; the hint lets '&' through as itself, the rows do not).
const CENTER_TEXT: u32 = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
const LEADING_TEXT: u32 = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX;
const HINT_TEXT: u32 = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;

/// A group of the frame's texts as one DirectWrite batch (upstream draws its emoji grid this way): a single
/// BindDC/BeginDraw/EndDraw instead of a GDI DrawTextW per row, and one font face for them all (`draws` carry each
/// row's own size and color). False = DirectWrite is not there: the caller falls back to the old GDI loop.
unsafe fn draw_batch(dc: HDC, bounds: RECT, face: &str, flags: u32, draws: &[TDraw]) -> bool {
    let b: Vec<(&str, RECT, i32, u32)> = draws.iter().map(|(s, r, px, c)| (s.as_str(), *r, *px, *c)).collect();
    winrust_common::dwrite::draw_text_batch(dc, bounds, face, 400, flags, &b)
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
    let fill = |r: &RECT, col: u32| {
        let b = CreateSolidBrush(col);
        FillRect(dc, r, b);
        DeleteObject(b);
    };
    fill(&cr, pal.bg);
    let brd = CreateSolidBrush(pal.line);
    FrameRect(dc, &cr, brd);
    DeleteObject(brd);
    SetBkMode(dc, TRANSPARENT as i32);

    let st = store().lock().unwrap();
    UI.with_borrow_mut(|slot| {
        let Some(ui) = slot.as_mut() else { return };
        ui.tab_rects.clear();
        ui.row_rects.clear();
        let (mut top, mut body_c, mut body_l): (Vec<TDraw>, Vec<TDraw>, Vec<TDraw>) = (Vec::new(), Vec::new(), Vec::new());
        let mut foot: Vec<TDraw> = Vec::new();

        // Title + tabs — every text of the frame is collected into the vectors below and drawn by a few DirectWrite
        // batches at the end (upstream draws its emoji grid this way); the per-row GDI DrawTextW is their fallback
        let tabs = [
            (ClipTab::All, t!("Все", "All", zh: "全部")),
            (ClipTab::Text, t!("Текст", "Text", zh: "文本")),
            (ClipTab::Images, t!("Фото", "Images", zh: "图片")),
            (ClipTab::RichColor, t!("Формат/Цвет", "Rich/Color", zh: "富文本/颜色")),
            (ClipTab::Pinned, t!("Закреп.", "Pinned", zh: "置顶")),
        ];
        let mut tx = 10;
        let tw = (w - 20) / tabs.len() as i32;
        for (tab, label) in tabs {
            let r = RECT { left: tx, top: 46, right: tx + tw - 4, bottom: 74 };
            let active = ui.tab == tab;
            fill(&r, if active { pal.active } else { pal.hover });
            top.push((label.to_string(), r, 12, if active { pal.accent } else { pal.dim }));
            ui.tab_rects.push((tab, r));
            tx += tw;
        }

        // Scrollable list body
        let body_top = HDR_H;
        let body_bot = h - FTR_H;
        let clip_rgn = CreateRectRgn(4, body_top, w - 4, body_bot);
        SelectClipRgn(dc, clip_rgn);

        if ui.filtered.is_empty() {
            let er = RECT { left: 20, top: body_top + 40, right: w - 20, bottom: body_top + 90 };
            top.push((t!("История буфера обмена пуста", "Clipboard history is empty", zh: "剪贴板历史为空").to_string(), er, 15, pal.dim));
        } else {
            let mut uia_rows: Vec<(usize, String, RECT)> = Vec::new();
            for (pos, &si) in ui.filtered.iter().enumerate() {
                let y = body_top + pos as i32 * ROW_H - ui.scroll;
                if y + ROW_H < body_top || y > body_bot {
                    continue;
                }
                let Some(e) = st.items.get(si) else { continue };
                let r = RECT { left: 10, top: y + 2, right: w - 10, bottom: y + ROW_H - 2 };
                let is_cur = pos == ui.cursor;
                let sel_ord = ui.selected.iter().position(|&x| x == si);
                let is_hot = ui.hot == Some(pos);
                let bg = if sel_ord.is_some() || is_cur {
                    pal.active
                } else if is_hot {
                    pal.hover
                } else {
                    pal.bg
                };
                fill(&r, bg);
                if is_cur {
                    let ab = CreateSolidBrush(pal.accent);
                    let bar_r = RECT { left: r.left, top: r.top + 6, right: r.left + 3, bottom: r.bottom - 6 };
                    FillRect(dc, &bar_r, ab);
                    DeleteObject(ab);
                }

                // Left visual badge: order badge, Alt+N shortcut, color swatch, or image thumb
                let mut text_left = r.left + 12;
                if let Some(ord) = sel_ord {
                    body_c.push((format!("[{}]", ord + 1), RECT { left: r.left + 8, top: r.top + 8, right: r.left + 28, bottom: r.bottom - 8 }, 12, pal.accent));
                    text_left = r.left + 32;
                } else if pos < 9 {
                    body_c.push((format!("{}", pos + 1), RECT { left: r.left + 6, top: r.top + 4, right: r.left + 22, bottom: r.bottom - 4 }, 12, pal.dim));
                    text_left = r.left + 24;
                }

                if let Some(col) = e.color_rgb {
                    let sw = RECT { left: text_left, top: r.top + 11, right: text_left + 26, bottom: r.bottom - 11 };
                    fill(&sw, col);
                    FrameRect(dc, &sw, brd);
                    text_left += 34;
                } else if e.kind == ClipKind::Image {
                    if let Some(&hb) = ui.thumbs.get(&e.blob_hash) {
                        let mem = CreateCompatibleDC(dc);
                        let ob = SelectObject(mem, hb as _);
                        let mut bm: BITMAP = std::mem::zeroed();
                        GetObjectW(hb as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut _);
                        SetStretchBltMode(dc, HALFTONE);
                        StretchBlt(dc, text_left, r.top + 6, 46, ROW_H - 16, mem, 0, 0, bm.bmWidth.max(1), bm.bmHeight.max(1), SRCCOPY);
                        SelectObject(mem, ob);
                        DeleteDC(mem);
                        text_left += 54;
                    }
                }

                // Main text + metadata subline
                let tr = RECT { left: text_left, top: r.top + 6, right: r.right - 34, bottom: r.top + 28 };
                let title = if e.pinned { format!("📌 {}", e.preview) } else { e.preview.clone() };
                body_l.push((title, tr, 15, pal.text));
                let sub = if e.source_exe.is_empty() {
                    format!("{} B", e.byte_size)
                } else {
                    format!("{} · {} B", e.source_exe, e.byte_size)
                };
                let sr = RECT { left: text_left, top: r.top + 28, right: r.right - 34, bottom: r.bottom - 4 };
                body_l.push((sub, sr, 12, pal.dim));

                // Hover delete '×' button
                let cr_btn = RECT { left: r.right - 28, top: r.top + 11, right: r.right - 6, bottom: r.bottom - 11 };
                if is_hot || ui.hot_close == Some(pos) {
                    body_c.push(("×".to_string(), cr_btn, 12, if ui.hot_close == Some(pos) { pal.accent } else { pal.dim }));
                }
                ui.row_rects.push((si, r, cr_btn));
                uia_rows.push((si, e.preview.clone(), r));
            }

            // The rows as UIA regions (screen px): Narrator reads each entry and Invoke pastes it
            let mut org = POINT { x: 0, y: 0 };
            if ClientToScreen(hw, &mut org) != 0 {
                let regions = uia_rows
                    .iter()
                    .map(|(si, name, r)| winrust_common::uia::Region {
                        id: *si as i32,
                        name: name.chars().take(120).collect(),
                        rect: ((org.x + r.left) as f64, (org.y + r.top) as f64, (r.right - r.left) as f64, (r.bottom - r.top) as f64),
                    })
                    .collect();
                winrust_common::uia::set_regions(hw, regions);
            }
        }
        SelectClipRgn(dc, null_mut());
        DeleteObject(clip_rgn);

        // Footer hints
        let fr = RECT { left: 12, top: h - FTR_H, right: w - 12, bottom: h - 2 };
        foot.push((t!(
            "Enter вставка · Shift+Enter текст · Alt+1..9 · Ctrl+клик объединить · F2 правка",
            "Enter paste · Shift+Enter plain · Alt+1..9 · Ctrl+click merge · F2 edit",
            zh: "Enter 粘贴 · Shift+Enter 纯文本 · Alt+1..9 瞬贴 · Ctrl 多选合并 · F2 编辑"
        ).to_string(), fr, 12, pal.dim));

        // The collected texts, one DirectWrite batch per flag group and clip area (upstream draws its emoji grid this
        // way): a single BindDC/BeginDraw/EndDraw each instead of a GDI DrawTextW per row. The body batches keep the
        // list's clip (a half-visible row must not paint over the footer); the old GDI loop is the fallback.
        let face = if style::style().mono() { "Consolas" } else { "Segoe UI" };
        let body = RECT { left: 4, top: body_top, right: w - 4, bottom: body_bot };
        let groups: [(RECT, u32, &Vec<TDraw>); 4] = [
            (cr, CENTER_TEXT, &top),
            (body, CENTER_TEXT, &body_c),
            (body, LEADING_TEXT, &body_l),
            (RECT { left: 12, top: h - FTR_H, right: w - 12, bottom: h - 2 }, HINT_TEXT, &foot),
        ];
        for (bounds, flags, draws) in groups {
            if draw_batch(dc, bounds, face, flags, draws) {
                continue;
            }
            for (s, r, px, c) in draws {
                SelectObject(dc, if *px == 15 { ui.font_ui } else { ui.font_sm } as _);
                SetTextColor(dc, *c);
                let mut rr = *r;
                let mut wt = wide(s);
                DrawTextW(dc, wt.as_mut_ptr(), -1, &mut rr, flags);
            }
        }
    });

    BitBlt(wdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hw, &ps);
}

unsafe extern "system" fn wnd_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { wnd_body(hw, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hw, msg, wp, lp) })
}

unsafe fn wnd_body(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hw);
            0
        }
        WM_ACTIVATE if (wp & 0xFFFF) == 0 => {
            // Close when focus leaves (unless opening our own context menu or inline edit)
            let editing = UI.with_borrow(|s| s.as_ref().is_some_and(|u| u.inline_edit.is_some()));
            if !editing {
                PostMessageW(hw, WM_CLOSE, 0, 0);
            }
            0
        }
        WM_COMMAND if (wp & 0xFFFF) == ID_EDIT && ((wp >> 16) & 0xFFFF) == EN_CHANGE as usize => {
            let len = GetWindowTextLengthW(lp as HWND);
            let mut buf = vec![0u16; len as usize + 1];
            GetWindowTextW(lp as HWND, buf.as_mut_ptr(), buf.len() as i32);
            let q = String::from_utf16_lossy(&buf[..len as usize]);
            UI.with_borrow_mut(|s| {
                if let Some(u) = s.as_mut() {
                    u.query = q;
                    u.scroll = 0;
                    u.cursor = 0;
                }
            });
            refresh_list(hw);
            0
        }
        WM_CTLCOLOREDIT => {
            let pal = style::pal();
            SetTextColor(wp as HDC, pal.text);
            SetBkColor(wp as HDC, pal.hover);
            static BR: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
            let old = BR.swap(CreateSolidBrush(pal.hover) as isize, std::sync::atomic::Ordering::Relaxed);
            if old != 0 {
                DeleteObject(old as _);
            }
            BR.load(std::sync::atomic::Ordering::Relaxed)
        }
        winrust_common::touch::WM_GESTURENOTIFY => {
            winrust_common::touch::allow_vertical_pan(hw);
            DefWindowProcW(hw, msg, wp, lp)
        }
        winrust_common::touch::WM_GESTURE => {
            if let Some(dy) = winrust_common::touch::vertical_pan(hw, lp) {
                if dy != 0 {
                    UI.with_borrow_mut(|s| {
                        if let Some(u) = s.as_mut() {
                            let max_scroll = ((u.filtered.len() as i32 * ROW_H) - (PANEL_H - HDR_H - FTR_H)).max(0);
                            u.scroll = (u.scroll + dy).clamp(0, max_scroll);
                        }
                    });
                    InvalidateRect(hw, null(), 0);
                }
                0
            } else {
                DefWindowProcW(hw, msg, wp, lp)
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            UI.with_borrow_mut(|s| {
                if let Some(u) = s.as_mut() {
                    let max_scroll = ((u.filtered.len() as i32 * ROW_H) - (PANEL_H - HDR_H - FTR_H)).max(0);
                    u.scroll = (u.scroll - delta / 2).clamp(0, max_scroll);
                }
            });
            InvalidateRect(hw, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp as i16) as i32, ((lp >> 16) as i16) as i32);
            let pt = POINT { x, y };
            let mut changed = false;
            UI.with_borrow_mut(|s| {
                if let Some(u) = s.as_mut() {
                    let new_hot = u.row_rects.iter().position(|(_, r, _)| PtInRect(r, pt) != 0);
                    let new_close = u.row_rects.iter().position(|(_, _, cr)| PtInRect(cr, pt) != 0);
                    if new_hot != u.hot || new_close != u.hot_close {
                        u.hot = new_hot;
                        u.hot_close = new_close;
                        changed = true;
                    }
                }
            });
            if changed {
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp as i16) as i32, ((lp >> 16) as i16) as i32);
            let pt = POINT { x, y };
            let tab_hit = UI.with_borrow(|s| s.as_ref().and_then(|u| u.tab_rects.iter().find(|(_, r)| PtInRect(r, pt) != 0).map(|(t, _)| *t)));
            if let Some(t) = tab_hit {
                UI.with_borrow_mut(|s| {
                    if let Some(u) = s.as_mut() {
                        u.tab = t;
                        u.scroll = 0;
                        u.cursor = 0;
                    }
                });
                refresh_list(hw);
                return 0;
            }
            let close_hit = UI.with_borrow(|s| s.as_ref().and_then(|u| u.row_rects.iter().find(|(_, _, cr)| PtInRect(cr, pt) != 0).map(|(si, _, _)| *si)));
            if let Some(si) = close_hit {
                UI.with_borrow_mut(|s| {
                    if let Some(u) = s.as_mut() {
                        u.selected = vec![si];
                    }
                });
                delete_selected(hw);
                return 0;
            }
            let row_hit = UI.with_borrow(|s| {
                s.as_ref().and_then(|u| {
                    u.row_rects.iter().enumerate().find(|(_, (_, r, _))| PtInRect(r, pt) != 0).map(|(vis_pos, (si, _, _))| (vis_pos, *si))
                })
            });
            if let Some((vis_pos, si)) = row_hit {
                let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                let shift = GetKeyState(VK_SHIFT as i32) < 0;
                if ctrl {
                    UI.with_borrow_mut(|s| {
                        if let Some(u) = s.as_mut() {
                            if let Some(p) = u.selected.iter().position(|&k| k == si) {
                                u.selected.remove(p);
                            } else {
                                u.selected.push(si);
                            }
                            u.cursor = u.filtered.iter().position(|&k| k == si).unwrap_or(vis_pos);
                        }
                    });
                    InvalidateRect(hw, null(), 0);
                } else if shift {
                    let cfg = config::load().clipboard;
                    let mut st = store().lock().unwrap();
                    st.toggle_pin(si);
                    let _ = st.save(cfg.dpapi_encrypt);
                    drop(st);
                    refresh_list(hw);
                } else {
                    paste_indices(&[si], false);
                }
            }
            0
        }
        WM_RBUTTONUP => {
            let (x, y) = ((lp as i16) as i32, ((lp >> 16) as i16) as i32);
            let pt = POINT { x, y };
            let row_hit = UI.with_borrow(|s| s.as_ref().and_then(|u| u.row_rects.iter().find(|(_, r, _)| PtInRect(r, pt) != 0).map(|(si, _, _)| *si)));
            if let Some(si) = row_hit {
                show_item_context_menu(hw, si, x, y);
            }
            0
        }
        WM_KEYDOWN if wp as u16 == VK_ESCAPE => {
            let inline = UI.with_borrow(|s| s.as_ref().is_some_and(|u| u.inline_edit.is_some()));
            if inline {
                finish_inline_edit(hw, false);
            } else {
                DestroyWindow(hw);
            }
            0
        }
        WM_KEYDOWN if wp as u16 == VK_RETURN => {
            let inline = UI.with_borrow(|s| s.as_ref().is_some_and(|u| u.inline_edit.is_some()));
            if inline && GetKeyState(VK_CONTROL as i32) < 0 {
                finish_inline_edit(hw, true);
            }
            0
        }
        WM_CLIP_REBUILD => {
            refresh_list(hw);
            0
        }
        m if m == winrust_common::uia::invoke_msg() => {
            // a UIA Invoke on a history row: the same paste a mouse click would run
            paste_indices(&[wp], false);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hw);
            0
        }
        WM_DESTROY => {
            winrust_common::uia::detach(hw);
            UI.with_borrow_mut(|slot| {
                if let Some(u) = slot.take() {
                    for (_, hb) in u.thumbs {
                        DeleteObject(hb as _);
                    }
                    DeleteObject(u.font_ui as _);
                    DeleteObject(u.font_sm as _);
                }
            });
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

/// Opens (or toggles closed) the themed persistent clipboard history panel near `cx` / cursor.
pub unsafe fn show(bar: HWND, cx: i32) {
    let existing = UI.with_borrow(|s| s.as_ref().map(|u| u.hwnd));
    if let Some(hw) = existing {
        if IsWindow(hw) != 0 {
            DestroyWindow(hw);
            return;
        }
    }

    let target = GetForegroundWindow();
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(mon, &mut mi);
    let work = mi.rcWork;
    let x = if cx > 0 {
        (cx - PANEL_W / 2).clamp(work.left + 8, (work.right - PANEL_W - 8).max(work.left))
    } else {
        (pt.x - PANEL_W / 2).clamp(work.left + 8, (work.right - PANEL_W - 8).max(work.left))
    };
    let y = if pt.y - PANEL_H - 12 >= work.top {
        pt.y - PANEL_H - 12
    } else {
        (work.bottom - PANEL_H - 12).max(work.top + 8)
    };

    let hi = GetModuleHandleW(null());
    let cls = wide("WinRustClipHist");
    static REG: OnceLock<()> = OnceLock::new();
    REG.get_or_init(|| {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = hi;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.lpszClassName = cls.as_ptr();
        RegisterClassW(&wc);
    });

    let hw = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        cls.as_ptr(),
        wide("WinRust Clipboard").as_ptr(),
        WS_POPUP,
        x, y, PANEL_W, PANEL_H,
        bar, null_mut(), hi, null(),
    );
    winrust_common::uia::attach_tree(hw, "WinRust Clipboard History");
    if hw.is_null() {
        return;
    }
    let corner: u32 = if style::style().square() { 1 } else { 2 };
    let _ = DwmSetWindowAttribute(hw, 33 /* DWMWA_WINDOW_CORNER_PREFERENCE */, &corner as *const _ as *const _, 4);

    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        wide("").as_ptr(),
        WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
        14, 12, PANEL_W - 28, 26,
        hw, ID_EDIT as HMENU, hi, null(),
    );
    let font_ui = mk_font(-15, false);
    let font_sm = mk_font(-12, false);
    SendMessageW(edit, WM_SETFONT, font_ui as usize, 1);
    let cue = wide(t!("Поиск в буфере (текст / пиньинь)…", "Search clipboard (text / pinyin)…", zh: "搜索剪贴板（关键词 / 拼音首字母）…"));
    SendMessageW(edit, 0x1501 /* EM_SETCUEBANNER */, 1, cue.as_ptr() as isize);
    let old = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_sub as *const () as isize);
    EDIT_PROC.set(old);

    UI.with_borrow_mut(|slot| {
        *slot = Some(ClipUi {
            hwnd: hw,
            bar,
            target,
            edit,
            inline_edit: None,
            query: String::new(),
            tab: ClipTab::All,
            filtered: Vec::new(),
            cursor: 0,
            selected: Vec::new(),
            scroll: 0,
            hot: None,
            hot_close: None,
            tab_rects: Vec::new(),
            row_rects: Vec::new(),
            thumbs: HashMap::new(),
            font_ui,
            font_sm,
        });
    });

    refresh_list(hw);
    ShowWindow(hw, SW_SHOW);
    crate::force_fg(hw);
    SetFocus(edit);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_persists_dedupes_evicts_and_merges() {
        let dir = std::env::temp_dir().join(format!("winrust-clipstore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut st = ClipStore::new(dir.clone());
        for s in ["alpha", "beta", "alpha", " ", "gamma"] {
            st.push(ClipEntry::text_only(s.into()), 25, 10 << 20, 30);
        }
        let texts: Vec<&str> = st.items.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, ["gamma", "alpha", "beta"]);

        // Pin first item ("gamma") and verify it survives eviction
        st.toggle_pin(0);
        for i in 0..30 {
            st.push(ClipEntry::text_only(format!("item-{i}")), 25, 10 << 20, 30);
        }
        assert!(st.items[0].pinned && st.items[0].text == "gamma");
        assert_eq!(st.items.iter().filter(|e| !e.pinned).count(), 25);

        // Save and reload from checked binary store
        st.save(false).unwrap();
        let loaded = ClipStore::load_from(dir.clone());
        assert_eq!(loaded.items.len(), st.items.len());
        assert_eq!(loaded.items[0].text, "gamma");

        // Ordered merge paste
        let merged = loaded.merge_text(&[2, 0], "\n");
        assert!(merged.ends_with("\ngamma"));

        // Pinyin + color detection
        let mut st2 = ClipStore::new(dir.clone());
        st2.push(ClipEntry::text_only("微信聊天记录".into()), 25, 10 << 20, 30);
        st2.push(ClipEntry::text_only("#FF8800".into()), 25, 10 << 20, 30);
        assert_eq!(st2.filter("wx", ClipTab::All).len(), 1);
        assert_eq!(st2.filter("", ClipTab::RichColor).len(), 1);
        assert_eq!(detect_color("#FF8800"), Some(0x0000_88FF));
        assert_eq!(detect_color("rgb(10, 20, 30)"), Some(0x001E_140A));

        assert!(is_process_excluded("KeePassXC.exe", &["keepassxc.exe".into()]));
        assert!(!is_process_excluded("notepad.exe", &["keepassxc.exe".into()]));
        let _ = fs::remove_dir_all(&dir);
    }
}
