#![allow(unsafe_op_in_unsafe_fn)]
//! The three sections of the left pane — Quick access, Drives and Network: each heading folds its rows on a click.
//! The folded state lasts while the window is open (no file is written).
use super::*;
use super::nav_pins::NAV;
use std::cell::Cell;
use std::path::PathBuf;

mod save;
pub(crate) use save::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section { Quick, Drives, Devices, Network }

thread_local! {
    static FOLDED: Cell<u8> = const { Cell::new(0) };
    static PORTABLE_SCAN: Cell<u32> = const { Cell::new(0) };
    static PORTABLE_IN_FLIGHT: Cell<bool> = const { Cell::new(false) };
    static PORTABLE_RESCAN: Cell<bool> = const { Cell::new(false) };
}

fn bit(s: Section) -> u8 { 1 << s as u8 }

/// Whether this window shows section `s` folded.
pub fn section_folded(s: Section) -> bool { FOLDED.get() & bit(s) != 0 }

/// Folds or unfolds section `s`; the caller lays the pane out again (`nav_refresh`).
pub fn set_section_folded(s: Section, folded: bool) {
    let b = bit(s);
    FOLDED.set(if folded { FOLDED.get() | b } else { FOLDED.get() & !b });
}

fn drives_label() -> &'static str { t!("Диски", "Drives", ar: "محركات الأقراص", ja: "ドライブ", pt: "Unidades", zh: "磁盘分区", cs: "Disky", es: "Unidades", de: "Laufwerke", fr: "Lecteurs", tr: "Sürücüler", tw: "磁碟分區", ko: "드라이브", uk: "Диски", pl: "Dyski") }
pub(crate) fn network_label() -> &'static str { t!("Сеть", "Network", ar: "الشبكة", ja: "ネットワーク", pt: "Rede", zh: "网络", cs: "Síť", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크", uk: "Мережа", pl: "Sieć") }

fn head(sec: Section, title: &str) -> NavItem {
    NavItem { title: title.into(), path: PathBuf::new(), glyph: "", cap: None, sec: Some(sec) }
}

fn drive_item(d: &Drive) -> NavItem {
    NavItem {
        title: d.title.clone(), path: PathBuf::from(&d.root), glyph: if d.icon == SIID_DRIVENET { "\u{E8CE}" } else { "\u{EDA2}" },
        cap: d.cap, sec: None,
    }
}

/// Paints a section heading: hover/drop tint, the hairline above it (not above the first), its title and fold chevron.
pub(crate) unsafe fn paint_heading(dc: HDC, it: &NavItem, i: usize, y: i32, right: i32, hot: i32, pin_hot: bool, f_head: HFONT, f_glyph: HFONT) {
    let drop = pin_hot && i == 0; // the Quick access heading is the drop target for pinning
    let hud = hot == i as i32;
    if drop || hud { fill(dc, rc(sc(8), y, right, y + sc(compact::cur().nav_head)), pal().hover, sc(8)); }
    if i > 0 { fill(dc, rc(sc(16), y, right - sc(8), y + sc(1).max(1)), pal().line, 0); } // hairline above each section but the first
    let ink = if drop { pal().accent } else if hud { pal().text } else { pal().dim };
    SelectObject(dc, f_head);
    text(dc, &it.title.to_uppercase(), rc(sc(18), y + sc(6), right - sc(22), y + sc(compact::cur().nav_head)), ink, DT_LEFT);
    // a chevron at the right: a click on the heading folds or unfolds its section
    SelectObject(dc, f_glyph);
    let chevron = if it.sec.is_some_and(section_folded) { "\u{E76C}" } else { "\u{E70D}" };
    text(dc, chevron, rc(right - sc(22), y + sc(6), right - sc(2), y + sc(compact::cur().nav_head)), ink, DT_CENTER);
}

