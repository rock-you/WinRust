//! Which audio endpoint belongs to a paired Bluetooth device, plus active connect / disconnect (#768).

#[cfg(feature = "audio")]
mod audio;
#[cfg(feature = "audio")]
mod service;

#[cfg(feature = "audio")]
pub use audio::{active_audio_endpoints, toggle_audio_connection};

/// An audio endpoint paired with the topology device ID of a connected filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioEndpoint {
    pub dev_id: String,
    pub friendly_name: String,
    pub interface_name: String,
    pub container_id: Option<u128>,
}

/// Outcome of asking Windows to connect or disconnect a paired Bluetooth audio device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectOutcome {
    Initiated,
    NotAudio,
    Failed,
}

pub fn format_mac(addr: u64) -> String {
    format!("{addr:012X}")
}

/// Parses a 48-bit Bluetooth address (12 hex digits, optional `:` or `-` separators).
/// Rejects empty, malformed, oversized, and zero addresses.
pub fn parse_mac(mac: &str) -> Option<u64> {
    let mut digits = [0u8; 12];
    let mut len = 0;
    for b in mac.trim().bytes() {
        if b == b':' || b == b'-' {
            continue;
        }
        if !b.is_ascii_hexdigit() || len == 12 {
            return None;
        }
        digits[len] = b;
        len += 1;
    }
    if len != 12 {
        return None;
    }
    let hex = std::str::from_utf8(&digits).ok()?;
    let addr = u64::from_str_radix(hex, 16).ok()?;
    (addr != 0).then_some(addr)
}

/// True when the topology device ID belongs to the Windows Bluetooth audio stack.
pub fn is_bt_audio_topo(dev_id: &str) -> bool {
    let up = dev_id.to_ascii_uppercase();
    up.contains("BTHENUM") || up.contains("BTHHFENUM") || up.contains("BTHLE")
}

/// Backward-compatible check matching either `mac` in `dev_id` or exact `endpoint_name(label)` against `name`.
pub fn matches_bt_endpoint(dev_id: &str, label: &str, mac: &str, name: &str) -> bool {
    let mac_ok = parse_mac(mac).map(format_mac).is_some_and(|m| dev_id.to_ascii_uppercase().contains(&m));
    mac_ok || (!name.is_empty() && endpoint_name(label).eq_ignore_ascii_case(name))
}

