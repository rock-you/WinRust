//! topbar: run (split out of main.rs; shares its items through `super::*`).
use super::*;

static TILE_KEY_DOWN: AtomicBool = AtomicBool::new(false);
static WIN_DOWN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0); // LWin 1, RWin 2, from every event the hook sees

/// The Win keys Windows still holds down although their release already went by.
fn stuck_win(seen: u8, system: u8) -> u8 {
    system & !seen
}

// ---------- synthetic keys, off the hook thread (#1294) ----------

/// The injections the hook asks for: the unassigned-key mask that hides a lone release (no Start menu or menu bar
/// opens), and a Win release behind its mask.
enum Synth {
    Mask,
    ReleaseWin(u16),
}

static SYNTH: std::sync::OnceLock<Option<std::sync::mpsc::SyncSender<Synth>>> = std::sync::OnceLock::new();
static SYNTH_FAIL: AtomicBool = AtomicBool::new(false); // SendInput was refused lately (elevated or protected foreground)

fn key_input(vk: u16, flags: u32) -> INPUT {
    // SAFETY: INPUT is a union of integer-only structs, and all-zero is a valid keyboard frame.
    let mut i: INPUT = unsafe { zeroed() };
    i.r#type = INPUT_KEYBOARD;
    i.Anonymous.ki = KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    i
}

/// Spawns the worker that runs SendInput off the WH_KEYBOARD_LL hook thread. An injected key waits for every
/// keyboard hook in line, and a blocked one stalled the hook thread and with it the bar's shortcuts (#1294).
pub(super) fn init_synth() {
    SYNTH.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Synth>(16);
        std::thread::Builder::new().name("kb-synth".into()).spawn(move || {
            for cmd in rx {
                let v: Vec<INPUT> = match cmd {
                    Synth::Mask => vec![key_input(0xE8, 0), key_input(0xE8, KEYEVENTF_KEYUP)],
                    Synth::ReleaseWin(vk) => vec![key_input(0xE8, 0), key_input(0xE8, KEYEVENTF_KEYUP), key_input(vk, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY)],
                };
                // SAFETY: v is a live slice of INPUT structs with the length passed in.
                let ok = unsafe { SendInput(v.len() as u32, v.as_ptr(), size_of::<INPUT>() as i32) } == v.len() as u32;
                SYNTH_FAIL.store(!ok, Relaxed);
            }
        }).ok().map(|_| tx)
    });
}

/// Hands `cmd` to the worker. False = SendInput kept failing here, the queue is full, or the worker is gone: the
/// caller lets the real key through. A refused send is retried by the next chord, which self-heals the flag.
fn queue(cmd: Synth) -> bool {
    init_synth();
    let Some(tx) = SYNTH.get().and_then(Option::as_ref) else { return false };
    if tx.try_send(cmd).is_err() {
        return false;
    }
    !SYNTH_FAIL.load(Relaxed)
}

/// The unassigned key tap between a chord's key and Win's release, so no Start menu (or menu bar) opens on it.
fn queue_mask() -> bool {
    queue(Synth::Mask)
}

/// Releases a Win key with an unassigned key tap before it, one SendInput so no real key lands in between.
fn queue_release_win(vk: u16) -> bool {
    queue(Synth::ReleaseWin(vk))
}

/// Pre-parsed snapshot of configurable hotkeys read inside `WH_KEYBOARD_LL` without allocating or touching disk per keystroke.
#[derive(Clone, Copy)]
struct CompiledHotkeys {
    workspaces_enabled: bool,
    snap_zones_enabled: bool,
    same_app_alt_tilde: bool,
    same_app_switch: Option<(u32, u32)>,
    clipboard_enabled: bool,
    tile_windows: Option<(u32, u32)>,
    clipboard_open: Option<(u32, u32)>,
    open_terminal: Option<(u32, u32)>,
    capture_enabled: bool,
    capture_region: Option<(u32, u32)>,
    capture_repeat: Option<(u32, u32)>,
    pin_clipboard: Option<(u32, u32)>,
    capture_record: Option<(u32, u32)>,
    takeover_win_shift_s: bool,
    takeover_win_v: bool,
}

