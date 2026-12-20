//! topbar: the Alt+Tab grid with live previews and type-to-filter.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

// ---------- Alt+Tab switcher: a grid of the open windows with live previews, most recently used first (#92) ----------

pub(super) const SW_CLIP_TIMER: usize = 9;

thread_local! {
    pub(super) static SW_MON: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) }; // the monitor it is shown on
    pub(super) static SW_CARDS: RefCell<(Vec<RECT>, Vec<Option<thumbs::Thumbnail>>)> = const { RefCell::new((Vec::new(), Vec::new())) }; // card rects, DWM previews
    pub(super) static SW_HOVER: Cell<Option<usize>> = const { Cell::new(None) };
    pub(super) static SW_CLOSE_PRESS: Cell<Option<HWND>> = const { Cell::new(None) };
    // where the pointer was when the cards were laid out: a window appearing under a still pointer gets a WM_MOUSEMOVE,
    // which must not pick the card under it (#183, #116); None once the pointer really moved
    pub(super) static SW_PT: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    // a game's cursor clip when the switcher opened, and its window: put back on close when we return to it
    pub(super) static SW_CLIP: Cell<Option<(RECT, HWND)>> = const { Cell::new(None) };
    pub(super) static SW_ALL: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
    pub(super) static SW_QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    pub(super) static SW_ALL_DESKTOPS: Cell<bool> = const { Cell::new(false) };
    pub(super) static SW_SAME_APP: Cell<bool> = const { Cell::new(false) };
}

pub(super) unsafe fn app_identity(w: HWND) -> String {
    use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    let exe = exe_of(w);
    if exe.rsplit('\\').next() == Some("applicationframehost.exe") {
        let core = FindWindowExW(w, null_mut(), wide("Windows.UI.Core.CoreWindow").as_ptr(), null());
        if !core.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(core, &mut pid);
            let p = OpenProcess(windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !p.is_null() {
                let mut buf = [0u16; 256];
                let mut len = buf.len() as u32;
                let ok = GetApplicationUserModelId(p, &mut len, buf.as_mut_ptr()) == 0;
                CloseHandle(p);
                if ok {
                    return format!("uwp:{}", wstr_of(&buf).to_ascii_lowercase());
                }
            }
            let cexe = exe_of(core);
            if !cexe.is_empty() {
                return cexe;
            }
        }
    }
    exe
}

pub(super) unsafe extern "system" fn collect_all_desktops(h: HWND, lp: LPARAM) -> i32 {
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(h, 14, &mut cloaked as *mut _ as *mut _, 4);
    let mut cls = [0u16; 32];
    let n = GetClassNameW(h, cls.as_mut_ptr(), 32) as usize;
    let ours = String::from_utf16_lossy(&cls[..n]) == "topbar";
    let skipped = SKIP.with_borrow(|s| s.contains(&h));
    if IsWindowVisible(h) != 0 && GetWindow(h, GW_OWNER).is_null() && (cloaked == 0 || cloaked == 2) && !ours && GetWindowTextLengthW(h) > 0 && app_style(ex) && !skipped {
        (*(lp as *mut Vec<HWND>)).push(h);
    }
    1
}

