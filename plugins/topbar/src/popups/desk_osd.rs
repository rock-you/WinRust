//! Virtual desktop switch OSD pill and registry watcher (#3358).

use super::*;
use std::sync::Mutex;
use std::sync::atomic::Ordering::{AcqRel, Acquire};
use windows_sys::Win32::Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_MORE_DATA, WAIT_OBJECT_0};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegCloseKey,
    RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetCurrentProcessId, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};

const DESK_OSD_MIN_W: i32 = 132;
const DESK_OSD_MAX_W: i32 = 420;
const DESK_OSD_H: i32 = 44;
const DESK_OSD_PAD_X: i32 = 20;
const DESK_OSD_MS: u32 = 1400;
const VD_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";

static STOP_EVENT: AtomicIsize = AtomicIsize::new(0);
static PENDING_NAME: Mutex<Option<String>> = Mutex::new(None);

/// Formats a 16-byte Windows virtual desktop GUID as `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
pub(super) fn format_guid(b: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let d2 = u16::from_le_bytes([b[4], b[5]]);
    let d3 = u16::from_le_bytes([b[6], b[7]]);
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        d1, d2, d3, b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

/// Returns the user's custom desktop name when non-empty, otherwise the localized `"Desktop N"` fallback.
pub(super) fn resolve_desktop_name(custom: Option<&str>, index: Option<usize>) -> Option<String> {
    if let Some(s) = custom.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(s.to_string());
    }
    index.map(crate::run::default_desktop_name)
}

/// Computes the desktop OSD pill width from measured text width, clamped to the bar monitor width.
pub(super) fn desk_osd_width(text_w: i32, scale: f32, max_mon_w: i32) -> i32 {
    let s = |v: i32| (v as f32 * scale).round() as i32;
    let min_w = s(DESK_OSD_MIN_W);
    let pad = s(DESK_OSD_PAD_X) * 2;
    let cap = (max_mon_w - s(48)).min(s(DESK_OSD_MAX_W)).max(min_w).min(max_mon_w.max(1));
    (text_w.max(0) + pad).clamp(min_w.min(cap), cap)
}

struct DeskWatch {
    last: Option<[u8; 16]>,
}

impl DeskWatch {
    const fn new(initial: Option<[u8; 16]>) -> Self {
        Self { last: initial }
    }

    fn on_change(&mut self, current: Option<[u8; 16]>) -> Option<[u8; 16]> {
        let guid = current?;
        if self.last == Some(guid) {
            return None;
        }
        self.last = Some(guid);
        Some(guid)
    }
}

fn session_vd_key() -> Option<String> {
    let mut sid = 0u32;
    (unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut sid) } != 0)
        .then(|| format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{sid}\VirtualDesktops"))
}

fn reg_binary(subkey: &str, value: &str) -> Option<Vec<u8>> {
    let k = wide(subkey);
    let v = wide(value);
    let mut buf = vec![0u8; 1024];
    let mut len = buf.len() as u32;
    let mut r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), RRF_RT_REG_BINARY, null_mut(), buf.as_mut_ptr().cast(), &mut len) };
    if r == ERROR_MORE_DATA && len > 0 && len <= 65_536 {
        buf.resize(len as usize, 0);
        r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), RRF_RT_REG_BINARY, null_mut(), buf.as_mut_ptr().cast(), &mut len) };
    }
    (r == 0).then(|| {
        buf.truncate(len as usize);
        buf
    })
}

fn read_guid_at(subkey: &str) -> Option<[u8; 16]> {
    reg_binary(subkey, "CurrentVirtualDesktop").and_then(|v| v.try_into().ok())
}

fn read_current_guid(session_key: Option<&str>, prefer_session: bool) -> Option<[u8; 16]> {
    if prefer_session {
        session_key.and_then(read_guid_at).or_else(|| read_guid_at(VD_KEY))
    } else {
        read_guid_at(VD_KEY).or_else(|| session_key.and_then(read_guid_at))
    }
}

fn read_custom_name(guid: &[u8; 16]) -> Option<String> {
    let subkey = format!(r"{VD_KEY}\Desktops\{}", format_guid(guid));
    let k = wide(&subkey);
    let v = wide("Name");
    let mut buf = vec![0u16; 256];
    let mut bytes = (buf.len() * 2) as u32;
    let mut r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr().cast(), &mut bytes) };
    if r == ERROR_MORE_DATA && bytes > 0 && bytes <= 8192 {
        buf.resize((bytes as usize).div_ceil(2), 0);
        r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr().cast(), &mut bytes) };
    }
    if r != 0 {
        return None;
    }
    let units = (bytes as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..units]);
    let trimmed = s.trim_end_matches('\0').trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn read_desktop_name(guid: &[u8; 16]) -> Option<String> {
    let custom = read_custom_name(guid);
    let index = reg_binary(VD_KEY, "VirtualDesktopIDs")
        .and_then(|ids| crate::run::index_in(&ids, guid))
        .map(|(i, _)| i);
    resolve_desktop_name(custom.as_deref(), index)
}

