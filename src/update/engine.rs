//! Release update orchestration separated from curl.exe and system paths behind `ReleaseTransport`.
use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};
use sha2::{Digest, Sha256};

pub(super) fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) fn same_files(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) else { return false };
    if ma.len() != mb.len() {
        return false;
    }
    let (Ok(mut fa), Ok(mut fb)) = (fs::File::open(a), fs::File::open(b)) else { return false };
    let (mut ba, mut bb) = ([0u8; 64 * 1024], [0u8; 64 * 1024]);
    loop {
        let Ok(na) = fa.read(&mut ba) else { return false };
        if na == 0 {
            return true;
        }
        if fb.read_exact(&mut bb[..na]).is_err() || ba[..na] != bb[..na] {
            return false;
        }
    }
}
use winrust_common::tf;

use super::{manifest, swap};
use manifest::{Manifest, VersionAction, sha256_hex, ver, version_action, verify};
use swap::swap_all;

/// Downloads a release artifact from `url` into `dst`.
pub(crate) trait ReleaseTransport {
    fn fetch(&self, url: &str, dst: &Path) -> Result<(), String>;
}

/// Inputs for a single release check run.
pub(crate) struct ReleaseConfig<'a> {
    pub base: &'a str,
    pub work: &'a Path,
    pub home: &'a Path,
    pub running_own: Option<&'a [u64]>,
    pub approved: Option<&'a str>, // manual updates must match the version shown to the user
    pub key: &'a str,
}

/// Whether an installed target should be replaced, or (for newly bundled companions) installed alongside its host plugin.
/// First renames an interrupted swap's backup into place, returning an error if recovery fails.
/// For paths in a user's profile, call inside `launch::as_user` because this can modify files.
/// Companion checks assume `resolve_targets` places each companion in the same directory as its host exe.
/// Non-NotFound read errors are surfaced so a locked file is retried rather than silently skipped.
pub(crate) fn needs_update(name: &str, t: &Path, sha: &str) -> Result<bool, String> {
    // Stage 2 can run without a sweep. A locked backup must keep the update pending:
    // treating its missing live exe as uninstalled would advance the version and skip the retry.
    swap::recover(t).map_err(|e| format!("{}: {e}", t.display()))?;
    match sha256_file(t) {
        Ok(got) => Ok(got != sha),
        // a companion that a newer release added to an installed plugin (lives in the same folder as its host exe)
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(match name {
            "oxid-settings.exe" | "rusty-lyrics.exe" => t.parent().is_some_and(|d| d.join("topbar.exe").is_file()),
            "rs-wallpaper.exe" => t.parent().is_some_and(|d| d.join("rust-settings.exe").is_file()),
            _ => false,
        }),
        Err(e) => Err(format!("{}: {e}", t.display())),
    }
}

/// Whether any file of an installed plugin is missing, unreadable, or differs from the copy this installer carries.
/// `expected` maps a payload name to its SHA-256 hex; names absent from the payload are ignored so they cannot loop.
pub(crate) fn plugin_stale(
    files: &[(&str, PathBuf)],
    expected: &mut impl FnMut(&str) -> Option<String>,
    installed_sha: &mut impl FnMut(&Path) -> Option<String>,
) -> bool {
    files.iter().any(|(name, path)| {
        expected(name).is_some_and(|sha| installed_sha(path).as_deref() != Some(sha.as_str()))
    })
}

/// Combines Stage 1 (`check_release`) and Stage 2 (`from_self`) results without dropping either message or error.
pub(crate) fn combine_outcomes(first: Result<String, String>, second: Result<String, String>) -> Result<String, String> {
    match (first, second) {
        (Ok(a), Ok(b)) => {
            if b.is_empty() {
                Ok(a)
            } else if a.is_empty() {
                Ok(b)
            } else {
                Ok(format!("{a}; {b}"))
            }
        }
        (Err(a), Ok(b)) => Err(if b.is_empty() { a } else { format!("{a}; {b}") }),
        (Ok(a), Err(b)) => Err(if a.is_empty() { b } else { format!("{a}; {b}") }),
        (Err(a), Err(b)) => Err(format!("{a}; {b}")),
    }
}