/// Extracts the device name from an endpoint label across Windows locales, e.g.
/// `"Speakers (2- Buds FE Stereo)"` or `"头戴式耳机（2- Buds FE 免提 AG 音频）"` -> `"Buds FE"`.
pub fn endpoint_name(label: &str) -> &str {
    let label = label.trim();
    let inner = strip_outer_parens(label).unwrap_or(label).trim();
    let inner = match inner.split_once("- ") {
        Some((n, rest)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => rest.trim(),
        _ => inner,
    };
    const SUFFIXES: &[&str] = &[
        // English
        " Hands-Free AG Audio",
        " Hands-Free Audio",
        " Hands-Free",
        " Stereo",
        // Simplified Chinese
        " 免提 AG 音频",
        " 免提音频",
        " 免提",
        " 立体声",
        // Traditional Chinese
        " 免持聽筒 AG 音訊",
        " 免持 AG 音訊",
        " 免持聽筒",
        " 免持",
        " 立體聲",
        // Russian
        " Головной телефон AG Audio",
        " Головной телефон",
        " Стерео",
        // Japanese
        " ハンズフリー AG オーディオ",
        " ハンズフリー",
        " ステレオ",
        // Korean
        " 핸즈프리 AG 오디오",
        " 핸즈프리",
        " 스테레오",
        // French
        " Mains libres AG Audio",
        " Mains libres",
        " Stéréo",
        // Spanish
        " Manos libres AG Audio",
        " Manos libres",
        " Estéreo",
        // Portuguese
        " Mãos-livres AG Audio",
        " Mãos-livres",
        // Polish
        " Zestaw głośnomówiący AG Audio",
        " Zestaw głośnomówiący",
        // German
        " Freisprech-AG-Audio",
        " Freisprechanlage",
        " Freisprechen",
        " Stereo",
    ];
    let stripped = SUFFIXES.iter().find_map(|s| inner.strip_suffix(s)).unwrap_or(inner);
    stripped.trim()
}

fn strip_outer_parens(s: &str) -> Option<&str> {
    if let Some(rest) = s.strip_suffix(')') {
        return rest.split_once('(').map(|(_, inner)| inner);
    }
    if let Some(rest) = s.strip_suffix('）') {
        return rest.split_once('（').map(|(_, inner)| inner);
    }
    None
}

/// Two-tier endpoint matcher:
/// - Tier 1 (exact hardware identity): non-zero `container_id` OR valid 48-bit `mac` in `dev_id`.
/// - Tier 2 (fallback only when Tier 1 finds nothing): Bluetooth topology ID plus exact
///   case-insensitive match against `endpoint_name` of `friendly_name` or `interface_name`.
pub fn match_endpoints(endpoints: &[AudioEndpoint], mac: &str, name: &str, container_id: Option<u128>) -> Vec<usize> {
    let cid = container_id.filter(|&c| c != 0);
    let mac_norm = parse_mac(mac).map(format_mac);
    if cid.is_some() || mac_norm.is_some() {
        let mut tier1: Vec<usize> = endpoints
            .iter()
            .enumerate()
            .filter(|(_, ep)| {
                cid.is_some_and(|c| ep.container_id == Some(c))
                    || mac_norm.as_deref().is_some_and(|m| ep.dev_id.to_ascii_uppercase().contains(m))
            })
            .map(|(i, _)| i)
            .collect();
        if !tier1.is_empty() {
            // Pull in sibling BT endpoints (e.g. HFP without MAC in dev_id) sharing a matched ContainerId.
            let matched_cids: Vec<u128> = tier1
                .iter()
                .filter_map(|&i| endpoints[i].container_id.filter(|&c| c != 0))
                .collect();
            if !matched_cids.is_empty() {
                for (i, ep) in endpoints.iter().enumerate() {
                    if !tier1.contains(&i)
                        && is_bt_audio_topo(&ep.dev_id)
                        && ep.container_id.is_some_and(|c| matched_cids.contains(&c))
                    {
                        tier1.push(i);
                    }
                }
            }
            return tier1;
        }
    }
    let name = name.trim();
    if name.is_empty() {
        return Vec::new();
    }
    endpoints
        .iter()
        .enumerate()
        .filter(|(_, ep)| {
            is_bt_audio_topo(&ep.dev_id)
                && (endpoint_name(&ep.friendly_name).eq_ignore_ascii_case(name)
                    || endpoint_name(&ep.interface_name).eq_ignore_ascii_case(name))
        })
        .map(|(i, _)| i)
        .collect()
}

pub fn bt_dev_connected(
    driver_connected: bool,
    mac: &str,
    name: &str,
    container_id: Option<u128>,
    active_audio: &[AudioEndpoint],
) -> bool {
    driver_connected || !match_endpoints(active_audio, mac, name, container_id).is_empty()
}

pub fn connect_outcome(matched: usize, ks_accepted: usize, fallback_ok: bool) -> ConnectOutcome {
    if ks_accepted > 0 || fallback_ok {
        ConnectOutcome::Initiated
    } else if matched == 0 {
        ConnectOutcome::NotAudio
    } else {
        ConnectOutcome::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(dev_id: &str, friendly: &str, iface: &str, cid: Option<u128>) -> AudioEndpoint {
        AudioEndpoint {
            dev_id: dev_id.into(),
            friendly_name: friendly.into(),
            interface_name: iface.into(),
            container_id: cid,
        }
    }

    #[test]
    fn parses_and_formats_mac_addresses() {
        assert_eq!(format_mac(0x0011_2233_AABB), "00112233AABB");
        assert_eq!(parse_mac("00:11:22:33:aa:bb"), Some(0x0011_2233_AABB));
        assert_eq!(parse_mac("00-11-22-33-AA-BB"), Some(0x0011_2233_AABB));
        assert_eq!(parse_mac("00112233AABB"), Some(0x0011_2233_AABB));
        assert_eq!(parse_mac("00:00:00:00:00:00"), None);
        assert_eq!(parse_mac("0011"), None);
        assert_eq!(parse_mac("00112233AABBCC"), None);
        assert_eq!(parse_mac("00112233AABZ"), None);
        assert_eq!(parse_mac(""), None);
    }

    #[test]
    fn extracts_endpoint_names_across_locales_and_parens() {
        assert_eq!(endpoint_name("Speakers (2- Buds FE Stereo)"), "Buds FE");
        assert_eq!(endpoint_name("Headset (Buds FE Hands-Free AG Audio)"), "Buds FE");
        assert_eq!(endpoint_name("Headset (Buds FE Hands-Free Audio)"), "Buds FE");
        assert_eq!(endpoint_name("扬声器 (Buds FE 立体声)"), "Buds FE");
        assert_eq!(endpoint_name("头戴式耳机（2- Buds FE 免提 AG 音频）"), "Buds FE");
        assert_eq!(endpoint_name("喇叭 (Buds FE 立體聲)"), "Buds FE");
        assert_eq!(endpoint_name("耳機（Buds FE 免持聽筒 AG 音訊）"), "Buds FE");
        assert_eq!(endpoint_name("Динамики (Buds FE Стерео)"), "Buds FE");
        assert_eq!(endpoint_name("Гарнитура (Buds FE Головной телефон)"), "Buds FE");
        assert_eq!(endpoint_name("ヘッドセット (Buds FE ハンズフリー AG オーディオ)"), "Buds FE");
        assert_eq!(endpoint_name("헤드셋 (Buds FE 핸즈프리 AG 오디오)"), "Buds FE");
        assert_eq!(endpoint_name("Casque (Buds FE Mains libres AG Audio)"), "Buds FE");
        assert_eq!(endpoint_name("Auriculares (Buds FE Estéreo)"), "Buds FE");
        assert_eq!(endpoint_name("Fones (Buds FE Mãos-livres AG Audio)"), "Buds FE");
        assert_eq!(endpoint_name("Słuchawki (Buds FE Zestaw głośnomówiący AG Audio)"), "Buds FE");
        assert_eq!(endpoint_name("Kopfhörer (Buds FE Freisprech-AG-Audio)"), "Buds FE");
        assert_eq!(endpoint_name("Headphones (Sony (XM5) Stereo)"), "Sony (XM5)");
    }

    #[test]
    fn matches_two_tier_hardware_identity_before_name() {
        let topo_a = r"{2}.\\?\BTHENUM#{0000110b-0000-1000-8000-00805f9b34fb}#7&1&00112233aabb_C00000000#";
        let topo_b = r"{2}.\\?\BTHENUM#{0000110b-0000-1000-8000-00805f9b34fb}#7&2&ffeeddccbbaa_C00000000#";
        let wired = r"{2}.\\?\HDAUDIO#FUNC_01#4&1234#";
        let eps = [
            ep(topo_a, "Headphones (Buds FE Stereo)", "", Some(0xAAA)),
            ep(topo_b, "Headphones (Buds FE Stereo)", "", Some(0xBBB)),
            ep(wired, "Speakers (Buds FE)", "", Some(0xCCC)),
        ];
        // Tier 1 by ContainerId selects only the matching headset, never the identical sibling.
        assert_eq!(match_endpoints(&eps, "998877665544", "Buds FE", Some(0xBBB)), vec![1]);
        // Tier 1 by MAC selects only the matching headset.
        assert_eq!(match_endpoints(&eps, "00:11:22:33:aa:bb", "Buds FE", None), vec![0]);
        // Tier 2 fallback matches BT endpoints by name (friendly or interface), never wired audio.
        assert_eq!(match_endpoints(&eps, "", "Buds FE", None), vec![0, 1]);
        let eps_iface = [ep(topo_a, "Headphones", "Buds FE Stereo", None), ep(wired, "Buds FE", "", None)];
        assert_eq!(match_endpoints(&eps_iface, "", "Buds FE", None), vec![0]);
        // Partial prefix must not match.
        assert!(match_endpoints(&eps, "", "Buds", None).is_empty());
        // Zero MAC / zero container ID never wildcard-match.
        assert!(match_endpoints(&eps, "000000000000", "", Some(0)).is_empty());
    }

    #[test]
    fn expands_mac_match_to_sibling_bt_endpoints_by_container_id() {
        let a2dp = r"{2}.\\?\BTHENUM#{0000110b-0000-1000-8000-00805f9b34fb}#7&1&00112233aabb_C00000000#";
        let hfp = r"{2}.\\?\BTHHFENUM#BthHFPAudio#8&9541f2&9&97#";
        let other = r"{2}.\\?\BTHENUM#{0000110b-0000-1000-8000-00805f9b34fb}#7&2&ffeeddccbbaa_C00000000#";
        let wired = r"{2}.\\?\HDAUDIO#FUNC_01#4&1234#";
        let eps = [
            ep(a2dp, "Headphones (AirPods Stereo)", "", Some(0xAAA)),
            ep(hfp, "Headset (AirPods Hands-Free)", "", Some(0xAAA)),
            ep(other, "Headphones (AirPods Stereo)", "", Some(0xBBB)),
            ep(wired, "Speakers (AirPods)", "", Some(0xAAA)),
        ];
        assert_eq!(match_endpoints(&eps, "00:11:22:33:aa:bb", "AirPods", None), vec![0, 1]);
    }

    #[test]
    fn computes_bt_connected_and_connect_outcome() {
        let topo = r"{2}.\\?\BTHHFENUM#BthHFPAudio#8&1234&0&2424b7951e95#";
        let active = [ep(topo, "Headset (Buds FE Hands-Free)", "", Some(0x42))];
        assert!(bt_dev_connected(true, "", "Mouse", None, &[]));
        assert!(bt_dev_connected(false, "2424B7951E95", "Renamed", None, &active));
        assert!(bt_dev_connected(false, "", "Renamed", Some(0x42), &active));
        assert!(!bt_dev_connected(false, "44CBAD2170B9", "Redmi Pad", Some(0x99), &active));
        assert!(!bt_dev_connected(false, "", "Buds", None, &active));

        assert_eq!(connect_outcome(0, 0, false), ConnectOutcome::NotAudio);
        assert_eq!(connect_outcome(2, 0, false), ConnectOutcome::Failed);
        assert_eq!(connect_outcome(2, 1, false), ConnectOutcome::Initiated);
        assert_eq!(connect_outcome(0, 0, true), ConnectOutcome::Initiated);
    }

    #[test]
    fn backward_compat_matches_bt_endpoint() {
        let mac = format_mac(0x0011_2233_AABB);
        let topo = r"{2}.\\?\BTHENUM#{0000111e-0000-1000-8000-00805f9b34fb}_LOCALMFG&0002#7&1234&0&00112233aabb_C00000000#";
        assert!(matches_bt_endpoint(topo, "Renamed Headset", &mac, "Buds FE"));
        assert!(matches_bt_endpoint("other", "Speakers (Buds FE)", "FFEEDDCCBBAA", "Buds FE"));
        assert!(!matches_bt_endpoint("other", "Realtek Audio", &mac, "Buds FE"));
        assert!(!matches_bt_endpoint("other", "Speakers (Buds FE)", "FFEEDDCCBBAA", "Buds"));
        assert!(!matches_bt_endpoint(topo, "Renamed", "0011", "Other"));
    }
}
