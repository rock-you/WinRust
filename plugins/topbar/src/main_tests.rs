use super::*;

// The unit tests make real windows, and the first window of a process starts the input methods' monitor thread (MSCTF's
// local monitor). The monitor's first step is an out-of-process COM activation, and it never gets its answer when
// another thread of the same process activates something out of process at that moment. The stuck monitor then takes
// the destruction of the process's last window with it: `DestroyWindow` waits for it with no timeout, and the suite
// never ended. One WMI query on another test thread was enough (a WMI connection is such an activation), and a serial
// run hung the same way before that test's turn, so nothing of ours is left to chance. The test process gets no input
// method at all, before `main` and the first window: no test here types into a window.
#[cfg(target_env = "msvc")]
#[unsafe(link_section = ".CRT$XCU")]
#[used]
static NO_INPUT_METHOD: unsafe extern "C" fn() = no_input_method;

#[cfg(target_env = "gnu")]
#[unsafe(link_section = ".init_array")]
#[used]
static NO_INPUT_METHOD: unsafe extern "C" fn() = no_input_method;

unsafe extern "C" fn no_input_method() {
    // every thread of the process
    unsafe { windows_sys::Win32::UI::Input::Ime::ImmDisableIME(u32::MAX) };
}

#[cfg(test)]
mod pin_match_tests {
    use super::{pin_choices, pin_of_other_exe};

    #[test]
    fn windows_find_their_pin_across_exes() {
        let up = r"c:\users\a\appdata\local\discord\update.exe";
        let app = r"c:\users\a\appdata\local\discord\app-1.0.9002\discord.exe";
        assert!(pin_of_other_exe(up, "--processStart Discord.exe", "", app, ""));
        assert!(pin_of_other_exe(up, "--processStart=\"Discord.exe\"", "", app, ""));
        assert!(pin_of_other_exe(r"c:\users\a\appdata\local\discord\app-1.0.9001\discord.exe", "", "", app, ""));
        assert!(pin_of_other_exe(r"c:\x\launcher.exe", "", "com.app", app, "com.app"));
        assert!(!pin_of_other_exe(up, "--processStart Slack.exe", "", app, ""));
        assert!(!pin_of_other_exe(r"c:\x\launcher.exe", "", "", app, ""));
        assert!(!pin_of_other_exe("", "", "", app, ""));
    }

    #[test]
    fn steams_own_windows_join_its_pin_but_its_games_do_not() {
        let pin = r"c:\program files (x86)\steam\steam.exe";
        let of = |exe: &str| pin_of_other_exe(pin, "", "", exe, "");
        assert!(of(r"c:\program files (x86)\steam\bin\cef\cef.win64\steamwebhelper.exe"));
        assert!(!of(r"c:\program files (x86)\steam\steamapps\common\portal\portal.exe"));
        assert!(!of(r"d:\other\bin\steamwebhelper.exe"));
        assert!(!of(""));
        // a program that only ends in "steam.exe" keeps the usual match
        assert!(pin_of_other_exe(r"c:\a\app-1.0\mysteam.exe", "", "", r"c:\a\app-1.1\mysteam.exe", ""));
    }