/// Swaps existing targets atomically and copies any newly bundled companion target that is not yet on disk.
pub(crate) fn apply_targets(tmp: &Path, targets: &[PathBuf], place_missing: &impl Fn(&Path, &Path) -> Result<(), String>) -> Result<(), String> {
    let (existing, missing): (Vec<PathBuf>, Vec<PathBuf>) = targets.iter().cloned().partition(|t| t.exists());
    if !existing.is_empty() {
        swap_all(tmp, &existing)?;
    }
    for t in &missing {
        place_missing(tmp, t)?;
    }
    Ok(())
}

/// Puts this installer's exe at `dst`, the installed copy the update watcher may be running from. The same exe is left
/// alone: this runs after every plugin, and each swap of a running copy leaves an `.old` file.
pub(crate) fn place_own(me: &Path, dst: &Path, place_missing: &impl Fn(&Path, &Path) -> Result<(), String>) -> Result<(), String> {
    if same_files(me, dst) {
        return Ok(());
    }
    apply_targets(me, &[dst.to_path_buf()], place_missing)
}

fn fetch_manifest(base: &str, work: &Path, key: &str, transport: &impl ReleaseTransport) -> Result<Manifest, String> {
    let (mt, ms) = (work.join("manifest.txt"), work.join("manifest.sig"));
    transport.fetch(&format!("{base}/latest/download/manifest.txt"), &mt)?;
    transport.fetch(&format!("{base}/latest/download/manifest.sig"), &ms)?;
    let text = fs::read(&mt).map_err(|e| e.to_string())?;
    let sig = fs::read_to_string(&ms).map_err(|e| e.to_string())?;
    verify(&text, &sig, key)
}

/// Fetches and verifies the latest signed manifest, returning its version string when newer than `current_ver`
/// (or equal when `allow_equal` is true for wait-for-next-Stable over an equal-semver dev build).
pub(crate) fn available_version_for(
    base: &str,
    work: &Path,
    key: &str,
    current_ver: &str,
    allow_equal: bool,
    transport: &impl ReleaseTransport,
) -> Result<Option<String>, String> {
    let m = fetch_manifest(base, work, key, transport)?;
    let parse = |v: &str| ver(v).ok_or_else(|| tf!("Неверная версия: {v}", "Invalid version: {v}", ar: "إصدار غير صالح: {v}", tw: "無法辨識版本 {v}", uk: "Неправильна версія: {v}", es: "Versión no válida: {v}", de: "Ungültige Version: {v}", pl: "Nieprawidłowa wersja: {v}"));
    let (mv, cv) = (parse(&m.version)?, parse(current_ver)?);
    let ok = if allow_equal { mv >= cv } else { mv > cv };
    Ok(ok.then_some(m.version))
}

/// The read-only probe has no handle to the installer. Only an explicit Yes may enter the apply stage.
pub(crate) fn manual_update(
    probe: Result<Option<String>, String>,
    confirm: impl FnOnce(&str) -> bool,
    apply: impl FnOnce(&str) -> Result<String, String>,
) -> Result<Option<String>, String> {
    match probe? {
        Some(v) if confirm(&v) => apply(&v).map(Some),
        _ => Ok(None),
    }
}

/// Runs one signed-manifest release check and applies any outdated or companion targets;
/// `allow_restore` permits rollback/same-version ONLY for an explicitly approved Stable restore.
/// Ed25519 signature verification and per-file SHA-256 checks remain mandatory in all cases.
pub(crate) fn check_release_with_restore(
    cfg: &ReleaseConfig<'_>,
    allow_restore: bool,
    transport: &impl ReleaseTransport,
    resolve_targets: &impl Fn(&str) -> Vec<PathBuf>,
    place_missing: &impl Fn(&Path, &Path) -> Result<(), String>,
) -> Result<String, String> {
    check_release_with_policy(cfg, allow_restore, None, transport, resolve_targets, place_missing)
}

