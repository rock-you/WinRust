//! Built-in "Always on top" for any window (#3943): toggle via shortcut or app menu,
//! with an optional Windows 11 accent border on pinned windows.

use crate::*;
use std::cell::RefCell;

const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_COLOR_DEFAULT: u32 = 0xFFFF_FFFF;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pinned {
    hwnd: isize,
    pid: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowProbe {
    AliveTopmost,
    AliveNotTopmost,
    Gone,
}

thread_local! {
    static PINNED: RefCell<Vec<Pinned>> = const { RefCell::new(Vec::new()) };
}

fn border_on() -> bool {
    opt(Opt::NoAlwaysOnTopBorder) == 0
}

fn is_shell_class(class: &str) -> bool {
    crate::fullscreen::is_desktop_class(class) || matches!(class, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

fn track_upsert(list: &mut Vec<Pinned>, hwnd: isize, pid: u32) {
    if let Some(entry) = list.iter_mut().find(|e| e.hwnd == hwnd) {
        entry.pid = pid;
    } else {
        list.push(Pinned { hwnd, pid });
    }
}

fn track_remove(list: &mut Vec<Pinned>, hwnd: isize) -> bool {
    let before = list.len();
    list.retain(|e| e.hwnd != hwnd);
    list.len() != before
}

fn reconcile<F: FnMut(isize, u32) -> WindowProbe>(list: &mut Vec<Pinned>, mut probe: F) -> Vec<isize> {
    let mut restore = Vec::new();
    list.retain(|e| match probe(e.hwnd, e.pid) {
        WindowProbe::AliveTopmost => true,
        WindowProbe::AliveNotTopmost => {
            restore.push(e.hwnd);
            false
        }
        WindowProbe::Gone => false,
    });
    restore
}

fn all_are_topmost<T: Copy, F: FnMut(T) -> Option<bool>>(wins: &[T], mut check: F) -> bool {
    let mut seen = false;
    for &w in wins {
        if let Some(top) = check(w) {
            seen = true;
            if !top {
                return false;
            }
        }
    }
    seen
}

pub(crate) unsafe fn is_topmost(w: HWND) -> bool {
    !w.is_null() && IsWindow(w) != 0 && (GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST) != 0
}

pub(crate) unsafe fn all_topmost(wins: &[HWND]) -> bool {
    all_are_topmost(wins, |w| {
        (!w.is_null() && IsWindow(w) != 0 && IsHungAppWindow(w) == 0).then(|| is_topmost(w))
    })
}

unsafe fn window_class(w: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(w, buf.as_mut_ptr(), buf.len() as i32) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

pub(crate) unsafe fn target_foreground() -> Option<HWND> {
    let raw = GetForegroundWindow();
    if raw.is_null() {
        return None;
    }
    let root = GetAncestor(raw, GA_ROOT);
    let w = if !root.is_null() { root } else { raw };
    if IsWindow(w) == 0 || IsWindowVisible(w) == 0 || IsIconic(w) != 0 || IsHungAppWindow(w) != 0 {
        return None;
    }
    if pid_of(w) == std::process::id() || is_shell_class(&window_class(w)) {
        return None;
    }
    Some(w)
}

unsafe fn set_border(w: HWND, show: bool) {
    if w.is_null() || IsWindow(w) == 0 || IsHungAppWindow(w) != 0 {
        return;
    }
    let color = if show { pal().accent } else { DWMWA_COLOR_DEFAULT };
    let _ = DwmSetWindowAttribute(w, DWMWA_BORDER_COLOR, &color as *const u32 as *const _, size_of::<u32>() as u32);
}

unsafe fn raise_bars() {
    if FULLSCREEN.load(Relaxed) {
        return;
    }
    let bar = BAR.load(Relaxed) as HWND;
    if !bar.is_null() && IsWindowVisible(bar) != 0 {
        SetWindowPos(bar, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    second::raise();
}

unsafe fn apply_window(w: HWND, on: bool) -> bool {
    if w.is_null() || IsWindow(w) == 0 || IsHungAppWindow(w) != 0 {
        return false;
    }
    let pid = pid_of(w);
    if pid == 0 || pid == std::process::id() || is_shell_class(&window_class(w)) {
        return false;
    }
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    if SetWindowPos(w, after, 0, 0, 0, 0, flags) == 0 {
        return false;
    }
    if on {
        PINNED.with_borrow_mut(|v| track_upsert(v, w as isize, pid));
        if border_on() {
            set_border(w, true);
        }
        raise_bars();
    } else if PINNED.with_borrow_mut(|v| track_remove(v, w as isize)) {
        set_border(w, false);
    }
    true
}

fn notice_text(on: bool) -> String {
    if on {
        t!("Поверх всех окон: вкл", "Always on top: On", ar: "دائمًا في المقدمة: تشغيل", ja: "常に手前に表示: オン", pt: "Sempre no topo: ativado", zh: "窗口置顶：开", tw: "視窗置頂：開", ko: "항상 위: 켜짐", uk: "Поверх усіх вікон: увімк.", es: "Siempre visible: activado", fr: "Toujours au premier plan : activé", de: "Immer im Vordergrund: Ein", tr: "Her zaman üstte: Açık", pl: "Zawsze na wierzchu: wł.").into()
    } else {
        t!("Поверх всех окон: выкл", "Always on top: Off", ar: "دائمًا في المقدمة: إيقاف", ja: "常に手前に表示: オフ", pt: "Sempre no topo: desativado", zh: "窗口置顶：关", tw: "視窗置頂：關", ko: "항상 위: 꺼짐", uk: "Поверх усіх вікон: вимк.", es: "Siempre visible: desactivado", fr: "Toujours au premier plan : désactivé", de: "Immer im Vordergrund: Aus", tr: "Her zaman üstte: Kapalı", pl: "Zawsze na wierzchu: wył.").into()
    }
}

pub(crate) unsafe fn toggle_foreground(bar: HWND) {
    let Some(w) = target_foreground() else {
        return;
    };
    let next = !is_topmost(w);
    if apply_window(w, next) {
        say(bar, notice_text(next));
    }
}

pub(crate) unsafe fn set_windows(wins: &[HWND], on: bool) {
    for &w in wins {
        apply_window(w, on);
    }
}

unsafe fn probe_window(hwnd: isize, pid: u32) -> WindowProbe {
    let w = hwnd as HWND;
    if IsWindow(w) == 0 || pid_of(w) != pid {
        return WindowProbe::Gone;
    }
    if is_topmost(w) { WindowProbe::AliveTopmost } else { WindowProbe::AliveNotTopmost }
}

pub(crate) unsafe fn prune() {
    let restore = PINNED.with_borrow_mut(|v| reconcile(v, |h, p| probe_window(h, p)));
    for h in restore {
        set_border(h as HWND, false);
    }
}

pub(crate) unsafe fn sync_borders() {
    prune();
    let show = border_on();
    let active: Vec<HWND> = PINNED.with_borrow(|v| v.iter().map(|p| p.hwnd as HWND).collect());
    for w in active {
        set_border(w, show);
    }
}

pub(crate) unsafe fn cleanup() {
    let drained: Vec<Pinned> = PINNED.with_borrow_mut(std::mem::take);
    for p in drained {
        let w = p.hwnd as HWND;
        if IsWindow(w) != 0 && pid_of(w) == p.pid {
            set_border(w, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_classes_are_rejected() {
        for cls in ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            assert!(is_shell_class(cls));
        }
        assert!(!is_shell_class("Notepad"));
        assert!(!is_shell_class("Chrome_WidgetWin_1"));
    }

    #[test]
    fn track_upsert_and_remove_deduplicate() {
        let mut list = Vec::new();
        track_upsert(&mut list, 10, 100);
        track_upsert(&mut list, 10, 200);
        assert_eq!(list, vec![Pinned { hwnd: 10, pid: 200 }]);
        assert!(track_remove(&mut list, 10));
        assert!(!track_remove(&mut list, 10));
        assert!(list.is_empty());
    }

    #[test]
    fn reconcile_restores_only_alive_unpinned_windows() {
        let mut list = vec![
            Pinned { hwnd: 1, pid: 10 },
            Pinned { hwnd: 2, pid: 20 },
            Pinned { hwnd: 3, pid: 30 },
        ];
        let restore = reconcile(&mut list, |h, _| match h {
            1 => WindowProbe::AliveTopmost,
            2 => WindowProbe::AliveNotTopmost,
            _ => WindowProbe::Gone,
        });
        assert_eq!(list, vec![Pinned { hwnd: 1, pid: 10 }]);
        assert_eq!(restore, vec![2]);
    }

    #[test]
    fn all_are_topmost_requires_non_empty_responsive_and_all_pinned() {
        assert!(!all_are_topmost(&[] as &[isize], |_| Some(true)));
        assert!(!all_are_topmost(&[1, 2], |_| None));
        assert!(all_are_topmost(&[1, 2], |h| Some(h == 1 || h == 2)));
        assert!(all_are_topmost(&[1, 2], |h| if h == 2 { None } else { Some(true) }));
        assert!(!all_are_topmost(&[1, 2], |h| Some(h == 1)));
    }
}
