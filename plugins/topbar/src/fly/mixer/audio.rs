//! Core Audio per-app session enumeration and stable app grouping.

use super::meta::{friendly_name, load_missing_icons, resolve_display_name};
use std::collections::HashSet;
use windows::{
    Win32::{
        Media::Audio::{AudioSessionStateActive, AudioSessionStateExpired, IMMDevice, ISimpleAudioVolume},
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
    },
    core::Interface,
};
use winrust_common::audio::{default_device, render_sessions};

/// One app row in the Volume Mixer flyout (`id == 0` is System sounds; multi-process apps share one row via `pids`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::fly) struct MixerApp {
    pub id: u64,
    pub pids: Vec<u32>,
    pub name: String,
    pub exe: String,
    pub vol: i32,
    pub muted: bool,
}

#[derive(Clone, Debug)]
struct RawSession {
    pid: u32,
    system: bool,
    on_default: bool,
    active: bool,
    display: String,
    exe: String,
    vol: i32,
    muted: bool,
}

/// Balances `CoInitializeEx` with `CoUninitialize` after all COM locals drop (STA for Shell + Core Audio).
pub(super) struct ComGuard(bool);

impl ComGuard {
    pub(super) fn enter() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn is_shared_host(exe: &str) -> bool {
    let file = exe.rsplit('\\').next().unwrap_or(exe);
    ["svchost.exe", "rundll32.exe", "dllhost.exe", "applicationframehost.exe", "wwahost.exe"]
        .iter()
        .any(|h| file.eq_ignore_ascii_case(h))
}

pub(super) fn fnv1a_64(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (h & !(1u64 << 63)).max(1)
}

fn group_key_and_id(pid: u32, exe: &str) -> ((u8, String), u64) {
    if pid == 0 {
        ((0, String::new()), 0)
    } else if !exe.is_empty() && !is_shared_host(exe) {
        let low = exe.to_lowercase();
        let id = fnv1a_64(&low);
        ((1, low), id)
    } else {
        ((2, pid.to_string()), (1u64 << 63) | u64::from(pid))
    }
}

fn merge_sessions(raw: Vec<RawSession>, name_of: impl Fn(u32, &str, &str) -> String) -> Vec<MixerApp> {
    let mut merged: Vec<((u8, String), u64, bool, Vec<u32>, RawSession)> = Vec::new();
    for s in raw {
        // System sounds writes target the default playback device; only read system sounds from it too.
        if s.system && !s.on_default {
            continue;
        }
        let pid = if s.system { 0 } else { s.pid };
        let (key, id) = group_key_and_id(pid, &s.exe);
        if let Some((_, _, active, pids, cur)) = merged.iter_mut().find(|(k, ..)| *k == key) {
            if !pids.contains(&pid) {
                pids.push(pid);
            }
            if cur.display.is_empty() && !s.display.is_empty() {
                cur.display = s.display;
            }
            if cur.exe.is_empty() && !s.exe.is_empty() {
                cur.exe = s.exe;
            }
            if !*active && s.active {
                *active = true;
                cur.vol = s.vol;
                cur.muted = s.muted;
            }
        } else {
            merged.push((key, id, s.active, vec![pid], s));
        }
    }
    let mut apps: Vec<MixerApp> = merged
        .into_iter()
        .map(|(_, id, _, mut pids, s)| {
            pids.sort_unstable();
            MixerApp {
                name: name_of(pids[0], &s.display, &s.exe),
                id,
                pids,
                exe: s.exe,
                vol: s.vol.clamp(0, 100),
                muted: s.muted,
            }
        })
        .collect();
    apps.sort_by(|a, b| {
        (a.id != 0)
            .cmp(&(b.id != 0))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    apps
}

/// Reads active/inactive playback sessions and uncached app icons off the UI thread.
pub(super) fn read_snapshot(known_icons: &HashSet<String>) -> (Vec<MixerApp>, Vec<(String, isize)>) {
    let _com = ComGuard::enter();
    let apps = read_apps_in_com(default_device(false));
    let icons = load_missing_icons(&apps, known_icons);
    (apps, icons)
}

fn read_apps_in_com(default: Option<IMMDevice>) -> Vec<MixerApp> {
    let mut raw = Vec::new();
    for (on_default, s) in render_sessions(default) {
        let state = unsafe { s.GetState() }.ok();
        if state == Some(AudioSessionStateExpired) {
            continue;
        }
        let system = unsafe { s.IsSystemSoundsSession() }.0 == 0;
        let pid = if system { 0 } else { unsafe { s.GetProcessId() }.unwrap_or(0) };
        if !system && pid == 0 {
            continue;
        }
        let Ok(sav) = s.cast::<ISimpleAudioVolume>() else { continue };
        let vol = unsafe { sav.GetMasterVolume() }.map(|f| (f * 100.0).round() as i32).unwrap_or(100);
        let muted = unsafe { sav.GetMute() }.map(|m| m.as_bool()).unwrap_or(false);
        let display = if system {
            String::new()
        } else {
            unsafe {
                s.GetDisplayName().ok().map(|p| {
                    let text = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0.cast()));
                    resolve_display_name(&text)
                })
            }
            .unwrap_or_default()
        };
        let exe = if system { String::new() } else { winrust_common::proc::exe_path(pid).unwrap_or_default() };
        raw.push(RawSession { pid, system, on_default, active: state == Some(AudioSessionStateActive), display, exe, vol, muted });
    }
    merge_sessions(raw, friendly_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(pid: u32, system: bool, on_default: bool, active: bool, display: &str, exe: &str, vol: i32, muted: bool) -> RawSession {
        RawSession { pid, system, on_default, active, display: display.into(), exe: exe.into(), vol, muted }
    }

    #[test]
    fn merges_same_exe_processes_and_keeps_stable_group_id() {
        let name = |pid: u32, disp: &str, exe: &str| {
            if pid == 0 { "System sounds".into() } else if !disp.is_empty() { disp.into() } else { exe.into() }
        };
        let first = merge_sessions(vec![
            raw(20, false, true, false, "", r"C:\Apps\Spotify.exe", 40, true),
            raw(10, false, true, true, "Discord", r"C:\Apps\Discord.exe", 80, false),
            raw(11, false, true, false, "Discord", r"c:\apps\discord.exe", 50, false),
            raw(0, true, true, true, "", "", 55, false),
            raw(0, true, false, true, "", "", 10, true), // non-default device system sounds ignored
            raw(20, false, true, true, "Spotify", r"C:\Apps\Spotify.exe", 75, false),
        ], name);
        assert_eq!(first.len(), 3);
        assert_eq!(first[0].id, 0);
        assert_eq!(first[0].vol, 55);
        assert_eq!(first[1].name, "Discord");
        assert_eq!(first[1].pids, vec![10, 11]);
        assert_eq!(first[1].vol, 80);
        assert_eq!(first[2].name, "Spotify");
        assert_eq!(first[2].vol, 75);

        // If a lower PID spawns for Discord mid-drag, its stable row id stays identical.
        let second = merge_sessions(vec![
            raw(3, false, true, true, "Discord", r"C:\Apps\Discord.exe", 80, false),
            raw(11, false, true, false, "Discord", r"C:\Apps\Discord.exe", 80, false),
        ], name);
        assert_eq!(second[0].id, first[1].id);
        assert_eq!(second[0].pids, vec![3, 11]);
    }
}
