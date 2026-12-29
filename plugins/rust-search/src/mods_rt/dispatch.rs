use super::kb::{KB_QUEUE_CAP, KbMsg, KbSnap, KbState, enqueue_kb};
use super::*;
use std::sync::{
    OnceLock,
    atomic::{AtomicU64, Ordering},
    mpsc::{self, SyncSender},
};

/// Calls `go` for every `on <name>` block of the loaded mods.
pub(super) fn event(name: &str, mut go: impl FnMut(Arc<Script>, rhai::FnPtr)) {
    for sc in scripts().into_iter().flatten() {
        for (ev, f) in &sc.on {
            if ev == name {
                go(sc.clone(), f.clone());
            }
        }
    }
}

pub(super) unsafe extern "system" fn win_event(_: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != 0 || child != 0 || !script_host::is_real_window(h) {
        return;
    }
    let name = if ev == EVENT_SYSTEM_FOREGROUND { "window_focused" } else { "window_opened" };
    let Some(w) = script_host::WinHost.windows().into_iter().find(|w| w.hwnd == h as i64) else { return };
    event(name, |sc, f| fire(sc, f, (w.clone(),)));
}

/// WM_CLIPBOARDUPDATE: the `on clipboard(text)` blocks, at most twice a second.
pub unsafe fn clipboard_changed() {
    let now = Instant::now();
    if rt(|r| r.clip_at.is_some_and(|t| now.duration_since(t) < Duration::from_millis(500))) {
        return;
    }
    rt(|r| r.clip_at = Some(now));
    let text = get_clip();
    event("clipboard", |sc, f| fire(sc, f, (text.clone(),)));
}

pub(super) fn search_change(was: bool, open: bool) -> Option<&'static str> {
    (was != open).then_some(if open { "search_opened" } else { "search_closed" })
}

/// The card was shown (`open`: as search, not as Run) or closed: the `on search_opened` / `on search_closed` blocks, once
/// per change. They learn nothing else: not the typed text, not what was opened.
pub fn search_card(open: bool) {
    let was = rt(|r| std::mem::replace(&mut r.search_open, open));
    if let Some(name) = search_change(was, open) {
        event(name, |sc, f| fire(sc, f, ()));
    }
}

/// The search card's rows from the mods' `search` blocks (called on the card's worker thread).
pub fn search_rows(q: &str, all: &Scripts) -> Vec<String> {
    let mut v = vec![];
    for sc in all.iter().flatten() {
        for f in &sc.search {
            if let Ok(d) = sc.call(f, (q.to_string(),)) {
                for (title, sub, act) in Script::rows(d) {
                    let act = if let Some(u) = act.strip_prefix("open:") {
                        if !script::may_open_for(u, &sc.perms) {
                            continue;
                        }
                        format!("sopen:{}", u.trim())
                    } else {
                        act
                    };
                    let sub = if sub.is_empty() { tf!("Мод {}", "Mod {}", ar: "الإضافة {}", ja: "MOD {}", pt: "Mod {}", zh: "模组 {}", es: "Mod {}", tw: "模組 {}", uk: "Мод {}", de: "Mod {}", pl: "Mod {}", sc.name) } else { sub };
                    v.push(quick::row(&title, &sub, "\u{EA86}", &act));
                }
            }
        }
    }
    v
}

static KB_TX: OnceLock<Option<SyncSender<KbMsg>>> = OnceLock::new();
static KB_EPOCH: AtomicU64 = AtomicU64::new(0);

unsafe fn snap_to_unicode(ev: &KbSnap) -> Option<String> {
    let mut state = [0u8; 256];
    if ev.shift {
        state[VK_SHIFT as usize] = 0x80;
    }
    if ev.ctrl && ev.alt { // AltGr: @ { [ on many layouts
        state[VK_CONTROL as usize] = 0x80;
        state[VK_MENU as usize] = 0x80;
    }
    if ev.caps {
        state[VK_CAPITAL as usize] = 1;
    }
    let mut buf = [0u16; 8];
    // flag 4: do not change the keyboard state (dead keys keep working in the app)
    let r = ToUnicodeEx(ev.vk as u32, ev.scan, state.as_ptr(), buf.as_mut_ptr(), buf.len() as i32, 4, ev.hkl as _);
    if r > 0 { String::from_utf16(&buf[..r as usize]).ok() } else { None }
}

