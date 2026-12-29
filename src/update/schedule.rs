//! When the background check may show its popup, and when it has to ask before a download.
//! It is a new process every hour, so what was shown is kept in a file.
use std::time::Duration;

/// "Not now" on a new version: asked again after this long.
pub const AGAIN: Duration = Duration::from_secs(24 * 3600);

/// `shown`: the version of the last popup somebody saw and how long ago. `again`: None = once per version is enough.
pub fn due(shown: Option<(&str, Duration)>, version: &str, again: Option<Duration>) -> bool {
    shown.is_none_or(|(v, age)| v.trim() != version || again.is_some_and(|a| age >= a))
}

/// Whether a connection of this cost (`INetworkCostManager::GetCost`) has a data limit or a price per megabyte. An unknown cost
/// is not metered: Windows then has nothing to say about it.
pub fn is_metered(cost: u32) -> bool {
    use windows::Win32::Networking::NetworkListManager::{NLM_CONNECTION_COST_FIXED, NLM_CONNECTION_COST_OVERDATALIMIT, NLM_CONNECTION_COST_ROAMING, NLM_CONNECTION_COST_VARIABLE};
    cost & (NLM_CONNECTION_COST_FIXED.0 | NLM_CONNECTION_COST_VARIABLE.0 | NLM_CONNECTION_COST_OVERDATALIMIT.0 | NLM_CONNECTION_COST_ROAMING.0) as u32 != 0
}

/// Whether installing `latest` would download it. `downloaded`: version.txt, written when every file of a release is in place;
/// what may be left then (the programs WinRust.exe carries) needs no connection. A developer build shares the version of a release.
pub fn needs_download(latest: &str, downloaded: Option<&str>, dev_build: bool) -> bool {
    dev_build || downloaded.is_none_or(|d| d.trim() != latest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_is_shown_once_per_version_and_repeated_only_when_asked() {
        let hour = Duration::from_secs(3600);
        assert!(due(None, "v1.0.0", None), "never shown, or a game was in front");
        assert!(!due(Some(("v1.0.0\n", hour)), "v1.0.0", Some(AGAIN)));
        assert!(due(Some(("v1.0.0", AGAIN)), "v1.0.0", Some(AGAIN)));
        assert!(!due(Some(("v1.0.0", AGAIN * 9)), "v1.0.0", None));
        assert!(due(Some(("v1.0.0", hour)), "v1.0.1", None));
    }

    #[test]
    fn a_connection_with_a_data_limit_or_a_price_is_metered() {
        for (cost, metered) in [
            (0, false),            // unknown
            (1, false),            // unrestricted
            (0x2_0001, false),     // unrestricted, but busy
            (2, true),             // fixed: a data plan, or "Metered connection" switched on
            (4, true),             // variable: paid per byte
            (0x8_0002, true),      // fixed, the limit is near
            (0x1_0001, true),      // over the limit
            (0x4_0001, true),      // roaming
        ] {
            assert_eq!(is_metered(cost), metered, "{cost:#x}");
        }
    }

    #[test]
    fn a_release_that_is_already_here_is_finished_without_asking() {
        assert!(needs_download("v1.0.1", Some("v1.0.0\n"), false));
        assert!(needs_download("v1.0.1", None, false), "not known: ask");
        assert!(!needs_download("v1.0.1", Some("v1.0.1\r\n"), false), "only the programs are left to update");
        assert!(needs_download("v1.0.1", Some("v1.0.1"), true), "a developer build of the same version");
    }
}
