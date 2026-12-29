//! Desktop host detection (Win11 24H2/25H2 Raised Desktop, rust-explorer, Win10/23H2) and Z-order guard.

use super::wide;
use std::{
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::*,
    },
};

/// Re-assert Z-order below `SHELLDLL_DefView` on Win11 24H2/25H2 Raised Desktop.
pub(super) const WM_ZORDER: u32 = WM_APP + 2;

const SPAWN_WORKERW: u32 = 0x052C;

static HOOK_PROGMAN: AtomicUsize = AtomicUsize::new(0);
static HOOK_DEFVIEW: AtomicUsize = AtomicUsize::new(0);
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
static ZORDER_PENDING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Host<H = HWND> {
    /// Win11 24H2/25H2: `Progman` carries `WS_EX_NOREDIRECTIONBITMAP`; surfaces are layered children of `Progman`
    /// placed directly below `SHELLDLL_DefView`.
    RaisedDesktop { progman: H, defview: Option<H> },
    /// Win10/23H2 Explorer and `rust-explorer --desktop`: non-layered children inside `WorkerW`.
    LegacyWorkerW { workerw: H },
}

impl<H: Copy> Host<H> {
    pub(super) fn parent(&self) -> H {
        match *self {
            Host::RaisedDesktop { progman, .. } => progman,
            Host::LegacyWorkerW { workerw } => workerw,
        }
    }

    pub(super) fn is_raised(&self) -> bool {
        matches!(self, Host::RaisedDesktop { .. })
    }

