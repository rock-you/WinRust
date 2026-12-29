//! The proxy of Windows' settings for curl.exe, which does not read them (#4046).
use windows_sys::Win32::System::Registry::{HKEY, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegGetValueW, RegOpenCurrentUser};

/// curl's arguments for HTTPS addresses: `--proxy <address>`, or nothing without a proxy.
/// shortcut: an address only; no PAC script, no list of exceptions and no password. WinHTTP if someone needs them.
pub fn curl_args() -> Vec<String> {
    if ["HTTPS_PROXY", "ALL_PROXY"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty())) {
        return vec![]; // curl reads these itself
    }
    // the update task runs as SYSTEM: the settings are the signed-in user's
    let server = if crate::launch::elevated() { crate::launch::as_user(server).flatten() } else { server() };
    server.as_deref().and_then(for_https).map_or(vec![], |p| vec!["--proxy".into(), p])
}

/// `ProxyServer` of the user this thread works for, when the proxy is on.
fn server() -> Option<String> {
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let sub = w(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    unsafe {
        let mut user: HKEY = std::ptr::null_mut();
        // not HKEY_CURRENT_USER: that stays the process's own user while the thread impersonates
        if RegOpenCurrentUser(KEY_READ, &mut user) != 0 {
            return None;
        }
        let (mut on, mut len) = (0u32, 4u32);
        let known = RegGetValueW(user, sub.as_ptr(), w("ProxyEnable").as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&raw mut on).cast(), &mut len) == 0;
        let mut b = [0u16; 1024];
        let mut len = size_of_val(&b) as u32;
        let read = RegGetValueW(user, sub.as_ptr(), w("ProxyServer").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), b.as_mut_ptr().cast(), &mut len) == 0;
        RegCloseKey(user);
        (known && on != 0 && read).then(|| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]))
    }
}

/// `host:port` for everything, or a list by protocol: `http=host:port;https=host:port;socks=host:port`.
fn for_https(server: &str) -> Option<String> {
    let parts = || server.split([';', ' ']).map(str::trim).filter(|p| !p.is_empty());
    let named = |name: &str| parts().filter_map(|p| p.split_once('=')).find(|(n, a)| n.eq_ignore_ascii_case(name) && !a.is_empty()).map(|(_, a)| a);
    let address = named("https").or_else(|| parts().find(|p| !p.contains('='))).map(str::to_string)
        // Windows speaks SOCKS 4 to it; 4a leaves looking up the name to the proxy
        .or_else(|| named("socks").map(|a| if a.contains("://") { a.to_string() } else { format!("socks4a://{a}") }))?;
    // the updater passes it on with its own rights: nothing but an address
    address.chars().all(|c| c.is_ascii_alphanumeric() || ".:-_[]/".contains(c)).then_some(address)
}

#[cfg(test)]
mod tests {
    use super::for_https;

    #[test]
    fn the_proxy_for_https_is_found() {
        let is = |s: &str, want: &str| assert_eq!(for_https(s).as_deref(), Some(want), "{s}");
        is("127.0.0.1:7890", "127.0.0.1:7890");
        is("http://proxy.example.com:8080", "http://proxy.example.com:8080");
        is("http=a:1;https=b:2;socks=c:3", "b:2");
        is("http=a:1; HTTPS=[::1]:2", "[::1]:2");
        is("socks=127.0.0.1:1080", "socks4a://127.0.0.1:1080");
        is("socks=socks5://127.0.0.1:1080", "socks5://127.0.0.1:1080");
    }

    #[test]
    fn without_a_usable_address_there_is_no_proxy() {
        for s in ["", " ; ", "http=a:1", "https=", "user@host:1", "a:1\"-o"] {
            assert_eq!(for_https(s), None, "{s}");
        }
    }
}
