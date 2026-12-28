//! "Save this network place": a row of the left pane's Network section, there while a `\\server` address is on screen that is
//! not saved yet. A click pins it to Quick access, so it opens again without a drive letter.
use super::*;
use crate::ui::nav_pins::NAV;
use std::path::{Path, PathBuf};

/// Not a folder: the left-pane row that saves the network place on screen.
pub const SAVENET: &str = "::savenet";

/// The network place to offer while `dir` is on screen. None: not on the network, or it or a folder above it is saved already.
fn offer(dir: &Path, pins: &[PathBuf]) -> Option<PathBuf> {
    let text = dir.to_string_lossy();
    let server = text.strip_prefix(r"\\")?.split('\\').next()?;
    if ["", "?", ".", "wsl.localhost", "wsl$"].iter().any(|s| server.eq_ignore_ascii_case(s)) { return None; } // Linux systems have rows of their own
    let place = pins::normalize(dir)?;
    let key = |p: &Path| format!(r"{}\", p.to_string_lossy().trim_end_matches('\\').to_lowercase());
    let here = key(&place);
    (!pins.iter().any(|p| here.starts_with(&key(p)))).then_some(place)
}

/// The network place on screen, when it can be saved.
pub fn place_to_save() -> Option<PathBuf> {
    let dir = ST.with(|c| c.try_borrow().ok().map(|st| st.dir.clone()))?;
    if !dir.to_string_lossy().starts_with(r"\\") { return None; } // the usual folder: the list of pins is not read
    offer(&dir, &KNOWN_FOLDERS.with(|c| pins::load(c.get_or_init(pins::known_folders))))
}

/// Puts the row above "Map network drive…" or takes it away; false when nothing changed. A folded section has neither row.
pub(crate) fn set_save_row(rows: &mut Vec<NavItem>, on: bool) -> bool {
    let find = |rows: &[NavItem], what: &str| rows.iter().position(|it| it.path.as_os_str() == what);
    match (find(rows, SAVENET), on) {
        (None, true) => {
            let Some(at) = find(rows, MAPDRIVE) else { return false };
            let title = t!("Сохранить это сетевое место", "Save this network place", ar: "حفظ موقع الشبكة هذا", ja: "このネットワークの場所を保存", pt: "Salvar este local de rede", zh: "保存此网络位置", cs: "Uložit toto síťové umístění", es: "Guardar esta ubicación de red", de: "Diese Netzwerkadresse speichern", fr: "Enregistrer cet emplacement réseau", tr: "Bu ağ konumunu kaydet", tw: "儲存此網路位置", ko: "이 네트워크 위치 저장", uk: "Зберегти це мережеве розташування", pl: "Zapisz to miejsce sieciowe");
            rows.insert(at, NavItem { title: title.into(), path: SAVENET.into(), glyph: "\u{E718}", cap: None, sec: None });
        }
        (Some(at), false) => { rows.remove(at); }
        _ => return false,
    }
    true
}

/// Another folder is on screen, or the pins changed: the row comes or goes.
pub fn nav_follow() {
    if NAVWND.get() == 0 { return; }
    let on = place_to_save().is_some();
    if NAV.with_borrow_mut(|rows| set_save_row(rows, on)) {
        NAVHOT.set(-1);
        unsafe { nav_scroll(NAVWND.get() as HWND, 0); }
        nav_dirty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_network_place_that_is_not_saved_is_offered() {
        let of = |dir: &str, pins: &[&str]| offer(Path::new(dir), &pins.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert_eq!(of(r"\\192.168.1.2", &[]), Some(r"\\192.168.1.2".into()));
        assert_eq!(of(r"\\nas\media\films", &[r"C:\Users"]), Some(r"\\nas\media\films".into()));
        assert_eq!(of(r"\\nas", &[r"\\nas2", r"\\nas\media"]), Some(r"\\nas".into())); // a like name, a folder below
        for (dir, pin) in [(r"\\nas", r"\\NAS"), (r"\\nas\media", r"\\nas"), (r"\\nas\media\films", r"\\nas\Media\")] {
            assert_eq!(of(dir, &[pin]), None, "{dir} with {pin}");
        }
        for dir in [r"C:\Users", THIS_PC, "", r"\\", r"\\?\C:\Users", r"\\.\pipe", r"\\wsl.localhost\Ubuntu\", r"\\wsl$\Ubuntu"] {
            assert_eq!(of(dir, &[]), None, "{dir}");
        }
    }

    #[test]
    fn the_row_is_above_map_network_drive_and_only_there_once() {
        let row = |p: &str| NavItem { title: String::new(), path: p.into(), glyph: "", cap: None, sec: None };
        let mut rows = vec![row("N:\\"), row(MAPDRIVE)];
        assert!(!set_save_row(&mut rows, false));
        assert!(set_save_row(&mut rows, true) && !set_save_row(&mut rows, true));
        assert_eq!(rows.iter().map(|r| r.path.to_str().unwrap()).collect::<Vec<_>>(), ["N:\\", SAVENET, MAPDRIVE]);
        assert!(set_save_row(&mut rows, false) && rows.len() == 2);
        assert!(!set_save_row(&mut vec![row("C:\\")], true)); // Network is folded
        assert!(command_row(Path::new(SAVENET)) && !can_open_nav_in_tab(Path::new(SAVENET)));
    }
}
