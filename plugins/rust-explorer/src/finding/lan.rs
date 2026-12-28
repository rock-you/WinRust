//! The computers of the local network, as Windows' own Network folder lists them: a place with a page of its own, like This PC.

use super::*;

/// The Network page. Its rows are `\\server` paths, so each one opens the list of that computer's shares.
pub(crate) fn is_network(p: &Path) -> bool { p.as_os_str() == NETWORK }

/// The Network page's address as Windows writes it: on a command line, in a shortcut or typed.
pub(crate) fn is_network_address(address: &str) -> bool {
    let a = address.trim();
    let a = a.get(..6).filter(|s| s.eq_ignore_ascii_case("shell:")).map_or(a, |_| &a[6..]);
    a.eq_ignore_ascii_case(NETWORK) || a.eq_ignore_ascii_case("NetworkPlacesFolder")
}

/// This PC, Home and Network: pages of the program, not folders. Nothing can be made, pasted or dropped there.
pub(crate) fn no_folder(p: &Path) -> bool { this_pc(p) || is_network(p) || is_home(p) }

/// The computers among what the Network folder holds: routers, printers and media devices have no `\\name`.
fn computers_of(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names.filter_map(|n| unc_server(Path::new(&n))).map(|s| format!(r"\\{s}")) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&name)) { out.push(name); }
    }
    out
}

/// Asks Windows for the computers it finds on the network. Takes seconds, so never on the UI thread. None: there is no such folder.
pub(crate) fn computers() -> Option<Vec<String>> {
    use windows::Win32::{System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx}, UI::Shell::{BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN_DESKTOPABSOLUTEPARSING}};
    let read = || unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(windows::core::PCWSTR(w(NETWORK).as_ptr()), None::<&IBindCtx>).ok()?;
        let items: IEnumShellItems = folder.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems).ok()?;
        let names = std::iter::from_fn(|| {
            let mut next = [None];
            let mut n = 0;
            items.Next(&mut next, Some(&mut n)).ok()?;
            next[0].take()
        }).filter_map(|item: IShellItem| {
            let name = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
            let text = wstr(name.0);
            CoTaskMemFree(Some(name.0 as *const _));
            Some(text)
        });
        Some(computers_of(names))
    };
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let found = read();
    if com { unsafe { CoUninitialize() }; }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_computers_are_listed_and_each_once() {
        let names = [r"\\NAS", r"::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}\\Provider\Microsoft.Networking.SSDP//uuid:1", r"\\nas", r"\\NAS\media", r"\\PC-2\", ""];
        assert_eq!(computers_of(names.into_iter().map(String::from)), [r"\\NAS", r"\\PC-2"]);
    }

    #[test]
    fn network_is_known_by_every_address_windows_gives_it() {
        for a in [NETWORK, "::{f02c1a0d-be21-4350-88b0-7367fc96ef3c}", "shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}", "shell:NetworkPlacesFolder", "SHELL:networkplacesfolder"] {
            assert!(is_network_address(a), "{a}");
        }
        for a in ["", "shell:", "Network", THIS_PC, r"\\nas", "shell:MyComputerFolder", "сеть::"] { assert!(!is_network_address(a), "{a}"); }
    }

    #[test]
    fn a_computer_on_the_network_page_opens_as_its_server_and_leads_back() {
        let network = Path::new(NETWORK);
        let row = exact::row_path(network, r"\\NAS");
        assert_eq!(unc_server(&row), Some("NAS".into()));
        assert_eq!(up_target(&row), Some(NETWORK.into()));
        assert_eq!(up_target(network), Some(THIS_PC.into()));
        assert!(no_folder(network) && no_folder(Path::new(THIS_PC)) && !no_folder(&row));
        assert!(!can_calc_folder_sizes(network)); // a walk would sign in to every computer listed
        assert!(!can_create(network) && !can_make_shortcuts(&[row], network));
    }

    #[test]
    fn asking_windows_for_the_computers_ends_with_servers_only() {
        let found = computers().expect("Windows has a Network folder");
        assert!(found.iter().all(|c| unc_server(Path::new(c)).is_some()));
    }
}
