use super::*;
use super::favorites::favorites_lead;
use super::layout::search_visible;

#[test]
fn grouped_keeps_leading_apps_out_of_open_folders() {
    let keys = [
        (Some("Tools"), None),
        (Some("Solo"), None),
        (Some("Tools"), None),
        (None, Some("Tools")),
        (Some("Tools"), None),
        (None, None),
    ];
    assert_eq!(grouped(&keys, vec![5, 2], "Tools"), [5, 2, 1, 3, 0, 4]);
    assert_eq!(grouped(&keys, vec![5, 2], ""), [5, 2, 1, 3]);
    assert_eq!(grouped(&keys, vec![3], "Tools"), [3, 1, 5]);
}

#[test]
fn a_game_launchers_url_is_an_app_and_a_web_link_is_not() {
    use super::catalog::url_starts_app;
    let file = |url: &str| format!("[{{000214A0-0000-0000-C000-000000000046}}]\r\nProp3=19,0\r\n[InternetShortcut]\r\nIDList=\r\nURL={url}\r\nIconFile=C:\\game.ico\r\n");
    for url in ["steam://rungameid/4080220", "com.epicgames.launcher://apps/Fortnite?action=launch&silent=true", "uplay://launch/1/0"] {
        assert!(url_starts_app(&file(url)), "{url}");
    }
    for url in ["https://help.steampowered.com/", "HTTP://nodejs.org", "file:///C:/doc/index.html", "mailto:a@b.c", r"C:\doc\readme.txt", "readme", ""] {
        assert!(!url_starts_app(&file(url)), "{url}");
    }
    assert!(!url_starts_app("URL=steam://rungameid/1")); // not in the shortcut's own section
    assert!(!url_starts_app("[InternetShortcut]\n[Other]\nURL=steam://rungameid/1"));
}

#[test]
fn hidden_search_returns_for_typing_and_ime() {
    assert!(search_visible(false, true, false));
    assert!(!search_visible(true, true, false));
    assert!(search_visible(true, false, false));
    assert!(search_visible(true, true, true));
}

#[test]
fn kbd_button_visibility_and_search_row_symmetry() {
    assert!(!kbd_button_visible(0, true));
    assert!(kbd_button_visible(0, false));
    assert!(kbd_button_visible(1, true));
    assert!(kbd_button_visible(1, false));
    assert!(!kbd_button_visible(2, true));
    assert!(!kbd_button_visible(2, false));
    assert!(is_physical_kbd_name(r"\\?\HID#VID_046D&PID_C31C#7&1234#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}"));
    assert!(!is_physical_kbd_name(r"\\?\ROOT#TabTip#0000"));
    assert!(!is_physical_kbd_name(r"\\?\ROOT#VirtualKeyboard#0000"));
    assert!(!is_physical_kbd_name(""));
    let (mag, fld, kbd) = mac_search_rects(500, true);
    let kbd = kbd.unwrap();
    assert_eq!(mag[0], 500 - kbd[2]); // matching left and right outer gutters
    assert!(fld[2] < kbd[0]); // no overlap between field and button
    assert_eq!(fld[0] - mag[2], kbd[0] - fld[2]); // matching inner gaps
    let (mag_h, fld_h, kbd_h) = mac_search_rects(500, false);
    assert!(kbd_h.is_none());
    assert_eq!(mag_h[0], 500 - fld_h[2]); // field expands to the shared right gutter
}

#[test]
fn recent_path_match_folds_like_to_lowercase() {
    // what Recent used to do: lower-case the whole path again on every layout
    let old = |a: &AppEntry, p: &str| a.path_str.eq_ignore_ascii_case(p) || (!a.path_str.is_ascii() && a.path_str.to_lowercase() == p);
    let paths = [r"C:\Apps\Notepad.LNK", r"C:\Программы\Блокнот.lnk", r"C:\программы\X.EXE", "C:\\\u{212A}elvin.exe", r"C:\ΟΔΟΣ.lnk", r"shell:AppsFolder\Microsoft.App!App"];
    let mut wanted: Vec<String> = paths.iter().map(|p| p.to_lowercase()).collect();
    wanted.extend([r"c:\программы\блокнот.lnk", r"C:\Программы\Блокнот.lnk", r"c:\οδοσ.lnk", ""].map(String::from));
    for p in paths {
        let app = AppEntry::new("x".into(), p.encode_utf16().collect(), false);
        for w in &wanted {
            assert_eq!(app.path_is(w), old(&app, w), "{p} vs {w}");
        }
        assert!(app.path_is(&p.to_lowercase()), "{p}");
    }
}