unsafe fn open_notify_key(path: &str) -> HKEY {
    let mut h = null_mut();
    let w = wide(path);
    if RegOpenKeyExW(HKEY_CURRENT_USER, w.as_ptr(), 0, KEY_NOTIFY, &mut h) == 0 { h } else { null_mut() }
}

unsafe fn notify_switch(watch: &mut DeskWatch, current: Option<[u8; 16]>) {
    let Some(guid) = watch.on_change(current) else { return };
    let Some(name) = read_desktop_name(&guid) else { return };
    if let Ok(mut slot) = PENDING_NAME.lock() {
        *slot = Some(name);
    }
    let bar = BAR.load(Relaxed) as HWND;
    if !bar.is_null() {
        PostMessageW(bar, DESKTOP_CHANGED, 0, 0);
    }
}

unsafe fn watch_loop(stop_ev: HANDLE) {
    let vd_ev = CreateEventW(null(), 0, 0, null());
    let sess_ev = CreateEventW(null(), 0, 0, null());
    if vd_ev.is_null() || sess_ev.is_null() {
        if !vd_ev.is_null() { CloseHandle(vd_ev); }
        if !sess_ev.is_null() { CloseHandle(sess_ev); }
        CloseHandle(stop_ev);
        return;
    }
    let session_key = session_vd_key();
    let mut watch = DeskWatch::new(read_current_guid(session_key.as_deref(), false));

    'outer: loop {
        // Watch both VirtualDesktops (Win11) and SessionInfo\<sid>\VirtualDesktops (Win10/upgraded) so neither key is missed.
        let vd_key = open_notify_key(VD_KEY);
        let sess_key = session_key.as_deref().map_or(null_mut(), |sk| open_notify_key(sk));
        if vd_key.is_null() && sess_key.is_null() {
            if WaitForSingleObject(stop_ev, 3000) == WAIT_OBJECT_0 { break; }
            continue;
        }
        let mut prefer_session = false;
        loop {
            let mut handles = [stop_ev, null_mut(), null_mut()];
            let mut count = 1u32;
            let mut vd_idx = None;
            let mut sess_idx = None;
            if !vd_key.is_null() {
                if RegNotifyChangeKeyValue(vd_key, 0, REG_NOTIFY_CHANGE_LAST_SET, vd_ev, 1) != 0 { break; }
                vd_idx = Some(count);
                handles[count as usize] = vd_ev;
                count += 1;
            }
            if !sess_key.is_null() {
                if RegNotifyChangeKeyValue(sess_key, 0, REG_NOTIFY_CHANGE_LAST_SET, sess_ev, 1) != 0 { break; }
                sess_idx = Some(count);
                handles[count as usize] = sess_ev;
                count += 1;
            }
            // Read after arming RegNotifyChangeKeyValue so a switch written between reads is never lost.
            notify_switch(&mut watch, read_current_guid(session_key.as_deref(), prefer_session));
            let w = WaitForMultipleObjects(count, handles.as_ptr(), 0, INFINITE);
            if w == WAIT_OBJECT_0 {
                if !vd_key.is_null() { RegCloseKey(vd_key); }
                if !sess_key.is_null() { RegCloseKey(sess_key); }
                break 'outer;
            }
            if Some(w) == vd_idx.map(|i| WAIT_OBJECT_0 + i) {
                prefer_session = false;
            } else if Some(w) == sess_idx.map(|i| WAIT_OBJECT_0 + i) {
                prefer_session = true;
            } else {
                break;
            }
        }
        if !vd_key.is_null() { RegCloseKey(vd_key); }
        if !sess_key.is_null() { RegCloseKey(sess_key); }
        if WaitForSingleObject(stop_ev, 2000) == WAIT_OBJECT_0 { break; }
    }
    CloseHandle(sess_ev);
    CloseHandle(vd_ev);
    CloseHandle(stop_ev);
}

/// Starts the background virtual-desktop registry watcher.
pub(crate) unsafe fn start_desktop_watch() {
    if STOP_EVENT.load(Acquire) != 0 {
        return;
    }
    let stop_ev = CreateEventW(null(), 1, 0, null());
    if stop_ev.is_null() {
        return;
    }
    let mut thread_ev: HANDLE = null_mut();
    let me = GetCurrentProcess();
    if DuplicateHandle(me, stop_ev, me, &mut thread_ev, 0, 0, DUPLICATE_SAME_ACCESS) == 0 || thread_ev.is_null() {
        CloseHandle(stop_ev);
        return;
    }
    if STOP_EVENT.compare_exchange(0, stop_ev as isize, AcqRel, Acquire).is_err() {
        CloseHandle(thread_ev);
        CloseHandle(stop_ev);
        return;
    }
    let raw = thread_ev as usize;
    if !crate::shared::spawn(move || unsafe { watch_loop(raw as HANDLE) }) {
        let _ = STOP_EVENT.swap(0, AcqRel);
        CloseHandle(thread_ev);
        CloseHandle(stop_ev);
    }
}

/// Signals the background virtual-desktop watcher to exit cleanly on bar shutdown.
pub(crate) unsafe fn stop_desktop_watch() {
    let ev = STOP_EVENT.swap(0, AcqRel) as HANDLE;
    if !ev.is_null() {
        SetEvent(ev);
        CloseHandle(ev);
    }
}