pub(super) fn ensure_kb_worker() -> bool {
    KB_TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<KbMsg>(KB_QUEUE_CAP);
        std::thread::Builder::new().name("rs-kb-expand".into()).spawn(move || {
            let mut state = KbState::default();
            while let Ok(msg) = rx.recv() {
                let current_gen = EXPAND_GEN.load(Ordering::Acquire);
                let hit = state.step(
                    msg,
                    current_gen,
                    |ev| unsafe { snap_to_unicode(ev) },
                    |typed| {
                        let guard = EXPAND.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.0 != current_gen {
                            return None;
                        }
                        guard.1.iter().position(|(t, _, _)| typed.ends_with(t.as_str()))
                    },
                );
                if let Some((i, reload_gen)) = hit {
                    unsafe { PostMessageW(MAIN.load(Relaxed) as HWND, WM_EXPAND, i, reload_gen as LPARAM) };
                }
            }
        }).ok().map(|_| tx)
    }).is_some()
}

pub(super) fn clear_kb_buffer() {
    if let Some(Some(tx)) = KB_TX.get() {
        enqueue_kb(tx, &KB_EPOCH, KbMsg::Clear);
    }
}

/// Text expansions: captures a Copy snapshot of the keystroke and forwards it without blocking
/// to the mods_rt worker thread (no locks, allocations or ToUnicodeEx inside WH_KEYBOARD_LL).
pub(super) unsafe extern "system" fn kb_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 && l != 0 && (w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize) {
        let k = &*(l as *const KBDLLHOOKSTRUCT);
        if k.flags & LLKHF_INJECTED == 0 {
            if let Some(Some(tx)) = KB_TX.get() {
                let down = |vk: u16| GetAsyncKeyState(vk as i32) < 0;
                let fg = GetForegroundWindow();
                let hkl = GetKeyboardLayout(GetWindowThreadProcessId(fg, null_mut())) as isize;
                let snap = KbSnap {
                    vk: k.vkCode as u16,
                    scan: k.scanCode,
                    shift: down(VK_SHIFT),
                    ctrl: down(VK_CONTROL),
                    alt: down(VK_MENU),
                    win: down(VK_LWIN) || down(VK_RWIN),
                    caps: GetKeyState(VK_CAPITAL as i32) & 1 != 0,
                    clicked: GetAsyncKeyState(VK_LBUTTON as i32) != 0,
                    front: fg as isize,
                    hkl,
                    epoch: KB_EPOCH.load(Ordering::Acquire),
                    reload_gen: EXPAND_GEN.load(Ordering::Acquire),
                };
                enqueue_kb(tx, &KB_EPOCH, KbMsg::Key(snap));
            }
        }
    }
    CallNextHookEx(null_mut(), n, w, l)
}

/// WM_EXPAND: the trigger was just typed; erase it and type the block's text if the reload generation still matches.
pub fn expand(i: usize, reload_gen: usize) {
    let guard = EXPAND.lock().unwrap();
    if guard.0 != reload_gen {
        return;
    }
    let Some((trigger, si, bi)) = guard.1.get(i).cloned() else { return };
    drop(guard);
    let Some(sc) = scripts().get(si).cloned().flatten() else { return };
    std::thread::spawn(move || {
        let Some(f) = sc.expand.get(bi).map(|x| x.1.clone()) else { return };
        if let Ok(v) = sc.call(&f, ()) {
            let text = if v.is_unit() { String::new() } else { v.to_string() };
            std::thread::sleep(Duration::from_millis(30)); // let the trigger's last key reach the app first
            script_host::backspaces(trigger.chars().count());
            script_host::type_unicode(&text);
        }
    });
}

/// `rs-launcher --check <file.rhai>`: loads the mod in a sandbox that does nothing and prints what it registers or
/// what is wrong (to the console it was started from). Exit code 0 = fine.
pub fn check_cli(path: &str) -> i32 {
    use std::io::Write;
    use windows_sys::Win32::System::Console::{AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE};
    // stdout when the caller redirected it (a pipe, CI), else the console it was started from
    let redirected = unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        !h.is_null() && h != INVALID_HANDLE_VALUE
    };
    let mut out: Box<dyn Write> = if redirected {
        Box::new(std::io::stdout())
    } else {
        unsafe { AttachConsole(u32::MAX) };
        winrust_common::utf8_console();
        fs::OpenOptions::new().write(true).open("CONOUT$").map_or_else(|_| Box::new(std::io::sink()) as Box<dyn Write>, |f| Box::new(f))
    };
    let src = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(out, "{path}: {e}");
            return 2;
        }
    };
    match script::check(&src) {
        Ok(s) => {
            let _ = writeln!(out, "OK: {}", script::header(&src, "name").unwrap_or(path));
            let _ = writeln!(out, "  hotkeys {}, commands {}, every {}, at {}, on {}, widgets {}, search {}, expand {}", s.hotkeys.len(), s.commands.len(), s.every.len(), s.at.len(), s.on.len(), s.widgets.len(), s.search.len(), s.expand.len());
            for p in s.perms.describe() {
                let _ = writeln!(out, "  permission: {p}");
            }
            0
        }
        Err(e) => {
            let _ = writeln!(out, "{path}: {e}");
            1
        }
    }
}
