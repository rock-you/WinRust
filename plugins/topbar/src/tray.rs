//! topbar: tray (split out of main.rs; shares its items through `super::*`).
use super::*;

/// First top-level window of the class that is not our own tray host (explorer's real taskbar).
pub(crate) unsafe fn find_other(class: &str) -> HWND {
    let (c, mut h) = (wide(class), null_mut());
    loop {
        h = FindWindowExW(null_mut(), h, c.as_ptr(), null());
        if h.is_null() || h != HOST.get() {
            return h;
        }
    }
}

/// Explorer's taskbars: the primary first (may be null), then one per other monitor. All of them: a second monitor's taskbar
/// left visible made every tick re-hide the others, which explorer then showed again (5 Hz flicker, #252).
pub(crate) unsafe fn tray() -> Vec<HWND> {
    let (c, mut h, mut v) = (wide("Shell_SecondaryTrayWnd"), null_mut(), vec![find_other("Shell_TrayWnd")]);
    loop {
        h = FindWindowExW(null_mut(), h, c.as_ptr(), null());
        if h.is_null() {
            return v;
        }
        if h != HOST.get() {
            v.push(h);
        }
    }
}

/// Some apps allocate a fresh icon ID on every TaskbarCreated. Retry only missing windows (#552, #799).
unsafe extern "system" fn ask_missing(h: HWND, msg: LPARAM) -> i32 {
    if !TAPPS.with_borrow(|t| t.iter().any(|x| x.hwnd == h && x.pid == window_pid(h))) {
        PostMessageW(h, msg as u32, 0, 0);
    }
    1
}

pub(crate) unsafe fn announce() {
    let msg = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
    if HOST.get().is_null() || TAPPS.with_borrow(|t| t.is_empty()) {
        PostMessageW(HWND_BROADCAST, msg, 0, 0); // handing back to Explorer, or starting fresh
    } else {
        EnumWindows(Some(ask_missing), msg as LPARAM);
    }
}

pub(crate) fn hide_onedrive() -> bool {
    // topbar.cfg sits next to the exe (the launcher writes it); cached by mtime so WM_COPYDATA never reads disk per icon.
    static CACHE: Mutex<(Option<std::time::SystemTime>, bool)> = Mutex::new((None, true));
    let path = std::env::current_exe().ok().map(|e| e.with_file_name("topbar.cfg"));
    let mtime = path.as_ref().and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if c.0 != mtime {
        c.0 = mtime;
        c.1 = path.and_then(|p| std::fs::read_to_string(p).ok()).is_none_or(|s| !s.contains("hide_onedrive=0"));
    }
    c.1
}

/// Tray icons the user chose to hide, from topbar-hide-tray-icons.txt (in %APPDATA%, like the other settings): one icon
/// per line, either the owner's exe name ("steam.exe") or the icon's GUID as 32 hex digits; "#" starts a comment.
/// Most apps register with a zero GUID, so those are matched by exe name only.
pub(crate) fn hidden_by_user(guid: &[u8; 16], exe: &str) -> bool {
    static CACHE: Mutex<(Option<std::time::SystemTime>, String)> = Mutex::new((None, String::new()));
    let path = appdata_file("topbar-hide-tray-icons.txt");
    let mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
    let c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let content = if c.0 != mtime {
        drop(c);
        let text = mtime.and_then(|_| std::fs::read_to_string(&path).ok()).unwrap_or_default();
        let mut w = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if w.0 != mtime {
            w.0 = mtime;
            w.1 = text;
        }
        return hidden_line(&w.1, guid, exe);
    } else {
        c
    };
    hidden_line(&content.1, guid, exe)
}

fn hidden_line(content: &str, guid: &[u8; 16], exe: &str) -> bool {
    let hex: String = guid.iter().map(|b| format!("{b:02x}")).collect();
    content
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .any(|l| l.eq_ignore_ascii_case(exe) || (*guid != [0; 16] && l.eq_ignore_ascii_case(&hex)))
}