pub(super) unsafe fn win_title_str(w: HWND) -> String {
    let mut b = [0u16; 256];
    let n = GetWindowTextW(w, b.as_mut_ptr(), 256).max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

pub(super) fn sw_matches(title: &str, exe: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let ql = query.to_lowercase();
    if title.to_lowercase().contains(&ql) || winrust_common::pinyin::matches_pinyin(title, query) {
        return true;
    }
    let base = exe.rsplit('\\').next().unwrap_or(exe).to_lowercase();
    base.contains(&ql)
}

pub(super) unsafe fn gather_switcher_windows() -> (Vec<HWND>, RECT) {
    let mut v: Vec<HWND> = Vec::new();
    let cb: unsafe extern "system" fn(HWND, LPARAM) -> i32 = if SW_ALL_DESKTOPS.get() { collect_all_desktops } else { collect };
    EnumWindows(Some(cb), &mut v as *mut _ as LPARAM);
    if SW_SAME_APP.get() {
        let fg = GetForegroundWindow();
        let target_id = if !fg.is_null() { app_identity(fg) } else { v.first().map(|&h| app_identity(h)).unwrap_or_default() };
        if !target_id.is_empty() {
            v.retain(|&w| app_identity(w) == target_id);
        }
    }
    let mut mon = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
    if i18n::style::alttab_per_monitor() && !v.is_empty() && !SW_ALL_DESKTOPS.get() {
        let of = |w: HWND| MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST);
        let m0 = of(v[0]);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(m0, &mut mi) != 0 {
            let same: Vec<HWND> = v.iter().copied().filter(|&w| of(w) == m0).collect();
            if same.len() > 1 || SW_SAME_APP.get() {
                v = same;
                mon = mi.rcMonitor;
            }
        }
    }
    (v, mon)
}

pub(super) unsafe fn apply_sw_filter(sw: HWND, back: bool, init_select: bool) {
    let q = SW_QUERY.with_borrow(|s| s.clone());
    let filtered: Vec<HWND> = SW_ALL.with_borrow(|all| {
        all.iter().copied().filter(|&w| IsWindow(w) != 0 && sw_matches(&win_title_str(w), &exe_of(w), &q)).collect()
    });
    let n = filtered.len();
    let idx = if n == 0 {
        0
    } else if init_select {
        if n == 1 { 0 } else if back { n - 1 } else { 1 }
    } else {
        0
    };
    SW.set((filtered, idx));
    sw_layout(sw);
    InvalidateRect(sw, null(), 0);
}

pub(super) fn sw_header_text() -> Option<String> {
    let q = SW_QUERY.with_borrow(|s| s.clone());
    let same = SW_SAME_APP.get();
    let all_d = SW_ALL_DESKTOPS.get();
    if q.is_empty() && !same && !all_d {
        return None;
    }
    let scope = if all_d {
        t!("Все рабочие столы", "All desktops", zh: "全部桌面")
    } else {
        t!("Текущий стол", "Current desktop", zh: "当前桌面")
    };
    let mode = if same {
        t!("Окна приложения", "Same app", zh: "同应用窗口")
    } else {
        t!("Окна", "Switch", zh: "切换窗口")
    };
    if q.is_empty() {
        Some(format!("{mode} · {scope}  (Ctrl+Tab)"))
    } else {
        Some(tf!("Поиск: {} · {}", "Search: {} · {}", zh: "搜索: {} · {}", q, scope))
    }
}

/// The pointer is still about where the switcher found it: a hand resting on the mouse while typing Alt+Tab nudges it a
/// few px, and that must not take the pick away from the keyboard (#389). Only a real move hands it to the pointer.
pub(super) fn nudged(at: (i32, i32), now: (i32, i32), slack: i32) -> bool {
    (at.0 - now.0).abs() <= slack && (at.1 - now.1).abs() <= slack
}

pub(super) unsafe fn cursor() -> (i32, i32) {
    let mut p: POINT = zeroed();
    GetCursorPos(&mut p);
    (p.x, p.y)
}

/// A clip smaller than the whole virtual desktop: a game (or another app) has confined the pointer.
pub(super) unsafe fn clipped(c: &RECT) -> bool {
    c.left > GetSystemMetrics(SM_XVIRTUALSCREEN)
        || c.top > GetSystemMetrics(SM_YVIRTUALSCREEN)
        || c.right < GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN)
        || c.bottom < GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN)
}