impl CompiledHotkeys {
    fn from_config(cfg: &winrust_common::config::Config) -> Self {
        Self {
            workspaces_enabled: cfg.window_kit.workspaces_enabled,
            snap_zones_enabled: cfg.window_kit.snap_zones_enabled,
            same_app_alt_tilde: cfg.window_kit.same_app_alt_tilde,
            same_app_switch: winrust_common::config::parse_hotkey(&cfg.hotkeys.same_app_switch),
            clipboard_enabled: cfg.clipboard.enabled,
            tile_windows: winrust_common::config::parse_hotkey(&cfg.hotkeys.tile_windows),
            clipboard_open: winrust_common::config::parse_hotkey(&cfg.hotkeys.clipboard_open),
            open_terminal: winrust_common::config::parse_hotkey(&cfg.hotkeys.open_terminal),
            capture_enabled: cfg.capture.enabled,
            capture_region: winrust_common::config::parse_hotkey(&cfg.hotkeys.capture_region),
            capture_repeat: winrust_common::config::parse_hotkey(&cfg.hotkeys.capture_repeat),
            pin_clipboard: winrust_common::config::parse_hotkey(&cfg.hotkeys.pin_clipboard),
            capture_record: winrust_common::config::parse_hotkey(&cfg.hotkeys.capture_record),
            takeover_win_shift_s: cfg.hotkeys.takeover_win_shift_s_in_express,
            takeover_win_v: cfg.hotkeys.takeover_win_v_in_express,
        }
    }
}

static HOTKEYS: std::sync::Mutex<Option<CompiledHotkeys>> = std::sync::Mutex::new(None);

pub(crate) fn sync_hotkeys(cfg: &winrust_common::config::Config) {
    *HOTKEYS.lock().unwrap_or_else(|e| e.into_inner()) = Some(CompiledHotkeys::from_config(cfg));
}

fn cached_hotkeys() -> CompiledHotkeys {
    let mut g = HOTKEYS.lock().unwrap_or_else(|e| e.into_inner());
    *g.get_or_insert_with(|| CompiledHotkeys::from_config(&winrust_common::config::load()))
}

/// The Windows "Run" box. `rundll32 shell32.dll,#61` cannot do it: ordinal 61 is RunFileDlg(hwnd, icon, dir, title,
/// prompt, flags) and rundll32 passes other arguments. Its own thread: the box runs a modal loop until closed.
pub(crate) fn run_dialog() {
    std::thread::spawn(|| unsafe {
        let sh = winrust_common::load_system_dll("shell32.dll");
        if !sh.is_null()
            && let Some(f) = GetProcAddress(sh, 61 as *const u8)
        {
            type RunFileDlg = unsafe extern "system" fn(HWND, HICON, *const u16, *const u16, *const u16, u32);
            std::mem::transmute::<_, RunFileDlg>(f)(null_mut(), null_mut(), null(), null(), null(), 0);
        }
    });
}

/// Win+R and the Start menu's "Run": rs-launcher's own Run mode when it runs (history, folder completion, the WinRust
/// look), else the Windows box.
pub(crate) unsafe fn run_box() {
    let mut h: HWND = null_mut();
    EnumWindows(Some(find_launcher), &mut h as *mut _ as LPARAM);
    if h.is_null() {
        return run_dialog();
    }
    let mut pid = 0;
    GetWindowThreadProcessId(h, &mut pid);
    AllowSetForegroundWindow(pid); // the card must take the keyboard, or the typing goes to the window below
    PostMessageW(h, WM_HOTKEY, 2, 0); // id 2: Run mode (1 is its Alt+Space)
}

pub(crate) unsafe extern "system" fn wheel_mouse_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { wheel_mouse_hook_body(n, w, l) }))
        .unwrap_or_else(|_| unsafe { CallNextHookEx(null_mut(), n, w, l) })
}