/// Explorer's volume, network and power icons ({7820AE73/74/75-23E3-4229-82C1-E41CB67D5B9C}): the bar draws those itself.
/// Its other icons (printer queue, Safely Remove Hardware, microphone in use) stay (#127).
fn own_icon(guid: &[u8; 16]) -> bool {
    matches!(guid[0], 0x73..=0x75) && guid[1..] == [0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C]
}

/// WM_COPYDATA (dwData 1) from Shell_NotifyIcon: u32 magic, u32 NIM_*, then the platform-neutral NOTIFYICONDATA
/// (32-bit handles): hWnd@12 uID@16 uFlags@20 callback@24 hIcon@28 dwState@288 mask@292 version@808 guid@944.
pub(crate) const TRAY_DATA: usize = 964;

unsafe fn window_pid(h: HWND) -> u32 {
    let mut pid = 0;
    GetWindowThreadProcessId(h, &mut pid);
    pid
}

/// A GUID icon belongs to the process that registered it, as in Explorer: another process may not re-bind it while the
/// owner is alive. Shell_NotifyIcon puts nid.hWnd in WM_COPYDATA wParam, which is 0 for GUID-only updates (H.NotifyIcon),
/// so ownership can only be checked when the message names a window. A GUID whose owner window is gone is free again.
unsafe fn owns_guid(x: &TIcon, h: HWND) -> bool {
    if h.is_null() {
        return true; // GUID-only update: no window to check
    }
    let pid = window_pid(h);
    pid != 0 && (x.pid == pid || (!x.hwnd.is_null() && window_pid(x.hwnd) == 0))
}