/// Same as `check_release_with_restore`, plus optional `wait_baseline` so an equal-semver Stable release can replace
/// an installed developer build once `wait_baseline` advances (without allowing downgrades).
pub(crate) fn check_release_with_policy(
    cfg: &ReleaseConfig<'_>,
    allow_restore: bool,
    wait_baseline: Option<&str>,
    transport: &impl ReleaseTransport,
    resolve_targets: &impl Fn(&str) -> Vec<PathBuf>,
    place_missing: &impl Fn(&Path, &Path) -> Result<(), String>,
) -> Result<String, String> {
    let m = fetch_manifest(cfg.base, cfg.work, cfg.key, transport)?;
    if cfg.approved.is_some_and(|v| v != m.version) {
        return Err(winrust_common::t!("Версия изменилась. Проверьте снова.", "Release changed. Check again.", ar: "تغيّر الإصدار. تحقق مرة أخرى.", tw: "可用的版本已變更，請重新檢查更新。", uk: "Версія змінилася. Перевірте ще раз.", es: "La versión publicada cambió. Compruebe de nuevo.", de: "Die Version hat sich geändert. Bitte erneut prüfen.", pl: "Wydanie się zmieniło. Sprawdź ponownie.").into());
    }
    // Only a newer release replaces anything: an older signed manifest is a rollback attack, an equal one would
    // overwrite a local build of the same version. Explicit Stable restore bypasses only this version gate;
    // wait-for-next-Stable over an installed dev build permits equal semver once the baseline advances.
    let new_v = ver(&m.version).ok_or("manifest version is not like v1.2.3")?;
    let vfile = cfg.home.join("version.txt");
    let recorded_text = fs::read_to_string(&vfile).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let recorded = recorded_text.as_deref().and_then(ver);
    let explicit_restore = allow_restore && cfg.approved.is_some_and(|v| v == m.version);
    if !explicit_restore {
        match version_action(&new_v, recorded.as_deref(), cfg.running_own) {
            VersionAction::Rollback => {
                return Err(tf!("{}: релиз старше установленного, отказ", "{}: older than the installed release, refused", ar: "{}: أقدم من الإصدار المثبّت، رُفض", ja: "{}: インストール済みのリリースより古いため拒否しました", pt: "{}: mais antiga que a versão instalada, recusada", zh: "{}：比已安装的版本旧，已拒绝", es: "{}: es anterior a la versión instalada, rechazada", de: "{}: Version älter als die installierte, abgelehnt", fr: "{} : version antérieure à celle installée, mise à jour refusée", tr: "{}: kurulu sürümden eski; reddedildi", tw: "{}：版本舊於目前已安裝的發行版本，已拒絕", uk: "{}: реліз старіший за встановлений, відмова", pl: "{}: starsze niż zainstalowane wydanie, odrzucono", m.version));
            }
            VersionAction::UpToDate => {
                let wait_replaces_dev = wait_baseline.is_some_and(|b| {
                    winrust_common::install::installed_dev_build_in(cfg.home).is_some()
                        && winrust_common::install::should_offer_stable_after_wait(b, &m.version)
                }) && recorded.as_deref().is_none_or(|r| new_v.as_slice() >= r)
                    && cfg.running_own.is_none_or(|r| new_v.as_slice() >= r);
                if !wait_replaces_dev {
                    return Ok(winrust_common::install::up_to_date(&m.version));
                }
            }
            VersionAction::Proceed => {}
        }
    }
    let (mut done, mut errs) = (vec![], vec![]);
    for (sha, name) in &m.files {
        let mut stale = vec![];
        let mut read_err = false;
        for t in resolve_targets(name) {
            match needs_update(name, &t, sha) {
                Ok(true) => stale.push(t),
                Ok(false) => {}
                Err(e) => {
                    errs.push(e);
                    read_err = true;
                }
            }
        }
        if read_err || stale.is_empty() {
            continue; // failed to read an installed target, not installed, or already this version
        }
        let tmp = cfg.work.join(name);
        // GitHub turns spaces in asset names into dots
        let got = transport.fetch(&format!("{}/download/{}/{}", cfg.base, m.version, name.replace(' ', ".")), &tmp).and_then(|_| {
            let b = fs::read(&tmp).map_err(|e| e.to_string())?;
            if sha256_hex(&b) == *sha { Ok(()) } else { Err(tf!("{name}: хеш не совпадает с манифестом", "{name}: hash does not match the manifest", ar: "{name}: لا تتطابق البصمة مع البيان", ja: "{name}: ハッシュがマニフェストと一致しません", pt: "{name}: o hash não corresponde ao manifesto", zh: "{name}：哈希与清单不匹配", es: "{name}: el hash no coincide con el manifiesto", de: "{name}: Hash stimmt nicht mit dem Manifest überein", fr: "{name} : le hachage ne correspond pas au manifeste", tr: "{name}: hash değeri manifestoyla uyuşmuyor", tw: "{name}：雜湊值與資訊清單不符", uk: "{name}: хеш не збігається з маніфестом", pl: "{name}: suma kontrolna nie zgadza się z manifestem")) }
        });
        match got.and_then(|_| apply_targets(&tmp, &stale, place_missing)) {
            Ok(()) => done.push(name.as_str()),
            Err(e) => errs.push(e),
        }
    }
    if done.is_empty() && !errs.is_empty() {
        return Err(format!("{}: {}", m.version, errs.join("; ")));
    }
    let msg = if done.is_empty() { winrust_common::install::up_to_date(&m.version) } else { tf!("{}: обновлено {}", "{}: updated {}", ar: "{}: حُدّث {}", ja: "{}: {} を更新しました", pt: "{}: atualizado {}", zh: "{}：已更新 {}", es: "{}: actualizado {}", de: "{}: {} aktualisiert", fr: "{} : {} mis à jour", tr: "{}: {} güncellendi", tw: "{}：已更新 {}", uk: "{}: оновлено {}", pl: "{}: zaktualizowano {}", m.version, done.join(", ")) };
    if errs.is_empty() {
        // Record the previous release in plugins.txt before advancing version.txt so an interrupted first Stage 2
        // does not leave plugins.txt missing and make installed_version() report the new launcher version (#3314).
        let pfile = cfg.home.join("plugins.txt");
        if fs::read_to_string(&pfile).ok().is_none_or(|s| s.trim().is_empty()) {
            if let (Some(prev), Some(prev_v)) = (recorded_text.as_deref(), recorded.as_deref()) {
                if prev_v < new_v.as_slice() {
                    fs::write(&pfile, prev).map_err(|e| format!("{msg}; plugins.txt: {e}"))?;
                }
            }
        }
        fs::write(&vfile, &m.version).map_err(|e| format!("{msg}; version.txt: {e}"))?; // failed files are retried: the version is recorded only when all went through
        Ok(msg)
    } else {
        Err(format!("{msg}; {}", errs.join("; ")))
    }
}

