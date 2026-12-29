//! topbar: primary bar click dispatch.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

pub(crate) unsafe fn click(h: i32, left: bool, mid: bool) {
    liquid::note(&format!("click {h} left {left}"));
    if h <= 0 || !left || mid {
        clear_toggle();
    }
    match h {
        // the wide pill is a search field itself: typing goes into it, the results open over it (#228)
        SEARCH if left && lead_keys().iter().filter(|&&k| k == SEARCH).count() > 1 => {
            fly::toggle_click(fly::Kind::Start);
            let bar = BAR.load(Relaxed) as HWND;
            let (mut r, mut c): (RECT, RECT) = (zeroed(), zeroed());
            GetWindowRect(bar, &mut r);
            GetClientRect(bar, &mut c);
            if fly::is_open(fly::Kind::Start) {
                if let Some(x) = layout(c.right).lead_pos(SEARCH) {
                    fly::move_over_pill(r.left + x);
                }
            }
        }
        SEARCH if left => {
            // our search (rs-launcher listens for Alt+Space); without it the Start panel's own search
            let exe = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"rs-search\rs-launcher.exe")).filter(|p| p.is_file());
            if let Some(exe) = exe {
                if !open_launcher() {
                    // killed: restart it; faked Alt+Space opens the window menu (#291)
                    let _ = i18n::launch::program(&exe.to_string_lossy());
                    fly::toggle_click(fly::Kind::Start);
                }
            } else {
                fly::toggle_click(fly::Kind::Start);
            }
        }
        // virtual desktops (#83). Task View lives in explorer's shell: without it Win+Tab does nothing (#120), so the button
        // opens our window grid instead (the Alt+Tab one: click a card, arrows + Enter, Esc or the button again closes)
        TASKVIEW if left && !find_other("Shell_TrayWnd").is_null() => keys(&[VK_LWIN, VK_TAB]),
        // right click: the virtual desktops (#367). Windows' own shortcuts for them need Explorer, like Win+Tab above
        TASKVIEW if !left && !mid && !find_other("Shell_TrayWnd").is_null() => desktops_menu(tip_cx(&bar_layout(BAR.load(Relaxed) as HWND), TASKVIEW)),
        TASKVIEW if left => toggle_task_grid(),
        // left: the language picker; right: straight to the next one (Win+Space is taken by the bar when there is more
        // than one input method, and is gone under rs-shell)
        LANG if left => lang_menu(BAR.load(Relaxed) as HWND),
        LANG => next_lang(BAR.load(Relaxed) as HWND, false),
        WIFI_I if left => if let Some(k) = tray_click_kind(WIFI_I, opt(Opt::ClassicFlyouts) != 0) { fly::toggle_click(k); },
        WIFI_I => match net_right_click(quick::has_wifi()) {
            NetRightClick::WifiFlyout => fly::toggle_click(fly::Kind::Wifi),
            NetRightClick::SettingsMenu => {
                // right click with no wireless adapter: only Network settings (like Windows 11's Ethernet icon)
                let items = vec![
                    fly::MItem::new(t!("Параметры сети", "Network settings", ar: "إعدادات الشبكة", ja: "ネットワーク設定", pt: "Configurações de rede", zh: "网络设置", es: "Configuración de red", de: "Netzwerkeinstellungen", fr: "Paramètres réseau", tr: "Ağ ayarları", tw: "網路設定", uk: "Параметри мережі", pl: "Ustawienia sieci")),
                ];
                fly::menu(tip_cx(&bar_layout(BAR.load(Relaxed) as HWND), WIFI_I), None, items, |_| {
                    open(&wide("ms-settings:network"));
                });
            }
        },
        VOL_I if !left => {
            if mid {
                fly::output_menu(false);
            } else {
                fly::speaker_menu(tip_cx(&bar_layout(BAR.load(Relaxed) as HWND), VOL_I));
            }
        }
        DEV_I if !left => fly::toggle_click(fly::Kind::Bt),
        VOL_I | BAT_I | DEV_I => if let Some(k) = tray_click_kind(h, opt(Opt::ClassicFlyouts) != 0) { fly::toggle_click(k); },
        CLOCK | BELL if left => fly::toggle_click(fly::Kind::Cal), // the notifications are under the calendar
        CLOCK => clock_menu(tip_cx(&bar_layout(BAR.load(Relaxed) as HWND), CLOCK)), // right click: date and time and notifications (#126)
        SHOWDESK if left => winrust_common::desktop::toggle(),
        POW_R | POW_S | POW_H if left => power_click(h),
        POW_R => restart_menu(tip_cx(&bar_layout(BAR.load(Relaxed) as HWND), POW_R)),
        KEYB if left => fly::touch_keyboard(),
        TRASH if left => { open(&wide("shell:RecycleBinFolder")); }
        TRASH => {
            let items = vec![fly::MItem::new(t!("Очистить корзину", "Empty Recycle Bin", ar: "إفراغ سلة المحذوفات", ja: "ごみ箱を空にする", pt: "Esvaziar Lixeira", zh: "清空回收站", es: "Vaciar la Papelera", de: "Papierkorb leeren", fr: "Vider la Corbeille", tr: "Geri Dönüşüm Kutusunu boşalt", tw: "清理資源回收筒", ko: "휴지통 비우기", uk: "Очистити Кошик", pl: "Opróżnij Kosz"))];
            fly::menu(tip_cx(&bar_layout(BAR.load(Relaxed) as HWND), TRASH), None, items, |_| {
                // Windows asks before it deletes; its own thread, a big bin takes a while
                crate::shared::spawn(|| _ = unsafe { windows_sys::Win32::UI::Shell::SHEmptyRecycleBinW(null_mut(), null(), 0) });
            });
        }
        // WinRust Settings, as asked (#852); the bar's own settings are on right-click. Without it: the bar's.
        TOOLS if left => fly::toggle_click(fly::Kind::Tools),
        TOOLS => {}
        GEAR => {
            AllowSetForegroundWindow(u32::MAX); // else it opens behind the window in front
            match winrust_settings().map(|exe| i18n::launch::program(&exe.to_string_lossy())) {
                Some(true) => {}
                _ => bar_settings(),
            }
        }
        TAPP..=-900 => {
            let slot = (h - TAPP) as usize;
            if slot == 0 {
                if left {
                    fly_toggle();
                } else if !mid {
                    fly_toggle(); // the ellipsis opens the complete tray list directly
                }
            } else if mid || (left && GetAsyncKeyState(VK_CONTROL as i32) < 0) {
                if let Some(k) = bar_idx().get(slot - 1).and_then(|&i| TAPPS.with_borrow(|t| t.get(i).map(|x| x.key.clone()))) {
                    toggle_shown(&k); // back into the flyout
                    fly_refresh();
                }
            } else {
                let ti = bar_idx().get(slot - 1).and_then(|&i| TAPPS.with_borrow(|t| t.get(i).map(|x| (x.hwnd, x.uid, x.cb, x.ver))));
                ti.into_iter().for_each(|ti| tray_click(ti, left));
            }
        }
        0 if left => if !start_program::open_chosen() { fly::toggle_click(fly::Kind::Start) },
        0 => start_menu(tip_cx(&bar_layout(BAR.load(Relaxed) as HWND), 0)),
        1.. => {
            if mid && opt(Opt::MidNew) == 2 { return; }
            if mid && opt(Opt::MidNew) == 1 {
                if let Some(button) = button_key(h) {
                    launch_instance(button);
                }
                return;
            }
            let (wins, pin) = BTNS.with_borrow(|b| b.get(h as usize).map(|b| (b.wins.clone(), b.pin))).unwrap_or_default();
            match (wins.first(), left) {
                // not running: launch the pinned app (a Store app may have updated since the pins were loaded)
                (None, true) => {
                    clear_toggle();
                    let launch = PINS.with_borrow_mut(|pins| pin.and_then(|i| pins.get_mut(i)).map(|p| {
                        if !p.file_manager {
                            p.target = fix_msix_pin(&p.lnk, &p.target).unwrap_or(std::mem::take(&mut p.target));
                        }
                        let direct = !p.args.is_empty() || pinmatch::pin_document(&p.target, &p.args).is_some();
                        (p.file_manager, p.lnk.clone(), p.target.clone(), direct)
                    }));
                    if let Some((manager, lnk, target, direct)) = launch {
                        if mac_dock() {
                            // the Mac's launch bounce, until the app's window shows up
                            if let Some(p) = pin {
                                mac::bounce(-(p as isize) - 1, false);
                            }
                        }
                        if manager {
                            here::expect(""); // a folder window
                            if let Some(exe) = file_manager::replacement() { open_file_manager(&exe, false); }
                        } else if direct {
                            open(&lnk);
                        } else {
                            // a hidden main window is restored for apps that do not live in the tray (#1193); an app with
                            // a tray icon, a hidden helper or a Chromium/CEF frame is launched through its shortcut so it
                            // restores its own real window (#1787, #1405, #1607). Exception (#1948): when the hidden window
                            // is that tray app's real main window it is shown directly, because launching only forwards to
                            // the hidden instance and shows nothing.
                            let hidden = hidden_window_of(&target);
                            let tray = app_has_tray_icon(&target, 0);
                            if hidden_pin_action(hidden.is_some(), tray, hidden.is_some_and(|(_, tray_main)| tray_main)) == PinAction::ShowHidden {
                                if let Some((w, _)) = hidden {
                                    let cmd = if IsIconic(w) != 0 { SW_RESTORE } else { SW_SHOW };
                                    ShowWindowAsync(w, cmd); // never wait for a busy app on the bar's thread
                                    here::bring_here(w);
                                }
                            } else {
                                open(&lnk);
                            }
                        }
                    }
                }
                (Some(&w), false) => close_window(w), // right / middle click
                // several windows of one app: pick which one (the same list the right-click menu opens with)
                (Some(_), true) if wins.len() > 1 => {
                    clear_toggle();
                    if !click_group(&wins) {
                        let bar = BAR.load(Relaxed) as HWND;
                        if opt(Opt::MenuClick) != 0 || !thumbs::show_preview(h, tip_cx(&bar_layout(bar), h)) {
                            app_menu(bar, h); // (#358)
                        }
                    }
                }
                (Some(&w), true) => {
                    // like the Windows taskbar: the active app's button minimizes it, a minimized one restores, any other raises
                    let fg = GetForegroundWindow();
                    // inference may stand in for a stale button only: while this button's own window is live,
                    // visible and enabled, an unlisted foreground window of the same app is another window
                    // (#3707), and the click raises this button's window instead of minimizing that one. A modal
                    // dialog of `w` disables `w`, and the dialog itself (unlisted, no `WS_EX_APPWINDOW`) is this
                    // button's active window: the click minimizes `w`, the dialog ignoring `SC_MINIMIZE` (#2211).
                    let own_stale = stale_button(IsWindow(w) != 0, IsWindowVisible(w) != 0, IsWindowEnabled(w) != 0);
                    let fg_owner = if fg.is_null() { null_mut() } else { GetWindow(fg, GW_OWNER) };
                    let fg_appwindow = !fg.is_null() && GetWindowLongW(fg, GWL_EXSTYLE) as u32 & WS_EX_APPWINDOW != 0;
                    let active = fg == w || modal_dialog_of(fg as usize, fg_owner as usize, w as usize, fg_appwindow) || (
                        BTNS.with_borrow(|buttons| can_infer_active_window(fg, crate::fullscreen::desktop_class(fg), own_stale, uncombine(), buttons))
                        && same_app_window(fg, w)
                    );
                    toggle_window(w, fg, active && IsIconic(fg) == 0);
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// A grouped button's cached list can miss a foreground window the app just made or swapped (#2211).
/// A window with its own button, including on another monitor, already belongs to that button.
/// The desktop is no window of an app: it runs in rust-explorer.exe (or explorer.exe) as the folder windows do, and a click
/// on their button minimized it while it had the focus (#3403).
/// Inference stands in only for a stale button (`own_stale`, see `stale_button`: its window is gone, hidden or
/// disabled behind a modal dialog, the cache behind the live foreground). While the button's own window is live,
/// visible and enabled, an unlisted foreground window of the same app is another window (#3707) — a refresh that
/// has not caught up must not turn this button's click into minimizing it.
///
/// Whether a button's cached window can no longer stand for its app by itself: gone (the app recycled it, #2211),
/// hidden, or disabled by the app's own modal dialog (which is not listed in `BTNS`: no `WS_EX_APPWINDOW`).
fn stale_button(is_window: bool, visible: bool, enabled: bool) -> bool {
    !is_window || !visible || !enabled
}

/// Whether the foreground window is this button's window's own modal dialog: owned by `button` without
/// `WS_EX_APPWINDOW`, the same predicate `toggle_window`'s minimize target uses (`grouping::minimize_target`).
/// Such a dialog is no button's window, yet a click on its owner's button minimizes the owner (#2211).
fn modal_dialog_of(fg: usize, fg_owner: usize, button: usize, fg_appwindow: bool) -> bool {
    fg != 0 && fg_owner == button && !fg_appwindow
}
fn can_infer_active_window(fg: HWND, desktop: bool, own_stale: bool, uncombined: bool, buttons: &[Btn]) -> bool {
    // The bar shares its executable with the settings window, but must never be minimized in its place.
    !fg.is_null() && !desktop && own_stale && !uncombined && fg != BAR.load(Relaxed) as HWND && !second::is_bar(fg)
        && !buttons.iter().any(|b| b.wins.contains(&fg))
}

/// Whether `fg` is a window of the app the button's `w` stands for (#2211): the same executable and, when a
/// host process needs it to tell hosted apps apart, the same AppUserModelID — the rule the buttons group by
/// (`grouping::same_app`). Read fresh rather than from the button's cached list, which is what can lag.
/// A desktop window (Progman/WorkerW, e.g. rust-explorer's `rs-desktop`) is never the app in front: it
/// becomes the foreground on a click on the wallpaper and shares rust-explorer.exe with the file manager,
/// so the exe check alone minimized the desktop instead of restoring the file manager.
unsafe fn same_app_window(fg: HWND, w: HWND) -> bool {
    !is_desktop_window(fg) && grouping::same_app(&exe_of(fg), &win_meta(fg).0, &exe_of(w), &win_meta(w).0)
}

/// Whether `h` is a shell desktop window (Explorer's Progman, the rs-desktop of `rust-explorer --desktop`, or a WorkerW).
unsafe fn is_desktop_window(h: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    let cls = String::from_utf16_lossy(&buf[..n.min(buf.len())]).to_owned();
    cls == "Progman" || cls == "WorkerW"
}

/// Which flyout a click on a system-tray icon opens.
/// When `classic` is true (Windows 10 style, #2709), Devices opens `Kind::Volume`,
/// Network opens `Kind::Wifi`, and Battery still opens `Kind::Quick`.
pub(crate) fn tray_click_kind(slot: i32, classic: bool) -> Option<fly::Kind> {
    match slot {
        VOL_I => Some(fly::Kind::Mixer),
        DEV_I => Some(if classic { fly::Kind::Volume } else { fly::Kind::Quick }),
        WIFI_I => Some(if classic { fly::Kind::Wifi } else { fly::Kind::Quick }),
        BAT_I => Some(fly::Kind::Quick),
        _ => None,
    }
}

#[cfg(test)]
mod tray_click_tests {
    use super::*;

    #[test]
    fn speaker_opens_mixer_in_both_tray_layouts() {
        assert_eq!(tray_click_kind(VOL_I, false), Some(fly::Kind::Mixer));
        for slot in [DEV_I, WIFI_I, BAT_I] {
            assert_eq!(tray_click_kind(slot, false), Some(fly::Kind::Quick));
        }
        assert_eq!(tray_click_kind(VOL_I, true), Some(fly::Kind::Mixer));
        assert_eq!(tray_click_kind(DEV_I, true), Some(fly::Kind::Volume));
        assert_eq!(tray_click_kind(WIFI_I, true), Some(fly::Kind::Wifi));
        assert_eq!(tray_click_kind(BAT_I, true), Some(fly::Kind::Quick));
        assert_eq!(tray_click_kind(CLOCK, true), None);
        assert_eq!(tray_click_kind(NONE, false), None);
    }
}

#[cfg(test)]
mod window_click_tests {
    use super::*;

    fn button(w: HWND, mon: isize) -> Btn {
        Btn { pin: None, wins: vec![w], icon: null_mut(), mon, title: String::new() }
    }

    #[test]
    fn a_foreground_window_on_another_button_cannot_activate_this_one() {
        let clicked = 1usize as HWND;
        let foreground = 2usize as HWND;
        assert!(!can_infer_active_window(foreground, false, true, true, &[button(clicked, 0), button(foreground, 0)]));
        assert!(!can_infer_active_window(foreground, false, true, false, &[button(clicked, 0), button(foreground, 1)]));
    }

    #[test]
    fn only_grouped_buttons_can_infer_membership_of_unlisted_windows() {
        let foreground = 2usize as HWND;
        let buttons = [button(1usize as HWND, 0)];
        assert!(can_infer_active_window(foreground, false, true, false, &buttons));
        assert!(!can_infer_active_window(foreground, false, true, true, &buttons));
        assert!(!can_infer_active_window(null_mut(), false, true, false, &buttons));
    }

    #[test]
    fn a_live_button_window_blocks_inference_for_an_unlisted_window_of_the_same_app() {
        // #3707: the button's own window is live and visible, so the unlisted foreground window is another
        // window of the app (a refresh has not caught up); the click must raise this button's window, not
        // minimize the foreground one. Inference stays for a stale button (#2211: the app recycled its window).
        let foreground = 2usize as HWND;
        let buttons = [button(1usize as HWND, 0)];
        assert!(!can_infer_active_window(foreground, false, false, false, &buttons));
        assert!(can_infer_active_window(foreground, false, true, false, &buttons));
    }

    #[test]
    fn a_button_is_stale_when_its_window_is_gone_hidden_or_disabled() {
        assert!(!stale_button(true, true, true), "live, visible, enabled: the button stands for itself");
        assert!(stale_button(false, true, true), "gone: the app recycled its frame (#2211)");
        assert!(stale_button(true, false, true), "hidden behind the tray");
        assert!(stale_button(true, true, false), "disabled by the app's own modal dialog");
        assert!(stale_button(false, false, false));
    }

    #[test]
    fn a_modal_dialog_of_the_button_window_is_that_buttons_active_window() {
        // fg dialog owned by the button's window, no WS_EX_APPWINDOW: the click minimizes the owner
        assert!(modal_dialog_of(2, 1, 1, false));
        // another window of the same app in front is not this button's dialog (#3707): unowned, or owned elsewhere
        assert!(!modal_dialog_of(2, 0, 1, false));
        assert!(!modal_dialog_of(2, 3, 1, false), "a dialog of a different window of the app is not this button's");
        // an owned window with its own taskbar button stands for itself, and no foreground window has no dialog
        assert!(!modal_dialog_of(2, 1, 1, true));
        assert!(!modal_dialog_of(0, 1, 1, false));
    }

    #[test]
    fn the_bar_is_never_the_active_window_of_its_settings_button() {
        let buttons = [button(1usize as HWND, 0)];
        let bar = 2usize as HWND;
        second::BARS.with_borrow_mut(|bars| bars.push((bar, [0; 4])));
        let inferred = can_infer_active_window(bar, false, true, false, &buttons);
        second::BARS.with_borrow_mut(|bars| { bars.pop(); });
        assert!(!inferred);
    }

    #[test]
    fn the_desktop_is_never_the_active_window_of_the_file_managers_button() {
        let buttons = [button(1usize as HWND, 0)];
        assert!(!can_infer_active_window(2usize as HWND, true, true, false, &buttons));
    }
}
