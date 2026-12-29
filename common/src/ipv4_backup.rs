//! Per-adapter IPv4 configuration backup and uninstall restore (HKLM\Software\WinRust\Ipv4Backup).

use crate::{launch, reg};
use std::{
    net::Ipv4Addr,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};
use windows_sys::{
    Win32::NetworkManagement::{
        IpHelper::{ConvertInterfaceGuidToLuid, ConvertInterfaceLuidToIndex},
        Ndis::NET_LUID_LH,
    },
    core::GUID,
};

const BACKUP_KEY: &str = r"HKLM\Software\WinRust\Ipv4Backup";
const NET_CLASS_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Network\{4D36E972-E325-11CE-BFC1-08002BE10318}";
const TCPIP_IFACES_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedIpv4Mode {
    Dhcp,
    Static { addr: Ipv4Addr, prefix: u8, gateway: Option<Ipv4Addr> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedIpv4 {
    pub if_index: u32,
    pub mode: SavedIpv4Mode,
}

/// Converts a host subnet prefix length (`1..=30`) to a dotted-quad IPv4 netmask.
pub fn prefix_to_mask(prefix: u8) -> Option<Ipv4Addr> {
    (1..=30).contains(&prefix).then(|| Ipv4Addr::from(!0u32 << (32 - prefix)))
}

/// Validates a registry adapter GUID string like `{12345678-9ABC-DEF0-1234-56789ABCDEF0}`.
pub fn is_valid_guid(guid: &str) -> bool {
    let b = guid.as_bytes();
    if b.len() != 38 || b[0] != b'{' || b[37] != b'}' {
        return false;
    }
    b[1..37].iter().enumerate().all(|(i, &c)| match i {
        8 | 13 | 18 | 23 => c == b'-',
        _ => c.is_ascii_hexdigit(),
    })
}

/// Builds `netsh interface ipv4 set address ...` arguments for `target` (interface index or name).
pub fn netsh_set_address_args(target: &str, mode: SavedIpv4Mode) -> Option<Vec<String>> {
    if target.is_empty() || target.chars().any(|c| c.is_control() || matches!(c, '"' | '=')) {
        return None;
    }
    let name = format!("name={target}");
    match mode {
        SavedIpv4Mode::Dhcp => Some(vec![
            "interface".into(), "ipv4".into(), "set".into(), "address".into(), name, "source=dhcp".into(),
        ]),
        SavedIpv4Mode::Static { addr, prefix, gateway } => {
            let mask = prefix_to_mask(prefix)?;
            let gw = gateway.map_or_else(|| "gateway=none".into(), |g| format!("gateway={g}"));
            Some(vec![
                "interface".into(), "ipv4".into(), "set".into(), "address".into(), name,
                "source=static".into(), format!("address={addr}"), format!("mask={mask}"), gw,
            ])
        }
    }
}

pub fn encode(saved: SavedIpv4) -> Option<String> {
    if saved.if_index == 0 {
        return None;
    }
    match saved.mode {
        SavedIpv4Mode::Dhcp => Some(format!("{}|dhcp", saved.if_index)),
        SavedIpv4Mode::Static { addr, prefix, gateway } => {
            prefix_to_mask(prefix)?;
            match gateway {
                Some(gw) => Some(format!("{}|static|{addr}/{prefix}|{gw}", saved.if_index)),
                None => Some(format!("{}|static|{addr}/{prefix}", saved.if_index)),
            }
        }
    }
}

pub fn decode(raw: &str) -> Option<SavedIpv4> {
    let mut parts = raw.trim().split('|');
    let if_index: u32 = parts.next()?.parse().ok().filter(|&n| n > 0)?;
    match parts.next()? {
        "dhcp" if parts.next().is_none() => Some(SavedIpv4 { if_index, mode: SavedIpv4Mode::Dhcp }),
        "static" => {
            let (ip_s, pfx_s) = parts.next()?.split_once('/')?;
            let addr: Ipv4Addr = ip_s.parse().ok()?;
            let prefix: u8 = pfx_s.parse().ok()?;
            prefix_to_mask(prefix)?;
            let gateway = match parts.next() {
                None => None,
                Some(gw_s) if parts.next().is_none() => Some(gw_s.parse().ok()?),
                Some(_) => return None,
            };
            Some(SavedIpv4 { if_index, mode: SavedIpv4Mode::Static { addr, prefix, gateway } })
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupState {
    Existing,
    Created,
    Failed,
}

/// Returns true iff `guid` already has a decodable IPv4 backup stored in the registry.
pub fn has_valid_backup(guid: &str) -> bool {
    is_valid_guid(guid) && reg::get_text(BACKUP_KEY, guid).and_then(|s| decode(&s)).is_some()
}

/// Saves the original IPv4 mode of `guid` once (never overwriting an existing valid backup).
pub fn ensure_backup(guid: &str, saved: SavedIpv4) -> BackupState {
    if !is_valid_guid(guid) {
        return BackupState::Failed;
    }
    if has_valid_backup(guid) {
        return BackupState::Existing;
    }
    let Some(encoded) = encode(saved) else { return BackupState::Failed };
    if reg::set_text(BACKUP_KEY, guid, &encoded) { BackupState::Created } else { BackupState::Failed }
}

/// Removes a stored IPv4 backup for `guid` (used to roll back a newly created backup on apply failure).
pub fn remove_backup(guid: &str) {
    if is_valid_guid(guid) {
        let _ = reg::delete_value(BACKUP_KEY, guid);
    }
}

fn parse_win_guid(guid: &str) -> Option<GUID> {
    if !is_valid_guid(guid) {
        return None;
    }
    let data1 = u32::from_str_radix(&guid[1..9], 16).ok()?;
    let data2 = u16::from_str_radix(&guid[10..14], 16).ok()?;
    let data3 = u16::from_str_radix(&guid[15..19], 16).ok()?;
    let mut data4 = [0u8; 8];
    data4[0] = u8::from_str_radix(&guid[20..22], 16).ok()?;
    data4[1] = u8::from_str_radix(&guid[22..24], 16).ok()?;
    for i in 0..6 {
        let off = 25 + i * 2;
        data4[2 + i] = u8::from_str_radix(&guid[off..off + 2], 16).ok()?;
    }
    Some(GUID { data1, data2, data3, data4 })
}

fn resolve_current_if_index(guid: &str) -> Option<u32> {
    let win_guid = parse_win_guid(guid)?;
    let mut luid = NET_LUID_LH { Value: 0 };
    // SAFETY: valid pointers to stack-allocated GUID and NET_LUID_LH.
    if unsafe { ConvertInterfaceGuidToLuid(&win_guid, &mut luid) } != 0 {
        return None;
    }
    let mut if_index = 0u32;
    // SAFETY: valid pointers to initialized NET_LUID_LH and stack-allocated u32.
    if unsafe { ConvertInterfaceLuidToIndex(&luid, &mut if_index) } != 0 || if_index == 0 {
        return None;
    }
    Some(if_index)
}

fn run_netsh(args: &[String]) -> bool {
    Command::new(launch::system_program("netsh.exe"))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

fn restore_adapter_with(
    guid: &str,
    saved: SavedIpv4,
    conn_name: impl Fn(&str) -> Option<String>,
    resolve_index: impl Fn(&str) -> Option<u32>,
    mut exec_netsh: impl FnMut(&[String]) -> bool,
) -> bool {
    // Prefer the GUID-bound Connection\Name; if that fails, only fall back to the live GUID-resolved index.
    if conn_name(guid)
        .and_then(|name| netsh_set_address_args(&name, saved.mode))
        .is_some_and(|args| exec_netsh(&args))
    {
        return true;
    }
    let Some(current_idx) = resolve_index(guid).filter(|&i| i > 0) else {
        return false;
    };
    let idx = current_idx.to_string();
    netsh_set_address_args(&idx, saved.mode).is_some_and(|args| exec_netsh(&args))
}

fn restore_adapter(guid: &str, saved: SavedIpv4) -> bool {
    restore_adapter_with(
        guid,
        saved,
        |g| reg::get_text(&format!(r"{NET_CLASS_KEY}\{g}\Connection"), "Name"),
        resolve_current_if_index,
        run_netsh,
    )
}

fn restore_with(
    entries: impl IntoIterator<Item = (String, Option<String>)>,
    iface_exists: impl Fn(&str) -> bool,
    mut restore_one: impl FnMut(&str, SavedIpv4) -> bool,
    mut delete_value: impl FnMut(&str),
) {
    for (guid, text) in entries {
        if !is_valid_guid(&guid) {
            delete_value(&guid);
            continue;
        }
        let Some(saved) = text.and_then(|s| decode(&s)) else {
            delete_value(&guid);
            continue;
        };
        if !iface_exists(&guid) || restore_one(&guid, saved) {
            delete_value(&guid);
        }
    }
}

/// Restores every backed-up adapter's pre-WinRust IPv4 configuration on uninstall and removes restored entries.
pub fn restore() {
    let entries = reg::values(BACKUP_KEY);
    if entries.is_empty() {
        return;
    }
    restore_with(
        entries.into_iter().map(|(guid, ty, data)| (guid, reg::text(ty, &data))),
        |guid| reg::exists(&format!(r"{TCPIP_IFACES_KEY}\{guid}"), None),
        restore_adapter,
        |guid| { let _ = reg::delete_value(BACKUP_KEY, guid); },
    );
    if reg::values(BACKUP_KEY).is_empty() {
        let _ = reg::delete_tree(BACKUP_KEY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_to_mask_converts_valid_host_prefixes() {
        assert_eq!(prefix_to_mask(0), None);
        assert_eq!(prefix_to_mask(1), Some(Ipv4Addr::new(128, 0, 0, 0)));
        assert_eq!(prefix_to_mask(8), Some(Ipv4Addr::new(255, 0, 0, 0)));
        assert_eq!(prefix_to_mask(16), Some(Ipv4Addr::new(255, 255, 0, 0)));
        assert_eq!(prefix_to_mask(24), Some(Ipv4Addr::new(255, 255, 255, 0)));
        assert_eq!(prefix_to_mask(30), Some(Ipv4Addr::new(255, 255, 255, 252)));
        assert_eq!(prefix_to_mask(31), None);
        assert_eq!(prefix_to_mask(32), None);
    }

    #[test]
    fn encode_decode_roundtrip_and_rejects_malformed() {
        let dhcp = SavedIpv4 { if_index: 7, mode: SavedIpv4Mode::Dhcp };
        assert_eq!(decode(&encode(dhcp).unwrap()), Some(dhcp));

        let stat_gw = SavedIpv4 {
            if_index: 12,
            mode: SavedIpv4Mode::Static { addr: Ipv4Addr::new(192, 168, 1, 50), prefix: 24, gateway: Some(Ipv4Addr::new(192, 168, 1, 1)) },
        };
        assert_eq!(decode(&encode(stat_gw).unwrap()), Some(stat_gw));

        let stat_no_gw = SavedIpv4 {
            if_index: 3,
            mode: SavedIpv4Mode::Static { addr: Ipv4Addr::new(10, 0, 0, 5), prefix: 16, gateway: None },
        };
        assert_eq!(decode(&encode(stat_no_gw).unwrap()), Some(stat_no_gw));

        assert_eq!(decode("0|dhcp"), None);
        assert_eq!(decode("7|dhcp|extra"), None);
        assert_eq!(decode("7|static|192.168.1.50/32"), None);
        assert_eq!(decode("7|static|192.168.1.50/24|bad|extra"), None);
    }

    #[test]
    fn guid_and_netsh_args_validate_inputs() {
        assert!(is_valid_guid("{12345678-9ABC-DEF0-1234-56789ABCDEF0}"));
        assert!(!is_valid_guid("12345678-9ABC-DEF0-1234-56789ABCDEF0"));
        assert!(!is_valid_guid("{bad}"));

        assert_eq!(
            netsh_set_address_args("7", SavedIpv4Mode::Dhcp),
            Some(vec!["interface".into(), "ipv4".into(), "set".into(), "address".into(), "name=7".into(), "source=dhcp".into()])
        );
        assert_eq!(
            netsh_set_address_args("7", SavedIpv4Mode::Static { addr: Ipv4Addr::new(192, 168, 1, 50), prefix: 24, gateway: Some(Ipv4Addr::new(192, 168, 1, 1)) }),
            Some(vec![
                "interface".into(), "ipv4".into(), "set".into(), "address".into(), "name=7".into(),
                "source=static".into(), "address=192.168.1.50".into(), "mask=255.255.255.0".into(), "gateway=192.168.1.1".into()
            ])
        );
        assert_eq!(
            netsh_set_address_args("7", SavedIpv4Mode::Static { addr: Ipv4Addr::new(192, 168, 1, 50), prefix: 24, gateway: None }),
            Some(vec![
                "interface".into(), "ipv4".into(), "set".into(), "address".into(), "name=7".into(),
                "source=static".into(), "address=192.168.1.50".into(), "mask=255.255.255.0".into(), "gateway=none".into()
            ])
        );
        assert_eq!(netsh_set_address_args("bad=name", SavedIpv4Mode::Dhcp), None);
    }

    #[test]
    fn parse_win_guid_parses_valid_and_rejects_invalid() {
        let g = parse_win_guid("{12345678-9ABC-DEF0-1234-56789ABCDEF0}").unwrap();
        assert_eq!(g.data1, 0x1234_5678);
        assert_eq!(g.data2, 0x9ABC);
        assert_eq!(g.data3, 0xDEF0);
        assert_eq!(g.data4, [0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE, 0xF0]);
        assert!(parse_win_guid("12345678-9ABC-DEF0-1234-56789ABCDEF0").is_none());
        assert!(parse_win_guid("{bad}").is_none());
    }

    #[test]
    fn restore_skips_reassigned_index_and_retains_backup_on_resolver_failure() {
        let guid_a = "{11111111-2222-3333-4444-555555555555}";
        let saved = SavedIpv4 {
            if_index: 7,
            mode: SavedIpv4Mode::Static { addr: Ipv4Addr::new(192, 0, 2, 1), prefix: 24, gateway: None },
        };
        let mut calls = Vec::<Vec<String>>::new();
        let mut deleted = Vec::<String>::new();

        restore_with(
            vec![(guid_a.to_string(), encode(saved))],
            |_| true,
            |g, s| {
                let ok = restore_adapter_with(
                    g,
                    s,
                    |_| Some("Original".into()),
                    |_| None,
                    |args| {
                        calls.push(args.to_vec());
                        args.iter().any(|a| a == "name=7")
                    },
                );
                assert!(!ok);
                ok
            },
            |g| deleted.push(g.to_string()),
        );

        assert_eq!(calls.len(), 1);
        assert!(calls[0].iter().any(|a| a == "name=Original"));
        assert!(!calls.iter().flatten().any(|a| a == "name=7"));
        assert!(deleted.is_empty());
    }

    #[test]
    fn restore_uses_guid_resolved_index_after_name_failure() {
        let guid_a = "{11111111-2222-3333-4444-555555555555}";
        let saved = SavedIpv4 {
            if_index: 7,
            mode: SavedIpv4Mode::Static { addr: Ipv4Addr::new(192, 0, 2, 1), prefix: 24, gateway: None },
        };
        let mut calls = Vec::<Vec<String>>::new();

        let ok = restore_adapter_with(
            guid_a,
            saved,
            |_| Some("Original".into()),
            |g| (g == guid_a).then_some(12),
            |args| {
                calls.push(args.to_vec());
                args.iter().any(|a| a == "name=12")
            },
        );

        assert!(ok);
        assert_eq!(calls.len(), 2);
        assert!(calls[0].iter().any(|a| a == "name=Original"));
        assert!(calls[1].iter().any(|a| a == "name=12"));
        assert!(!calls.iter().flatten().any(|a| a == "name=7"));
    }
}