/// Any process may send this (the bar lets WM_COPYDATA through UIPI), so a short payload is dropped here as well as by the
/// caller: with panic = "abort" one bad slice would end the bar (#423). Tells `(accepted, changed)`: what Shell_NotifyIcon
/// answers its caller, and whether what the bar draws changed (an icon added, removed or replaced, or its visibility), so
/// the caller repaints at once: apps flash their tray icon by toggling NIM_MODIFY, which a one-second tick cannot
/// show (#545). Accepted is false for a request the bar cannot carry out, above all NIM_MODIFY of an icon that was never
/// added: a tray library that first tries to modify and only then adds trusts Shell_NotifyIcon's answer and would
/// otherwise never add its icon.
pub(crate) unsafe fn tray_msg(d: &[u8]) -> (bool, bool) {
    if d.len() < TRAY_DATA {
        return (false, false);
    }
    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let (op, flags, uid) = (u(4), u(20), u(16));
    let h = u(12) as i32 as isize as HWND;
    let guid: [u8; 16] = if flags & 0x20 != 0 { d[944..960].try_into().unwrap() } else { [0; 16] };
    if op == 0 && h.is_null() {
        return (false, false); // NIM_ADD without a callback window: a click would post to topbar's own message queue
    }
    let mut changed = false;
    let ok = TAPPS.with_borrow_mut(|t| {
        // A GUID icon is identified by its GUID alone: H.NotifyIcon (Wave Link) sends modify, set version and delete
        // with hWnd = 0 and uID = 0. Without a GUID, window and id identify the icon.
        let pos = if guid != [0; 16] {
            t.iter().position(|x| x.guid == guid)
        } else {
            t.iter().position(|x| x.hwnd == h && x.uid == uid && x.guid == guid)
        };
        if guid != [0; 16] && pos.is_some_and(|i| !owns_guid(&t[i], h)) {
            return false; // another process's GUID icon: refuse instead of pretending it worked
        }
        match (op, pos) {
            (2, Some(i)) => {
                DestroyIcon(t.remove(i).icon);
                changed = true;
                true
            }
            (2, None) => true, // deleting an icon that is not there: nothing to do, nothing to report
            (4, Some(i)) => {
                t[i].ver = u(808);
                true
            }
            (0 | 1, _) => {
                let i = match pos {
                    Some(i) => i,
                    None if op == 1 => return false, // modify of an icon we never saw: fail so the app adds it
                    None => {
                        if t.len() >= 512 || (!h.is_null() && IsWindow(h) == 0) {
                            return false; // reject bogus handles or GDI/USER exhaustion floods via WM_COPYDATA
                        }
                        let exe = exe_of(h);
                        let n = exe.rsplit('\\').next().unwrap_or("");
                        if (n == "explorer.exe" && own_icon(&guid)) || n == "topbar.exe" || (n == "onedrive.exe" && hide_onedrive()) {
                            return true; // the system's own icons are drawn by the bar itself; report success so they don't retry
                        }
                        if hidden_by_user(&guid, n) {
                            return true; // the user hid this icon (topbar-hide-tray-icons.txt, #1214)
                        }
                        // TaskbarCreated can change the window (#799). Intel Graphics Software also
                        // re-registers its single icon with a new uid on the same window.
                        let pid = window_pid(h);
                        if let Some(j) = t.iter().position(|x| {
                            let intel = n == "intelgraphicssoftware.exe" && x.hwnd == h && x.pid == pid;
                            pid != 0 && x.guid == guid && (x.uid == uid || intel) && window_pid(x.hwnd) == pid
                        }) {
                            j
                        } else {
                            t.push(TIcon { hwnd: h, uid, guid, pid, icon: null_mut(), cb: 0, ver: 0, hidden: false, tip: String::new(), key: n.to_string() });
                            changed = true;
                            t.len() - 1
                        }
                    }
                };
                let x = &mut t[i];
                if !h.is_null() {
                    // the owner recreated its window: NIM_ADD or NIM_MODIFY carries the new handle
                    x.hwnd = h;
                    x.uid = uid;
                }
                if flags & 1 != 0 {
                    x.cb = u(24);
                }
                if flags & 2 != 0 {
                    // hIcon = 0 is the off half of a blink, not a no-op (#622)
                    let raw = u(28) as i32 as isize as HICON;
                    let ic = if raw.is_null() { null_mut() } else { CopyIcon(raw) };
                    match tray_icon::icon_frame(!x.icon.is_null(), raw.is_null(), !ic.is_null()) {
                        tray_icon::IconFrame::Clear => {
                            DestroyIcon(x.icon);
                            x.icon = null_mut();
                            changed = true;
                        }
                        tray_icon::IconFrame::Show => {
                            if !x.icon.is_null() {
                                DestroyIcon(x.icon);
                            }
                            x.icon = ic;
                            changed = true;
                        }
                        tray_icon::IconFrame::Keep => {}
                    }
                }
                if flags & 4 != 0 {
                    let w: Vec<u16> = d[32..288].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                    let tip = String::from_utf16_lossy(&w);
                    if x.tip != tip {
                        x.tip = tip;
                        changed = true;
                    }
                }
                if flags & 8 != 0 && u(292) & 1 != 0 {
                    let hidden = u(288) & 1 != 0; // NIS_HIDDEN
                    if x.hidden != hidden {
                        x.hidden = hidden;
                        changed = true;
                    }
                }
                true
            }
            _ => true,
        }
    });
    (ok, changed)
}

/// WM_COPYDATA (dwData 3) from Shell_NotifyIconGetRect: u32 magic, u32 op, size, pad, hWnd@16 uID@20 guid@24.
/// Op 1 wants the icon's left / top, op 2 its width / height, packed in one LRESULT.
fn icon_query(d: &[u8]) -> Option<(u32, isize, u32, [u8; 16])> {
    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    (d.len() >= 40).then(|| (u(4), u(16) as i32 as isize, u(20), d[24..40].try_into().unwrap()))
}

pub(super) fn main_icon_bounds(client: RECT, along: i32) -> RECT {
    let size = icon_sc(16);
    let offset = (sc(24) - size) / 2;
    let (left, top) = if vert() {
        (client.right / 2 - size / 2, along + offset)
    } else {
        (along + offset, client.bottom / 2 - size / 2)
    };
    RECT { left, top, right: left + size, bottom: top + size }
}

