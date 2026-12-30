

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub app_id: String,
    /// Where the track is and how long it is, in ms (0 and 0: the player does not say). `pos` was true at `at`
    /// (ms of wall clock, see wall_ms): a playing track has moved on since.
    pub pos: i64,
    pub len: i64,
    pub at: u64,
}

/// Milliseconds since 1970: the clock the track's position is kept against.
pub fn wall_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub static MEDIA: std::sync::Mutex<Option<Media>> = std::sync::Mutex::new(None);
/// The session `MEDIA` was read from. Kept apart from `Media` so cloning the displayed track (on every island tick and
/// preview paint) does not add and release a COM reference each time.
static SESSION: std::sync::Mutex<Option<Session>> = std::sync::Mutex::new(None);

use windows::Media::Control::GlobalSystemMediaTransportControlsSession as Session;
use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;

mod art;
mod bridge;
mod fallback;
mod session;
pub(crate) use art::{ART, ART_DATA};
pub(crate) use bridge::command_line;
static BRIDGE_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LAST_BRIDGE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
use session::{preferred_session, ranked_sessions, read_session, usable_session};

/// A session that still owns a playable track. Closed and Stopped are left by players when playback ends (Telegram
/// videos, browser players): keeping them showed the last track forever and sent the play button to a dead session.
pub(super) fn live_status(status: Option<Status>) -> bool {
    !matches!(status, Some(Status::Closed) | Some(Status::Stopped))
}

/// A paused track sitting at the end of its timeline has finished too; some players (notably video players in chats)
/// leave it Paused instead of reporting Stopped. Allow half a second of player rounding at the tail.
pub(super) fn ended(playing: bool, pos: i64, len: i64) -> bool {
    !playing && len > 0 && pos >= len.saturating_sub(500)
}

/// A session worth showing or controlling: still open, with a track that has not ended.
pub(super) fn playable(status: Option<Status>, pos: i64, len: i64) -> bool {
    live_status(status) && !ended(status == Some(Status::Playing), pos, len)
}

