//! Whether a game owns a screen exclusively, and Windows `SHQueryUserNotificationState` classification.

use super::*;
use super::rules::{FgSample, fg_needs_exclusive_sample};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[link(name = "gdi32")]
unsafe extern "system" {
    /// d3dkmthk.h: TRUE while any device owns a video present source exclusively. No arguments; any process may ask.
    fn D3DKMTCheckExclusiveOwnership() -> u8;
}

static EXCLUSIVE_OWNED: AtomicBool = AtomicBool::new(false);

pub(crate) fn quns_is_fullscreen(state: i32) -> bool {
    matches!(state, 2..=4) // QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE
}

/// Exclusive Direct3D fullscreen or presentation mode only — borderless windowed games report `QUNS_BUSY` (2).
pub(crate) fn quns_is_exclusive_fullscreen(state: i32) -> bool {
    matches!(state, 3 | 4) // QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE
}

/// An ordinary app window: not a popup, and it kept its caption or its sizing border (#4136). A popup is exempted
/// from the exemption (#723): an exclusive-fullscreen game window can keep a frame, and raising the bar over it
/// would throw it out of full screen. Trade-off: a window that dropped both caption and border counts as before,
/// because a browser's fullscreen video does exactly that and style alone cannot tell it from an Electron app
/// momentarily dropping its frame while starting or maximizing. ChatGPT's measured steady style keeps the sizing
/// border (#3826), so it is exempt while maximized and while starting; a brief frame-drop is read as fullscreen
/// only until the frame returns.
fn ordinary_framed(style: u32) -> bool {
    style & WS_POPUP == 0 && !bare(style)
}

/// The one QUNS decision every consumer shares (#4136): `state` counts as fullscreen (or, with `exclusive`, as
/// exclusive fullscreen) unless the foreground window of `style` is an ordinary framed app window reporting
/// `QUNS_BUSY` or `QUNS_RUNNING_D3D_FULL_SCREEN` about its own composited window. Presentation mode (4) is a
/// deliberate fullscreen state, never such an artifact, so it always counts. No `zoomed` input: a framed window
/// is ordinary at startup too, maximized or not.
pub(super) fn quns_counts(state: i32, style: u32, exclusive: bool) -> bool {
    let base = if exclusive { quns_is_exclusive_fullscreen(state) } else { quns_is_fullscreen(state) };
    base && (state == 4 || !ordinary_framed(style))
}

/// Style of the foreground window, 0 when there is none — bare, so QUNS counts as it did (#4136).
unsafe fn foreground_style() -> u32 {
    let fg = GetForegroundWindow();
    if fg.is_null() { 0 } else { GetWindowLongW(fg, GWL_STYLE) as u32 }
}

/// True when Windows reports a fullscreen game, video, or presentation via `SHQueryUserNotificationState`,
/// unless the window in front is an ordinary framed app one (#4136).
pub(crate) unsafe fn quns_fullscreen() -> bool {
    let mut q = 0;
    windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut q) >= 0 && quns_counts(q, foreground_style(), false)
}

/// True when Windows reports exclusive Direct3D fullscreen or presentation mode via `SHQueryUserNotificationState`,
/// unless the window in front is an ordinary framed app one (#4136).
pub(crate) unsafe fn quns_exclusive_fullscreen() -> bool {
    let mut q = 0;
    windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut q) >= 0 && quns_counts(q, foreground_style(), true)
}

/// Raw `state` read through the shared decision (#4136): a framed app window's BUSY/D3D report becomes
/// QUNS_ACCEPTS_NOTIFICATIONS (5), so gates that branch on the state itself (toasts, missed reminders) agree
/// with `quns_counts` instead of suppressing themselves for a ChatGPT window.
pub(super) fn effective_quns_state(state: i32, style: u32) -> i32 {
    if matches!(state, 2 | 3) && !quns_counts(state, style, false) { 5 } else { state }
}