pub(super) fn overflow_icon_bounds(slot: usize, cols: usize) -> RECT {
    let size = sc(16);
    let left = sc(8) + (slot % cols) as i32 * sc(FCELL) + sc(19) - size / 2;
    let top = sc(8) + (slot / cols) as i32 * sc(FCELL) + sc(18) - size / 2;
    RECT { left, top, right: left + size, bottom: top + size }
}

unsafe fn client_bounds(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    (IsWindowVisible(window) != 0 && GetClientRect(window, &mut rect) != 0).then_some(rect)
}

unsafe fn screen_bounds(window: HWND, rect: RECT) -> Option<RECT> {
    let mut origin = POINT::default();
    let moved = ClientToScreen(window, &mut origin);
    (moved != 0).then_some(RECT {
        left: rect.left + origin.x, top: rect.top + origin.y,
        right: rect.right + origin.x, bottom: rect.bottom + origin.y,
    })
}

unsafe fn drawn_icon_bounds(index: usize) -> Option<RECT> {
    let slot = bar_idx().iter().position(|&i| i == index);
    let bar = BAR.load(Relaxed) as HWND;
    let main = client_bounds(bar).and_then(|client| {
        let axis = if vert() { client.bottom } else { client.right };
        let tray_start = layout(axis).apps.0;
        let along = tray_start + sc(24) * slot.map_or(0, |i| i as i32 + 1);
        screen_bounds(bar, main_icon_bounds(client, along))
    });
    let fly = TRAYFLY.get();
    let overflow = if slot.is_none() && IsWindowVisible(fly) != 0 {
        let icons = over_idx();
        icons.iter().position(|&i| i == index)
            .and_then(|i| screen_bounds(fly, overflow_icon_bounds(i, icons.len().min(6))))
    } else { None };

    let primary = if slot.is_some() { main } else { overflow };
    let mut secondary = second::tray_icon_rects(index).into_iter()
        .filter_map(|(window, rect)| screen_bounds(window, rect));
    let first = primary.or_else(|| secondary.next());
    // An icon can be pinned to several monitors. Under the pointer, prefer that copy.
    let (x, y) = cursor();
    first.into_iter().chain(secondary).find(|r| {
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    }).or(first).or(main) // an icon in a collapsed overflow falls back to the chevron
}

/// Tauri and other trays use the drawn rectangle to anchor menus (#316).
/// An unrecognized icon can still be resolved by the real Explorer taskbar.
unsafe fn icon_rect(d: &[u8]) -> Option<LRESULT> {
    let (op, h, uid, guid) = icon_query(d)?;
    let index = TAPPS.with_borrow(|t| t.iter().position(|x| !x.hidden && if guid != [0; 16] {
        x.guid == guid
    } else {
        x.hwnd as isize == h && x.uid == uid
    }))?;
    let rect = drawn_icon_bounds(index)?;
    let (a, b) = match op {
        1 => (rect.left, rect.top),
        2 => (rect.right - rect.left, rect.bottom - rect.top),
        _ => return None,
    };
    Some(((a as u32 & 0xffff) | (b as u32) << 16) as i32 as LRESULT)
}

/// What ITaskbarList asks of the task band, applied to `skip`: DeleteTab (HSHELL_WINDOWDESTROYED for a window that lives
/// on) takes the window's button away, AddTab (HSHELL_WINDOWCREATED) gives it back. Closed windows are forgotten.
/// true = the window's button comes or goes.
fn taskband(skip: &mut Vec<HWND>, code: WPARAM, w: HWND, alive: impl Fn(HWND) -> bool) -> bool {
    skip.retain(|&x| alive(x));
    let had = skip.contains(&w);
    match code {
        2 if !had && alive(w) => skip.push(w),
        1 if had => skip.retain(|&x| x != w),
        _ => return false,
    }
    true
}