pub(super) unsafe fn open_switcher(back: bool, same_app: bool) {
    let sw = SWWND.get();
    if IsWindowVisible(sw) == 0 {
        SW_SAME_APP.set(same_app);
        SW_ALL_DESKTOPS.set(false);
        SW_QUERY.with_borrow_mut(|q| q.clear());
        let (v, mon) = gather_switcher_windows();
        let n = v.len();
        if n == 0 {
            return SWITCHING.store(false, Relaxed);
        }
        SW_ALL.set(v.clone());
        SW.set((v, if n == 1 { 0 } else if back { n - 1 } else { 1 }));
        SW_MON.set(mon);
        // a game in mouse-look clips the pointer to a pixel at its center and re-clips it while it keeps the focus, so the
        // pointer snaps back the moment it leaves the cards. Take the focus (as the system switcher does) so the game lets
        // the pointer go anywhere, and release the clip too in case it keeps it without the focus.
        let mut c: RECT = zeroed();
        let fg = GetForegroundWindow();
        SW_CLIP.set(None);
        if GetClipCursor(&mut c) != 0 && clipped(&c) {
            SW_CLIP.set(Some((c, fg)));
            ClipCursor(null());
            SetTimer(sw, SW_CLIP_TIMER, 10, None);
        }
        sw_layout(sw);
        if SW_CLIP.get().is_some() {
            let ex = GetWindowLongW(sw, GWL_EXSTYLE) as u32;
            SetWindowLongW(sw, GWL_EXSTYLE, (ex & !WS_EX_NOACTIVATE) as i32);
            force_fg(sw);
        }
    } else {
        SW.with_borrow_mut(|(v, i)| {
            if !v.is_empty() {
                *i = if back { (*i + v.len() - 1) % v.len() } else { (*i + 1) % v.len() };
            }
        });
    }
    InvalidateRect(sw, null(), 0);
}

pub(super) unsafe fn alt_tab(back: bool) {
    open_switcher(back, false);
}

pub(super) unsafe fn alt_same_app(back: bool) {
    let cfg = winrust_common::config::load();
    if !cfg.window_kit.same_app_alt_tilde {
        return SWITCHING.store(false, Relaxed);
    }
    open_switcher(back, true);
}

pub(super) unsafe fn sw_handle_char(vk: u32, ctrl: bool) {
    let sw = SWWND.get();
    if IsWindowVisible(sw) == 0 {
        return;
    }
    if vk == VK_TAB as u32 && ctrl {
        SW_ALL_DESKTOPS.set(!SW_ALL_DESKTOPS.get());
        let (v, mon) = gather_switcher_windows();
        SW_ALL.set(v);
        SW_MON.set(mon);
        apply_sw_filter(sw, false, true);
        return;
    }
    let q_empty = SW_QUERY.with_borrow(|q| q.is_empty());
    if q_empty && (0x31..=0x39).contains(&vk) {
        let idx = (vk - 0x31) as usize;
        let has = SW.with_borrow(|(v, _)| idx < v.len());
        if has {
            SW.with_borrow_mut(|(_, i)| *i = idx);
            SWITCHING.store(false, Relaxed);
            if GetAsyncKeyState(VK_MENU as i32) < 0 {
                keys(&[0xE8]);
            }
            alt_done(false);
            return;
        }
    }
    if q_empty && vk == b'W' as u32 && !ctrl {
        alt_close(SW.with_borrow(|(_, i)| *i));
        return;
    }
    let mut changed = false;
    SW_QUERY.with_borrow_mut(|q| {
        if vk == VK_BACK as u32 {
            changed = q.pop().is_some();
        } else if vk == VK_SPACE as u32 {
            if !q.is_empty() && !q.ends_with(' ') {
                q.push(' ');
                changed = true;
            }
        } else if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) {
            q.push((vk as u8 as char).to_ascii_lowercase());
            changed = true;
        }
    });
    if changed {
        apply_sw_filter(sw, false, false);
    }
}