/// `SHQueryUserNotificationState` as `effective_quns_state` reads it (#4136); None when Windows gave no answer.
pub(crate) unsafe fn effective_quns() -> Option<i32> {
    let mut q = 0;
    if windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut q) < 0 { return None; }
    Some(effective_quns_state(q, foreground_style()))
}

/// Whether asking the graphics kernel (`D3DKMTCheckExclusiveOwnership`) can still change the answer. As a defensive
/// guard (#4025: the reporter's wake premise did not reproduce in a controlled A/B, so this is not a proven cure for
/// the stutter) the kernel is not polled in the steady state: it runs only when QUNS itself is ambiguous
/// (`QUNS_BUSY` / `QUNS_PRESENTATION_MODE`) or the bar already sees a fullscreen window (QUNS gives no useful answer
/// under WinRust, with no Explorer tray, and never answers `QUNS_RUNNING_D3D_FULL_SCREEN` there), and never when QUNS
/// already confirms exclusive ownership. No adapter power state may suppress the question: an exclusive game can run
/// on a different adapter than a sleeping one, and skipping the kernel then would show popups over it (#723).
pub(crate) fn should_query_kernel_ownership(quns: Option<i32>, fullscreen_window: bool) -> bool {
    match quns {
        Some(3) => false, // QUNS_RUNNING_D3D_FULL_SCREEN
        Some(q) if quns_is_fullscreen(q) => true,
        _ => fullscreen_window,
    }
}

/// QUNS credit for exclusive ownership after the shared framed-app filter (#4136). The raw state is kept for
/// `should_query_kernel_ownership`: `QUNS_BUSY` is still ambiguous for the graphics kernel even when the window in
/// front is an ordinary framed app whose report earns no fullscreen credit itself.
fn quns_for_exclusive(raw_quns: Option<i32>, style: u32) -> Option<i32> {
    raw_quns.filter(|&state| quns_counts(state, style, true))
}

/// `quns`: Windows' notification state, if it gave one; `kernel`: the graphics kernel says a screen is owned.
pub(super) fn owns_the_screen(quns: Option<i32>, kernel: bool) -> bool {
    kernel || quns == Some(3) // QUNS_RUNNING_D3D_FULL_SCREEN
}

/// Last kernel exclusive-ownership answer, for `notify_state` (which must not call D3DKMT itself, #4025).
pub(crate) fn cached_exclusive_ownership() -> bool {
    EXCLUSIVE_OWNED.load(Relaxed)
}

/// Whether the graphics kernel says a device owns a video present source exclusively.
pub(crate) unsafe fn exclusive_ownership() -> bool {
    let v = D3DKMTCheckExclusiveOwnership() != 0;
    EXCLUSIVE_OWNED.store(v, Relaxed);
    v
}

unsafe fn fg_sample(fg: HWND) -> FgSample {
    let mut rect: RECT = zeroed();
    if fg.is_null() || GetWindowRect(fg, &mut rect) == 0 {
        rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    }
    let style = if fg.is_null() { 0 } else { GetWindowLongW(fg, GWL_STYLE) as u32 };
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let monitor = if !fg.is_null() && GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
        [mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom]
    } else {
        [0, 0, 0, 0]
    };
    FgSample { fg: fg as isize, style, rect: [rect.left, rect.top, rect.right, rect.bottom], monitor }
}

/// Samples `exclusive_ownership()` when the foreground window, its style, rect or monitor changed (Alt+Enter can
/// enter exclusive fullscreen in the same window), when the shared policy says the kernel can still change the answer
/// (QUNS ambiguous or a fullscreen window is in front, so in-place exclusive toggles are noticed), or while the cached
/// answer is true so leaving exclusive ownership is seen too. Never polls the kernel on an unchanged idle desktop.
/// Returns the current kernel exclusive-ownership answer after this observation.
pub(crate) unsafe fn sample_exclusive_on_fg(fg: HWND) -> bool {
    thread_local! { static LAST: std::cell::Cell<Option<FgSample>> = const { std::cell::Cell::new(None) }; }
    let cur = fg_sample(fg);
    let changed = LAST.with(|last| { let changed = fg_needs_exclusive_sample(last.get(), cur); last.set(Some(cur)); changed });
    let mut q = 0;
    let quns = (windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut q) >= 0).then_some(q);
    let fullscreen_window = crate::FULLSCREEN.load(Relaxed);
    if !changed && !should_query_kernel_ownership(quns, fullscreen_window) && !cached_exclusive_ownership() {
        return false;
    }
    exclusive_ownership()
}