#[cfg(test)]
mod windows_recent_tests {
    use super::filter::{push_windows_recent, select_windows_recent};

    #[test]
    fn explicit_launches_are_case_folded_most_recent_first_and_bounded() {
        let mut history = vec![];
        for i in 0..40 {
            push_windows_recent(&mut history, &format!("App{i}.exe"));
        }
        push_windows_recent(&mut history, "APP20.EXE");
        assert_eq!(&history[..3], &["app20.exe", "app39.exe", "app38.exe"]);
        assert_eq!(history.len(), 32);
        assert_eq!(history.iter().filter(|p| *p == "app20.exe").count(), 1);
        history.clear();
        assert!(select_windows_recent(&history, |_| Some(1)).is_empty());
    }

    #[test]
    fn recent_limits_to_six_eligible_entries_and_keeps_all_unchanged() {
        let history = (0..12).map(|i| i.to_string()).collect::<Vec<_>>();
        let recent = select_windows_recent(&history, |p| {
            p.parse::<usize>().ok().filter(|n| ![0, 2, 4].contains(n))
        });
        assert_eq!(recent, [1, 3, 5, 6, 7, 8]); // stale/grouped/pinned exclusions don't consume a slot
        let all = (0..12).collect::<Vec<_>>();
        let prefix_len = recent.len();
        let combined = recent.into_iter().chain(all.iter().copied()).collect::<Vec<_>>();
        assert_eq!(combined[prefix_len..], all);
    }
}


#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn first_down_selects_first_row() {
        assert_eq!(arrow_row(None, true, 1, 5), 0);
    }

    #[test]
    fn first_up_selects_last_grid_row() {
        assert_eq!(arrow_row(None, false, 2, 5), 4);
    }

    #[test]
    fn arrows_move_by_step_and_clamp() {
        assert_eq!(arrow_row(Some(0), true, 2, 5), 2);
        assert_eq!(arrow_row(Some(4), true, 2, 5), 4);
        assert_eq!(arrow_row(Some(1), false, 2, 5), 0);
    }

    #[test]
    fn favourites_lead_only_until_selection_or_search() {
        assert!(favorites_lead(true, true, false));
        assert!(!favorites_lead(true, true, true));
        assert!(!favorites_lead(false, true, false));
        assert!(!favorites_lead(true, false, false));
    }

    #[test]
    fn enter_prefers_hover_over_default_or_keyboard_selection() {
        assert_eq!(enter_choice(true, Some(EnterHover::App(3)), false, 0, Some(8)), EnterTarget::Row(3));
        assert_eq!(enter_choice(true, Some(EnterHover::Favorite(4)), true, 2, None), EnterTarget::Favorite(4));
        assert_eq!(enter_choice(false, Some(EnterHover::App(3)), false, 2, Some(8)), EnterTarget::Favorite(8));
    }

    #[test]
    fn enter_uses_keyboard_selection_before_default_favorite() {
        assert_eq!(enter_choice(false, None, true, 2, Some(8)), EnterTarget::Row(2));
        assert_eq!(enter_choice(false, None, false, 0, Some(8)), EnterTarget::Favorite(8));
        assert_eq!(enter_choice(false, None, false, 0, None), EnterTarget::Row(0));
    }
}

#[cfg(test)]
mod pinyin_tests {
    use super::*;
    use winrust_common::apps::score_pre;

    fn has(name: &str, full: &str, ini: &str) -> bool {
        pinyin_keys(name).iter().any(|(f, i)| f == full && i == ini)
    }

