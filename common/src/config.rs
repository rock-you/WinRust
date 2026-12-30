//! Unified WinRust Productivity Suite configuration (`%LOCALAPPDATA%\WinRust\config.json`),
//! atomic persistence with `.bak` recovery, hot-reload broadcast, and real-time hotkey conflict detection.
use crate::binstore;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN},
    WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, RegisterWindowMessageW},
};

pub const SCHEMA_VERSION: u32 = 1;

static CFG_MSG: OnceLock<u32> = OnceLock::new();
static CACHE: OnceLock<Mutex<(u64, Config)>> = OnceLock::new();
static LAST_CHECK_MS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub schema_version: u32,
    pub hotkeys: HotkeysConfig,
    pub clipboard: ClipboardConfig,
    pub capture: CaptureConfig,
    pub search: SearchConfig,
    pub text_expander: TextExpanderConfig,
    pub quicklook: QuickLookConfig,
    pub file_locksmith: FileLocksmithConfig,
    pub dialog_assistant: DialogAssistantConfig,
    pub window_kit: WindowKitConfig,
    pub input: InputConfig,
    pub presentation: PresentationConfig,
    pub backup: BackupConfig,
    pub butler: ButlerConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            hotkeys: HotkeysConfig::default(),
            clipboard: ClipboardConfig::default(),
            capture: CaptureConfig::default(),
            search: SearchConfig::default(),
            text_expander: TextExpanderConfig::default(),
            quicklook: QuickLookConfig::default(),
            file_locksmith: FileLocksmithConfig::default(),
            dialog_assistant: DialogAssistantConfig::default(),
            window_kit: WindowKitConfig::default(),
            input: InputConfig::default(),
            presentation: PresentationConfig::default(),
            backup: BackupConfig::default(),
            butler: ButlerConfig::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HotkeysConfig {
    pub takeover_win_v_in_express: bool,
    pub takeover_win_shift_s_in_express: bool,
    pub clipboard_open: String,
    pub capture_region: String,
    pub capture_repeat: String,
    pub capture_record: String,
    pub pin_clipboard: String,
    pub search_open: String,
    pub open_terminal: String,
    pub same_app_switch: String,
    pub tile_windows: String,
    pub taskmgr_restore: String,
    pub dialog_jump: String,
    pub remote_unstuck: String,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            takeover_win_v_in_express: false,
            takeover_win_shift_s_in_express: false,
            clipboard_open: "Alt+V".into(),
            capture_region: "F1".into(),
            capture_repeat: "Shift+F1".into(),
            capture_record: "Ctrl+Alt+R".into(),
            pin_clipboard: "F3".into(),
            search_open: "Alt+Space".into(),
            open_terminal: "Win+T".into(),
            same_app_switch: "Alt+`".into(),
            tile_windows: "Ctrl+Alt+T".into(),
            taskmgr_restore: "Ctrl+Shift+Alt+T".into(),
            dialog_jump: "Ctrl+G".into(),
            remote_unstuck: "Ctrl+Alt+Backspace".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ClipboardConfig {
    pub enabled: bool,
    pub max_items: usize,
    pub max_blob_mb: usize,
    pub retention_days: u32,
    pub dpapi_encrypt: bool,
    pub excluded_processes: Vec<String>,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_items: 1000,
            max_blob_mb: 200,
            retention_days: 30,
            dpapi_encrypt: false,
            excluded_processes: vec![
                "keepass.exe".into(),
                "keepassxc.exe".into(),
                "1password.exe".into(),
                "bitwarden.exe".into(),
            ],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TranslateConfig {
    pub enabled: bool,
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
    pub target_lang: String,
}

impl Default for TranslateConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "ollama".into(),
            endpoint: "http://127.0.0.1:11434/api/chat".into(),
            model: "qwen2.5:7b".into(),
            api_key: String::new(),
            target_lang: "zh-CN".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CaptureConfig {
    pub enabled: bool,
    pub auto_copy: bool,
    pub auto_save: bool,
    pub save_dir: String,
    pub pin_cold_compress_sec: u32,
    pub ocr_backend: String,
    pub ocr_model_dir: String,
    pub saved_regions: Vec<[i32; 4]>,
    pub record_seconds: u32,
    pub translate: TranslateConfig,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_copy: true,
            auto_save: false,
            save_dir: String::new(),
            pin_cold_compress_sec: 30,
            record_seconds: 10,
            ocr_backend: "winrt".into(),
            ocr_model_dir: String::new(),
            saved_regions: Vec::new(),
            translate: TranslateConfig::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SearchConfig {
    pub memory_tier: String, // "fast" | "balanced" | "sleep"
    pub idle_trim_sec: u64,
    pub idle_sleep_sec: u64,
    pub enable_bookmarks: bool,
    pub enable_pinyin: bool,
    pub content_max_file_mb: usize,
    pub mcp_enabled: bool,
    pub mcp_deny_globs: Vec<String>,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            memory_tier: "balanced".into(),
            idle_trim_sec: 120,
            idle_sleep_sec: 300,
            enable_bookmarks: true,
            enable_pinyin: true,
            content_max_file_mb: 16,
            mcp_enabled: false,
            mcp_deny_globs: vec![
                "**/.ssh/**".into(),
                "**/.env*".into(),
                "**/.aws/**".into(),
                "**/.gnupg/**".into(),
                "**/Login Data*".into(),
            ],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SnippetRule {
    pub id: String,
    pub trigger: String,
    pub expansion: String,
    pub immediate: bool,
    pub keep_delimiter: bool,
    pub enabled: bool,
}

impl Default for SnippetRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            trigger: String::new(),
            expansion: String::new(),
            immediate: false,
            keep_delimiter: false,
            enabled: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TextExpanderConfig {
    pub enabled: bool,
    pub pause_in_password_managers: bool,
    pub cjk_width_compat: bool,
    pub snippets: Vec<SnippetRule>,
}

impl Default for TextExpanderConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            pause_in_password_managers: true,
            cjk_width_compat: true,
            snippets: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct QuickLookConfig {
    pub enabled: bool,
    pub hook_native_explorer: bool,
    pub autoplay_media: bool,
}

impl Default for QuickLookConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hook_native_explorer: true,
            autoplay_media: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FileLocksmithConfig {
    pub enabled: bool,
    pub register_explorer_context_menu: bool,
}

impl Default for FileLocksmithConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            register_explorer_context_menu: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DialogAssistantConfig {
    pub enabled: bool,
    pub recent_dirs: Vec<String>,
}

impl Default for DialogAssistantConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            recent_dirs: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SnapZoneRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Default for SnapZoneRect {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, w: 0.5, h: 1.0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SnapLayout {
    pub name: String,
    pub zones: Vec<SnapZoneRect>,
}

impl Default for SnapLayout {
    fn default() -> Self {
        Self {
            name: "Split 50/50".into(),
            zones: vec![
                SnapZoneRect { x: 0.0, y: 0.0, w: 0.5, h: 1.0 },
                SnapZoneRect { x: 0.5, y: 0.0, w: 0.5, h: 1.0 },
            ],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WorkspaceWindow {
    pub exe: String,
    pub args: String,
    pub workdir: String,
    pub rect: [i32; 4],
    pub maximized: bool,
}

impl Default for WorkspaceWindow {
    fn default() -> Self {
        Self {
            exe: String::new(),
            args: String::new(),
            workdir: String::new(),
            rect: [100, 100, 1000, 700],
            maximized: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WorkspaceSnapshot {
    pub name: String,
    pub windows: Vec<WorkspaceWindow>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WindowKitConfig {
    pub enhanced_alt_tab: bool,
    pub same_app_alt_tilde: bool,
    pub snap_zones_enabled: bool,
    pub snap_trigger_modifier: String,
    pub active_layout: usize,
    pub workspaces_enabled: bool,
    pub focus_border_enabled: bool,
    pub layouts: Vec<SnapLayout>,
    pub workspaces: Vec<WorkspaceSnapshot>,
}

impl Default for WindowKitConfig {
    fn default() -> Self {
        Self {
            enhanced_alt_tab: true,
            same_app_alt_tilde: true,
            snap_zones_enabled: true,
            snap_trigger_modifier: "Shift".into(),
            active_layout: 0,
            workspaces_enabled: true,
            focus_border_enabled: false,
            layouts: default_snap_layouts(),
            workspaces: Vec::new(),
        }
    }
}

pub fn default_snap_layouts() -> Vec<SnapLayout> {
    vec![
        SnapLayout {
            name: "2 Columns (50/50)".into(),
            zones: vec![
                SnapZoneRect { x: 0.0, y: 0.0, w: 0.5, h: 1.0 },
                SnapZoneRect { x: 0.5, y: 0.0, w: 0.5, h: 1.0 },
            ],
        },
        SnapLayout {
            name: "3 Columns (25/50/25)".into(),
            zones: vec![
                SnapZoneRect { x: 0.0, y: 0.0, w: 0.25, h: 1.0 },
                SnapZoneRect { x: 0.25, y: 0.0, w: 0.5, h: 1.0 },
                SnapZoneRect { x: 0.75, y: 0.0, w: 0.25, h: 1.0 },
            ],
        },
        SnapLayout {
            name: "Priority Grid".into(),
            zones: vec![
                SnapZoneRect { x: 0.0, y: 0.0, w: 0.6, h: 1.0 },
                SnapZoneRect { x: 0.6, y: 0.0, w: 0.4, h: 0.5 },
                SnapZoneRect { x: 0.6, y: 0.5, w: 0.4, h: 0.5 },
            ],
        },
        SnapLayout {
            name: "Quadrants".into(),
            zones: vec![
                SnapZoneRect { x: 0.0, y: 0.0, w: 0.5, h: 0.5 },
                SnapZoneRect { x: 0.5, y: 0.0, w: 0.5, h: 0.5 },
                SnapZoneRect { x: 0.0, y: 0.5, w: 0.5, h: 0.5 },
                SnapZoneRect { x: 0.5, y: 0.5, w: 0.5, h: 0.5 },
            ],
        },
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GestureRule {
    pub pattern: String, // e.g. "L", "R", "DR", "UD"
    pub action: String,  // "back" | "forward" | "close_tab" | "close_window" | "minimize" | "maximize" | "rhai:<mod>" | "cmd:<line>"
    pub label: String,
    pub enabled: bool,
}

impl Default for GestureRule {
    fn default() -> Self {
        Self { pattern: String::new(), action: String::new(), label: String::new(), enabled: true }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct KeyRemapRule {
    pub from: String,
    pub to: String, // key chord or "launch:<exe>|<args>"
    pub app_filter: String, // "" = global, else exe name e.g. "code.exe"
    pub enabled: bool,
}

impl Default for KeyRemapRule {
    fn default() -> Self {
        Self { from: String::new(), to: String::new(), app_filter: String::new(), enabled: true }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct InputConfig {
    pub remote_desktop_guard: bool,
    pub remote_processes: Vec<String>,
    pub mouse_gestures_enabled: bool,
    pub edge_wheel_volume: bool,
    pub edge_wheel_brightness: bool,
    pub gesture_bypass_processes: Vec<String>,
    pub gestures: Vec<GestureRule>,
    pub keyboard_remapper_enabled: bool,
    pub capslock_ijkl_layer: bool,
    pub remaps: Vec<KeyRemapRule>,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            remote_desktop_guard: true,
            remote_processes: vec![
                "mstsc.exe".into(),
                "rustdesk.exe".into(),
                "todesk.exe".into(),
                "parsecd.exe".into(),
                "moonlight.exe".into(),
            ],
            mouse_gestures_enabled: false,
            edge_wheel_volume: true,
            edge_wheel_brightness: false,
            gesture_bypass_processes: vec![
                "blender.exe".into(),
                "acad.exe".into(),
                "sldworks.exe".into(),
                "photoshop.exe".into(),
                "maya.exe".into(),
                "houdini.exe".into(),
                "zbrush.exe".into(),
            ],
            gestures: vec![
                GestureRule { pattern: "L".into(), action: "back".into(), label: "Browser / Explorer Back".into(), enabled: true },
                GestureRule { pattern: "R".into(), action: "forward".into(), label: "Forward".into(), enabled: true },
                GestureRule { pattern: "DR".into(), action: "close_tab".into(), label: "Close Tab".into(), enabled: true },
                GestureRule { pattern: "D".into(), action: "minimize".into(), label: "Minimize Window".into(), enabled: true },
                GestureRule { pattern: "U".into(), action: "maximize".into(), label: "Maximize / Restore".into(), enabled: true },
            ],
            keyboard_remapper_enabled: false,
            capslock_ijkl_layer: false,
            remaps: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PresentationConfig {
    pub spotlight_enabled: bool,
    pub spotlight_radius: u32,
    pub spotlight_zoom: f32,
    pub spotlight_dim_alpha: u8,
    pub keycast_enabled: bool,
    pub keycast_duration_ms: u32,
    pub keycast_modifiers_only: bool,
}

impl Default for PresentationConfig {
    fn default() -> Self {
        Self {
            spotlight_enabled: false,
            spotlight_radius: 160,
            spotlight_zoom: 2.0,
            spotlight_dim_alpha: 165,
            keycast_enabled: false,
            keycast_duration_ms: 1400,
            keycast_modifiers_only: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BackupConfig {
    pub provider: String, // "none" | "sync_folder"
    pub sync_dir: String,
    pub encrypted: bool,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            provider: "none".into(),
            sync_dir: String::new(),
            encrypted: true,
        }
    }
}

/// `rs-butler`, the resident assistant: what it does by itself, and which OpenAI-compatible endpoint answers its questions.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ButlerConfig {
    /// The resident process watches and acts; off = it exits at once (`--once`, `--status` and `--doctor` still work).
    pub enabled: bool,
    /// An OpenAI-compatible `chat/completions` URL. The fork's default is a llama-server on this machine.
    pub endpoint: String,
    /// Sent as `model`; empty = the first model the server lists.
    pub model: String,
    /// `Authorization: Bearer`: this text, or the first line of `api_key_file` when that is set.
    pub api_key: String,
    pub api_key_file: String,
    /// Warnings and alarms as toasts (the ledger is kept either way; "Do not disturb" wins over this).
    pub toast: bool,
    /// What a finding is sent to the model for: `off` = nothing, `warn` = warnings and alarms, `all` = information too.
    pub ask_ai: String,
    /// When the butler runs the disk cleaner's safe items by itself: `off`, `lowdisk` (a drive under its warning line), `always` (daily).
    pub auto_clean: String,
    /// A drive warns under this share of its size, and is critical under the next line's.
    pub disk_warn_pct: u8,
    pub disk_crit_pct: u8,
    /// ... and under this many free megabytes it warns whatever its size.
    pub disk_min_free_mb: u32,
    /// Memory in use, per cent, that counts as high.
    pub mem_warn_pct: u8,
    /// CPU busy, per cent, that counts as busy when it holds for ten minutes.
    pub cpu_warn_pct: u8,
}

impl Default for ButlerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            endpoint: "http://127.0.0.1:8080/v1/chat/completions".into(),
            model: String::new(),
            api_key: String::new(),
            api_key_file: String::new(),
            toast: true,
            ask_ai: "warn".into(),
            auto_clean: "lowdisk".into(),
            disk_warn_pct: 10,
            disk_crit_pct: 5,
            disk_min_free_mb: 10_240,
            mem_warn_pct: 90,
            cpu_warn_pct: 90,
        }
    }
}

/// Returns `%LOCALAPPDATA%\WinRust`.
pub fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("WinRust")
}

/// Returns `%LOCALAPPDATA%\WinRust\config.json`.
pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

/// Registered Windows broadcast message sent whenever `save()` persists changes.
pub fn msg() -> u32 {
    *CFG_MSG.get_or_init(|| {
        let n: Vec<u16> = "WINRUST_CONFIG_CHANGED\0".encode_utf16().collect();
        unsafe { RegisterWindowMessageW(n.as_ptr()) }
    })
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Loads config from `%LOCALAPPDATA%\WinRust\config.json` (cached up to 1000ms).
pub fn load() -> Config {
    let now = now_ms();
    let cache = CACHE.get_or_init(|| Mutex::new((0, load_from(&config_path()))));
    if now.saturating_sub(LAST_CHECK_MS.load(Relaxed)) > 1000 {
        LAST_CHECK_MS.store(now, Relaxed);
        let fresh = load_from(&config_path());
        if let Ok(mut guard) = cache.lock() {
            guard.0 = now;
            guard.1 = fresh.clone();
            return fresh;
        }
    }
    cache.lock().map(|g| g.1.clone()).unwrap_or_default()
}

/// Forces an immediate disk reload (call on `WINRUST_CONFIG_CHANGED` broadcast).
pub fn reload() -> Config {
    let fresh = load_from(&config_path());
    let now = now_ms();
    LAST_CHECK_MS.store(now, Relaxed);
    let cache = CACHE.get_or_init(|| Mutex::new((now, fresh.clone())));
    if let Ok(mut g) = cache.lock() {
        g.0 = now;
        g.1 = fresh.clone();
    }
    fresh
}

pub fn load_from(path: &Path) -> Config {
    if let Ok(text) = fs::read_to_string(path)
        && let Ok(mut cfg) = serde_json::from_str::<Config>(&text)
    {
        cfg.schema_version = SCHEMA_VERSION;
        return cfg;
    }
    let bak = binstore::bak_path(path);
    if let Ok(text) = fs::read_to_string(&bak)
        && let Ok(mut cfg) = serde_json::from_str::<Config>(&text)
    {
        cfg.schema_version = SCHEMA_VERSION;
        return cfg;
    }
    Config::default()
}

pub fn save_to(cfg: &Config, path: &Path) -> Result<(), String> {
    let mut c = cfg.clone();
    c.schema_version = SCHEMA_VERSION;
    let json = serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?;
    binstore::write_atomic(path, json.as_bytes())
}

/// Atomically persists `cfg` to `%LOCALAPPDATA%\WinRust\config.json` and broadcasts `WINRUST_CONFIG_CHANGED`.
pub fn save(cfg: &Config) -> Result<(), String> {
    save_to(cfg, &config_path())?;
    let now = now_ms();
    LAST_CHECK_MS.store(now, Relaxed);
    if let Some(cache) = CACHE.get()
        && let Ok(mut g) = cache.lock()
    {
        g.0 = now;
        g.1 = cfg.clone();
    }
    unsafe { PostMessageW(HWND_BROADCAST, msg(), 0, 0) };
    Ok(())
}

/// Parses strings like `"Ctrl+Shift+Alt+T"`, `"Alt+Space"`, `"F1"`, `"Alt+`"`, `"Ctrl+Alt+Backspace"`
/// into `(win32_mod_bits, vk)`.
pub fn parse_hotkey(spec: &str) -> Option<(u32, u32)> {
    let s = spec.trim();
    if s.is_empty() {
        return None;
    }
    let mut mods = 0u32;
    let mut vk = None;
    for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" => mods |= MOD_WIN,
            other => vk = parse_vk(other),
        }
    }
    Some((mods, vk?))
}

fn parse_vk(k: &str) -> Option<u32> {
    if k.len() == 1 {
        let b = k.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(b.to_ascii_uppercase() as u32);
        }
        return match b {
            b'`' | b'~' => Some(0xC0), // VK_OEM_3
            b'-' => Some(0xBD),
            b'=' => Some(0xBB),
            b'[' => Some(0xDB),
            b']' => Some(0xDD),
            b'\\' => Some(0xDC),
            b';' => Some(0xBA),
            b'\'' => Some(0xDE),
            b',' => Some(0xBC),
            b'.' => Some(0xBE),
            b'/' => Some(0xBF),
            _ => None,
        };
    }
    if let Some(num) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=24).contains(&num)
    {
        return Some(0x70 + num - 1);
    }
    match k {
        "space" => Some(0x20),
        "enter" | "return" => Some(0x0D),
        "tab" => Some(0x09),
        "esc" | "escape" => Some(0x1B),
        "backspace" | "back" => Some(0x08),
        "del" | "delete" => Some(0x2E),
        "ins" | "insert" => Some(0x2D),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pgup" | "pageup" => Some(0x21),
        "pgdn" | "pagedown" => Some(0x22),
        "up" => Some(0x26),
        "down" => Some(0x28),
        "left" => Some(0x25),
        "right" => Some(0x27),
        "prtsc" | "printscreen" => Some(0x2C),
        _ => None,
    }
}

pub fn format_hotkey(mods: u32, vk: u32) -> String {
    let mut parts = Vec::new();
    if mods & MOD_CONTROL != 0 { parts.push("Ctrl".to_string()); }
    if mods & MOD_SHIFT != 0 { parts.push("Shift".to_string()); }
    if mods & MOD_ALT != 0 { parts.push("Alt".to_string()); }
    if mods & MOD_WIN != 0 { parts.push("Win".to_string()); }
    let key = match vk {
        0x20 => "Space".into(),
        0x0D => "Enter".into(),
        0x09 => "Tab".into(),
        0x1B => "Esc".into(),
        0x08 => "Backspace".into(),
        0x2E => "Delete".into(),
        0x2D => "Insert".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x26 => "Up".into(),
        0x28 => "Down".into(),
        0x25 => "Left".into(),
        0x27 => "Right".into(),
        0x2C => "PrtSc".into(),
        0xC0 => "`".into(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x30..=0x39 | 0x41..=0x5A => ((vk as u8) as char).to_string(),
        other => format!("VK_{other:02X}"),
    };
    parts.push(key);
    parts.join("+")
}

/// Returns `(action_a, action_b, normalized_hotkey)` for any conflicting hotkey bindings.
pub fn detect_hotkey_conflicts(hk: &HotkeysConfig) -> Vec<(String, String, String)> {
    let entries = [
        ("clipboard_open", hk.clipboard_open.as_str()),
        ("capture_region", hk.capture_region.as_str()),
        ("capture_repeat", hk.capture_repeat.as_str()),
        ("capture_record", hk.capture_record.as_str()),
        ("pin_clipboard", hk.pin_clipboard.as_str()),
        ("search_open", hk.search_open.as_str()),
        ("open_terminal", hk.open_terminal.as_str()),
        ("same_app_switch", hk.same_app_switch.as_str()),
        ("tile_windows", hk.tile_windows.as_str()),
        ("taskmgr_restore", hk.taskmgr_restore.as_str()),
        ("dialog_jump", hk.dialog_jump.as_str()),
        ("remote_unstuck", hk.remote_unstuck.as_str()),
    ];
    let mut seen: HashMap<(u32, u32), &str> = HashMap::new();
    let mut conflicts = Vec::new();
    for (name, spec) in entries {
        if let Some(combo) = parse_hotkey(spec) {
            if let Some(prev) = seen.get(&combo) {
                conflicts.push(((*prev).into(), name.into(), format_hotkey(combo.0, combo.1)));
            } else {
                seen.insert(combo, name);
            }
        }
    }
    conflicts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_backup_fallback() {
        let dir = std::env::temp_dir().join(format!("winrust-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.json");

        let mut cfg = Config::default();
        cfg.search.mcp_enabled = true;
        cfg.clipboard.max_items = 2500;
        cfg.presentation.spotlight_enabled = true;
        cfg.presentation.spotlight_radius = 220;
        cfg.presentation.spotlight_zoom = 2.5;
        cfg.presentation.keycast_enabled = true;
        cfg.presentation.keycast_modifiers_only = true;
        save_to(&cfg, &p).unwrap();
        assert_eq!(load_from(&p), cfg);

        cfg.hotkeys.capture_region = "Ctrl+Shift+A".into();
        save_to(&cfg, &p).unwrap(); // creates .bak of previous cfg

        // Corrupt primary config.json -> must fall back to .bak cleanly
        fs::write(&p, "{ broken json").unwrap();
        let recovered = load_from(&p);
        assert!(recovered.search.mcp_enabled);
        assert_eq!(recovered.clipboard.max_items, 2500);
        assert!(recovered.presentation.spotlight_enabled);
        assert_eq!(recovered.presentation.spotlight_radius, 220);
        assert!(recovered.presentation.keycast_enabled);
        assert!(recovered.presentation.keycast_modifiers_only);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hotkey_parsing_and_conflict_detection() {
        assert_eq!(parse_hotkey("Alt+Space"), Some((MOD_ALT, 0x20)));
        assert_eq!(parse_hotkey("Ctrl+Shift+Alt+T"), Some((MOD_CONTROL | MOD_SHIFT | MOD_ALT, b'T' as u32)));
        assert_eq!(parse_hotkey("Alt+`"), Some((MOD_ALT, 0xC0)));
        assert_eq!(parse_hotkey("F1"), Some((0, 0x70)));
        assert_eq!(format_hotkey(MOD_CONTROL | MOD_ALT, b'T' as u32), "Ctrl+Alt+T");

        let mut hk = HotkeysConfig::default();
        assert!(detect_hotkey_conflicts(&hk).is_empty());

        hk.taskmgr_restore = "Ctrl+Alt+T".into(); // collide with tile_windows
        let c = detect_hotkey_conflicts(&hk);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].2, "Ctrl+Alt+T");
    }
}