    #[test]
    fn pin_offers_one_row_per_distinct_command_line() {
        let row = |title: &str, args: &str| (title.to_string(), args.to_string());
        assert_eq!(pin_choices(&[row("a", "--x"), row("b", "--x")]), vec![0]); // one line everywhere: the plain row stays
        assert_eq!(pin_choices(&[row("a", "--profile=1"), row("b", "--profile=1"), row("c", "--profile=2")]), vec![0, 2]); // two profiles: the first window of each
        assert_eq!(pin_choices(&[row("a", "--p2"), row("a", "--p1"), row("a", "--p2")]), vec![0, 1]); // the first of each line, whatever the order
        assert!(pin_choices(&[]).is_empty());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn grouped_overlay_keeps_a_copy_and_falls_back_when_cleared() {
        use super::*;
        unsafe {
            let a = GetDesktopWindow();
            let b = GetShellWindow();
            let icon = LoadIconW(null_mut(), IDI_APPLICATION);
            assert!(!icon.is_null());
            set_overlay(a, icon);
            let first = overlay_for(&[a]);
            assert!(!first.is_null() && first != icon);
            if !b.is_null() && b != a {
                set_overlay(b, icon);
                assert_ne!(overlay_for(&[a, b]), first);
                set_overlay(b, null_mut());
                assert_eq!(overlay_for(&[a, b]), first);
            }
            set_overlay(a, null_mut());
            assert!(overlay_for(&[a]).is_null());
        }
    }

    #[test]
    fn attention_marker_only_paints_the_upper_right_of_an_alerting_icon() {
        use super::*;
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let screen = GetDC(null_mut());
            let bmp = CreateCompatibleBitmap(screen, 96, 96);
            ReleaseDC(null_mut(), screen);
            let old = SelectObject(dc, bmp);
            for size in [16, 24, 32, 48, 64] {
                PatBlt(dc, 0, 0, 96, 96, BLACKNESS);
                let x = 8 + size - size / 5;
                let y = 8 + size / 5;
                task_icon(dc, null_mut(), 8, 8, size, false, &[]);
                assert_eq!(GetPixel(dc, x, y), 0);
                task_icon(dc, null_mut(), 8, 8, size, true, &[]);
                assert_eq!(GetPixel(dc, x, y), BAD);
                assert_eq!(GetPixel(dc, 8 + size / 2, 8 + size / 2), 0);
                assert_eq!(GetPixel(dc, 8 + size + 1, y), 0);
            }
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
    }

    /// The survey's P2 guard, in its testable form: the exact resource lifecycle of a paint cycle
    /// (BeginPaint, back buffer, fonts, fill, text, present, and every release) run 300 times must
    /// return the process to its GDI/USER baseline — a slow leak in the shared drawing stack would
    /// show up here long before the 10,000-object ceiling killed a real bar.
    #[test]
    fn the_paint_stack_returns_to_its_gdi_baseline() {
        use super::*;
        use winrust_common::gdi;
        unsafe {
            let cls = wide("WinRustPaintLeakTest");
            let hi = GetModuleHandleW(null());
            let wc = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: hi, lpszClassName: cls.as_ptr(), ..zeroed() };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(0, cls.as_ptr(), null(), WS_POPUP | WS_VISIBLE, 0, 0, 200, 60, null_mut(), null_mut(), hi, null());
            assert!(!hwnd.is_null(), "the leak-test window must exist");
            // a few warm-up cycles: bar_fonts and the style palette allocate their caches on first use,
            // and those one-off allocations must not count as leaks
            for _ in 0..3 {
                let mut ps: PAINTSTRUCT = zeroed();
                let wdc = BeginPaint(hwnd, &mut ps);
                let mut cr: RECT = zeroed();
                GetClientRect(hwnd, &mut cr);
                let dc = CreateCompatibleDC(wdc);
                let (bmp, bits) = back_buffer(wdc, cr.right, cr.bottom, false);
                let old = SelectObject(dc, bmp);
                SetBkMode(dc, TRANSPARENT as i32);
                let fonts = bar_fonts();
                let of = SelectObject(dc, fonts[0]);
                fill(dc, cr, pal().bg, 0);
                text(dc, "warm-up", RECT { left: 4, top: 4, right: cr.right - 4, bottom: cr.bottom - 4 }, pal().text, DT_LEFT);
                let bg = vec![0u32; (cr.right * cr.bottom).max(1) as usize];
                present(hwnd, wdc, dc, bits, &bg, cr, 255);
                SelectObject(dc, of);
                SelectObject(dc, old);
                DeleteObject(bmp);
                DeleteDC(dc);
                EndPaint(hwnd, &ps);
            }
            let (mut g0, mut u0) = gdi::current_counts();
            let (mut g1, mut u1) = (g0, u0);
            let mut stable = false;
            for attempt in 0..8 {
                for _ in 0..300 {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let wdc = BeginPaint(hwnd, &mut ps);
                    let mut cr: RECT = zeroed();
                    GetClientRect(hwnd, &mut cr);
                    let dc = CreateCompatibleDC(wdc);
                    let (bmp, bits) = back_buffer(wdc, cr.right, cr.bottom, false);
                    let old = SelectObject(dc, bmp);
                    SetBkMode(dc, TRANSPARENT as i32);
                    let fonts = bar_fonts();
                    let of = SelectObject(dc, fonts[0]);
                    fill(dc, cr, pal().bg, 0);
                    text(dc, "0123 温度 45", RECT { left: 4, top: 4, right: cr.right - 4, bottom: cr.bottom - 4 }, pal().text, DT_LEFT);
                    let bg = vec![0u32; (cr.right * cr.bottom).max(1) as usize];
                    present(hwnd, wdc, dc, bits, &bg, cr, 255);
                    SelectObject(dc, of);
                    SelectObject(dc, old);
                    DeleteObject(bmp);
                    DeleteDC(dc);
                    EndPaint(hwnd, &ps);
                }
                (g1, u1) = gdi::current_counts();
                if (g1 as i32 - g0 as i32).abs() <= 3 && (u1 as i32 - u0 as i32).abs() <= 3 {
                    stable = true;
                    break;
                }
                // other tests run in parallel and hold a font or a DC of their own for a moment; that wobbles
                // the process-wide count without our cycles leaking. Every attempt starts from the current
                // count: a real leak drifts on each of them, the wobble ends. The later attempts wait a
                // little, which gives the neighbours time to finish.
                (g0, u0) = (g1, u1);
                if attempt >= 2 {
                    thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            DestroyWindow(hwnd);
            assert!(stable, "GDI and USER objects still drift after 300 paint cycles on every attempt: {} -> {} and {} -> {}", g0, g1, u0, u1);
        }
    }

    #[test]
    fn switcher_close_preserves_selection_until_the_window_closes() {
        use super::*;
        use windows_sys::Win32::{
            System::{StationsAndDesktops::*, Threading::{GetCurrentProcessId, GetCurrentThreadId}},
            UI::Accessibility::{SetWinEventHook, UnhookWinEvent},
        };

        unsafe extern "system" fn app_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            if msg == WM_CLOSE && GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 { return 0; } // the app vetoes close
            DefWindowProcW(hwnd, msg, wp, lp)
        }

        unsafe {
            let original = GetThreadDesktop(GetCurrentThreadId());
            let desk_name = wide(&format!("WinRustCloseTest-{}", std::process::id()));
            let desk = CreateDesktopW(desk_name.as_ptr(), null(), null(), 0, DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS, null());
            assert!(!desk.is_null());
            assert_ne!(SetThreadDesktop(desk), 0);
            let hi = GetModuleHandleW(null());
            let (switcher_class, app_class) = (wide("WinRustTestSwitcher"), wide("WinRustTestCloseApp"));
            let classes: [(&[u16], WNDPROC); 2] = [(&switcher_class, Some(sw_proc)), (&app_class, Some(app_proc))];
            for (class, proc) in classes {
                RegisterClassW(&WNDCLASSW { lpfnWndProc: proc, hInstance: hi, lpszClassName: class.as_ptr(), ..zeroed() });
            }
            let sw = CreateWindowExW(WS_EX_NOACTIVATE, switcher_class.as_ptr(), null(), WS_POPUP, 0, 0, 240, 100, null_mut(), null_mut(), hi, null());
            let app = || CreateWindowExW(0, app_class.as_ptr(), wide("Test app").as_ptr(), WS_POPUP | WS_VISIBLE | WS_MINIMIZEBOX, 30, 30, 200, 100, null_mut(), null_mut(), hi, null());
            let [pointed, selected] = [app(), app()];
            assert!([sw, pointed, selected].iter().all(|w| !w.is_null()));
            ShowWindow(pointed, SW_SHOWMINNOACTIVE);
            SWWND.set(sw);
            SW_MON.set(RECT { left: 0, top: 0, right: 1920, bottom: 1080 });
            SW.set((vec![pointed, selected], 1));
            SW_CARDS.set((vec![
                RECT { left: 10, top: 10, right: 100, bottom: 90 },
                RECT { left: 110, top: 10, right: 200, bottom: 90 },
            ], Vec::new()));
            ShowWindow(sw, SW_SHOWNOACTIVATE);

            let opt = &opt_vals()[Opt::NoAltHover as usize];
            let saved = opt.swap(1, Relaxed);
            let first_card = (50 << 16) | 50;
            SW_PT.set(Some(cursor()));
            SendMessageW(sw, WM_MOUSEMOVE, 0, first_card);
            assert!(SW_HOVER.get().is_none(), "a card appearing under a still mouse must not pick it");
            SW_PT.set(None);
            SendMessageW(sw, WM_MOUSEMOVE, 0, first_card);
            assert_eq!(SW_HOVER.get(), Some(0));
            assert_eq!(SW.with_borrow(|(_, i)| *i), 1);
            SendMessageW(sw, WM_MOUSELEAVE, 0, 0);
            assert!(SW_HOVER.get().is_none());
            opt.store(0, Relaxed);
            SendMessageW(sw, WM_MOUSEMOVE, 0, first_card);
            assert_eq!(SW.with_borrow(|(_, i)| *i), 0, "hover still picks a window when enabled");
            opt.store(1, Relaxed);
            alt_tab(false);

            let close = SW_CARDS.with_borrow(|(cards, _)| thumbs::close_rect(&cards[0]));
            let at_close = ((close.top + 2) << 16 | (close.left + 2)) as isize;
            let click_close = || {
                SendMessageW(sw, WM_MOUSEMOVE, 0, at_close);
                SendMessageW(sw, WM_LBUTTONDOWN, 0, at_close);
                SendMessageW(sw, WM_LBUTTONUP, 0, at_close);
            };
            let dispatch_close = |target| {
                let mut msg: MSG = zeroed();
                assert_ne!(PeekMessageW(&mut msg, target, WM_CLOSE, WM_CLOSE, PM_REMOVE), 0);
                DispatchMessageW(&msg);
            };
            click_close();
            dispatch_close(pointed);
            SW.with_borrow(|(wins, i)| assert_eq!((wins.as_slice(), *i), (&[pointed, selected][..], 1)));
            assert_ne!(IsIconic(pointed), 0, "requesting close must not restore the other window");
            wndproc(sw, ALT_UP, 2, 0); // Delete still requests close on the selected card.
            dispatch_close(selected);
            assert_ne!(IsWindowVisible(sw), 0);

            let hook = SetWinEventHook(0x8001, 0x8003, null_mut(), Some(win_event), GetCurrentProcessId(), GetCurrentThreadId(), 0);
            assert!(!hook.is_null());
            SetWindowLongPtrW(pointed, GWLP_USERDATA, 1);
            click_close();
            dispatch_close(pointed);
            assert_eq!(IsWindow(pointed), 0);
            let start = std::time::Instant::now();
            while SW.with_borrow(|(wins, _)| wins.len()) > 1 && start.elapsed().as_secs() < 2 {
                let mut msg: MSG = zeroed();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 { DispatchMessageW(&msg); }
                thread::sleep(std::time::Duration::from_millis(10));
            }
            UnhookWinEvent(hook);
            SW.with_borrow(|(wins, i)| assert_eq!((wins.as_slice(), *i), (&[selected][..], 0)));
            assert_ne!(IsWindowVisible(sw), 0);

            opt.store(saved, Relaxed);
            alt_done(true);
            DestroyWindow(sw);
            DestroyWindow(selected);
            SWWND.set(null_mut());
            UnregisterClassW(app_class.as_ptr(), hi);
            UnregisterClassW(switcher_class.as_ptr(), hi);
            SetThreadDesktop(original); // best effort: fails while a system window (IME) is left on the thread, which ends here anyway
            CloseDesktop(desk);
        }
    }

    #[test]
    fn win_x_letters_sit_on_their_items() {
        let targets: Vec<&str> = super::WINX_TOOLS.iter().chain(super::WINX_POWER.iter()).map(|t| t.5).collect();
        assert_eq!(targets.len(), super::WINX_KEYS.len(), "an item without a letter (or a letter without an item)");
        let key = |to: &str| super::WINX_KEYS[targets.iter().position(|&t| t == to).unwrap()];
        // the letters Windows' own Win+X menu uses
        for (to, k) in [("mblctr.exe", "b"), ("ms-settings:appsfeatures", "f"), ("powercfg.cpl", "o"), ("eventvwr.msc", "v"), ("ms-settings:about", "y"),
            ("devmgmt.msc", "m"), ("ms-settings:network", "w"), ("diskmgmt.msc", "k"), ("compmgmt.msc", "g"), ("!term", "i"), ("!term_admin", "a"), ("taskmgr.exe", "t"),
            ("ms-settings:", "n"), ("shell:MyComputerFolder", "e"), ("!run", "r"), ("!desktop", "d"), ("!sleep", "us"), ("!hibernate", "uh"),
            ("!restart", "ur"), ("!shutdown", "uu")]
        {
            assert_eq!(key(to), k, "{to}");
        }
    }

    #[test]
    fn a_nudge_does_not_pick_an_alt_tab_card() {
        assert!(super::nudged((500, 300), (500, 300), 10)); // the switcher appeared under a still pointer
        assert!(super::nudged((500, 300), (507, 296), 10)); // the hand on the mouse while typing
        assert!(!super::nudged((500, 300), (512, 300), 10)); // a real move: the pointer picks
        assert!(!super::nudged((500, 300), (500, 280), 10));
    }

    #[test]
    fn an_overlay_of_a_tray_app_gets_no_button() {
        use super::{app_style, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW};
        const NOACTIVATE: u32 = 0x0800_0000;
        assert!(app_style(0), "an ordinary window");
        assert!(app_style(WS_EX_APPWINDOW));
        assert!(app_style(WS_EX_TOOLWINDOW | WS_EX_APPWINDOW), "a tool window that asks for a button");
        assert!(!app_style(WS_EX_TOOLWINDOW), "a plain tool window");
        assert!(!app_style(WS_EX_TOOLWINDOW | WS_EX_APPWINDOW | NOACTIVATE), "a full-screen layer that cannot be activated");
        assert!(app_style(NOACTIVATE), "no-activate alone is not a tool window: it keeps its button");
    }

    #[test]
    fn work_area_fights_end() {
        let mut g = (0, 0);
        let ok: Vec<bool> = (0..5).map(|i| { let (n, ok) = super::drift_gate(g, 1000 + i); g = n; ok }).collect();
        assert_eq!(ok, [true, true, true, false, false]);
        assert!(super::drift_gate(g, 70_000).1);
    }

    #[test]
    fn magnet_picks_the_nearest_edge_within_reach() {
        let r = windows_sys::Win32::Foundation::RECT { left: 105, top: 50, right: 505, bottom: 350 };
        assert_eq!(super::magnet(r, &[100, 900], &[0, 1000], 14), (-5, 0)); // left edge to 100
        assert_eq!(super::magnet(r, &[512, 100], &[], 14), (-5, 0)); // 105->100 (5) beats 505->512 (7)
        assert_eq!(super::magnet(r, &[515], &[340], 14), (10, -10)); // right edge to 515, bottom to 340
        assert_eq!(super::magnet(r, &[130, 0], &[80], 14), (0, 0)); // nothing close enough
    }

    #[test]
    fn a_far_off_appbar_edge_goes_back_to_the_screen_edge() {
        assert_eq!(super::sane_edge(48, 1080), 48); // another bar below ours: stack above it
        assert_eq!(super::sane_edge(540, 1080), 0); // half the screen (#106)
        assert_eq!(super::sane_edge(-20, 1080), 0);
    }

    /// The clock cell is measured from the time and the date in the bar's own fonts, so the air around the block is the
    /// same in every language, and the date of a locale still fits (no ellipsis, no clipped slash).
    #[test]
    fn clock_cell_fits_every_locale() {
        use super::*;
        const LOCALES: [(u32, &str); 5] = [(0x0409, "en-US"), (0x0419, "ru-RU"), (0x0411, "ja-JP"), (0x0416, "pt-BR"), (0x0804, "zh-CN")];
        unsafe {
            SCALE.set(2.0); // the 200 % case, the tightest one: everything else scales with it
            let [_, f_date, _, f_time] = bar_fonts(); // the fonts the bar paints the clock with
            let dc = CreateCompatibleDC(null_mut());
            for (locale, name) in LOCALES {
                let (tm, dt) = clock_texts_of(locale);
                let (tw, dw) = (text_size(dc, f_time, &tm).0, text_size(dc, f_date, &dt).0);
                let w = clock_cell_w(tw, dw);
                assert!(tw <= w - 2 * sc(CLOCK_PAD), "{name}: the time {tm} does not fit its cell");
                assert!(dw <= w - 2 * sc(CLOCK_PAD), "{name}: the date {dt} does not fit its cell");
                assert!(w >= sc(CLOCK_MIN), "{name}: the cell is narrower than the minimum");
            }
            DeleteDC(dc);
        }
    }

    /// The battery percentage's cell is measured in the bar's own text font: the font follows the Windows message
    /// font (Microsoft YaHei UI on a Chinese system), whose "100%" is wider than the designed Segoe slot.
    #[test]
    fn battery_percentage_fits_its_cell() {
        use super::*;
        unsafe {
            SCALE.set(2.0);
            let [f_txt, ..] = bar_fonts();
            let dc = CreateCompatibleDC(null_mut());
            let tw = text_size(dc, f_txt, "100%").0;
            DeleteDC(dc);
            assert!(bat_cell_w(tw) >= tw, "100% ({tw}px) does not fit its cell");
            assert_eq!(bat_cell_w(0), sc(SYS_BAT_PCT)); // a narrow font keeps the designed slot
        }
    }

    #[test]
    fn single_layout_indicator_has_a_compact_slot() {
        use super::*;
        let saved = LANG_LABEL.replace("ENG".to_string());
        assert_eq!(lang_slot(), SYS_LANG);
        LANG_LABEL.set("中".to_string());
        if !vert() { assert_eq!(lang_slot(), 28); }
        LANG_LABEL.set(saved);
    }

    /// The right group ends where its last icon ends: a wider slot was the hole between the volume icon and the clock
    /// (and a battery panel under a click on empty space).
    #[test]
    fn system_group_is_as_wide_as_it_draws() {
        use super::*;
        BAT.set((-1, false)); // a desktop: no battery in the group
        assert_eq!(sys_w(), SYS_LANG + SYS_WIFI + SYS_VOL + SYS_END);
        BAT.set((80, false));
        // the percentage's cell grows past its designed width only as far as the text font needs it (bat_pct_px)
        assert_eq!(sys_w(), SYS_LANG + SYS_WIFI + SYS_VOL + SYS_BAT + SYS_END + bat_pct_px() - sc(SYS_BAT_PCT));
        BAT.set((-1, false));
    }

    #[test]
    fn borderless_games_count_as_fullscreen() {
        use super::{RECT, covers_monitor};
        let m = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(covers_monitor(m, m, false, false)); // plain borderless / exclusive fullscreen
        assert!(covers_monitor(m, m, true, false)); // borderless window that kept its caption style
        // Minecraft (SDL_app): caption style, not maximized, sized one pixel past the monitor — still fullscreen
        assert!(covers_monitor(RECT { left: 0, top: 0, right: 1921, bottom: 1080 }, m, true, false));
        assert!(!covers_monitor(RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, m, true, true)); // framed maximized window (#88)
        assert!(!covers_monitor(m, m, true, true)); // a maximized window is never a game
        assert!(!covers_monitor(RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, m, true, false)); // same, IsZoomed false (#237)
        assert!(!covers_monitor(RECT { left: 0, top: 0, right: 1920, bottom: 1032 }, m, false, false)); // leaves the bar's strip
    }

    #[test]
    fn a_middle_click_goes_round_the_monitors() {
        let m = [[0, 0, 1000, 1000], [1000, 0, 3000, 500]];
        assert_eq!(super::next_spot((500, 500), &m), Some((2000, 250)));
        assert_eq!(super::next_spot((2000, 250), &m), Some((500, 500)));
        assert_eq!(super::next_spot((500, 500), &m[..1]), None);
    }

    #[test]
    fn a_window_keeps_its_place_on_the_next_monitor() {
        let r = |l, t, rr, b| super::RECT { left: l, top: t, right: rr, bottom: b };
        let (a, b) = ([0, 0, 1920, 1080], [1920, 0, 3200, 1024]);
        assert_eq!(super::same_spot(r(100, 50, 900, 650), a, b), (2020, 50));
        assert_eq!(super::same_spot(r(1200, 600, 1900, 1070), a, b), (2500, 554)); // pulled in
        assert_eq!(super::same_spot(r(0, 0, 1920, 1080), a, b), (1920, 0)); // bigger than the monitor: its corner
    }

    #[test]
    fn slots_follow_the_hidden_buttons_and_start() {
        use super::{SEARCH, TASKVIEW, slot_key};
        let row = |lead: &[i32], first, corner| (0..4).map(|i| slot_key(i, lead, first, corner)).collect::<Vec<_>>();
        assert_eq!(row(&[SEARCH, TASKVIEW], false, false), [SEARCH, TASKVIEW, 0, 1]);
        assert_eq!(row(&[SEARCH, TASKVIEW], true, false), [0, SEARCH, TASKVIEW, 1]);
        assert_eq!(row(&[SEARCH, TASKVIEW], true, true), [SEARCH, TASKVIEW, 1, 2]); // Start in the corner
        assert_eq!(row(&[TASKVIEW], false, false), [TASKVIEW, 0, 1, 2]);
        assert_eq!(row(&[], true, false), [0, 1, 2, 3]);
        assert_eq!(row(&[], false, true), [1, 2, 3, 4]);
    }

    #[test]
    fn pinned_and_running_items_can_be_reordered_together() {
        use super::DragButton::{Pin, Window};
        let mut items = vec![Pin(vec![1]), Window(42), Pin(vec![2])];
        assert!(super::move_item(&mut items, 0, 1));
        assert!(matches!(items.as_slice(), [Window(42), Pin(_), Pin(_)]));
        assert!(super::move_item(&mut items, 2, 0));
        assert!(matches!(items.as_slice(), [Pin(_), Window(42), Pin(_)]));
    }
    #[test]
    fn drag_accepts_gaps_and_edges_without_targeting_start() {
        assert_eq!(super::drag_slot(208, 100, 40, 4, 5, 400, 1), Some(1));
        assert_eq!(super::drag_slot(232, 100, 40, 4, 5, 400, 1), Some(2));
        assert_eq!(super::drag_slot(399, 100, 40, 4, 5, 400, 1), Some(4));
        assert_eq!(super::drag_slot(400, 100, 40, 4, 5, 400, 1), None);
        // search and Task View before Start: the first button after Start is three slots in
        assert_eq!(super::drag_slot(100 + 3 * 44, 100, 40, 4, 5, 400, 2), Some(1));
    }
    #[test]
    fn repaint_tracks_visible_icon_changes() {
        use super::{network_icon, volume_icon};
        let samples = [70, 72, 71, 69, 67, 66, 65, 66, 67];
        let changes = samples.windows(2).filter(|p| network_icon(p[0], true) != network_icon(p[1], true)).count();
        assert_eq!(changes, 2); // only the two crossings at 67%
        assert_ne!(network_icon(33, true), network_icon(34, true));
        assert_ne!(network_icon(0, true), network_icon(-1, true));
        assert_ne!(network_icon(80, true), network_icon(80, false));
        assert_ne!(network_icon(-1, true), network_icon(-1, false));
        assert_eq!(volume_icon((34, false)), volume_icon((66, false)));
        assert_eq!(volume_icon((1, true)), volume_icon((100, true)));
        assert_ne!(volume_icon((0, false)), volume_icon((0, true)));
        for v in [1, 34, 67] {
            assert_ne!(volume_icon((v - 1, false)), volume_icon((v, false)));
        }
    }

    #[test]
    fn network_icon_state() {
        use super::{INET, Link, WIFI, arcs_lit, net};
        let at = |q: i32, inet: bool| {
            WIFI.set(q);
            INET.set(inet);
            net()
        };
        assert!(at(80, true) == Link::Wifi(80));
        assert!(at(80, false) == Link::NoInternet(80)); // wifi without a way out: the warning icon
        assert!(at(-1, true) == Link::Cable);
        assert!(at(-1, false) == Link::Offline); // nothing at all: the crossed-out wifi icon
        assert_eq!((arcs_lit(0), arcs_lit(40), arcs_lit(100)), (1, 2, 3));
    }

    #[test]
    fn file_manager_windows_belong_to_the_file_explorer_pin() {
        use super::as_pinned_exe;
        let (rx, ex) = (r"c:\program files\rust-explorer\rust-explorer.exe", r"c:\windows\explorer.exe");
        assert_eq!(as_pinned_exe(rx, ex, true), ex); // the pin the user clicks gets the windows
        assert_eq!(as_pinned_exe(rx, ex, false), rx); // no such pin: the file manager's own pin keeps them
        assert_eq!(as_pinned_exe(r"c:\tools\other.exe", ex, true), r"c:\tools\other.exe");
    }

    #[test]
    fn bar_fonts_key_changes_with_icon_size() {
        let a = super::bar_fonts_key(1.0, "Segoe UI Variable", "Segoe Fluent Icons", 60);
        let b = super::bar_fonts_key(1.0, "Segoe UI Variable", "Segoe Fluent Icons", 100);
        assert_ne!(a, b);
    }

    #[test]
    fn mix_blends() {
        assert_eq!(super::mix(super::rgb(0, 0, 0), super::rgb(200, 100, 50), 0.0), super::rgb(0, 0, 0));
        assert_eq!(super::mix(super::rgb(0, 0, 0), super::rgb(200, 100, 50), 1.0), super::rgb(200, 100, 50));
        assert_eq!(super::mix(super::rgb(0, 0, 0), super::rgb(200, 100, 50), 0.5), super::rgb(100, 50, 25));
    }

    #[test]
    fn msix_family_from_package_path() {
        let f = super::msix_family(r"C:\Program Files\WindowsApps\Claude_5.11492.5.0_x64__pzs8sxrjxfjjc\app\claude.exe");
        assert_eq!(f, Some(("claude_pzs8sxrjxfjjc".into(), r"app\claude.exe".into())));
        assert_eq!(super::msix_family(r"C:\Program Files\Steam\steam.exe"), None);
    }

    #[test]
    fn stale_claude_pin_resolves_to_installed_version() {
        // real system check: skipped where the Claude package is not installed (CI)
        // A real release number can match the installed version, leaving no stale path to repair.
        let old = r"c:\program files\windowsapps\claude_0.0.0.0_x64__pzs8sxrjxfjjc\app\claude.exe";
        let Some((fam, _)) = super::msix_family(old) else { panic!() };
        let mut n = 0u32;
        let mut len = 0u32;
        unsafe { windows_sys::Win32::Storage::Packaging::Appx::GetPackagesByPackageFamily(super::wide(&fam).as_ptr(), &mut n, std::ptr::null_mut(), &mut len, std::ptr::null_mut()) };
        if n == 0 {
            return;
        }
        let tmp = std::env::temp_dir().join("topbar-msix-test.lnk");
        let _ = std::fs::remove_file(&tmp);
        unsafe {
            use windows::Win32::System::Com::*;
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let sl: windows::Win32::UI::Shell::IShellLinkW = CoCreateInstance(&windows::Win32::UI::Shell::ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            sl.SetPath(windows::core::PCWSTR(super::wide(old).as_ptr())).unwrap();
            windows::core::Interface::cast::<IPersistFile>(&sl).unwrap().Save(windows::core::PCWSTR(super::wide(&tmp.to_string_lossy()).as_ptr()), true).unwrap();
            let lnk = super::wide(&tmp.to_string_lossy());
            let new = super::fix_msix_pin(&lnk, old).expect("re-pointed");
            assert!(std::path::Path::new(&new).exists() && new.ends_with(r"\app\claude.exe"), "{new}");
            assert_eq!(super::lnk_target(&lnk), new);
        }
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod env_tests {
    #[test]
    fn expands_known_variables_only() {
        let windir = std::env::var("windir").unwrap();
        assert_eq!(super::expand_env(r"%windir%\explorer.exe"), format!(r"{windir}\explorer.exe"));
        assert_eq!(super::expand_env(r"%no_such_var_x%\a.exe"), r"%no_such_var_x%\a.exe");
        assert_eq!(super::expand_env("100% sure"), "100% sure");
    }
}

#[cfg(test)]
mod restore_rect_tests {
    use super::*;

    #[test]
    fn maximized_restore_rect_fits_under_a_top_bar() {
        let m = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let work = workspace(RECT { top: 40, ..m }, m);
        let mut n = RECT { left: -8, top: -8, right: 1928, bottom: 1088 };
        assert!(clamp_rect(&mut n, work));
        assert_eq!((n.left, n.top, n.right, n.bottom), (0, 0, 1920, 1040));
        assert!(!clamp_rect(&mut n, work));
    }
}

#[cfg(test)]
mod pill_tests {
    #[test]
    fn the_pill_shows_the_end_of_a_long_query() {
        assert_eq!(super::pill_text("paint"), "paint|");
        assert_eq!(super::pill_text("abcdefghijklmnopqrstuvwxyz"), "klmnopqrstuvwxyz|");
    }
}

#[cfg(test)]
mod monitor_tests {
    use super::*;

    #[test]
    fn each_bar_gets_its_own_windows() {
        let h = |n: usize| n as HWND;
        let b = |pin, wins: Vec<HWND>| Btn { pin, wins, icon: null_mut(), mon: 0, title: "win".into() };
        // window numbers double as their monitor: 1 = primary, 2 = the other one
        let (out, primary) = by_monitor(vec![b(None, vec![]), b(Some(0), vec![h(2)]), b(None, vec![h(1), h(2)])], 1, |w| w as isize);
        let got: Vec<(isize, usize, &str)> = out.iter().map(|b| (b.mon, b.wins.len(), b.title.as_str())).collect();
        assert_eq!(primary, 3); // Start, the idle pin, the loose app
        assert_eq!(got, [(0, 0, "win"), (0, 0, "win"), (0, 1, "win"), (2, 1, "win"), (2, 1, "win")]);
    }

    #[test]
    fn compute_widths_expands_labels_and_shrinks_under_crowding() {
        // Plenty of room: compact buttons stay icon_max (44), labeled buttons take label_max (160)
        assert_eq!(super::compute_widths(1000, 4, 3, 2, 16, 44, 160, false), (44, 160));
        // Moderate crowding: compact stays 44, labeled shrinks proportionally to fit
        assert_eq!(super::compute_widths(350, 4, 3, 2, 16, 44, 160, false), (44, 101));
        // Heavy crowding: both compact and labeled shrink together down to icon_min
        assert_eq!(super::compute_widths(150, 4, 3, 2, 16, 44, 160, false), (26, 26));
        assert_eq!(super::compute_widths(60, 4, 3, 2, 16, 44, 160, false), (16, 16));
        // Content-fit bars preserve natural button widths instead of shrinking to the fitted window.
        assert_eq!(super::compute_widths(150, 4, 3, 2, 16, 44, 160, true), (44, 160));
        assert_eq!(super::compute_widths(60, 4, 3, 2, 16, 44, 160, true), (44, 160));
    }

    #[test]
    fn dragged_off_bar_requires_clear_perpendicular_pull() {
        // Horizontal bar (1920x48), margin 52
        assert!(!super::dragged_off_bar(500, 20, 1920, 48, false, 52));
        assert!(!super::dragged_off_bar(500, -40, 1920, 48, false, 52)); // slight jitter stays pinned
        assert!(super::dragged_off_bar(500, -60, 1920, 48, false, 52));  // pulled up off bottom bar
        assert!(super::dragged_off_bar(500, 110, 1920, 48, false, 52));  // pulled down off top bar
        // Vertical bar (56x1080), margin 52
        assert!(!super::dragged_off_bar(28, 300, 56, 1080, true, 52));
        assert!(super::dragged_off_bar(120, 300, 56, 1080, true, 52));   // pulled right off left bar
        assert!(super::dragged_off_bar(-60, 300, 56, 1080, true, 52));   // pulled left off right bar
    }
}

#[cfg(test)]
mod smart_hide_tests {
    #[test]
    fn only_a_window_under_the_bar_hides_it() {
        let bar = [0, 1032, 1920, 1080];
        assert!(super::in_the_way("Notepad", true, [-8, -8, 1928, 1040], bar));
        assert!(super::in_the_way("Notepad", false, [100, 600, 700, 1050], bar));
        assert!(!super::in_the_way("Notepad", false, [100, 100, 700, 900], bar));
        assert!(!super::in_the_way("RustExplorer", false, [0, 0, 1920, 1080], bar)); // the desktop
        assert!(super::in_the_way("RustExplorer", true, [0, 0, 1920, 1080], bar)); // a maximized file manager
        assert!(!super::in_the_way("Progman", false, [0, 0, 1920, 1080], bar));
    }
}

#[cfg(test)]
mod opacity_tests {
    use super::*;

    #[test]
    fn only_the_background_fades() {
        let bg = 0x0064_3210;
        assert_eq!(composite_pixel(bg, bg, 128), 0x8032_1908);
        assert_eq!(composite_pixel(bg, 0x00FF_FFFF, 128), 0xFFFF_FFFF); // text
        assert_eq!(composite_pixel(bg, 0xFF10_2030, 128), 0xFF10_2030); // an icon pixel
    }

    /// The window must keep getting WM_PAINT and take each mode in turn, or the bar would stay invisible.
    #[test]
    fn a_window_changes_between_both_layered_modes() {
        unsafe {
            let class = wide("STATIC");
            let w = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE, class.as_ptr(), null(), WS_POPUP, 0, 0, 40, 20, null_mut(), null_mut(), null_mut(), null());
            assert!(!w.is_null());
            ShowWindow(w, SW_SHOWNOACTIVATE);
            for per_pixel in [true, false, true] {
                layer(w, per_pixel);
                assert_ne!(GetUpdateRect(w, null_mut(), 0), 0, "nothing to paint");
                let wdc = GetDC(w);
                let dc = CreateCompatibleDC(wdc);
                let (bmp, bits) = back_buffer(wdc, 40, 20, per_pixel);
                let old = SelectObject(dc, bmp);
                let bg = background(bits, 40, 20);
                assert!(present(w, wdc, dc, bits, &bg, RECT { left: 0, top: 0, right: 40, bottom: 20 }, 128));
                if per_pixel {
                    assert_eq!(GetLayeredWindowAttributes(w, null_mut(), null_mut(), null_mut()), 0);
                } else {
                    assert_ne!(GetLayeredWindowAttributes(w, null_mut(), null_mut(), null_mut()), 0);
                }
                SelectObject(dc, old);
                DeleteObject(bmp);
                DeleteDC(dc);
                ReleaseDC(w, wdc);
                ValidateRect(w, null());
            }
            DestroyWindow(w);
        }
    }
}

#[cfg(test)]
mod fullscreen_hold_tests {
    #[test]
    fn start_temporarily_reveals_the_bar_in_fullscreen() {
        assert!(super::hide_for_fullscreen(true, false));
        assert!(!super::hide_for_fullscreen(true, true));
        assert!(!super::hide_for_fullscreen(false, true));
        assert!(!super::hide_for_fullscreen(false, false));
    }

    use super::keeps_fullscreen;

    #[test]
    fn work_on_another_monitor_keeps_the_fullscreen_one() {
        assert!(keeps_fullscreen(false, false, false)); // a window clicked on the other screen
        assert!(keeps_fullscreen(false, true, true)); // the desktop spans every screen
        assert!(keeps_fullscreen(true, false, true));
        assert!(!keeps_fullscreen(false, false, true)); // another window brought up over it
    }
}