    #[test]
    fn han_names_get_full_pinyin_and_initials() {
        let keys = pinyin_keys("微信");
        assert_eq!(keys[0], ("weixin".to_string(), "wx".to_string())); // the common reading comes first
        assert!(keys.contains(&("weixin".to_string(), "wx".to_string())));
        assert!(has("音乐", "yinyue", "yy"));
        assert!(has("音乐", "yinle", "yl"));
        assert!(has("重庆", "chongqing", "cq"));
        assert!(has("银行", "yinhang", "yh"));
        assert!(has("QQ音乐", "qqyinyue", "qqyy"));
        assert!(has("WPS 文字", "wpswenzi", "wpswz"));
        assert!(has("音乐 Studio 2", "yinyuestudio2", "yystudio2"));
    }

    #[test]
    fn names_without_han_get_no_pinyin_keys() {
        assert!(pinyin_keys("Visual Studio Code").is_empty());
        assert!(pinyin_keys("7-Zip").is_empty());
        assert!(pinyin_keys("Éditeur 💻 2026").is_empty());
        assert!(pinyin_keys("").is_empty());
    }

    #[test]
    fn pinyin_matches_by_score_pre() {
        let (full, ini) = &pinyin_keys("微信")[0];
        assert_eq!(score_pre(full, ini, "weixin", 6), Some(0));
        assert_eq!(score_pre(full, ini, "wx", 2), Some(2));
        assert_eq!(score_pre(full, ini, "xin", 3), Some(3));
    }

}

#[test]
fn dead_pins_are_pruned_and_live_or_uncertain_pins_stay() {
    use super::pins_io::is_pin_gone_by;
    use std::collections::HashSet;

    let folder: HashSet<String> = ["microsoft.windowscalculator_8wekyb3d8bbwe!app".into()].into_iter().collect();
    let gone_paths = [
        r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Deleted.lnk",
        r"C:\Program Files\Removed\removed.exe",
        r"C:\Program Files\OldApp\old.exe",
    ];
    let is_gone = |p: &str| gone_paths.iter().any(|g| g.eq_ignore_ascii_case(p));
    let lnk_target = |p: &str| match p {
        r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Orphan.lnk" => r"C:\Program Files\Removed\removed.exe".into(),
        r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Live.lnk" => r"C:\Program Files\Live\live.exe".into(),
        _ => String::new(),
    };
    let app_path = |id: &str| (id == r"{6D809377}\OldApp\old.exe").then(|| r"C:\Program Files\OldApp\old.exe".into());
    let pkg = |f: &str| f == "microsoft.windowscalculator_8wekyb3d8bbwe";
    let check = |p: &str, ids: &HashSet<String>| is_pin_gone_by(p, ids, is_gone, lnk_target, app_path, pkg);

    assert!(check(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Deleted.lnk", &folder));
    assert!(check(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Orphan.lnk", &folder));
    assert!(check(r"C:\Program Files\Removed\removed.exe", &folder));
    assert!(check(r"shell:AppsFolder\{6D809377}\OldApp\old.exe", &folder));
    assert!(check(r"shell:AppsFolder\Removed.App_12345!App", &folder));
    assert!(check(r"SHELL:APPSFOLDER\Removed.App_12345!App", &folder));

    assert!(!check(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Live.lnk", &folder));
    assert!(!check(r"E:\Portable\tool.exe", &folder));
    assert!(!check(r"\\server\share\tool.lnk", &folder));
    assert!(!check(r"\\?\C:\Program Files\Removed\removed.exe", &folder));
    assert!(!check(r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", &folder));
    assert!(!check(r"shell:AppsFolder\Removed.App_12345!App", &HashSet::new()));
    assert!(!check(r"shell:AppsFolder\Microsoft.Windows.Explorer", &folder));
    assert!(!check(r"shell:RecycleBinFolder", &folder));
    assert!(!check("ПриветМир", &folder));
}

#[test]
fn duplicate_shortcut_names_collapse_to_one_app() {
    use super::pins_io::pin_name_key;
    let a = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Simple Live.lnk";
    let b = r"C:\Users\June\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\simple_live.lnk";
    let c = r"C:\softwares\SimpleLive\simple_live_app.exe";
    assert_eq!(pin_name_key(a), "simplelive");
    assert_eq!(pin_name_key(a), pin_name_key(b));
    assert_eq!(pin_name_key(a), pin_name_key(c));
    assert_ne!(pin_name_key(r"C:\x\Chrome.lnk"), pin_name_key(r"C:\x\Chrome Beta.lnk"));
}