/// Sizes the switcher for its windows (centered on its monitor) and puts the live previews on the cards.
pub(super) unsafe fn sw_layout(sw: HWND) {
    SW_HOVER.set(None);
    SW_PT.set(Some(cursor()));
    let mon = SW_MON.get();
    let (scr, sch) = (mon.right - mon.left, mon.bottom - mon.top);
    let pad = sc(thumbs::GAP) + sc(4);
    let hdr_h = if sw_header_text().is_some() { sc(34) } else { 0 };
    let wins = SW.with_borrow(|(v, _)| v.clone());
    let k = if opt(Opt::BigAltTab) != 0 { 5 } else { 3 }; // halves: bigger than the hover previews (#190)
    let (mut rects, tw, th) = thumbs::grid(wins.len(), scr * 9 / 10 - 2 * pad, sch * 8 / 10 - 2 * pad - hdr_h, sc(thumbs::CARD_W * k / 2), sc(thumbs::CARD_H * k / 2), sc(thumbs::GAP));
    rects.iter_mut().for_each(|r| *r = RECT { left: r.left + pad, top: r.top + pad + hdr_h, right: r.right + pad, bottom: r.bottom + pad + hdr_h });
    let (w, h) = (tw.max(sc(280)) + 2 * pad, th.max(sc(60)) + 2 * pad + hdr_h);
    SW_CARDS.with_borrow_mut(|(_, ids)| thumbs::unregister(sw, ids));
    SetWindowRgn(sw, CreateRoundRectRgn(0, 0, w + 1, h + 1, rr(18), rr(18)), 1);
    SetWindowPos(sw, HWND_TOPMOST, mon.left + (scr - w) / 2, mon.top + (sch - h) / 2, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let ids = thumbs::register(sw, &wins, &rects);
    SW_CARDS.set((rects, ids));
}

/// Request a normal close without activating the target. The app may cancel, so wait for its window to go away.
pub(super) unsafe fn alt_close(index: usize) {
    let w = SW.with_borrow(|(v, _)| v.get(index).copied());
    if let Some(w) = w {
        SW_ALL.with_borrow_mut(|all| all.retain(|&x| x != w));
        PostMessageW(w, WM_CLOSE, 0, 0);
    }
}

pub(super) unsafe fn sw_remove_window(w: HWND) {
    let empty = SW.with_borrow_mut(|(v, i)| {
        let index = v.iter().position(|&candidate| candidate == w)?;
        v.remove(index);
        *i = (*i - usize::from(index < *i)).min(v.len().saturating_sub(1));
        Some(v.is_empty())
    });
    if empty == Some(true) {
        alt_done(true);
        SWITCHING.store(false, Relaxed);
    } else if empty == Some(false) {
        sw_layout(SWWND.get());
        InvalidateRect(SWWND.get(), null(), 0);
    }
}

/// Alt released: switch to the selected window (restored if minimized). Esc: just close.
pub(super) unsafe fn alt_done(cancel: bool) {
    ShowWindow(SWWND.get(), SW_HIDE);
    KillTimer(SWWND.get(), SW_CLIP_TIMER);
    SW_HOVER.set(None);
    SW_CLOSE_PRESS.set(None);
    SW_CARDS.with_borrow_mut(|(r, ids)| {
        thumbs::unregister(SWWND.get(), ids);
        r.clear();
    });
    SW_ALL.with_borrow_mut(|a| a.clear());
    SW_QUERY.with_borrow_mut(|q| q.clear());
    SW_SAME_APP.set(false);
    SW_ALL_DESKTOPS.set(false);
    let (v, i) = SW.take();
    let target = v.get(i).copied().filter(|&w| !cancel && IsWindowVisible(w) != 0);
    if let Some(w) = target {
        if w as isize != FS_WND.get() {
            FS_LEFT.set(now_ms()); // the user left the fullscreen window: no settling wait (#269)
        }
        bring(w);
    }
    // we took the focus and made the switcher activatable because a game was clipping the pointer: put the style back,
    // return the focus to that game on Esc, and give it its mouse-look clip back when we stay on / return to it
    if let Some((c, fg)) = SW_CLIP.take() {
        let sw = SWWND.get();
        let ex = GetWindowLongW(sw, GWL_EXSTYLE) as u32;
        SetWindowLongW(sw, GWL_EXSTYLE, (ex | WS_EX_NOACTIVATE) as i32);
        let return_to_game = cancel && IsWindowVisible(fg) != 0;
        if return_to_game {
            force_fg(fg);
        }
        if return_to_game || target == Some(fg) {
            ClipCursor(&c);
        }
    }
}

pub(super) unsafe extern "system" fn sw_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { sw_body(hwnd, msg, wp, lp) }))
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

