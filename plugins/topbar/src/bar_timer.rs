//! topbar: WM_TIMER dispatch for the main bar window.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

pub(super) unsafe fn on_timer(hwnd: HWND, wp: WPARAM) {
    match wp {
        _ if wp == DIM_TIMER => dim::tick(hwnd),
        _ if wp == 41 => mac::width_step(hwnd),
        _ if wp == 43 => {
            KillTimer(hwnd, 43);
            liquid::refresh(hwnd);
            InvalidateRect(hwnd, null(), 0);
        }
        _ if wp == 42 => {
            KillTimer(hwnd, 42);
            let h = HOT.get();
            if h >= 1 && !fly::any_open() && thumbs::show_preview(h, tip_cx(&bar_layout(hwnd), h)) {
                hide_tip(hwnd);
            }
        }
        _ if wp == 2 && mac_dock() => {
            KillTimer(hwnd, 2);
            let h = HOT.get();
            if h != NONE && !(h == SEARCH && mac::search().2) && !fly::any_open() {
                if thumbs::preview_of() == h {
                    return; // back on the app whose previews are open: they say more than its name
                }
                thumbs::hide_preview(); // another app's
                let cx = tip_cx(&bar_layout(hwnd), h);
                show_tip(if h >= 0 { mac::label(h) } else { tip_text(h) }, cx, false);
                if h >= 1 {
                    SetTimer(hwnd, 42, bar_input::hover_ms(opt(Opt::PreviewDelay), true).1, None);
                }
            }
        }
        _ if wp == 2 => {
            KillTimer(hwnd, 2);
            let h = HOT.get();
            if h != NONE && !fly::any_open() {
                let cx = tip_cx(&bar_layout(hwnd), h);
                // an app button with windows shows their live previews (#92), anything else its tip
                if !thumbs::show_preview(h, cx) {
                    thumbs::hide_preview();
                    show_tip(tip_text(h), cx, false);
                }
            }
        }
        _ if wp == 6 => {
            // the volume readout after a wheel turn, a screenshot's notice (which waits while the pointer is on it)
            if shot::notice_on() {
                shot::notice_tick(hwnd); // the fade line ticks, the pointer's presence holds it, the end brings the next shot up
            } else {
                let (mut pt, mut tr): (POINT, RECT) = (zeroed(), zeroed());
                GetCursorPos(&mut pt);
                GetWindowRect(TIPWND.get(), &mut tr);
                if !popups::tip_is_osd() && pt.x >= tr.left && pt.x < tr.right && pt.y >= tr.top && pt.y < tr.bottom {
                    SetTimer(hwnd, 6, 1000, None);
                } else {
                    KillTimer(hwnd, 6);
                    shot::forget_notice();
                    hide_tip(hwnd);
                }
            }
        }
        _ if wp == 3 => {
            tiler::watch();
            fs_update(hwnd);
        }
        _ if wp == tray::hover::TIMER => tray::hover::show(hwnd),
        _ if wp == 44 => edge_watch(hwnd),
        _ if wp == 45 => drop_target::bring_rest(hwnd), // a drag rested on an app button: its first window comes forward
        _ if wp == 46 => drop_target::drag_tick(), // a drag is over the bar: its picture stays above the bar, the cancel is polled
        _ if wp == EJECT_TIMER => {
            KillTimer(hwnd, EJECT_TIMER);
            buttons::prune_eject_icons(); // USB removal follow-up: drop leftover Safely Remove icons
        }
        _ if wp == HOST_TIMER => host_back(hwnd),
        _ if wp == UNLOCK_TIMER => unlock_look(hwnd),
        _ if wp == 7 => {
            KillTimer(hwnd, 7);
            let (tid, before, next, asked) = LANG_TRY.get();
            match lang_retry(before, GetKeyboardLayout(tid) as usize, asked, lang_target() as isize) {
                LangRetry::Cancel => {} // the user moved to another window: never retry into it (#1337)
                LangRetry::Done => {}
                LangRetry::Retry if !system_switcher() => {
                    // no explorer, so no system switcher to fall back on: ask the app's top-level window as well (some apps
                    // only listen there, not on the focused child)
                    PostMessageW(app_window(), WM_INPUTLANGCHANGEREQUEST, 0, next as isize);
                }
                // an injected Win up while the key is still held would turn the next Space into a typed one: wait for the release
                LangRetry::Retry if GetAsyncKeyState(VK_LWIN as i32) < 0 || GetAsyncKeyState(VK_RWIN as i32) < 0 => {
                    SetTimer(hwnd, 7, 50, None);
                }
                LangRetry::Retry => {
                    let w = app_window();
                    if GetForegroundWindow() != w {
                        force_fg(w); // Win+Space switches the window in front: put the app back there first
                    }
                    keys(&[VK_LWIN, VK_SPACE]); // the app ignored the request: explorer's switcher reaches it another way
                }
            }
            refresh_lang();
        }
        _ if wp == tiler::SETTLE_TIMER => {
            KillTimer(hwnd, tiler::SETTLE_TIMER);
            tiler::settle();
        }
        _ if wp == FLASH_TIMER => {
            if blink_pending() {
                FLASH_ON.set(!FLASH_ON.get());
                redraw_attention(hwnd);
            } else {
                KillTimer(hwnd, FLASH_TIMER);
            }
        }
        _ if wp == LANG_TIMER => {
            refresh_lang();
            drop_target::poll(); // a drag held over a button of an elevated bar (no drop target there) brings its window forward
            popups::poll_brightness_osd();
        }
        _ if wp == 9 => _ = InvalidateRect(hwnd, null(), 0), // the next charging bar
        _ if wp == 4 => {
            InvalidateRect(hwnd, null(), 0);
        }
        _ if wp == 5 => bar_step(hwnd),
        _ if wp == 8 => {
            // window events since the last look (win_event): one refresh for the whole burst; defer until a slide lands so
            // EnumWindows / WM_GETICON / multi-bar repaints do not hitch the bar animation
            KillTimer(hwnd, 8);
            if bar_sliding() {
                WIN_DIRTY.set(true);
                return;
            }
            WIN_DIRTY.set(false);
            hide_taskbar_if_shown();
            refresh_windows();
            keep_in_place(hwnd); // content-fit sizing follows opened, closed, or retitled app buttons immediately
            repaint_if_changed(hwnd, false);
        }
        _ => {
            second::follow_hidden(); // a display taken off or put back on the list in rust-settings
            outside_click::sweep(); // expire a swallowed outside-click whose button-up was lost
            if bar_sliding() {
                return;
            }
            hide_taskbar_if_shown();
            desk_icons::ensure();
            if work_area_drifted() { if may_fix_drift() { fix_work_area_drift(hwnd); } } else { note_work_area_healthy(); }
            if wp == 1 { keep_maximized_clear_of_bar(GetForegroundWindow()); }
            refresh_status();
            note_front();
            argus::poll(hwnd); // an Argus readings strip is taken over, followed, or given back here
            if widgets::poll() {
                if HOT.get() == CPU_METER && IsWindowVisible(TIPWND.get()) != 0 {
                    show_tip(widgets::cpu_tip(), tip_cx(&bar_layout(hwnd), CPU_METER), false);
                }
                invalidate_widgets(BAR.load(Relaxed) as HWND); // this tick may run on another window
                second::invalidate_widgets();
            }
            if TICK.get().is_multiple_of(5) {
                refresh_windows(); // safety net for a window event the hook did not report
            }
            if TICK.get().is_multiple_of(30) {
                i18n::shortcuts::reload(); // a safety net for a missed broadcast, kept off the hook thread
                quiet::reload(); // the same
            }
            fs_update(hwnd); // style switches (auto-hide, dock) take effect without a window event
            keep_in_place(hwnd);
            repaint_if_changed(hwnd, true);
        }
    }
}