/// Newest timeline update first (the player active now); sessions with no time keep their order after the timed ones.
pub(super) fn newer_first<T>(mut rows: Vec<(T, Option<i64>)>) -> Vec<T> {
    rows.sort_by(|a, b| match (a.1, b.1) {
        (Some(x), Some(y)) => y.cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    rows.into_iter().map(|(t, _)| t).collect()
}

/// Whether a title is worth keeping over a later session's.
pub(super) fn titled(title: &str) -> bool {
    !title.trim().is_empty()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pick {
    /// Take this session and stop looking.
    Take,
    /// Keep it only if no later session has a title.
    Hold,
}

/// Whether read_media takes a candidate outright or holds an untitled fallback while it looks for a titled one.
/// A playing or current session and one whose metadata request failed are never walked past: another session's old
/// title must not replace them (#3988). Only an untitled lower-ranked fallback may yield to a later titled session.
pub(super) fn pick_candidate(playing: bool, current: bool, props_failed: bool, title: &str) -> Pick {
    if playing || current || props_failed || titled(title) { Pick::Take } else { Pick::Hold }
}

pub(super) fn choose<T: PartialEq>(current: Option<T>, previous: Option<T>, sessions: impl IntoIterator<Item = T>, playing: impl Fn(&T) -> bool) -> Option<T> {
    if current.as_ref().is_some_and(&playing) {
        return current;
    }
    let mut paused = None;
    let mut first = None;
    for s in sessions {
        if playing(&s) {
            return Some(s);
        }
        if previous.as_ref() == Some(&s) {
            paused = Some(s);
        } else if first.is_none() {
            first = Some(s);
        }
    }
    // Keep the pause button bound to the same player while its session exists. Otherwise show any live session:
    // Windows may name no current one (no Explorer shell) and a player's status is not always Playing (paused, opening).
    paused.or(current).or(first)
}

fn displayed_session() -> Option<Session> {
    SESSION.lock().ok()?.clone()
}

/// Windows' media session manager, asked for once and kept: every new one leaves about 5 KB behind, and the Dynamic Island
/// reads the media every 1.5 s. A dead one (the service behind it restarted) is replaced.
pub(super) fn manager() -> Option<windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as M;
    static KEPT: std::sync::Mutex<Option<M>> = std::sync::Mutex::new(None);
    static MTA: std::sync::Once = std::sync::Once::new();
    // the threads that use it come and go: COM stays up without them
    MTA.call_once(|| unsafe { let _ = windows::Win32::System::Com::CoIncrementMTAUsage(); });
    let mut kept = KEPT.lock().unwrap();
    if kept.as_ref().is_none_or(|m| m.GetSessions().is_err()) {
        *kept = M::RequestAsync().and_then(|a| a.join()).ok();
    }
    kept.clone()
}

fn session() -> Option<Session> {
    preferred_session(&manager()?)
}

/// Keep the previous title and artist when a metadata read fails on the same live session.
pub(super) fn props_or_keep(props: Option<(String, String)>, prev: Option<&Media>) -> (String, String) {
    props.or_else(|| prev.map(|m| (m.title.clone(), m.artist.clone()))).unwrap_or_default()
}

/// Reads SMTC directly in this process without spawning the unelevated helper (used by `--media-read`).
pub(super) fn read_media_direct() -> Option<Media> {
    let (_, hit) = scan_direct();
    let (props, mut media, _) = hit?;
    (media.title, media.artist) = props_or_keep(props, None);
    Some(media)
}

fn scan_direct() -> (bool, Option<(Option<(String, String)>, Media, Session)>) {
    let Some(mgr) = manager() else { return (false, None) };
    let current = mgr.GetCurrentSession().ok();
    let (prev_session, prev_media) = {
        let media_guard = MEDIA.lock().unwrap();
        let session_guard = SESSION.lock().unwrap();
        (session_guard.clone(), media_guard.clone())
    };
    let mut m = None;
    for s in ranked_sessions(&mgr) {
        let Some((props, media)) = read_session(&s) else { continue };
        let kept = prev_media.as_ref().filter(|_| prev_session.as_ref() == Some(&s));
        let props_failed = props.is_none();
        let title = props_or_keep(props.clone(), kept).0;
        let is_current = current.as_ref().is_some_and(|c| c == &s);
        match pick_candidate(media.playing, is_current, props_failed, &title) {
            Pick::Take => { m = Some((props, media, s)); break; }
            Pick::Hold if m.is_none() => m = Some((props, media, s)),
            Pick::Hold => {}
        }
    }
    (true, m)
}

pub(crate) fn read_media() {
    read_media_mode(false);
}

fn read_media_mode(force: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    let (mgr_ok, m) = scan_direct();
    if let Some((_, _, s)) = &m
        && winrust_common::style::caelestia()
        && let Ok(props) = s.TryGetMediaPropertiesAsync().and_then(|a| a.join())
    {
        art::keep(&props);
    }
    if let Some((props, mut media, s)) = m {
        BRIDGE_ACTIVE.store(false, Relaxed);
        let old = {
            let mut media_guard = MEDIA.lock().unwrap();
            let mut session_guard = SESSION.lock().unwrap();
            let prev = media_guard.as_ref().filter(|_| session_guard.as_ref() == Some(&s));
            (media.title, media.artist) = props_or_keep(props, prev);
            *media_guard = Some(media);
            session_guard.replace(s)
        };
        drop(old);
        return;
    }
    let elevated = winrust_common::launch::elevated();
    let has_donor = elevated && winrust_common::launch::has_session_user_token();
    let now = wall_ms();
    let elapsed = now.saturating_sub(LAST_BRIDGE_MS.load(Relaxed));
    let active = BRIDGE_ACTIVE.load(Relaxed);
    let audio = has_donor && !force && !active && elapsed >= 2000 && !super::source::sounding_apps().0.is_empty();
    if bridge::should_query(elevated, has_donor, force, active, !mgr_ok, audio, elapsed) {
        LAST_BRIDGE_MS.store(now, Relaxed);
        let bridged = bridge::query_media().flatten();
        BRIDGE_ACTIVE.store(bridged.is_some(), Relaxed);
        let old = {
            *MEDIA.lock().unwrap() = bridged;
            SESSION.lock().unwrap().take()
        };
        drop(old);
        return;
    }
    if !active {
        let old = {
            *MEDIA.lock().unwrap() = None;
            SESSION.lock().unwrap().take()
        };
        drop(old);
    }
}

/// Refreshes media state on its own non-overlapping worker so WinRT radio stalls never block the media card (#4711).
pub fn refresh_media() {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    crate::shared::spawn_one(&BUSY, || {
        read_media_mode(true);
        crate::fly::radios_changed();
    });
}

/// True when an SMTC `SourceAppUserModelId` belongs to the window's executable or AppUserModelID.
pub(crate) fn media_matches_app(app_id: &str, exe_path: &str, win_aumid: &str) -> bool {
    let id = app_id.trim().to_ascii_lowercase();
    if id.is_empty() {
        return false;
    }
    if !win_aumid.is_empty() && win_aumid.eq_ignore_ascii_case(&id) {
        return true;
    }
    let file = exe_path.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    let stem = file.strip_suffix(".exe").unwrap_or(&file);
    if file.is_empty() || stem.is_empty() {
        return false;
    }
    if id == file || id == stem || id.strip_suffix(".exe") == Some(stem) {
        return true;
    }
    stem.len() >= 3 && id.rsplit_once('!').is_some_and(|(_, app)| app == stem)
}

fn run_session_cmd(s: &Session, cmd: u8) -> bool {
    let res = match cmd {
        0 => s.TrySkipPreviousAsync().and_then(|a| a.join()),
        2 => s.TrySkipNextAsync().and_then(|a| a.join()),
        3 => s.TryStopAsync().and_then(|a| a.join()),
        4 => s.TryPlayAsync().and_then(|a| a.join()),
        5 => s.TryPauseAsync().and_then(|a| a.join()),
        _ => s.TryTogglePlayPauseAsync().and_then(|a| a.join()),
    };
    res.is_ok()
}

/// Sends a media command directly via in-process SMTC (used by `--media-cmd`).
pub(super) fn exec_media_direct(cmd: u8) -> bool {
    session().is_some_and(|s| run_session_cmd(&s, cmd))
}

/// 0 previous, 1 play / pause, 2 next, 3 stop, 4 play, 5 pause.
pub fn media(cmd: u8) {
    if let Some(m) = MEDIA.lock().unwrap().as_mut() {
        match cmd {
            1 => m.playing = !m.playing, // the button follows the click at once
            3 | 5 => m.playing = false,
            4 => m.playing = true,
            _ => {}
        }
    }
    // Do not hand a command to an ended session: pick a live one again if the displayed one died meanwhile.
    let selected = displayed_session().filter(usable_session);
    crate::shared::spawn(move || {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let mut handled = selected.or_else(session).is_some_and(|s| run_session_cmd(&s, cmd));
        if !handled && winrust_common::launch::elevated() && winrust_common::launch::has_session_user_token() {
            handled = bridge::run_media_cmd(cmd) == Some(true);
        }
        if !handled {
            handled = fallback::send_media_command(cmd);
        }
        if handled {
            std::thread::sleep(std::time::Duration::from_millis(300)); // the player needs a moment to report the new track
        }
        read_media_mode(true);
    });
}

/// Jumps to this part of the track (0 = its start, 1 = its end), if the player lets us.
pub fn seek(part: f32) {
    let len = {
        let mut m = MEDIA.lock().unwrap();
        let Some(m) = m.as_mut().filter(|m| m.len > 0) else { return };
        (m.pos, m.at) = ((m.len as f32 * part) as i64, wall_ms()); // the line follows the click at once
        m.len
    };
    crate::shared::spawn(move || {
        if let Some(s) = session() {
            let start = s.GetTimelineProperties().and_then(|t| t.StartTime()).map_or(0, |t| t.Duration);
            let _ = s.TryChangePlaybackPositionAsync(start + (len as f64 * part as f64) as i64 * 10_000).and_then(|a| a.join());
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        read_media();
    });
}

// ---- VPN (#340) ----
// The tile is shown only where there is a VPN to switch: Mullvad installed, or a VPN connection set up in Windows.
// Mullvad when it is installed (its own command line client), else the VPN connections set up in Windows (rasdial).
// -1: no VPN to switch, 0 off, 1 on, 2 connecting, -2 not read yet