pub(crate) unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { tray_body(hwnd, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

unsafe fn tray_body(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == SET_OVERLAY {
        set_overlay(wp as HWND, lp as HICON);
        return 0;
    }
    if msg != 0 && msg == SH_MSG.get() {
        // ITaskbarList on the task band we named in TaskbandHWND. Tauri's skipTaskbar works this way, and Tauri sends it again
        // when the bar announces itself (TaskbarCreated), so a restarted bar learns it too.
        if SKIP.with_borrow_mut(|s| taskband(s, wp, lp as HWND, |x| IsWindow(x) != 0)) {
            let bar = BAR.load(Relaxed) as HWND;
            if !bar.is_null() && !WIN_DIRTY.replace(true) {
                SetTimer(bar, 8, 30, None);
            }
        }
        return 0;
    }
    if msg == WM_COPYDATA {
        let c = &*(lp as *const Cds);
        const MAX_CDS: usize = 4096;
        if c.dw == 1 && (TRAY_DATA..=MAX_CDS).contains(&(c.cb as usize)) && !c.p.is_null() {
            let (ok, changed) = tray_msg(std::slice::from_raw_parts(c.p, c.cb as usize));
            second::invalidate(); // the icons kept on the other monitors' bars
            if changed {
                icon_contrast::clear_cache(); // replaced or removed icons may free handles the next icon reuses
                let bar = BAR.load(Relaxed) as HWND;
                if IsWindowVisible(TRAYFLY.get()) != 0 {
                    fly_refresh(); // startup apps can add another row while the overflow is open
                } else if !bar.is_null() {
                    repaint_if_changed(bar, false); // what apps flash by toggling NIM_MODIFY shows at once (#545)
                }
            }
            return ok as LRESULT;
        }
        if c.dw == 3 && (40..=MAX_CDS).contains(&(c.cb as usize)) && !c.p.is_null() {
            if let Some(r) = icon_rect(std::slice::from_raw_parts(c.p, c.cb as usize)) {
                return r;
            }
        }
        // SHAppBarMessage (our own bar's work-area reservation, ABM_SETSTATE...) also goes to "Shell_TrayWnd": hand it to explorer's
        // with a timeout: a hung explorer must not freeze the bar
        let mut r = 0usize;
        SendMessageTimeoutW(find_other("Shell_TrayWnd"), msg, wp, lp, SMTO_ABORTIFHUNG, 2000, &mut r);
        return r as LRESULT;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

thread_local! {
    static LAST_CLICK: Cell<(usize, u32, u32)> = const { Cell::new((0, 0, 0)) }; // (icon window, icon id, tick) of the last left click
}

/// Posts the same messages explorer would for a click on the icon; the app shows its own window or menu.
pub(crate) unsafe fn tray_click(t: (HWND, u32, u32, u32), left: bool) {
    let (hwnd, uid, cb, ver) = t;
    if cb == 0 {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    AllowSetForegroundWindow(pid); // so the app can bring its popup menu to the front
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let post = |ev: u32| {
        if ver >= 4 {
            PostMessageW(hwnd, cb, ((pt.x as u32 & 0xffff) | (pt.y as u32) << 16) as usize, (ev | (uid & 0xffff) << 16) as isize);
        } else {
            PostMessageW(hwnd, cb, uid as usize, ev as isize);
        }
    };
    // what Explorer sends: the raw button messages always, plus NIN_SELECT / WM_CONTEXTMENU for version 4. Many apps open
    // only on the button-up or the double click (Steam), so NIN_SELECT alone left them dead (#115).
    let now = windows_sys::Win32::System::SystemInformation::GetTickCount();
    let prev = if left { LAST_CLICK.replace((hwnd as usize, uid, now)) } else { (0, 0, 0) };
    let double = left && (prev.0, prev.1) == (hwnd as usize, uid) && now.wrapping_sub(prev.2) <= GetDoubleClickTime();
    if double {
        LAST_CLICK.set((0, 0, 0)); // a third click starts a new pair
    }
    match (left, ver >= 4) {
        (true, v4) => {
            [WM_LBUTTONDOWN, WM_LBUTTONUP].into_iter().for_each(post);
            if v4 { post(0x400); } // NIN_SELECT
            if double { post(WM_LBUTTONDBLCLK); }
        }
        (false, v4) => {
            [WM_RBUTTONDOWN, WM_RBUTTONUP].into_iter().for_each(post);
            if v4 { post(WM_CONTEXTMENU); }
        }
    }
}

/// Indices into TAPPS of the icons kept on the bar; the rest live in the chevron flyout ("every icon" keeps none there).
pub(crate) fn bar_idx() -> Vec<usize> {
    let shown = SHOWN.with_borrow(|s| s.clone());
    let all = i18n::style::tray_all();
    TAPPS.with_borrow(|t| t.iter().enumerate().filter(|(_, x)| !x.hidden && (all || shown.as_ref().is_some_and(|s| s.contains(&x.key)))).map(|(i, _)| i).collect())
}

/// Windows 11 keeps a "show on the taskbar" choice per icon (Settings, Personalization, Taskbar, other system tray icons):
/// the bar starts from it until the user makes choices of their own here. Exe names, lowercase, as `TIcon::key`.
/// Windows 10 has only the global "Always show all icons", which `style::tray_all` follows.
pub(crate) fn windows_promoted() -> Option<Vec<String>> {
    if !winrust_common::win11() {
        return None;
    }
    use winrust_common::reg;
    const KEY: &str = r"HKCU\Control Panel\NotifyIconSettings";
    let shown: Vec<String> = reg::subkeys(KEY)
        .into_iter()
        .map(|id| format!(r"{KEY}\{id}"))
        .filter(|k| reg::get_dword(k, "IsPromoted") == Some(1))
        .filter_map(|k| reg::get_text(&k, "ExecutablePath"))
        .filter_map(|p| p.rsplit('\\').next().map(str::to_lowercase))
        .collect();
    (!shown.is_empty()).then_some(shown)
}
/// Bar slots of the tray: the chevron plus the icons kept on the bar.
pub(crate) fn tray_count() -> usize {
    bar_idx().len() + 1
}

/// Indices into TAPPS of the icons only the flyout shows (everything not kept on the bar).
pub(crate) fn over_idx() -> Vec<usize> {
    let bar = bar_idx();
    TAPPS.with_borrow(|t| (0..t.len()).filter(|i| !t[*i].hidden && !bar.contains(i)).collect())
}

/// Adds `key` to the shown list, or removes it when it is already there.
pub(crate) fn flip_shown(cur: &mut Vec<String>, key: &str) {
    match cur.iter().position(|k| k == key) {
        Some(p) => drop(cur.remove(p)),
        None => cur.push(key.to_string()),
    }
}

/// Back to the icons a fresh install keeps on the bar.
pub(crate) fn reset_shown() {
    let _ = std::fs::remove_file(appdata_file("topbar-tray.txt"));
    SHOWN.set(windows_promoted());
}

pub(crate) fn toggle_shown(key: &str) {
    let mut cur = SHOWN.with_borrow(|s| s.clone()).unwrap_or_else(|| TAPPS.with_borrow(|t| bar_idx().into_iter().map(|i| t[i].key.clone()).collect()));
    flip_shown(&mut cur, key);
    let _ = std::fs::write(appdata_file("topbar-tray.txt"), cur.join("\n"));
    SHOWN.set(Some(cur));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flip_shown_adds_and_removes() {
        let mut v = vec!["a.exe".into(), "b.exe".into()];
        flip_shown(&mut v, "c.exe");
        assert_eq!(v, ["a.exe", "b.exe", "c.exe"]);
        flip_shown(&mut v, "b.exe");
        assert_eq!(v, ["a.exe", "c.exe"]);
        flip_shown(&mut v, "b.exe");
        assert_eq!(v, ["a.exe", "c.exe", "b.exe"]);
    }

    #[test]
    fn reads_an_icon_rect_query() {
        // captured from Windows 11 26300
        let mut d = vec![0x23, 0x34, 0x75, 0x34, 2, 0, 0, 0, 0x20, 0, 0, 0, 0, 0, 0, 0, 0x10, 0x02, 0x36, 0, 7, 0, 0, 0];
        assert!(icon_query(&d).is_none());
        d.resize(40, 0);
        assert_eq!(icon_query(&d), Some((2, 0x360210, 7, [0; 16])));
    }

    #[test]
    fn a_short_tray_message_is_dropped_not_a_crash() {
        // NIM_ADD with the icon flag set, cut short anywhere: nothing is read past the end, nothing is added
        let mut d = vec![0u8; TRAY_DATA];
        d[4] = 0; // NIM_ADD
        d[20] = 0x20; // NIF_GUID: the guid at 944..960 is read
        for n in [0, 4, 20, 300, 812, 950, TRAY_DATA - 1] {
            unsafe { tray_msg(&d[..n]) };
        }
        assert!(TAPPS.with_borrow(|t| t.is_empty()));
    }

    #[test]
    fn an_icon_update_is_reported_so_the_bar_can_repaint() {
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW};
            let mut d = vec![0u8; TRAY_DATA];
            d[16..20].copy_from_slice(&7u32.to_le_bytes());
            let message = |op: u8, flags: u8, icon: isize| {
                let mut m = d.clone();
                m[4] = op;
                m[20] = flags;
                m[28..32].copy_from_slice(&(icon as i32).to_le_bytes());
                m
            };
            TAPPS.set(vec![TIcon { hwnd: null_mut(), uid: 7, guid: [0; 16], pid: 0, icon: null_mut(), cb: 0, ver: 0,
                hidden: false, tip: String::new(), key: "fixture".into() }]);
            assert_eq!(tray_msg(&message(1, 1, 0)), (true, false), "a callback-only modify changes nothing drawn");
            let icon = LoadIconW(null_mut(), IDI_APPLICATION) as isize;
            assert_eq!(tray_msg(&message(1, 2, icon)), (true, true), "a new icon must reach the bar at once");
            assert!(!TAPPS.with_borrow(|t| t[0].icon).is_null());
            let mut hidden = message(1, 9, 0);
            hidden[288..292].copy_from_slice(&1u32.to_le_bytes()); // NIS_HIDDEN
            hidden[292..296].copy_from_slice(&1u32.to_le_bytes()); // NIF_STATE
            assert_eq!(tray_msg(&hidden), (true, true), "showing or hiding an icon must reach the bar at once");
            assert!(TAPPS.with_borrow(|t| t[0].hidden));
            assert_eq!(tray_msg(&message(2, 0, 0)), (true, true), "removing an icon must reach the bar at once");
            assert!(TAPPS.with_borrow(|t| t.is_empty()));
            assert_eq!(tray_msg(&message(1, 2, icon)), (false, false), "modify of an icon we never saw must fail so the app adds it");
            TAPPS.set(Vec::new());
        }
    }

    #[test]
    fn a_modify_before_add_fails_and_delete_of_a_missing_icon_succeeds() {
        unsafe {
            let w = CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(),
                WS_POPUP, -28000, -24700, 10, 10, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!w.is_null());
            let mut d = vec![0u8; TRAY_DATA];
            d[12..16].copy_from_slice(&(w as isize as i32).to_le_bytes());
            d[16..20].copy_from_slice(&5u32.to_le_bytes());
            TAPPS.set(Vec::new());
            // an app may modify first, add only when that fails
            let send = |op: u8, uid: u32| {
                let mut m = d.clone();
                m[4] = op;
                m[16..20].copy_from_slice(&uid.to_le_bytes());
                tray_msg(&m)
            };
            assert_eq!(send(1, 5), (false, false), "an unknown icon cannot be modified");
            assert_eq!(send(0, 5), (true, true));
            assert_eq!(send(1, 5), (true, false), "now the icon exists");
            assert_eq!(send(2, 6), (true, false), "deleting an icon that is not there is not an error");
            TAPPS.set(Vec::new());
            DestroyWindow(w);
        }
    }

    #[test]
    fn icon_query_uses_the_drawn_slot_in_the_bar_or_overflow() {
        unsafe {
            let make_window = |x, y| {
                CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(),
                    WS_POPUP | WS_VISIBLE, x, y, 1000, 85, null_mut(), null_mut(), GetModuleHandleW(null()), null())
            };
            let bar = make_window(-28000, -26000);
            let overflow = make_window(-28000, -25000);
            assert!(!bar.is_null() && !overflow.is_null());
            let prior_bar = BAR.swap(bar as isize, Relaxed);
            let prior_fly = TRAYFLY.replace(overflow);
            TAPPS.set(vec![TIcon { hwnd: bar, uid: 7, guid: [0; 16], pid: 0, icon: null_mut(), cb: 0, ver: 0,
                hidden: false, tip: String::new(), key: "fixture".into() }]);
            let query = |op: u32| {
                let mut data = [0; 40];
                data[4..8].copy_from_slice(&op.to_le_bytes());
                data[16..20].copy_from_slice(&(bar as isize as i32).to_le_bytes());
                data[20..24].copy_from_slice(&7u32.to_le_bytes());
                icon_rect(&data).map(|value| ((value as u16 as i16) as i32, ((value >> 16) as u16 as i16) as i32))
            };
            SHOWN.set(Some(vec!["fixture".into()]));
            let client = client_bounds(bar).unwrap();
            let axis = if vert() { client.bottom } else { client.right };
            let pinned = main_icon_bounds(client, layout(axis).apps.0 + sc(24));
            let expected = screen_bounds(bar, pinned).unwrap();
            assert_eq!(query(1), Some((expected.left, expected.top)));
            assert_eq!(query(2), Some((pinned.right - pinned.left, pinned.bottom - pinned.top)));
            SHOWN.set(None);
            let expected = screen_bounds(overflow, overflow_icon_bounds(0, 1)).unwrap();
            assert_eq!(query(1), Some((expected.left, expected.top)));
            ShowWindow(overflow, SW_HIDE);
            let anchor = screen_bounds(bar, main_icon_bounds(client, layout(axis).apps.0)).unwrap();
            assert_eq!(query(1), Some((anchor.left, anchor.top)));
            TAPPS.with_borrow_mut(|icons| icons[0].hidden = true);
            assert_eq!(query(1), None);

            TAPPS.set(Vec::new());
            BAR.store(prior_bar, Relaxed);
            TRAYFLY.set(prior_fly);
            DestroyWindow(overflow);
            DestroyWindow(bar);
        }
    }

    #[test]
    fn delete_tab_hides_and_add_tab_brings_back() {
        let (a, b, gone) = (1 as HWND, 2 as HWND, 3 as HWND);
        let alive = |x: HWND| x != gone;
        let mut skip = vec![];
        assert!(taskband(&mut skip, 2, a, alive)); // DeleteTab
        assert!(!taskband(&mut skip, 2, a, alive)); // again (Tauri repeats it on TaskbarCreated): nothing new
        assert!(!taskband(&mut skip, 1, b, alive)); // AddTab of a window that kept its button
        assert!(!taskband(&mut skip, 2, gone, alive)); // a closed window
        assert!(!taskband(&mut skip, 4, a, alive)); // ActivateTab and the rest change nothing
        assert_eq!(skip, [a]);
        assert!(taskband(&mut skip, 1, a, alive)); // AddTab
        assert!(skip.is_empty());
        skip.push(gone);
        assert!(!taskband(&mut skip, 1, b, alive));
        assert!(skip.is_empty(), "closed windows are forgotten");
    }
}

// ---------- tray overflow flyout (the chevron): every icon, click / right click work as in the real tray ----------