fn build_nav(h: HWND, devices: Vec<crate::sh::PortableDevice>) {
    NAVWND.set(h as isize);
    NAVPINHOT.set(false);
    let mut v = vec![head(Section::Quick, pins::heading())];
    let mut pin_count = 0;
    if !section_folded(Section::Quick) {
        v.push(NavItem { title: crate::home_label().into(), path: PathBuf::from(crate::HOME), glyph: "\u{E80F}", cap: None, sec: None });
        let rows = pin_rows();
        pin_count = rows.len();
        v.extend(rows);
        if let Some(p) = onedrive().filter(|_| !onedrive_hidden()) {
            v.push(NavItem { title: "OneDrive".into(), path: p, glyph: ONEDRIVE_GLYPH, cap: None, sec: None });
        }
        if recent_allowed() { v.push(NavItem { title: recent_label().into(), path: RECENT.into(), glyph: "\u{E823}", cap: None, sec: None }); }
        let favorites = labels::folders();
        if !favorites.is_empty() {
            let folded = labels::folded();
            v.push(NavItem { title: labels::favorites_label().into(), path: FAVORITES.into(), glyph: if folded { "\u{E76C}" } else { "\u{E70D}" }, cap: None, sec: None });
            if !folded { v.extend(favorites.into_iter().map(|p| NavItem { title: label(&p), path: p, glyph: FAVORITE_GLYPH, cap: None, sec: None })); }
        }
        v.push(NavItem { title: t!("Корзина", "Recycle Bin", ar: "سلة المحذوفات", ja: "ごみ箱", pt: "Lixeira", zh: "回收站", es: "Papelera de reciclaje", de: "Papierkorb", fr: "Corbeille", tr: "Geri Dönüşüm Kutusu", tw: "資源回收筒", ko: "휴지통", uk: "Кошик", pl: "Kosz").into(), path: PathBuf::from(crate::BIN), glyph: "\u{E74D}", cap: None, sec: None });
        v.push(NavItem { title: pc_label().into(), path: THIS_PC.into(), glyph: "\u{E7F4}", cap: None, sec: None });
    }
    let drives = drive_inventory();
    v.push(head(Section::Drives, drives_label()));
    if !section_folded(Section::Drives) {
        v.extend(drives.iter().filter(|d| d.icon != SIID_DRIVENET).map(drive_item));
    }
    if !devices.is_empty() {
        v.push(head(Section::Devices, devices_label()));
        if !section_folded(Section::Devices) {
            for d in &devices {
                v.push(NavItem { title: d.name.clone(), path: d.path.clone(), glyph: "\u{E8EA}", cap: None, sec: None });
            }
        }
    }
    v.push(head(Section::Network, network_label()));
    if !section_folded(Section::Network) {
        v.push(NavItem { title: t!("Компьютеры в сети", "Network computers", ar: "أجهزة الشبكة", ja: "ネットワークのコンピューター", pt: "Computadores da rede", zh: "网络计算机", cs: "Počítače v síti", es: "Equipos de la red", de: "Netzwerkcomputer", fr: "Ordinateurs du réseau", tr: "Ağdaki bilgisayarlar", tw: "網路電腦", ko: "네트워크 컴퓨터", uk: "Комп'ютери в мережі", pl: "Komputery w sieci").into(), path: crate::NETWORK.into(), glyph: "\u{E968}", cap: None, sec: None });
        v.extend(drives.iter().filter(|d| d.icon == SIID_DRIVENET).map(drive_item));
        for d in wsl_distros() {
            v.push(NavItem { path: PathBuf::from(format!(r"\\wsl.localhost\{d}\")), title: d, glyph: "\u{E756}", cap: None, sec: None });
        }
        v.push(NavItem { title: t!("Подключить сетевой диск…", "Map network drive…", ar: "تعيين محرك أقراص الشبكة…", ja: "ネットワーク ドライブの割り当て…", pt: "Mapear unidade de rede…", zh: "映射网络驱动器…", es: "Conectar a unidad de red…", fr: "Connecter un lecteur réseau…", ko: "네트워크 드라이브 연결…", tw: "連線網路磁碟機…", uk: "Підключити мережевий диск…", de: "Netzlaufwerk verbinden…", pl: "Mapuj dysk sieciowy…").into(), path: PathBuf::from(MAPDRIVE), glyph: "\u{E710}", cap: None, sec: None });
    }
    set_save_row(&mut v, place_to_save().is_some());
    DRIVES.set(drives);
    DEVICES.set(devices);
    nav_icons::ask_again();
    PIN_COUNT.set(pin_count);
    NAV.with_borrow_mut(|n| *n = v);
}

fn refresh_portable_devices(nav_hwnd: HWND) {
    if nav_hwnd.is_null() { return; }
    let parent = unsafe { GetParent(nav_hwnd) };
    if parent.is_null() { return; }
    if PORTABLE_IN_FLIGHT.get() {
        PORTABLE_RESCAN.set(true);
        return;
    }
    PORTABLE_IN_FLIGHT.set(true);
    PORTABLE_RESCAN.set(false);
    let scan_id = PORTABLE_SCAN.get().wrapping_add(1);
    PORTABLE_SCAN.set(scan_id);
    let target = parent as isize;
    if std::thread::Builder::new().name("portable-devices".into()).spawn(move || {
        crate::sh::fetch_portable_devices(|result| {
            let _ = crate::wm::PORTABLE_DEVICES.post(target, (scan_id, result));
        });
    }).is_err() {
        PORTABLE_IN_FLIGHT.set(false);
    }
}

pub fn nav_init(h: HWND) {
    let cached = DEVICES.with_borrow(|d| d.clone());
    build_nav(h, cached);
    refresh_portable_devices(h);
}

/// Applies the result of a background portable-device scan on the UI thread (`WM_PORTABLE_DEVICES`).
pub(crate) fn on_portable_devices(
    main: HWND,
    scan_id: u32,
    result: Option<crate::sh::PortableScan>,
) {
    if scan_id != PORTABLE_SCAN.get() { return; }
    PORTABLE_IN_FLIGHT.set(false);
    if let Some((devices, pidls)) = result {
        crate::sh::hydrate_portable_items(pidls, Some(&devices));
        let changed = DEVICES.with_borrow(|prev| *prev != devices);
        if changed {
            let nav = NAVWND.get() as HWND;
            if !nav.is_null() {
                build_nav(nav, devices);
                nav_dirty();
            } else {
                DEVICES.set(devices);
            }
            let dir = crate::cur_dir();
            if crate::showing_drives() {
                crate::reload_kept(main);
            } else if crate::sh::is_portable(&dir) && !has_device(&dir) {
                crate::load(main, crate::THIS_PC.into());
            }
        }
    }
    if PORTABLE_RESCAN.replace(false) {
        let nav = NAVWND.get() as HWND;
        refresh_portable_devices(nav);
    }
}

#[cfg(test)]
mod tests {
    use super::{Section, section_folded, set_section_folded};

    #[test]
    fn sections_fold_independently() {
        set_section_folded(Section::Drives, true);
        assert!(section_folded(Section::Drives));
        assert!(!section_folded(Section::Quick) && !section_folded(Section::Devices) && !section_folded(Section::Network));
        set_section_folded(Section::Quick, true);
        set_section_folded(Section::Drives, false);
        assert!(section_folded(Section::Quick) && !section_folded(Section::Drives) && !section_folded(Section::Devices) && !section_folded(Section::Network));
        set_section_folded(Section::Devices, true);
        assert!(section_folded(Section::Devices) && !section_folded(Section::Network));
        set_section_folded(Section::Network, true);
        assert!(section_folded(Section::Quick) && section_folded(Section::Devices) && section_folded(Section::Network));
        set_section_folded(Section::Quick, false);
        set_section_folded(Section::Devices, false);
        set_section_folded(Section::Network, false);
        assert!(!section_folded(Section::Quick) && !section_folded(Section::Drives) && !section_folded(Section::Devices) && !section_folded(Section::Network));
    }

    #[test]
    fn stale_portable_device_scan_is_ignored() {
        use super::{DEVICES, PORTABLE_SCAN, on_portable_devices};
        use std::path::PathBuf;
        let prev = DEVICES.with_borrow(|d| d.clone());
        let prev_scan = PORTABLE_SCAN.get();
        let active = prev_scan.wrapping_add(1);
        PORTABLE_SCAN.set(active);
        let stale = vec![crate::sh::PortableDevice {
            name: "Stale Phone".into(),
            path: PathBuf::from(crate::sh::PORTABLE).join("Stale Phone"),
            icon: -1,
        }];
        on_portable_devices(std::ptr::null_mut(), active.wrapping_sub(1), Some((stale, vec![])));
        assert_eq!(DEVICES.with_borrow(|d| d.clone()), prev);
        PORTABLE_SCAN.set(prev_scan);
        DEVICES.set(prev);
    }
}
