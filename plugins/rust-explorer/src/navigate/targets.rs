//! The places the window can show: their names, and what is above each of them.

use super::*;

pub(crate) fn this_pc(path: &Path) -> bool { path.as_os_str() == THIS_PC }

pub(crate) fn pc_label() -> &'static str { t!("Этот компьютер", "This PC", ar: "هذا الكمبيوتر", ja: "PC", pt: "Este Computador", zh: "此电脑", es: "Este equipo", de: "Dieser PC", fr: "Ce PC", tr: "Bu Bilgisayar", tw: "本機", ko: "내 PC", uk: "Цей ПК", pl: "Ten komputer") }

pub(crate) fn address_text(path: &Path) -> String {
    if no_folder(path) { label(path) } else { path.to_string_lossy().into_owned() }
}

pub(crate) fn window_target() -> (PathBuf, Option<String>) {
    match namespace_target() {
        Some(t) if is_this_pc_address(&t) => (THIS_PC.into(), None),
        Some(t) if is_network_address(&t) => (NETWORK.into(), None),
        Some(t) if is_home_address(&t) => (HOME.into(), None),
        _ => start_target(),
    }
}

pub(crate) fn up_target(path: &Path) -> Option<PathBuf> {
    if unc_server(path).is_some() { return Some(NETWORK.into()); } // \\server: up to the computers of the network
    if is_network(path) { return Some(THIS_PC.into()); }
    if let Ok(rest) = path.strip_prefix(sh::PORTABLE) {
        return match rest.parent() {
            Some(p) if !p.as_os_str().is_empty() => Some(Path::new(sh::PORTABLE).join(p)),
            _ => Some(THIS_PC.into()),
        };
    }
    if let Some(server) = unc_root_server(path) { return Some(PathBuf::from(format!(r"\\{server}"))); } // \\server\share: up to the server's shares
    path.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf)
        .or_else(|| path.has_root().then(|| THIS_PC.into()))
}

pub(crate) fn above(dir: &Path) -> PathBuf { up_target(dir).unwrap_or_else(|| THIS_PC.into()) }

pub(crate) fn label(dir: &Path) -> String {
    if this_pc(dir) { return pc_label().into(); }
    if is_home(dir) { return home_label().into(); }
    if is_network(dir) { return ui::network_label().into(); }
    if dir.as_os_str() == sh::PORTABLE { return ui::devices_label().into(); }
    dir.file_name().map_or_else(|| dir.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}