pub(super) unsafe fn sw_body(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
    let at = || SW_CARDS.with_borrow(|(r, _)| thumbs::card_at(r, x, y));
    let close_at = |k| SW_CARDS.with_borrow(|(r, _)| {
        let c = thumbs::close_rect(&r[k]);
        x >= c.left && x < c.right && y >= c.top && y < c.bottom
    });
    let close_shown = |k| SW_HOVER.get() == Some(k) || SW.with_borrow(|(_, i)| *i == k);
    match msg {
        WM_GETOBJECT => {
            let r = winrust_common::uia::handle_getobject(hwnd, wp, lp);
            if r != 0 {
                return r;
            }
        }
        WM_PAINT => {
            let hdr = sw_header_text();
            SW.with_borrow(|(v, sel)| SW_CARDS.with_borrow(|(r, ids)| thumbs::paint_ext(hwnd, v, r, ids, Some(*sel), SW_HOVER.get(), hdr.as_deref(), true)));
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_MOUSEMOVE => {
            if SW_PT.get().is_some_and(|p| nudged(p, cursor(), sc(10))) {
                return 0;
            }
            SW_PT.set(None);
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            let hit = at();
            let hover_changed = SW_HOVER.replace(hit) != hit;
            // Even when hovering does not pick a window, show which card can be closed.
            let selection_changed = opt(Opt::NoAltHover) == 0 && hit.is_some_and(|k|
                SW.with_borrow_mut(|(_, i)| std::mem::replace(i, k)) != k);
            if hover_changed || selection_changed {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSELEAVE => {
            if SW_HOVER.take().is_some() { InvalidateRect(hwnd, null(), 0); }
        }
        WM_LBUTTONDOWN => {
            let hit = at().filter(|&k| close_at(k) && close_shown(k));
            SW_CLOSE_PRESS.set(hit.and_then(|k| SW.with_borrow(|(v, _)| v.get(k).copied())));
        }
        WM_LBUTTONUP => {
            let pressed = SW_CLOSE_PRESS.take();
            let Some(k) = at() else { return 0 };
            if let Some(w) = pressed {
                if close_at(k) && SW.with_borrow(|(v, _)| v.get(k) == Some(&w)) {
                    alt_close(k);
                }
            } else {
                SW.with_borrow_mut(|(_, i)| *i = k);
                SWITCHING.store(false, Relaxed);
                if GetAsyncKeyState(VK_MENU as i32) < 0 {
                    keys(&[0xE8]); // Alt is still down: its release must not open the menu bar of the app we switch to
                }
                alt_done(false);
            }
        }
        WM_MBUTTONUP => { if let Some(k) = at() { alt_close(k); } }
        WM_MOUSEWHEEL => alt_tab((wp >> 16) as i16 > 0),
        WM_TIMER if wp == SW_CLIP_TIMER => { ClipCursor(null()); }
        _ if msg == winrust_common::config::msg() => {
            winrust_common::config::reload();
            snapzones::sync_from_config();
            workspaces::update_focus_highlight(GetForegroundWindow());
            let tid = KB_TID.load(Relaxed);
            if tid != 0 {
                windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(tid, WM_SYNC_WHEEL, 0, 0);
            }
            return 0;
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