unsafe fn with_desk_font<T>(dc: HDC, op: impl FnOnce() -> T) -> T {
    let f = CreateFontW(-sc(14), 0, 0, 0, if mac() { 500 } else { 600 }, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr());
    let of = if !f.is_null() { SelectObject(dc, f) } else { null_mut() };
    let out = op();
    if !f.is_null() {
        SelectObject(dc, of);
        DeleteObject(f);
    }
    out
}

/// Shows the bottom-center OSD pill with the active virtual desktop's name.
pub(crate) unsafe fn show_desktop_osd(bar: HWND) {
    let Some(name) = PENDING_NAME.lock().ok().and_then(|mut s| s.take()) else { return };
    let tw = TIPWND.get();
    if tw.is_null() || name.is_empty() || osd_suppressed() {
        return;
    }
    let [left, _, right, _] = barmon::rect();
    let max_text_w = (sc(DESK_OSD_MAX_W) - sc(DESK_OSD_PAD_X) * 2).max(1);
    let dc = GetDC(tw);
    let tw_px = if !dc.is_null() {
        let measured = with_desk_font(dc, || winrust_common::dwrite::measure_text(dc, &name, max_text_w, DT_SINGLELINE | DT_NOPREFIX).0);
        ReleaseDC(tw, dc);
        measured
    } else {
        0
    };
    let w = desk_osd_width(tw_px, display_scale(), right - left);
    let h = sc(DESK_OSD_H);
    KillTimer(bar, 2);
    TIP.set(name);
    show_osd_pill_sized(tw, OsdKind::Desktop, w, h);
    SetTimer(bar, 6, DESK_OSD_MS, None);
}

pub(super) unsafe fn paint_desktop_osd_content(dc: HDC, w: i32, h: i32) {
    SetBkMode(dc, TRANSPARENT as i32);
    let pad = sc(DESK_OSD_PAD_X).min(w);
    let tr = RECT { left: pad, top: 0, right: (w - pad).max(pad), bottom: h };
    with_desk_font(dc, || TIP.with_borrow(|s| text(dc, s, tr, pal().text, DT_CENTER)));
}

#[cfg(test)]
mod tests {
    use super::{DESK_OSD_MAX_W, DESK_OSD_MIN_W, DeskWatch, desk_osd_width, format_guid, resolve_desktop_name};

    #[test]
    fn formats_guid_in_standard_windows_registry_order() {
        let bytes = [
            0x78, 0x56, 0x34, 0x12, // Data1 LE
            0xAB, 0x90, // Data2 LE
            0xEF, 0xCD, // Data3 LE
            0x01, 0x23, // Data4[0..2]
            0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, // Data4[2..8]
        ];
        assert_eq!(format_guid(&bytes), "{12345678-90AB-CDEF-0123-456789ABCDEF}");
    }

    #[test]
    fn resolves_custom_name_or_falls_back_to_localized_index() {
        assert_eq!(resolve_desktop_name(Some("Work"), Some(0)).as_deref(), Some("Work"));
        assert_eq!(resolve_desktop_name(Some("  Gaming  "), None).as_deref(), Some("Gaming"));
        assert_eq!(resolve_desktop_name(Some("   "), Some(1)).as_deref(), Some(crate::run::default_desktop_name(1).as_str()));
        assert_eq!(resolve_desktop_name(None, Some(0)).as_deref(), Some(crate::run::default_desktop_name(0).as_str()));
        assert_eq!(resolve_desktop_name(None, None), None);
    }

    #[test]
    fn desk_osd_width_respects_min_max_and_monitor_bounds() {
        assert_eq!(desk_osd_width(40, 1.0, 1920), DESK_OSD_MIN_W);
        assert_eq!(desk_osd_width(200, 1.0, 1920), 240);
        assert_eq!(desk_osd_width(900, 1.0, 1920), DESK_OSD_MAX_W);
        assert_eq!(desk_osd_width(200, 1.5, 2560), 260);
        assert_eq!(desk_osd_width(900, 1.0, 100), 100);
        assert_eq!(desk_osd_width(0, 1.0, 0), 1);
    }

    #[test]
    fn watch_ignores_initial_and_duplicate_guids_but_fires_on_switch() {
        let a = [1u8; 16];
        let b = [2u8; 16];
        let mut w = DeskWatch::new(Some(a));
        assert_eq!(w.on_change(Some(a)), None);
        assert_eq!(w.on_change(None), None);
        assert_eq!(w.on_change(Some(a)), None);
        assert_eq!(w.on_change(Some(b)), Some(b));
        assert_eq!(w.on_change(Some(b)), None);
        assert_eq!(w.on_change(Some(a)), Some(a));
    }

    #[test]
    fn watch_fires_when_first_guid_appears_after_empty_seed() {
        let a = [7u8; 16];
        let mut w = DeskWatch::new(None);
        assert_eq!(w.on_change(None), None);
        assert_eq!(w.on_change(Some(a)), Some(a));
    }
}