/// Stage 2 after from_self has checked the launcher and version. Only record completion
/// when all file updates succeeded and the user-owned widget could be checked.
pub(crate) fn apply_embedded(
    work: &Path,
    own: &str,
    payload: &[(&str, &[u8])],
    targets: impl Fn(&str) -> Vec<PathBuf>,
    place_missing: &impl Fn(&Path, &Path) -> Result<(), String>,
    update_widget: impl FnOnce() -> Option<Result<bool, String>>,
    write_markers: impl FnOnce() -> Result<(), String>,
) -> Result<String, String> {
    let (mut done, mut errs) = (vec![], vec![]);
    for (name, bytes) in payload {
        let sha = sha256_hex(bytes);
        let mut stale = vec![];
        let mut read_err = false;
        for t in targets(name) {
            match needs_update(name, &t, &sha) {
                Ok(true) => stale.push(t),
                Ok(false) => {}
                Err(e) => {
                    errs.push(e);
                    read_err = true;
                }
            }
        }
        if read_err || stale.is_empty() {
            continue;
        }
        let tmp = work.join(name);
        match fs::write(&tmp, bytes).map_err(|e| format!("{name}: {e}")).and_then(|_| apply_targets(&tmp, &stale, place_missing)) {
            Ok(()) => done.push(*name),
            Err(e) => errs.push(e),
        }
    }
    let widget = update_widget();
    match &widget {
        Some(Ok(true)) => done.push("view-bar-spotify.exe"),
        Some(Err(e)) => errs.push(e.clone()),
        _ => {}
    }
    let msg = if done.is_empty() { String::new() } else { tf!("{own}: обновлено {}", "{own}: updated {}", ar: "{own}: حُدّث {}", ja: "{own}: {} を更新しました", pt: "{own}: atualizado {}", zh: "{own}：已更新 {}", es: "{own}: actualizado {}", de: "{own}: {} aktualisiert", fr: "{own} : {} mis à jour", tr: "{own}: {} güncellendi", tw: "{own}：已更新 {}", uk: "{own}: оновлено {}", pl: "{own}: zaktualizowano {}", done.join(", ")) };
    if errs.is_empty() {
        if widget.is_some() { // else the next run looks again
            if let Err(e) = write_markers() {
                return Err(if msg.is_empty() { e } else { format!("{msg}; {e}") });
            }
        }
        Ok(msg)
    } else if msg.is_empty() {
        Err(format!("{own}: {}", errs.join("; ")))
    } else {
        Err(format!("{msg}; {}", errs.join("; ")))
    }
}