unsafe fn wheel_mouse_hook_body(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 && w == WM_MOUSEWHEEL as usize {
        let held = |vk: u16| GetAsyncKeyState(vk as i32) < 0;
        if held(VK_CONTROL) && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_MENU) && !held(VK_SHIFT) {
            let m = &*(l as *const MSLLHOOKSTRUCT);
            let delta = (m.mouseData >> 16) as i16;
            if delta != 0 {
                PostMessageW(BAR.load(Relaxed) as HWND, WIN_OPACITY_WHEEL, (delta > 0) as usize, 0);
                return 1;
            }
        }
    }
    CallNextHookEx(null_mut(), n, w, l)
}

/// Win key on its own opens our Start. Runs on its own thread so a busy bar can never stall the system keyboard.
pub(crate) unsafe extern "system" fn kb_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { kb_hook_body(n, w, l) }))
        .unwrap_or_else(|_| unsafe { CallNextHookEx(null_mut(), n, w, l) })
}

unsafe fn kb_hook_body(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 {
        let k = &*(l as *const KBDLLHOOKSTRUCT);
        let down0 = w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize;
        // without explorer nobody handles the volume keys, and Surface's power + volume-up arrives as an injected Win+PrtSc
        // (the injected events are skipped below, so these two are taken before that check)
        if !EXPLORER_UP.load(Relaxed) {
            let vol = [(VK_VOLUME_UP, 0), (VK_VOLUME_DOWN, 1), (VK_VOLUME_MUTE, 2)].into_iter().find(|&(vk, _)| k.vkCode == vk as u32);
            if let Some((_, v)) = vol {
                if down0 {
                    PostMessageW(BAR.load(Relaxed) as HWND, VOLKEY, v, 0);
                }
                return 1;
            }
            if k.vkCode == VK_SNAPSHOT as u32 && k.flags & LLKHF_INJECTED != 0 {
                if down0 {
                    PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 1, 0);
                }
                return 1;
            }
        }
        // 0xE8 means "Win was used": reshell swallows Win+E before this hook sees E (#452)
        if k.vkCode == 0xE8 && down0 {
            WIN_ALONE.store(false, Relaxed);
        }
        let win_bit = match k.vkCode as u16 { VK_LWIN => 1, VK_RWIN => 2, _ => 0 };
        if win_bit != 0 {
            if down0 { WIN_DOWN.fetch_or(win_bit, Relaxed) } else { WIN_DOWN.fetch_and(!win_bit, Relaxed) };
        } else if down0 && k.flags & LLKHF_INJECTED == 0 {
            // a lost release leaves Win held: typing G then opened the Game Bar (#308)
            let sys = (GetAsyncKeyState(VK_LWIN as i32) < 0) as u8 | ((GetAsyncKeyState(VK_RWIN as i32) < 0) as u8) << 1;
            let stuck = stuck_win(WIN_DOWN.load(Relaxed), sys);
            if stuck != 0 {
                let mut healed = true;
                for (bit, vk) in [(1, VK_LWIN), (2, VK_RWIN)] {
                    if stuck & bit != 0 && !queue_release_win(vk) {
                        healed = false;
                    }
                }
                if healed {
                    return 1; // the keystroke that caught the stuck Win key is swallowed (#1430)
                }
                // the heal could not go out (SendInput keeps failing, queue full): per the queue contract the real
                // key goes through, or this branch would eat every ordinary key until topbar restarts
            }
        }
        if k.flags & LLKHF_INJECTED == 0 {
            let held = |vk: u16| GetAsyncKeyState(vk as i32) < 0;
            let hk = cached_hotkeys();
            let ctrl = held(VK_CONTROL);
            let alt = held(VK_MENU);
            let shift = held(VK_SHIFT);
            let win = held(VK_LWIN) || held(VK_RWIN);
            let cur_mods = (ctrl as u32 * MOD_CONTROL) | (alt as u32 * MOD_ALT) | (shift as u32 * MOD_SHIFT) | (win as u32 * MOD_WIN);
            let match_parsed = |spec: Option<(u32, u32)>| -> bool {
                spec.is_some_and(|(mods, vk)| k.vkCode == vk && cur_mods == mods)
            };

            // Configurable tile windows hotkey (default Ctrl+Alt+T)
            if match_parsed(hk.tile_windows) {
                if !down0 {
                    if TILE_KEY_DOWN.swap(false, Relaxed) { return 1; }
                } else if !TILE_KEY_DOWN.swap(true, Relaxed) {
                    PostMessageW(BAR.load(Relaxed) as HWND, TILE_WINDOWS, 0, 0);
                    return 1;
                }
            }
            // Always-on-Top hotkey (Ctrl+Win+T)
            if hk.workspaces_enabled && k.vkCode == b'T' as u32 && win && ctrl && !alt && !shift {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    queue_mask();
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_AOT, 0, 0);
                }
                return 1;
            }
            // Win+Alt+0..9: SnapZones cycle / snap to zone N
            if hk.snap_zones_enabled
                && (0x30..=0x39).contains(&k.vkCode)
                && win
                && alt
                && !ctrl
                && !shift
            {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    queue_mask();
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_SNAP_ZONE, (k.vkCode - 0x30) as usize, 0);
                }
                return 1;
            }
            // Configurable Alt+` same-app switcher (allows Shift to reverse)
            if hk.same_app_alt_tilde {
                if let Some((mods, vk)) = hk.same_app_switch {
                    if k.vkCode == vk
                        && ctrl == (mods & MOD_CONTROL != 0)
                        && alt == (mods & MOD_ALT != 0)
                        && win == (mods & MOD_WIN != 0)
                    {
                        if down0 {
                            SWITCHING.store(true, Relaxed);
                            PostMessageW(BAR.load(Relaxed) as HWND, ALT_SAME, shift as usize, 0);
                        }
                        return 1;
                    }
                }
            }
            // Configurable universal clipboard shortcut (default Alt+V)
            if hk.clipboard_enabled && match_parsed(hk.clipboard_open) {
                if down0 {
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_V, 0, 0);
                }
                return 1;
            }
            // Configurable terminal shortcut (default Win+T, #1034)
            if match_parsed(hk.open_terminal) {
                if down0 {
                    std::thread::spawn(|| unsafe { crate::open_terminal(); });
                }
                return 1;
            }
            // Configurable capture / repeat / F3 pin shortcuts
            if hk.capture_enabled {
                if match_parsed(hk.capture_region) {
                    if down0 { PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 0, 0); }
                    return 1;
                }
                if match_parsed(hk.capture_repeat) {
                    if down0 { PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 4, 0); }
                    return 1;
                }
                if match_parsed(hk.pin_clipboard) {
                    if down0 { PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 5, 0); }
                    return 1;
                }
                if match_parsed(hk.capture_record) {
                    if down0 { PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 6, 0); }
                    return 1;
                }
            }
            let snip_key = !EXPLORER_UP.load(Relaxed) && k.vkCode == VK_SNAPSHOT as u32;
            let alt_snip = snip_key && alt && !win;
            let win_shift_s = (!EXPLORER_UP.load(Relaxed) || hk.takeover_win_shift_s)
                && k.vkCode == b'S' as u32
                && down0
                && win
                && shift
                && !ctrl
                && !alt;
            if snip_key || win_shift_s {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    if win_shift_s {
                        queue_mask();
                    }
                    let wp = if alt_snip { 3 } else { snip_key as usize }; // wp 3: Alt+PrtSc, 1: PrtSc, 0: region
                    PostMessageW(BAR.load(Relaxed) as HWND, SNIP, wp, 0);
                }
                return 1;
            }
            // Win+1..9: the n-th app button of the bar (Windows 11 taskbar behaviour)
            if (0x31..=0x39).contains(&k.vkCode) && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    queue_mask(); // a key between Win down and up: no Start menu on release
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_NUM, k.vkCode as usize - 0x31, 0);
                }
                return 1;
            }
            // Win+Space / Win+Shift+Space: without explorer nobody switches the keyboard layout (Alt+Shift still works, the
            // system handles that one itself). Our own Start in front: the system switcher's request never reaches the elevated
            // bar (UIPI drops it), so it is done here too (#105).
            if (!system_switcher() || own_foreground()) && k.vkCode == VK_SPACE as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    queue_mask(); // a key between Win down and up: no Start menu on release
                    PostMessageW(BAR.load(Relaxed) as HWND, NEXT_LANG, held(VK_SHIFT) as usize, 0);
                }
                return 1;
            }
            // Win+R: always our Run box, also while Explorer runs (lent to Settings, or not replaced): its own box is the plain one
            if k.vkCode == b'R' as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    queue_mask(); // a key between Win down and up: no Start menu on release
                    run_box();
                }
                return 1;
            }
            // Win+S: our search card when it runs (rust-search switches Windows' own search off, so Win+S opened nothing)
            if k.vkCode == b'S' as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                let h = FindWindowW(wide("rs_launcher").as_ptr(), null());
                if !h.is_null() {
                    if down0 {
                        WIN_ALONE.store(false, Relaxed);
                        queue_mask(); // a key between Win down and up: no Start menu on release
                        let mut pid = 0;
                        GetWindowThreadProcessId(h, &mut pid);
                        AllowSetForegroundWindow(pid);
                        PostMessageW(h, WM_HOTKEY, 1, 0); // id 1: search mode, like its Alt+Space
                    }
                    return 1;
                }
            }
            // Win+I: without Explorer Windows half-opens its Settings (a black window that eats the clicks, #464)
            if !EXPLORER_UP.load(Relaxed) && k.vkCode == b'I' as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    queue_mask(); // a key between Win down and up: no Start menu on release
                    std::thread::spawn(|| winrust_common::settings::open("ms-settings:")); // the hook must not wait
                }
                return 1;
            }
            // Win+V: clipboard history is Explorer's; without it or when takeover enabled, ours (#171)
            if (!EXPLORER_UP.load(Relaxed) || hk.takeover_win_v) && hk.clipboard_enabled && k.vkCode == b'V' as u32 && win && !ctrl && !alt && !shift {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    queue_mask(); // a key between Win down and up: no Start menu on release
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_V, 0, 0);
                }
                return 1;
            }
            // Win+. / Win+;: emoji & symbol panel is Explorer's; without it, ours (#65)
            if !EXPLORER_UP.load(Relaxed) && matches!(k.vkCode, 0xBE | 0xBA) && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    queue_mask();
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_DOT, 0, 0);
                }
                return 1;
            }
            // Win+Left/Right/Up/Down: keyboard window snapping without Explorer
            let arrow = match k.vkCode as u16 {
                VK_LEFT => Some(0usize),
                VK_RIGHT => Some(1),
                VK_UP => Some(2),
                VK_DOWN => Some(3),
                _ => None,
            };
            if !EXPLORER_UP.load(Relaxed) && arrow.is_some() && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if let Some(a) = arrow {
                    if down0 {
                        WIN_ALONE.store(false, Relaxed);
                        queue_mask();
                        PostMessageW(BAR.load(Relaxed) as HWND, WIN_SNAP, a, 0);
                    }
                }
                return 1;
            }
            // Win+X: our power-user menu (the one Start's right click opens); Explorer's needs its own taskbar, which is hidden
            if k.vkCode == b'X' as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 {
                    WIN_ALONE.store(false, Relaxed);
                    queue_mask(); // a key between Win down and up: no Start menu on release
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_X, 0, 0);
                }
                return 1;
            }
            let down = w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize;
            let bar = BAR.load(Relaxed) as HWND;
            // Alt+Tab: our own switcher. Without explorer Windows only flips to the next window blindly, and a fullscreen
            // game often takes the focus straight back.
            if k.vkCode == VK_TAB as u32 && k.flags & LLKHF_ALTDOWN != 0 {
                if GetAsyncKeyState(VK_CONTROL as i32) < 0 {
                    if SWITCHING.load(Relaxed) {
                        if down {
                            PostMessageW(bar, SW_CHAR, VK_TAB as usize, 1);
                        }
                        return 1;
                    }
                } else {
                    if down {
                        SWITCHING.store(true, Relaxed);
                        PostMessageW(bar, ALT_TAB, (GetAsyncKeyState(VK_SHIFT as i32) < 0) as usize, 0);
                    }
                    return 1;
                }
            }
            if SWITCHING.load(Relaxed) {
                if k.vkCode == VK_ESCAPE as u32 && down {
                    SWITCHING.store(false, Relaxed);
                    PostMessageW(bar, ALT_UP, 1, 0);
                    return 1;
                }
                // the switcher owns these keys while open (they must not reach the app behind it, #92)
                if matches!(k.vkCode as u16, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_DELETE | VK_RETURN) {
                    if down {
                        match k.vkCode as u16 {
                            VK_LEFT | VK_UP => { PostMessageW(bar, ALT_TAB, 1, 0); }
                            VK_RIGHT | VK_DOWN => { PostMessageW(bar, ALT_TAB, 0, 0); }
                            VK_DELETE => { PostMessageW(bar, ALT_UP, 2, 0); }
                            _ => {
                                // Enter: switch now; the Alt release afterwards must not open the menu bar
                                SWITCHING.store(false, Relaxed);
                                PostMessageW(bar, ALT_UP, 0, 0);
                                queue_mask();
                            }
                        }
                    }
                    return 1;
                }
                // Search typing, 1-9 direct jump, W close, Backspace: intercept while switcher is open
                if matches!(k.vkCode, 0x30..=0x39 | 0x41..=0x5A) || k.vkCode == VK_BACK as u32 || k.vkCode == VK_SPACE as u32 {
                    if down {
                        PostMessageW(bar, SW_CHAR, k.vkCode as usize, (GetAsyncKeyState(VK_CONTROL as i32) < 0) as isize);
                    }
                    return 1;
                }
                if matches!(k.vkCode as u16, VK_LMENU | VK_RMENU | VK_MENU) && !down {
                    SWITCHING.store(false, Relaxed);
                    queue_mask(); // the target app must not take the lone Alt release as "open the menu bar"
                    PostMessageW(bar, ALT_UP, 0, 0);
                }
            }
            if k.vkCode == VK_LWIN as u32 || k.vkCode == VK_RWIN as u32 {
                if down {
                    WIN_ALONE.store(true, Relaxed);
                } else if WIN_ALONE.swap(false, Relaxed) {
                    // A lone Win *release* is what opens Windows' own Start. An E8 sent from here used to be queued behind
                    // the release already being dispatched, so the shell sometimes saw no other key in time and opened its
                    // Start on top of ours. Swallow the real release and hand the shell an E8 and then a synthetic Win-up:
                    // it sees a key between down and up (so no Start), and the synthetic up still clears the Win key for
                    // everything else (our own hook skips it: injected). A Win+key chord never reaches here: the key down
                    // clears WIN_ALONE before the release.
                    let queued = queue_release_win(k.vkCode as u16);
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_START, 0, 0);
                    if queued {
                        return 1;
                    }
                    // not queued (SendInput kept failing, queue full): the real release must get through
                }
            } else if down {
                WIN_ALONE.store(false, Relaxed); // Win+something else: a shortcut, not a Start press
            }
        }
    }
    CallNextHookEx(null_mut(), n, w, l)
}

#[cfg(test)]
mod tests {
    use super::stuck_win;

    #[test]
    fn only_a_released_win_key_is_stuck() {
        assert_eq!(stuck_win(0, 1), 1);
        assert_eq!(stuck_win(1, 1), 0); // really held
        assert_eq!(stuck_win(2, 3), 1);
        assert_eq!(stuck_win(1, 0), 0); // Windows cannot say (an elevated app in front)
    }
}

// ---------- drawing ----------
