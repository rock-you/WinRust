use super::*;

#[test]
fn file_manager_never_combine_keeps_one_button_per_window() {
    use std::sync::atomic::AtomicU32;
    use windows_sys::Win32::{
        System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::Input::Ime::ImmDisableIME,
    };
    const CHILD: &str = "WINRUST_4044_BUILD_TEST_CHILD";
    const TEST: &str = "buttons::build::build_tests::file_manager_never_combine_keeps_one_button_per_window";

    // Replacement, options and style are process-wide: isolate them in a dedicated test process.
    if std::env::var_os(CHILD).is_none() {
        let profile = std::env::temp_dir().join(format!("winrust-4044-build-test-{}", std::process::id()));
        assert!(!profile.exists(), "the synthetic profile path must not already exist");
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, "1").env("APPDATA", &profile).env("LOCALAPPDATA", &profile).env("PROGRAMDATA", &profile).env_remove("WINRUST_STYLE")
            .output().unwrap();
        eprintln!("{}", String::from_utf8_lossy(&result.stdout));
        eprintln!("{}", String::from_utf8_lossy(&result.stderr));
        assert!(result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{}\n{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
        return;
    }

    unsafe {
        // Real Win32 class, titles and HWNDs on an isolated desktop, but no real Explorer, path or shortcut.
        let original = GetThreadDesktop(GetCurrentThreadId());
        let desk_name = wide(&format!("WinRust4044Test-{}", std::process::id()));
        let desk = CreateDesktopW(desk_name.as_ptr(), null(), null(), 0,
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS, null());
        assert!(!desk.is_null());
        assert_ne!(SetThreadDesktop(desk), 0);
        ImmDisableIME(GetCurrentThreadId());
        let hi = GetModuleHandleW(null());
        let class = wide("RustExplorer");
        assert_ne!(RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW), hInstance: hi, lpszClassName: class.as_ptr(), ..zeroed()
        }), 0);
        let app = |title: &str| CreateWindowExW(0, class.as_ptr(), wide(title).as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            0, 0, 320, 200, null_mut(), null_mut(), hi, null());
        let (a, b) = (app("Fixture Alpha"), app("Fixture Beta"));
        assert!(!a.is_null() && !b.is_null() && a != b);
        let target = PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("rust-explorer.exe");
        assert!(!target.exists());
        let target_s = target.to_string_lossy().to_lowercase();
        for w in [a, b] {
            let mut pid = 0;
            assert_ne!(GetWindowThreadProcessId(w, &mut pid), 0);
            EXE_CACHE.with_borrow_mut(|c| c.insert(w as usize, (pid, target_s.clone())));
            META.with_borrow_mut(|c| c.insert(w as usize, (pid, now_ms(), String::new(), null_mut())));
            assert!(file_manager::window(w, &exe_of(w)));
        }
        // Directly initialize test-process settings; never read or change the user's settings.
        assert!(crate::options::OPT_VALS.set(std::array::from_fn(|_| AtomicU32::new(0))).is_ok());
        i18n::style::set_own_style(i18n::style::OwnStyle::Fixed(Style::Win11Light));
        file_manager::set_replacement(Some(target));
        let pin_icon = LoadIconW(null_mut(), IDI_APPLICATION);
        assert!(!pin_icon.is_null());
        PINS.set(vec![Pin { lnk: wide("fixture.lnk"), target: target_s, args: String::new(),
            aumid: String::new(), icon: pin_icon, file_manager: true }]);

        let grouped = build_buttons(vec![a, b]);
        opt_vals()[Opt::NeverCombine as usize].store(1, Relaxed);
        let split = build_buttons(vec![a, b]);
        let describe = |btns: &[Btn]| btns.iter().skip(1).map(|btn| (btn.pin, btn.wins.len(), btn.title.clone())).collect::<Vec<_>>();
        eprintln!("GROUPED={:?}; NEVER_COMBINE={:?}", describe(&grouped), describe(&split));

        // Reversing the enumeration order must not move the windows away from their
        // original pin or change the stable order. An unpinned manager stays split.
        let reordered = build_buttons(vec![b, a]);
        PINS.set(vec![]);
        let unpinned = build_buttons(vec![a, b]);
        DestroyWindow(a);
        DestroyWindow(b);
        UnregisterClassW(class.as_ptr(), hi);
        SetThreadDesktop(original);
        CloseDesktop(desk);

        assert_eq!(grouped.len(), 2, "grouped mode should preserve Start and one launcher");
        assert_eq!(grouped[1].pin, Some(0));
        assert_eq!(grouped[1].wins, [a, b]);
        assert!(grouped[1].title.is_empty());
        eprintln!("GROUPED CONTROL PASS");
        assert_eq!(split.len(), 3, "never-combine should show Start, the launcher and a separate second window");
        assert_eq!(split[1].pin, Some(0));
        assert_eq!(split[1].wins, [a]);
        assert_eq!(split[1].title, "Fixture Alpha");
        assert_eq!(split[2].pin, None);
        assert_eq!(split[2].wins, [b]);
        assert_eq!(split[2].title, "Fixture Beta");
        assert_eq!(split[2].icon, pin_icon, "missing window icon should fall back to the pinned icon");
        assert_eq!(reordered[1].pin, Some(0));
        assert_eq!(reordered[1].wins, [a]);
        assert_eq!(reordered[2].wins, [b]);
        assert_eq!(unpinned.len(), 3);
        assert!(unpinned[1..].iter().all(|btn| btn.pin.is_none() && btn.wins.len() == 1));
    }
}