/// A game owns a screen exclusively: not a borderless window, and not a game under "fullscreen optimizations", which
/// Windows composes like one. A window raised over such a game makes it lose full screen and minimize (#723), so what
/// is only shown, not needed, stays away. Two answers that do not depend on each other, and either is enough: Windows'
/// notification state and the graphics kernel's own.
pub(crate) unsafe fn exclusive_fullscreen() -> bool {
    let mut q = 0;
    let raw_quns = (windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut q) >= 0).then_some(q);
    // No kernel poll on the idle desktop (#4025): ask it only when QUNS is ambiguous or a fullscreen window is in
    // front, so the steady state (e.g. QUNS=1 with no fullscreen window under WinRust) never reaches the kernel.
    // Gate on the raw QUNS state: a framed foreground app's BUSY report is still ambiguous for kernel ownership.
    let fullscreen_window = crate::FULLSCREEN.load(std::sync::atomic::Ordering::Relaxed);
    // Route through `exclusive_ownership()` so a sampled kernel answer also refreshes the cache `notify_state` reads (#4004).
    let kernel = should_query_kernel_ownership(raw_quns, fullscreen_window) && exclusive_ownership();
    // The QUNS half goes through the shared decision (#4136); a rejected report is None and claims no ownership.
    let quns = quns_for_exclusive(raw_quns, foreground_style());
    owns_the_screen(quns, kernel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_framed_app_window_gets_no_quns_credit_but_games_and_video_keep_it() {
        // ChatGPT/Electron steady style (#3826): no caption, sizing border kept, not a popup — maximized or starting.
        let chatgpt = 0x1507_0000;
        let framed = WS_VISIBLE | WS_CAPTION | WS_THICKFRAME;
        for style in [chatgpt, framed] {
            assert!(!quns_counts(3, style, false), "D3D report for {style:#x}");
            assert!(!quns_counts(3, style, true), "D3D report for {style:#x}");
            assert!(!quns_counts(2, style, false), "busy report for {style:#x}");
            assert!(quns_counts(4, style, true), "presentation still counts for {style:#x}");
        }
        // Bare windows keep the credit: a browser's fullscreen video, maximized and frameless.
        let bare_video = WS_VISIBLE | WS_MAXIMIZE;
        assert!(quns_counts(3, bare_video, true) && quns_counts(2, bare_video, false));
        // A popup keeps the credit even with a frame (#723): an exclusive game window at the display size.
        let popup_game = WS_VISIBLE | WS_POPUP | WS_CAPTION | WS_THICKFRAME;
        assert!(quns_counts(3, popup_game, true) && quns_counts(2, popup_game, false));
        let bare_popup = WS_VISIBLE | WS_POPUP;
        assert!(quns_counts(3, bare_popup, true));
        // The exclusive flavour still refuses merely busy, whatever the window.
        assert!(!quns_counts(2, bare_popup, true));
        // No fullscreen state, no credit, whatever the window.
        for state in [0, 1, 5, 6, 7] {
            assert!(!quns_counts(state, bare_popup, false) && !quns_counts(state, chatgpt, true), "{state}");
        }
        // No foreground window (style 0, bare) counts as before.
        assert!(quns_counts(3, 0, true));
    }

    #[test]
    fn a_framed_app_window_busy_or_d3d_report_reads_as_accepting_notifications() {
        let chatgpt = 0x1507_0000;
        let framed = WS_VISIBLE | WS_CAPTION | WS_THICKFRAME;
        for style in [chatgpt, framed] {
            assert_eq!(effective_quns_state(3, style), 5, "D3D report for {style:#x}");
            assert_eq!(effective_quns_state(2, style), 5, "busy report for {style:#x}");
            // Everything else is read as Windows reports it.
            for state in [0, 1, 4, 5, 6, 7] {
                assert_eq!(effective_quns_state(state, style), state, "{state} for {style:#x}");
            }
        }
        // Bare video and framed popups keep their fullscreen states.
        for style in [WS_VISIBLE | WS_MAXIMIZE, WS_VISIBLE | WS_POPUP | WS_CAPTION | WS_THICKFRAME, 0] {
            assert_eq!(effective_quns_state(3, style), 3, "{style:#x}");
            assert_eq!(effective_quns_state(2, style), 2, "{style:#x}");
        }
    }

    #[test]
    fn a_game_owns_the_screen_when_either_answer_says_so() {
        assert!(owns_the_screen(Some(3), false)); // Windows: a Direct3D app in exclusive full screen
        assert!(owns_the_screen(Some(5), true) && owns_the_screen(None, true)); // the graphics kernel
        // a fullscreen window, a presentation, nothing at all: none of them owns it
        for quns in [None, Some(1), Some(2), Some(4), Some(5), Some(6), Some(7)] {
            assert!(!owns_the_screen(quns, false), "{quns:?}");
        }
    }

    #[test]
    fn kernel_ownership_check_skips_desktop_and_known_exclusive_only() {
        // steady state: no fullscreen window and a desktop QUNS state never touch the kernel (#4025)
        for quns in [None, Some(0), Some(1), Some(5), Some(6), Some(7), Some(99)] {
            assert!(!should_query_kernel_ownership(quns, false), "{quns:?}");
        }
        // QUNS_RUNNING_D3D_FULL_SCREEN (3) already confirms exclusive ownership without the kernel
        assert!(!should_query_kernel_ownership(Some(3), false));
        assert!(!should_query_kernel_ownership(Some(3), true));
        // QUNS_BUSY (2) / QUNS_PRESENTATION_MODE (4): the kernel tells them from exclusive fullscreen
        for quns in [Some(2), Some(4)] {
            assert!(should_query_kernel_ownership(quns, false), "{quns:?}");
            assert!(should_query_kernel_ownership(quns, true), "{quns:?}");
        }
        // QUNS gives nothing useful (failure, or the tray's answer under WinRust, which is never 3): a fullscreen
        // window in front is the signal, so a real exclusive game still reaches the kernel
        for quns in [None, Some(1), Some(5)] {
            assert!(should_query_kernel_ownership(quns, true), "{quns:?}");
        }
    }

    #[test]
    fn framed_app_quns_report_still_reaches_the_kernel_but_claims_no_ownership() {
        let chatgpt = 0x1507_0000;
        // BUSY from an ordinary framed foreground app earns no QUNS credit, but remains ambiguous for the kernel.
        assert!(should_query_kernel_ownership(Some(2), false));
        assert_eq!(quns_for_exclusive(Some(2), chatgpt), None);
        assert!(!owns_the_screen(None, false));
        assert!(owns_the_screen(None, true));
        // The raw D3D report still skips the kernel poll like any confirmed D3D fullscreen state.
        assert!(!should_query_kernel_ownership(Some(3), false));
        assert_eq!(quns_for_exclusive(Some(3), chatgpt), None);
        // Bare games/video and popup games keep their D3D/presentation QUNS credit after the shared filter; a
        // merely BUSY report never earns exclusive credit, whatever the window style.
        for style in [WS_VISIBLE | WS_MAXIMIZE, WS_VISIBLE | WS_POPUP | WS_CAPTION | WS_THICKFRAME] {
            assert_eq!(quns_for_exclusive(Some(2), style), None);
            assert_eq!(quns_for_exclusive(Some(3), style), Some(3));
            assert_eq!(quns_for_exclusive(Some(4), style), Some(4));
        }
    }
}