    pub(super) fn defview(&self) -> Option<H> {
        match *self {
            Host::RaisedDesktop { defview, .. } => defview,
            Host::LegacyWorkerW { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct DesktopProbe<H> {
    pub progman: H,
    pub progman_ex_style: u32,
    pub defview: Option<H>,
    pub child_workerw: Option<H>,
    pub toplevel_workerw: Option<H>,
}

/// Pure host classification: `WS_EX_NOREDIRECTIONBITMAP` takes precedence over a child `WorkerW` because
/// Win11 24H2/25H2 `Progman` has both, while `rust-explorer --desktop` and Win10/23H2 do not set that style.
pub(super) fn select_host<H: Copy>(p: DesktopProbe<H>) -> Option<Host<H>> {
    if p.progman_ex_style & WS_EX_NOREDIRECTIONBITMAP != 0 {
        return Some(Host::RaisedDesktop { progman: p.progman, defview: p.defview });
    }
    if let Some(workerw) = p.child_workerw {
        return Some(Host::LegacyWorkerW { workerw });
    }
    p.toplevel_workerw.map(|workerw| Host::LegacyWorkerW { workerw })
}

/// `(dwExStyle, dwStyle)` for a wallpaper surface. Legacy `WorkerW` keeps `ex_style == 0`.
pub(super) fn surface_styles(raised: bool) -> (u32, u32) {
    if raised { (WS_EX_LAYERED, WS_CHILD | WS_CLIPSIBLINGS) } else { (0, WS_CHILD) }
}

/// Converts a display's virtual-screen rect `(l, t, r, b)` into `(x, y, w, h)` relative to the host's client origin.
pub(super) fn surface_rect_in_host(display: (i32, i32, i32, i32), host_origin: (i32, i32)) -> (i32, i32, i32, i32) {
    (display.0 - host_origin.0, display.1 - host_origin.1, display.2 - display.0, display.3 - display.1)
}

/// Minimal idempotent `(surface, insert_after)` moves to keep `surfaces` directly below `defview` in order.
/// Returns an empty list when every surface is already positioned correctly, preventing `REORDER` feedback loops.
pub(super) fn restack_plan<H: Copy + PartialEq>(
    defview: Option<H>,
    surfaces: &[H],
    mut next_after: impl FnMut(H) -> Option<H>,
) -> Vec<(H, Option<H>)> {
    let mut moves = Vec::new();
    let Some(mut anchor) = defview else {
        // Without DefView yet, leave surfaces in place until DefView appears instead of cycling z-order each tick.
        return moves;
    };
    let mut moved_prev = false;
    for &s in surfaces {
        if moved_prev || next_after(anchor) != Some(s) {
            moves.push((s, Some(anchor)));
            moved_prev = true;
        }
        anchor = s;
    }
    moves
}

/// Filters `SetWinEventHook` callbacks to top-level window structure events affecting `Progman` or `SHELLDLL_DefView`.
pub(super) fn should_restack_event(event: u32, id_object: i32, hwnd: usize, parent: usize, progman: usize, defview: usize) -> bool {
    if id_object != OBJID_WINDOW || hwnd == 0 || progman == 0 {
        return false;
    }
    if !matches!(event, EVENT_OBJECT_CREATE | EVENT_OBJECT_SHOW | EVENT_OBJECT_REORDER) {
        return false;
    }
    hwnd == progman || (defview != 0 && hwnd == defview) || parent == progman
}

fn non_null(h: HWND) -> Option<HWND> {
    (!h.is_null()).then_some(h)
}

pub(super) fn find_defview(progman: HWND) -> Option<HWND> {
    unsafe { non_null(FindWindowExW(progman, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null())) }
}

/// Finds the desktop host behind the icons, asking `Progman` to ensure its `WorkerW` exists first.
pub(super) fn detect() -> Option<Host<HWND>> {
    unsafe {
        let (progman_cls, worker_cls) = (wide("Progman"), wide("WorkerW"));
        let p = FindWindowW(progman_cls.as_ptr(), null());
        if p.is_null() {
            return None;
        }
        SendMessageTimeoutW(p, SPAWN_WORKERW, 0xD, 1, SMTO_ABORTIFHUNG, 1000, null_mut());
        let ex_style = GetWindowLongW(p, GWL_EXSTYLE) as u32;
        if ex_style & WS_EX_NOREDIRECTIONBITMAP != 0 {
            return select_host(DesktopProbe {
                progman: p,
                progman_ex_style: ex_style,
                defview: find_defview(p),
                child_workerw: None,
                toplevel_workerw: None,
            });
        }
        let child_workerw = non_null(FindWindowExW(p, null_mut(), worker_cls.as_ptr(), null()));
        let toplevel_workerw = if child_workerw.is_none() { find_toplevel_workerw() } else { None };
        select_host(DesktopProbe { progman: p, progman_ex_style: ex_style, defview: None, child_workerw, toplevel_workerw })
    }
}

unsafe fn find_toplevel_workerw() -> Option<HWND> {
    unsafe extern "system" fn find(w: HWND, out: LPARAM) -> i32 {
        unsafe {
            let view = wide("SHELLDLL_DefView");
            if FindWindowExW(w, null_mut(), view.as_ptr(), null()).is_null() {
                return 1;
            }
            *(out as *mut HWND) = FindWindowExW(null_mut(), w, wide("WorkerW").as_ptr(), null());
            0
        }
    }
    let mut found: HWND = null_mut();
    unsafe { EnumWindows(Some(find), &mut found as *mut _ as LPARAM) };
    non_null(found)
}

/// Ensures `surfaces` sit immediately below `SHELLDLL_DefView` when on Raised Desktop.
pub(super) fn restack(host: &mut Host<HWND>, surfaces: &[HWND]) {
    let Host::RaisedDesktop { progman, defview } = host else { return };
    unsafe {
        if defview.is_none_or(|dv| IsWindow(dv) == 0) {
            *defview = find_defview(*progman);
            HOOK_DEFVIEW.store(defview.map_or(0, |h| h as usize), Release);
        }
        let plan = restack_plan(*defview, surfaces, |h| non_null(GetWindow(h, GW_HWNDNEXT)));
        for (hwnd, after) in plan {
            SetWindowPos(hwnd, after.unwrap_or(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

pub(super) fn clear_pending() {
    ZORDER_PENDING.store(false, Release);
}

/// RAII `SetWinEventHook` guard active only on Win11 24H2/25H2 Raised Desktop.
pub(super) struct ZOrderGuard {
    hook: HWINEVENTHOOK,
    progman: HWND,
}

impl ZOrderGuard {
    pub(super) fn new() -> Self {
        Self { hook: null_mut(), progman: null_mut() }
    }

    pub(super) fn sync(&mut self, host: Option<Host<HWND>>) {
        match host {
            Some(Host::RaisedDesktop { progman, defview }) => {
                HOOK_DEFVIEW.store(defview.map_or(0, |h| h as usize), Release);
                if self.progman == progman && !self.hook.is_null() {
                    return;
                }
                self.unhook();
                unsafe {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(progman, &mut pid);
                    if pid == 0 {
                        return;
                    }
                    HOOK_PROGMAN.store(progman as usize, Release);
                    HOOK_THREAD.store(GetCurrentThreadId(), Release);
                    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
                    self.hook = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_REORDER, null_mut(), Some(win_event_proc), pid, 0, flags);
                    if !self.hook.is_null() {
                        self.progman = progman;
                    }
                }
            }
            _ => self.unhook(),
        }
    }

    fn unhook(&mut self) {
        if !self.hook.is_null() {
            unsafe { UnhookWinEvent(self.hook) };
            self.hook = null_mut();
        }
        self.progman = null_mut();
        HOOK_PROGMAN.store(0, Release);
        HOOK_DEFVIEW.store(0, Release);
        ZORDER_PENDING.store(false, Release);
    }
}

impl Drop for ZOrderGuard {
    fn drop(&mut self) {
        self.unhook();
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let progman = HOOK_PROGMAN.load(Acquire);
    let defview = HOOK_DEFVIEW.load(Acquire);
    let parent = if hwnd.is_null() { 0 } else { unsafe { GetParent(hwnd) as usize } };
    if should_restack_event(event, id_object, hwnd as usize, parent, progman, defview) && !ZORDER_PENDING.swap(true, AcqRel) {
        let tid = HOOK_THREAD.load(Acquire);
        if tid != 0 {
            unsafe { PostThreadMessageW(tid, WM_ZORDER, 0, 0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raised_desktop_wins_even_when_child_workerw_exists() {
        let host = select_host(DesktopProbe {
            progman: 10usize,
            progman_ex_style: WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW,
            defview: Some(20),
            child_workerw: Some(30),
            toplevel_workerw: Some(40),
        });
        assert_eq!(host, Some(Host::RaisedDesktop { progman: 10, defview: Some(20) }));
    }

    #[test]
    fn rust_explorer_desktop_stays_legacy_child_workerw() {
        let host = select_host(DesktopProbe {
            progman: 10usize,
            progman_ex_style: WS_EX_TOOLWINDOW,
            defview: Some(20),
            child_workerw: Some(30),
            toplevel_workerw: Some(40),
        });
        assert_eq!(host, Some(Host::LegacyWorkerW { workerw: 30 }));
    }

    #[test]
    fn win10_and_23h2_use_toplevel_workerw() {
        let host = select_host(DesktopProbe {
            progman: 10usize,
            progman_ex_style: 0,
            defview: None,
            child_workerw: None,
            toplevel_workerw: Some(40),
        });
        assert_eq!(host, Some(Host::LegacyWorkerW { workerw: 40 }));
    }

    #[test]
    fn missing_workerw_without_raised_desktop_returns_none() {
        let host = select_host(DesktopProbe {
            progman: 10usize,
            progman_ex_style: 0,
            defview: None,
            child_workerw: None,
            toplevel_workerw: None,
        });
        assert_eq!(host, None);
    }

    #[test]
    fn raised_desktop_without_defview_does_not_panic() {
        let host = select_host(DesktopProbe {
            progman: 10usize,
            progman_ex_style: WS_EX_NOREDIRECTIONBITMAP,
            defview: None,
            child_workerw: Some(30),
            toplevel_workerw: None,
        });
        assert_eq!(host, Some(Host::RaisedDesktop { progman: 10, defview: None }));
        let moves = restack_plan(None, &[100usize, 101], |h| if h == 100 { Some(30) } else { None });
        assert_eq!(moves, vec![]);
    }

    #[test]
    fn styles_only_enable_layered_for_raised_desktop() {
        assert_eq!(surface_styles(false), (0, WS_CHILD));
        assert_eq!(surface_styles(true), (WS_EX_LAYERED, WS_CHILD | WS_CLIPSIBLINGS));
    }

    #[test]
    fn surface_rect_handles_negative_virtual_desktop_origin() {
        // Secondary monitor at (-1920, -1080) sets Progman's client origin to (-1920, -1080).
        let origin = (-1920, -1080);
        assert_eq!(surface_rect_in_host((-1920, -1080, 0, 0), origin), (0, 0, 1920, 1080));
        assert_eq!(surface_rect_in_host((0, 0, 1920, 1080), origin), (1920, 1080, 1920, 1080));
        assert_eq!(surface_rect_in_host((-1920, 0, 0, 1080), (-1920, 0)), (0, 0, 1920, 1080));
    }

    #[test]
    fn restack_plan_is_idempotent_for_single_and_multi_monitor() {
        // Already ordered: defview(20) -> s1(100) -> s2(101) -> workerw(30)
        let next = |h| match h {
            20 => Some(100),
            100 => Some(101),
            101 => Some(30),
            _ => None,
        };
        assert_eq!(restack_plan(Some(20usize), &[100], next), vec![]);
        assert_eq!(restack_plan(Some(20usize), &[100, 101], next), vec![]);

        // Displaced: defview(20) -> workerw(30) -> s1(100) -> s2(101)
        // Moving s1 below defview leaves s2 behind workerw unless s2 is also chained after s1.
        let displaced = |h| match h {
            20 => Some(30),
            30 => Some(100),
            100 => Some(101),
            _ => None,
        };
        assert_eq!(restack_plan(Some(20usize), &[100, 101], displaced), vec![(100, Some(20)), (101, Some(100))]);
    }

    #[test]
    fn winevent_filter_accepts_progman_tree_and_ignores_unrelated() {
        let (pm, dv) = (10usize, 20usize);
        assert!(should_restack_event(EVENT_OBJECT_REORDER, OBJID_WINDOW, pm, 0, pm, dv));
        assert!(should_restack_event(EVENT_OBJECT_REORDER, OBJID_WINDOW, dv, pm, pm, dv));
        assert!(should_restack_event(EVENT_OBJECT_SHOW, OBJID_WINDOW, 30, pm, pm, dv));
        assert!(should_restack_event(EVENT_OBJECT_CREATE, OBJID_WINDOW, 30, pm, pm, dv));
        // Unrelated window, non-window object, or irrelevant event
        assert!(!should_restack_event(EVENT_OBJECT_REORDER, OBJID_WINDOW, 99, 88, pm, dv));
        assert!(!should_restack_event(EVENT_OBJECT_REORDER, OBJID_CLIENT, pm, 0, pm, dv));
        assert!(!should_restack_event(EVENT_OBJECT_DESTROY, OBJID_WINDOW, pm, 0, pm, dv));
        assert!(!should_restack_event(EVENT_OBJECT_REORDER, OBJID_WINDOW, 0, pm, pm, dv));
    }
}
