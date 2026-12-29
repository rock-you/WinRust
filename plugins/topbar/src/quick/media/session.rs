//! Reading one media session and ranking the system's sessions for the media card.

use super::*;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

fn status_of(s: &Session) -> Option<Status> {
    s.GetPlaybackInfo().ok().and_then(|i| i.PlaybackStatus().ok())
}

/// Position and length in ms (0, 0 when the player does not say) and when it last updated its timeline (100 ns since
/// 1601, None when unknown). The age of a playing track is not added: ended() does not need it.
fn timeline_of(s: &Session) -> (i64, i64, Option<i64>) {
    let Ok(t) = s.GetTimelineProperties() else { return (0, 0, None) };
    let updated = t.LastUpdatedTime().ok().map(|d| d.UniversalTime).filter(|&u| u > 0);
    let (Ok(start), Ok(end), Ok(pos)) = (t.StartTime(), t.EndTime(), t.Position()) else { return (0, 0, updated) };
    let span = end.Duration.saturating_sub(start.Duration).max(0);
    (pos.Duration.saturating_sub(start.Duration).clamp(0, span) / 10_000, span / 10_000, updated)
}

pub(super) fn usable_session(s: &Session) -> bool {
    let status = status_of(s);
    if !live_status(status) {
        return false;
    }
    if status == Some(Status::Playing) {
        return true;
    }
    let (pos, len, _) = timeline_of(s);
    !ended(false, pos, len)
}

/// Usable sessions in order of preference: the one the current session names or the one playing, then the rest newest
/// timeline first. Ended sessions are left out before choosing, so a paused video at its end never hides a live player.
pub(super) fn ranked_sessions(manager: &Manager) -> Vec<Session> {
    let mut rows = Vec::new();
    if let Ok(list) = manager.GetSessions() {
        for i in 0..list.Size().unwrap_or(0) {
            let Ok(s) = list.GetAt(i) else { continue };
            let status = status_of(&s);
            if !live_status(status) {
                continue;
            }
            let (pos, len, updated) = timeline_of(&s);
            if playable(status, pos, len) {
                rows.push((s, updated));
            }
        }
    }
    let ordered = newer_first(rows);
    let current = manager.GetCurrentSession().ok().filter(usable_session);
    let previous = displayed_session().filter(usable_session);
    let preferred = choose(current, previous, ordered.iter().cloned(), |s| status_of(s) == Some(Status::Playing));
    let mut out = Vec::new();
    if let Some(p) = preferred {
        out.push(p);
    }
    for s in ordered {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

pub(crate) fn preferred_session(manager: &Manager) -> Option<Session> {
    ranked_sessions(manager).into_iter().next()
}

pub(super) fn read_session(s: &Session) -> Option<(Option<(String, String)>, Media)> {
    let status = status_of(s);
    if !live_status(status) {
        return None;
    }
    let playing = status == Some(Status::Playing);
    let props = s
        .TryGetMediaPropertiesAsync()
        .ok()
        .and_then(|a| a.join().ok())
        .map(|p| (p.Title().map(|t| t.to_string()).unwrap_or_default(), p.Artist().map(|t| t.to_string()).unwrap_or_default()));
    let at = wall_ms();
    let (pos, len) = s
        .GetTimelineProperties()
        .ok()
        .and_then(|t| {
            let (start, end) = (t.StartTime().ok()?.Duration, t.EndTime().ok()?.Duration);
            let mut pos = t.Position().ok()?.Duration - start; // 100 ns units
            if playing {
                // the player said this a while ago (LastUpdatedTime counts from 1601): the track went on meanwhile
                let age = (at as i64 + 11_644_473_600_000) * 10_000 - t.LastUpdatedTime().ok()?.UniversalTime;
                if (0..36_000_000_000).contains(&age) {
                    pos += age;
                }
            }
            Some((pos.clamp(0, (end - start).max(0)) / 10_000, (end - start).max(0) / 10_000))
        })
        .unwrap_or((0, 0));
    if ended(playing, pos, len) {
        return None;
    }
    let app_id = s.SourceAppUserModelId().map(|a| a.to_string()).unwrap_or_default();
    Some((props, Media { playing, app_id, pos, len, at, ..Default::default() }))
}
