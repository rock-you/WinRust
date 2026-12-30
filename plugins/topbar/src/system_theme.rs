//! The one owner of Windows' light and dark switches. `SystemUsesLightTheme` follows `topbar`'s theme so
//! third-party tray icons match the bar; under Caelestia it and `AppsUseLightTheme` follow the wallpaper's
//! colours. The original values come back on clean exit or `--restore`.

use super::*;

const PERSONALIZE: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const KEY: &str = "SystemUsesLightTheme";
const BACKUP_NAME: &str = "topbar-system-theme.txt";
const APPS_KEY: &str = "AppsUseLightTheme";
const APPS_BACKUP_NAME: &str = "topbar-apps-theme.txt";

/// The colour stamp Windows was last switched to match under Caelestia.
static FOLLOWED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// Set when the bar is closing: the frame's thread must not switch Windows again. Read and written under `FOLLOWED`.
static EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    static LAST_LIGHT: Cell<Option<bool>> = const { Cell::new(None) };
}

/// True when a COLORREF (`0x00BBGGRR`) background is light enough for dark glyphs.
pub(crate) fn is_light_bg(bg: u32) -> bool {
    (bg & 255) * 299 + ((bg >> 8) & 255) * 587 + ((bg >> 16) & 255) * 114 >= 160_000
}

fn encode_backup(orig: Option<u32>) -> String {
    match orig {
        Some(v) => v.to_string(),
        None => "none".into(),
    }
}

fn decode_backup(text: &str) -> Option<Option<u32>> {
    let t = text.trim();
    if t == "none" {
        Some(None)
    } else {
        t.parse::<u32>().ok().map(Some)
    }
}

pub(crate) fn broadcast_theme_change() {
    let change = crate::wide("ImmersiveColorSet");
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            change.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            200,
            null_mut(),
        );
    }
}

/// Sets one switch, saving the user's value first. False: Windows was not changed as asked.
fn set_saved(key: &str, backup: &str, want: u32) -> bool {
    let current = i18n::reg::get_dword(PERSONALIZE, key);
    if current == Some(want) {
        return true;
    }
    let file = appdata_file(backup);
    let created_backup = !file.exists();
    if created_backup && winrust_common::user_fs::write_atomic(&file, encode_backup(current)).is_err() {
        return false; // do not modify Windows settings without a saved rollback value
    }
    let ok = i18n::reg::set_dword(PERSONALIZE, key, want);
    if !ok && created_backup {
        let _ = winrust_common::user_fs::remove_file(file);
    }
    ok
}

/// Puts one switch back as it was. A failed write keeps the backup, so a later `--restore` can retry.
fn give_back(key: &str, backup: &str) {
    let path = appdata_file(backup);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Some(orig) = decode_backup(&text) else {
        let _ = winrust_common::user_fs::remove_file(&path);
        return;
    };
    if i18n::reg::get_dword(PERSONALIZE, key) != orig {
        let ok = match orig {
            Some(v) => i18n::reg::set_dword(PERSONALIZE, key, v),
            None => i18n::reg::delete_value(PERSONALIZE, key),
        };
        if !ok {
            return;
        }
        broadcast_theme_change();
    }
    let _ = winrust_common::user_fs::remove_file(&path);
}

/// Updates `SystemUsesLightTheme` when `topbar`'s light/dark background changes. Under Caelestia `follow`
/// does it instead.
pub(crate) fn sync() {
    if winrust_common::style::caelestia() {
        LAST_LIGHT.set(None); // write again after the style is left
        return;
    }
    if i18n::style::high_contrast() {
        return;
    }
    let light = is_light_bg(pal().bg);
    if LAST_LIGHT.get() == Some(light) {
        return;
    }
    LAST_LIGHT.set(Some(light));
    *FOLLOWED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let want = light as u32;
    if i18n::reg::get_dword(PERSONALIZE, KEY) != Some(want) && set_saved(KEY, BACKUP_NAME, want) {
        crate::shared::spawn(broadcast_theme_change);
    }
}

/// Caelestia: switches Windows and its apps once for each new set of colours (`stamp`). True: switched now.
pub(crate) fn follow(stamp: &str, light: bool) -> bool {
    if i18n::style::high_contrast() {
        return false;
    }
    let mut followed = FOLLOWED.lock().unwrap_or_else(|e| e.into_inner());
    if EXITING.load(std::sync::atomic::Ordering::Relaxed) || followed.as_deref() == Some(stamp) {
        return false;
    }
    let system = set_saved(KEY, BACKUP_NAME, light as u32);
    let apps = set_saved(APPS_KEY, APPS_BACKUP_NAME, light as u32);
    if !(system && apps) {
        return false; // tried again at the next look
    }
    *followed = Some(stamp.to_string());
    broadcast_theme_change();
    true
}

/// The style is not Caelestia: apps get their own setting back.
pub(crate) fn restore_apps() {
    *FOLLOWED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    give_back(APPS_KEY, APPS_BACKUP_NAME);
}

/// Clean exit: restores, and `follow` does nothing from here on.
pub(crate) fn restore_at_exit() {
    {
        // waits for a `follow` that is writing now; the next one sees the flag
        let _followed = FOLLOWED.lock().unwrap_or_else(|e| e.into_inner());
        EXITING.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    restore();
}

/// Restores the user's pre-topbar values on clean exit or `--restore`.
pub(crate) fn restore() {
    LAST_LIGHT.set(None);
    give_back(KEY, BACKUP_NAME);
    restore_apps();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_light_bg_matches_builtin_palettes() {
        for (s, p) in i18n::style::ALL.iter().zip(&i18n::style::PALS) {
            if *s == Style::Mac {
                assert!(!is_light_bg(p.bg));
                assert!(is_light_bg(i18n::style::MAC_LIGHT.bg));
            } else if *s == Style::Caelestia {
                assert!(!is_light_bg(p.bg)); // `light` follows the wallpaper's colours, these are the ones before them
            } else {
                assert_eq!(is_light_bg(p.bg), s.light(), "mismatch for {:?}", s);
            }
        }
    }

    #[test]
    fn backup_encoding_round_trips() {
        for orig in [Some(0), Some(1), None] {
            let enc = encode_backup(orig);
            assert_eq!(decode_backup(&enc), Some(orig));
            assert_eq!(decode_backup(&format!("  {enc}\n")), Some(orig));
        }
        assert_eq!(decode_backup(""), None);
        assert_eq!(decode_backup("garbage"), None);
    }
}
