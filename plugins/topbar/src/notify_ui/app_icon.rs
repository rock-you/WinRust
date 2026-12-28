//! Non-blocking in-memory cached application icon lookup for notification cards.
//! Uses exact AUMID matching first, then unique exact normalized stem matching without substring guesses.
//! Never touches COM, disk, `ExtractIcon`, or shell APIs on the UI thread.

use super::*;
use super::model::ToastSource;

/// Normalizes an executable/shortcut path or app name to its exact stem (lower-case, no dir or `.exe`/`.lnk`).
pub(crate) fn norm_stem(s: &str) -> String {
    let base = s.rsplit(['\\', '/']).next().unwrap_or(s).trim().to_ascii_lowercase();
    base.strip_suffix(".exe").or_else(|| base.strip_suffix(".lnk")).unwrap_or(&base).trim().to_string()
}

/// Strict exact normalized stem equality (minimum 3 chars, zero substring matching).
pub(crate) fn exact_stem_matches(candidate: &str, app: &str) -> bool {
    let (c, a) = (norm_stem(candidate), norm_stem(app));
    c.len() >= 3 && c == a
}

/// Returns `Some(icon)` only when all matches refer to the same unambiguous handle.
pub(crate) fn pick_unique<T: Copy + PartialEq>(matches: impl IntoIterator<Item = T>) -> Option<T> {
    let mut found: Option<T> = None;
    for ic in matches {
        match found {
            None => found = Some(ic),
            Some(prev) if prev == ic => {}
            Some(_) => return None,
        }
    }
    found
}

/// Pure identity selector for unit tests: exact AUMID wins; otherwise unique exact stem with no conflicting AUMID.
#[cfg(test)]
pub(crate) fn resolve_identity<'a>(
    entries: &[(&'a str, &'a str, u64)], // (aumid, stem_or_path, icon_id)
    aumid: &str,
    app: &str,
) -> Option<u64> {
    let al = aumid.trim().to_ascii_lowercase();
    if !al.is_empty() {
        if let Some(id) = pick_unique(entries.iter().filter(|(ea, _, id)| *id != 0 && !ea.is_empty() && ea.eq_ignore_ascii_case(&al)).map(|(_, _, id)| *id)) {
            return Some(id);
        }
    }
    pick_unique(
        entries.iter()
            .filter(|(ea, stem, id)| *id != 0 && ea.is_empty() && exact_stem_matches(stem, app))
            .map(|(_, _, id)| *id),
    )
}

fn non_null(ic: HICON) -> Option<HICON> {
    (!ic.is_null()).then_some(ic)
}

/// Returns a borrowed in-memory `HICON` owned by `PINS`, `META`, `EXE_ICONS`, or `TAPPS`.
/// Only valid synchronously on the UI thread during the current paint call.
pub(crate) fn lookup_cached(src: &ToastSource, app: &str) -> Option<HICON> {
    match src {
        ToastSource::TrayBalloon => {
            let app_trim = app.trim();
            TAPPS.with_borrow(|list| {
                pick_unique(
                    list.iter()
                        .filter(|t| !t.icon.is_null() && (exact_stem_matches(&t.key, app_trim) || (!t.tip.is_empty() && t.tip.trim().eq_ignore_ascii_case(app_trim))))
                        .map(|t| t.icon),
                )
            })
        }
        ToastSource::App { aumid, .. } => {
            let al = aumid.trim().to_ascii_lowercase();
            if !al.is_empty() {
                if let Some(ic) = PINS.with_borrow(|pins| {
                    pick_unique(pins.iter().filter(|p| !p.aumid.is_empty() && p.aumid == al).filter_map(|p| non_null(p.icon)))
                }) {
                    return Some(ic);
                }
                if let Some(ic) = buttons::cached_meta_icon(&al) {
                    return Some(ic);
                }
                if let Some(ic) = apps::cached_aumid_exact(&al) {
                    return Some(ic);
                }
            }
            // Fallback only to entries carrying NO conflicting AUMID, with exact normalized stem and uniqueness.
            if let Some(ic) = PINS.with_borrow(|pins| {
                pick_unique(
                    pins.iter()
                        .filter(|p| p.aumid.is_empty() && (exact_stem_matches(&p.target, app) || exact_stem_matches(&wstr_of(&p.lnk), app)))
                        .filter_map(|p| non_null(p.icon)),
                )
            }) {
                return Some(ic);
            }
            if let Some(ic) = apps::cached_stem_exact(app) {
                return Some(ic);
            }
            TAPPS.with_borrow(|list| {
                pick_unique(list.iter().filter(|t| exact_stem_matches(&t.key, app)).filter_map(|t| non_null(t.icon)))
            })
        }
        _ => None,
    }
}
