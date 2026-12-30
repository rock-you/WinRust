//! File-backed journal operations and entry playback (also a test target, std + winrust-common only).
use std::{fs, io::Write, path::Path};
use winrust_common::{journal::Entry, tf};

pub(crate) fn entries_at(file: &Path) -> Result<Vec<Entry>, String> {
    let path = file.display();
    let text = fs::read_to_string(file).map_err(|e| format!("{path}: {e}"))?;
    winrust_common::journal::parse_all(&text)
        .map_err(|line| tf!("{path}: повреждена строка журнала {line}", "{path}: invalid journal record on line {line}", ar: "{path}: سجل غير صالح في دفتر اليومية في السطر {line}", ja: "{path}: {line} 行目のジャーナル レコードが無効です", pt: "{path}: registro de diário inválido na linha {line}", zh: "{path}：第 {line} 行的日志记录无效", es: "{path}: registro del diario no válido en la línea {line}", de: "{path}: ungültiger Journaleintrag in Zeile {line}", fr: "{path} : enregistrement de journal invalide à la ligne {line}", tr: "{path}: {line} satırında geçersiz günlük kaydı", tw: "{path}：第 {line} 行的異動日誌記錄無效", uk: "{path}: пошкоджений рядок журналу {line}", pl: "{path}: nieprawidłowy wpis dziennika w wierszu {line}"))
}

fn cut_file(path: &Path, len: u64) {
    let _ = fs::OpenOptions::new().write(true).open(path).and_then(|f| {
        f.set_len(len)?;
        f.sync_all()
    });
}

/// Writes `e` down before the change it describes; a value already in the journal keeps its original.
/// Returns the previous file length when a new line was appended, or `None` when `e` was already present.
fn record_entry(path: &Path, e: Entry) -> Result<Option<u64>, String> {
    if entries_at(path)?.iter().any(|x| x.same(&e)) {
        return Ok(None);
    }
    let line = e.line().ok_or(tf!("не могу сохранить старое значение: {e:?}", "cannot save the old value: {e:?}", ar: "لا يمكن حفظ القيمة القديمة: {e:?}", ja: "古い値を保存できません: {e:?}", pt: "não foi possível salvar o valor antigo: {e:?}", zh: "无法保存旧值：{e:?}", es: "no se puede guardar el valor anterior: {e:?}", de: "Der alte Wert kann nicht gespeichert werden: {e:?}", fr: "impossible d’enregistrer l’ancienne valeur : {e:?}", tr: "Eski değer kaydedilemiyor: {e:?}", tw: "無法儲存舊值：{e:?}", uk: "не вдалося зберегти старе значення: {e:?}", pl: "nie można zapisać poprzedniej wartości: {e:?}"))?;
    let mut f = fs::OpenOptions::new().append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let before = f.metadata().map_err(|e| format!("{}: {e}", path.display()))?.len();
    if let Err(e) = writeln!(f, "{line}").and_then(|_| f.sync_all()) {
        drop(f);
        cut_file(path, before);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(Some(before))
}

/// Appends `e` to the journal before running `op`, truncating back to the previous length if `op` fails.
/// A pre-existing entry for the same key or service is never removed when `op` fails.
pub(crate) fn record_and_apply(path: &Path, e: Entry, op: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let before = record_entry(path, e)?;
    let res = op();
    if res.is_err() {
        if let Some(len) = before {
            cut_file(path, len);
        }
    }
    res
}

fn is_ucpd_protected(key: &str, name: &str) -> bool {
    name.eq_ignore_ascii_case("SearchboxTaskbarMode")
        || name.eq_ignore_ascii_case("TaskbarDa")
        || key.split('\\').any(|seg| seg.eq_ignore_ascii_case("UserChoice") || seg.eq_ignore_ascii_case("UserChoiceLatest"))
}

fn is_access_denied(err: &str) -> bool {
    err.contains("(os error 5)")
}

fn ucpd_soft(key: &str, name: &str, err: String, on_soft: &mut dyn FnMut(&str, Result<(), String>)) -> Result<(), String> {
    // UCPD denies protected cosmetic/default-app values with ERROR_ACCESS_DENIED: never block uninstall (#299)
    if !is_ucpd_protected(key, name) || !is_access_denied(&err) {
        return Err(err);
    }
    on_soft(name, Err(err));
    Ok(())
}

pub(crate) fn restore_with(
    e: &Entry,
    set_start: impl FnOnce(&str, &str) -> Result<(), u32>,
    mut run_cmd: impl FnMut(&str, &[&str]) -> Result<(), String>,
    mut read_reg: impl FnMut(&str, &str) -> Result<Option<(String, String)>, String>,
    mut on_soft: impl FnMut(&str, Result<(), String>),
) -> Result<(), String> {
    match e {
        // the change itself may have failed: a value that is not there is already restored
        Entry::Reg { key, name, old: None } => run_cmd("reg", &["delete", key, "/v", name, "/f"]).or_else(|e| {
            if matches!(read_reg(key, name), Ok(None)) {
                Ok(())
            } else {
                ucpd_soft(key, name, e, &mut on_soft)
            }
        }),
        Entry::Reg { key, name, old: Some((ty, d)) } => run_cmd("reg", &["add", key, "/v", name, "/t", ty, "/d", d, "/f"]).or_else(|e| ucpd_soft(key, name, e, &mut on_soft)),
        // A stripped build may have lost the service. Only SCM can confirm that.
        // A failed registry lookup could also mean access denied.
        Entry::Svc { name, mode } => {
            const ERROR_SERVICE_DOES_NOT_EXIST: u32 = 1060;
            match set_start(name, mode) {
                Ok(()) | Err(ERROR_SERVICE_DOES_NOT_EXIST) => Ok(()),
                Err(rc) => Err(format!("sc config {name} start= {mode}: {}", std::io::Error::from_raw_os_error(rc as i32))),
            }
        }
    }
}

/// Opens a journal file at `path`, seeding a missing one with `legacy()`.
pub(crate) fn open_at(path: &Path, legacy: impl FnOnce() -> Vec<Entry>) -> Result<(), String> {
    match fs::metadata(path) {
        Ok(_) => {
            entries_at(path)?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            let text: String = legacy().iter().filter_map(Entry::line).map(|l| l + "\n").collect();
            let mut f = fs::OpenOptions::new().write(true).create_new(true).open(path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            f.write_all(text.as_bytes()).and_then(|_| f.sync_all())
                .map_err(|e| format!("{}: {e}", path.display()))
        }
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Leaves the journal file on disk, empty and synced, so a retry does not mistake a missing file for a pre-journal install.
pub(crate) fn clear_file(path: &Path) -> Result<(), String> {
    let f = fs::OpenOptions::new().write(true).truncate(true).open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.sync_all().map_err(|e| format!("{}: {e}", path.display()))
}

/// Deletes the journal file (and its parent directory when empty) only after uninstall cleanup finished cleanly.
pub(crate) fn remove_if_clean(path: &Path, clean: bool) -> Result<(), String> {
    if !clean {
        return Ok(());
    }
    if let Err(e) = fs::remove_file(path) && e.kind() != std::io::ErrorKind::NotFound {
        return Err(format!("{}: {e}", path.display()));
    }
    if let Some(dir) = path.parent() {
        if let Err(e) = fs::remove_dir(dir)
            && !matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty)
        {
            return Err(format!("{}: {e}", dir.display()));
        }
    }
    Ok(())
}

/// Puts everything back, newest first. Nothing is taken out of the journal here, so a retry can finish.
pub(crate) fn play_back_with(path: &Path, mut restore_entry: impl FnMut(&Entry) -> Result<(), String>) -> Result<(), String> {
    let errs: Vec<String> = entries_at(path)?.iter().rev().filter_map(|e| restore_entry(e).err()).collect();
    if !errs.is_empty() {
        return Err(errs.join("; "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    const SB_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Search";
    const SH_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\SearchHost.exe";

    fn temp_journal(content: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("winrust-install-journal-{}-{id}.txt", std::process::id()));
        fs::write(&path, content).unwrap();
        path
    }

    fn reg(key: &str, name: &str, old: Option<(&str, &str)>) -> Entry {
        Entry::Reg { key: key.into(), name: name.into(), old: old.map(|(t, d)| (t.into(), d.into())) }
    }

    #[test]
    fn restore_old_none_soft_warns_for_searchbox_when_ucpd_blocks_delete() {
        let entry = reg(SB_KEY, "SearchboxTaskbarMode", None);
        let mut warnings = Vec::new();
        let res = restore_with(
            &entry,
            |_, _| unreachable!(),
            |prog, args| {
                assert_eq!(prog, "reg");
                assert_eq!(args, ["delete", SB_KEY, "/v", "SearchboxTaskbarMode", "/f"]);
                Err("reg delete: Access is denied. (os error 5)".into())
            },
            |_, _| Ok(Some(("REG_DWORD".into(), "0".into()))),
            |what, r| warnings.push((what.to_string(), r)),
        );
        assert_eq!(res, Ok(()));
        assert_eq!(warnings, vec![("SearchboxTaskbarMode".into(), Err("reg delete: Access is denied. (os error 5)".into()))]);

        // Also soft-warns when reg_get itself fails to confirm absence, and matches case-insensitively on os error 5.
        let mut warnings = Vec::new();
        let res = restore_with(
            &reg(SB_KEY, "searchboxtaskbarmode", None),
            |_, _| unreachable!(),
            |_, _| Err("reg delete: Access is denied. (os error 5)".into()),
            |_, _| Err("read denied".into()),
            |what, r| warnings.push((what.to_string(), r)),
        );
        assert_eq!(res, Ok(()));
        assert_eq!(warnings, vec![("searchboxtaskbarmode".into(), Err("reg delete: Access is denied. (os error 5)".into()))]);
    }

    #[test]
    fn restore_old_none_succeeds_silently_when_value_is_already_absent() {
        let mut warnings = Vec::new();
        for name in ["SearchboxTaskbarMode", "Debugger"] {
            let entry = reg(SB_KEY, name, None);
            let res = restore_with(
                &entry,
                |_, _| unreachable!(),
                |_, _| Err("not found".into()),
                |_, _| Ok(None),
                |what, r| warnings.push((what.to_string(), r)),
            );
            assert_eq!(res, Ok(()));
        }
        assert!(warnings.is_empty());
    }

    #[test]
    fn restore_old_none_returns_error_for_other_registry_values() {
        let entry = reg(SH_KEY, "Debugger", None);
        let mut warnings = Vec::new();
        let res = restore_with(
            &entry,
            |_, _| unreachable!(),
            |_, _| Err("access denied".into()),
            |_, _| Ok(Some(("REG_SZ".into(), "cmd.exe /c exit".into()))),
            |what, r| warnings.push((what.to_string(), r)),
        );
        assert_eq!(res, Err("access denied".into()));
        assert!(warnings.is_empty());

        let res = restore_with(
            &entry,
            |_, _| unreachable!(),
            |_, _| Err("access denied".into()),
            |_, _| Err("query failed".into()),
            |what, r| warnings.push((what.to_string(), r)),
        );
        assert_eq!(res, Err("access denied".into()));
        assert!(warnings.is_empty());
    }

    #[test]
    fn restore_old_some_soft_warns_only_for_searchbox() {
        let mut warnings = Vec::new();
        let res = restore_with(
            &reg(SB_KEY, "SearchboxTaskbarMode", Some(("REG_DWORD", "2"))),
            |_, _| unreachable!(),
            |prog, args| {
                assert_eq!(prog, "reg");
                assert_eq!(args, ["add", SB_KEY, "/v", "SearchboxTaskbarMode", "/t", "REG_DWORD", "/d", "2", "/f"]);
                Err("reg add: Access is denied. (os error 5)".into())
            },
            |_, _| panic!("reg_get must not run on old: Some"),
            |what, r| warnings.push((what.to_string(), r)),
        );
        assert_eq!(res, Ok(()));
        assert_eq!(warnings, vec![("SearchboxTaskbarMode".into(), Err("reg add: Access is denied. (os error 5)".into()))]);

        let mut warnings = Vec::new();
        let res = restore_with(
            &reg(SH_KEY, "Debugger", Some(("REG_SZ", "old.exe"))),
            |_, _| unreachable!(),
            |_, _| Err("reg add: Access is denied. (os error 5)".into()),
            |_, _| panic!("reg_get must not run on old: Some"),
            |what, r| warnings.push((what.to_string(), r)),
        );
        assert_eq!(res, Err("reg add: Access is denied. (os error 5)".into()));
        assert!(warnings.is_empty());
    }

    fn restore_mode(entry: &Entry, result: Result<(), u32>) -> Result<(), String> {
        restore_with(
            entry,
            |name, mode| {
                assert_eq!((name, mode), ("WSearch", "delayed-auto"));
                result
            },
            |_, _| unreachable!(),
            |_, _| unreachable!(),
            |_, _| unreachable!(),
        )
    }

    #[test]
    fn failed_service_restore_preserves_the_original_mode_for_retry() {
        let original = "svc|WSearch|delayed-auto\n";
        let path = temp_journal(original);
        let give_back = |result| play_back_with(&path, |entry| restore_mode(entry, result)).and_then(|_| clear_file(&path));
        // Access denied, RPC unavailable and marked for deletion are all retryable.
        for rc in [5, 1722, 1072] {
            let err = give_back(Err(rc)).unwrap_err();
            assert!(err.contains("WSearch") && err.contains(&format!("os error {rc}")), "{err}");
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
        give_back(Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn missing_service_needs_no_restore() {
        let entry = Entry::Svc { name: "WSearch".into(), mode: "delayed-auto".into() };
        assert_eq!(restore_mode(&entry, Err(1060)), Ok(()));
    }

    #[test]
    fn record_and_apply_truncates_newly_appended_line_when_op_fails() {
        let path = temp_journal("");
        let entry = reg(SB_KEY, "SearchboxTaskbarMode", None);
        let err = record_and_apply(&path, entry, || {
            assert_eq!(fs::read_to_string(&path).unwrap(), format!("reg|{SB_KEY}|SearchboxTaskbarMode|-\n"));
            Err("ERROR: Access is denied.".into())
        });
        assert_eq!(err, Err("ERROR: Access is denied.".into()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn record_and_apply_keeps_prior_entries_when_new_entry_op_fails() {
        let first = format!("svc|WSearch|delayed-auto\nreg|{SH_KEY}|Debugger|-\n");
        let path = temp_journal(&first);
        let err = record_and_apply(&path, reg(SB_KEY, "SearchboxTaskbarMode", None), || {
            assert_eq!(fs::read_to_string(&path).unwrap(), format!("{first}reg|{SB_KEY}|SearchboxTaskbarMode|-\n"));
            Err("denied".into())
        });
        assert_eq!(err, Err("denied".into()));
        assert_eq!(fs::read_to_string(&path).unwrap(), first);

        // A later successful write appends cleanly after the preserved entries.
        record_and_apply(&path, reg(SB_KEY, "SearchboxTaskbarMode", Some(("REG_DWORD", "2"))), || Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{first}reg|{SB_KEY}|SearchboxTaskbarMode|REG_DWORD|2\n")
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn record_and_apply_never_deletes_preexisting_entry_when_op_fails() {
        let initial = format!("svc|WSearch|delayed-auto\nreg|{SB_KEY}|SearchboxTaskbarMode|REG_DWORD|2\n");
        let path = temp_journal(&initial);

        // Same registry value (even different casing and new old-value) must not append or truncate on failure.
        let err = record_and_apply(&path, reg(&SB_KEY.to_lowercase(), "searchboxtaskbarmode", None), || {
            assert_eq!(fs::read_to_string(&path).unwrap(), initial);
            Err("denied".into())
        });
        assert_eq!(err, Err("denied".into()));
        assert_eq!(fs::read_to_string(&path).unwrap(), initial);

        // Same service (case-insensitive) must also remain intact on failure.
        let err = record_and_apply(&path, Entry::Svc { name: "wsearch".into(), mode: "disabled".into() }, || {
            Err("sc failed".into())
        });
        assert_eq!(err, Err("sc failed".into()));
        assert_eq!(fs::read_to_string(&path).unwrap(), initial);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn record_and_apply_rejects_unserializable_and_corrupt_journal_before_op() {
        let path = temp_journal("");
        let err = record_and_apply(&path, reg(SH_KEY, "Bad", Some(("REG_BINARY", "00ff"))), || {
            panic!("op must not run when entry cannot be serialized");
        });
        assert!(err.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
        let _ = fs::remove_file(path);

        let corrupt = temp_journal("garbage\n");
        let err = record_and_apply(&corrupt, reg(SH_KEY, "Debugger", None), || {
            panic!("op must not run when journal is corrupt");
        });
        assert!(err.is_err());
        assert_eq!(fs::read_to_string(&corrupt).unwrap(), "garbage\n");
        let _ = fs::remove_file(corrupt);
    }

    #[test]
    fn play_back_runs_newest_first_and_completes_when_searchbox_old_none_soft_warns() {
        let content = format!(
            "svc|WSearch|delayed-auto\nreg|{SH_KEY}|Debugger|-\nreg|{SB_KEY}|SearchboxTaskbarMode|-\n"
        );
        let path = temp_journal(&content);
        let mut order = Vec::new();
        let mut warnings = Vec::new();
        play_back_with(&path, |entry| {
            order.push(entry.clone());
            restore_with(
                entry,
                |_, _| Ok(()),
                |prog, args| {
                    if prog == "reg" && args.contains(&"SearchboxTaskbarMode") {
                        Err("reg delete: Access is denied. (os error 5)".into())
                    } else {
                        Ok(())
                    }
                },
                |_, _| Ok(Some(("REG_DWORD".into(), "0".into()))),
                |what, r| warnings.push((what.to_string(), r)),
            )
        })
        .unwrap();
        assert_eq!(order, vec![
            reg(SB_KEY, "SearchboxTaskbarMode", None),
            reg(SH_KEY, "Debugger", None),
            Entry::Svc { name: "WSearch".into(), mode: "delayed-auto".into() },
        ]);
        assert_eq!(warnings, vec![("SearchboxTaskbarMode".into(), Err("reg delete: Access is denied. (os error 5)".into()))]);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn interrupted_uninstall_keeps_empty_journal_so_retry_never_replays_legacy_defaults() {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!("winrust-uninstall-retry-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&root);
        let jdir = root.join("journal");
        let jpath = jdir.join("rust-search.txt");
        let exe = root.join("rs.exe");
        fs::create_dir_all(&root).unwrap();
        fs::write(&exe, b"placeholder").unwrap();

        open_at(&jpath, || vec![Entry::Svc { name: "WSearch".into(), mode: "disabled".into() }]).unwrap();
        let mut restored = Vec::new();
        play_back_with(&jpath, |e| {
            restored.push(e.clone());
            Ok(())
        }).unwrap();
        clear_file(&jpath).unwrap();
        assert_eq!(restored, vec![Entry::Svc { name: "WSearch".into(), mode: "disabled".into() }]);

        // Interrupted before rs.exe was deleted: the empty journal stays on disk.
        remove_if_clean(&jpath, !exe.is_file()).unwrap();
        assert!(jpath.is_file());
        assert_eq!(fs::read_to_string(&jpath).unwrap(), "");

        // Retry opens the empty journal without invoking legacy() or replaying defaults.
        open_at(&jpath, || panic!("legacy defaults must not be synthesized after restore")).unwrap();
        let mut retry = Vec::new();
        play_back_with(&jpath, |e| {
            retry.push(e.clone());
            Ok(())
        }).unwrap();
        assert!(retry.is_empty());

        // Failed uninstall step keeps the empty journal even if rs.exe is already gone.
        fs::remove_file(&exe).unwrap();
        remove_if_clean(&jpath, false).unwrap();
        assert!(jpath.is_file());

        // Clean finish removes the empty journal and its empty directory.
        remove_if_clean(&jpath, !exe.is_file()).unwrap();
        assert!(!jpath.exists());
        assert!(!jdir.exists());
        // Repeating on an already-removed journal is a no-op.
        remove_if_clean(&jpath, true).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ucpd_soft_matches_exact_values_and_full_segments_only_on_access_denied() {
        const ADV_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
        const UC_KEY: &str = r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice";
        const UCL_KEY: &str = r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoiceLatest\ProgId";

        // Exact protected entries soften on ERROR_ACCESS_DENIED (locale-independent `(os error 5)`).
        for (key, name, err) in [
            (ADV_KEY, "TaskbarDa", "reg add: Acceso denegado. (os error 5)"),
            (ADV_KEY, "taskbarda", "reg add: Отказано в доступе. (os error 5)"),
            (UC_KEY, "ProgId", "reg add: Access is denied. (os error 5)"),
            (UCL_KEY, "ProgId", "reg delete: Access is denied. (os error 5)"),
            (r"HKCU\Software\Classes\.pdf\userchoice", "Hash", "reg add: Zugriffsverletzung (os error 5)"),
        ] {
            let mut warnings = Vec::new();
            let res = restore_with(
                &reg(key, name, Some(("REG_SZ", "EdgeHTM"))),
                |_, _| unreachable!(),
                |_, _| Err(err.into()),
                |_, _| panic!("reg_get must not run on old: Some"),
                |what, r| warnings.push((what.to_string(), r)),
            );
            assert_eq!(res, Ok(()), "expected soft-warn for {key}\\{name}");
            assert_eq!(warnings, vec![(name.into(), Err(err.into()))]);
        }

        // Non-access-denied errors remain hard errors even on UCPD entries.
        for (key, name) in [(SB_KEY, "SearchboxTaskbarMode"), (ADV_KEY, "TaskbarDa"), (UC_KEY, "ProgId")] {
            let mut warnings = Vec::new();
            let err = "reg add: sharing violation (os error 32)";
            let res = restore_with(
                &reg(key, name, Some(("REG_DWORD", "1"))),
                |_, _| unreachable!(),
                |_, _| Err(err.into()),
                |_, _| panic!("reg_get must not run on old: Some"),
                |what, r| warnings.push((what.to_string(), r)),
            );
            assert_eq!(res, Err(err.into()), "non-access-denied must stay hard for {key}\\{name}");
            assert!(warnings.is_empty());
        }

        // Prefix/suffix lookalikes are NOT matched (closed full-segment set only).
        for (key, name) in [
            (r"HKCU\Software\Test\MyUserChoice", "ProgId"),
            (r"HKCU\Software\Test\UserChoiceFoo", "ProgId"),
            (r"HKCU\Software\Test\UserChoiceLatestExtra", "ProgId"),
            (ADV_KEY, "UserChoice"),
            (ADV_KEY, "UserChoiceFoo"),
            (ADV_KEY, "MyUserChoice"),
            (ADV_KEY, "TaskbarDaExtra"),
        ] {
            let mut warnings = Vec::new();
            let err = "reg add: Access is denied. (os error 5)";
            let res = restore_with(
                &reg(key, name, Some(("REG_SZ", "val"))),
                |_, _| unreachable!(),
                |_, _| Err(err.into()),
                |_, _| panic!("reg_get must not run on old: Some"),
                |what, r| warnings.push((what.to_string(), r)),
            );
            assert_eq!(res, Err(err.into()), "lookalike {key}\\{name} must stay hard");
            assert!(warnings.is_empty());
        }
    }

    #[test]
    fn ucpd_journal_coherence_forward_fail_not_recorded_and_rollback_continues() {
        const ADV_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
        const UC_KEY: &str = r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice";

        // Forward direction: a UCPD write that fails with ERROR_ACCESS_DENIED is truncated out of the journal,
        // so a later rollback never tries to restore an unapplied change.
        let path = temp_journal("");
        record_and_apply(&path, Entry::Svc { name: "WSearch".into(), mode: "delayed-auto".into() }, || Ok(())).unwrap();
        let err = record_and_apply(&path, reg(ADV_KEY, "TaskbarDa", Some(("REG_DWORD", "1"))), || {
            Err("reg add: Access is denied. (os error 5)".into())
        });
        assert!(err.is_err());
        assert_eq!(entries_at(&path).unwrap(), vec![Entry::Svc { name: "WSearch".into(), mode: "delayed-auto".into() }]);
        let _ = fs::remove_file(path);

        // Rollback direction: when old: Some hits UCPD ERROR_ACCESS_DENIED, it soft-warns and playback finishes remaining entries.
        let content = format!(
            "svc|WSearch|delayed-auto\nreg|{UC_KEY}|ProgId|REG_SZ|MSEdgeHTM\nreg|{ADV_KEY}|TaskbarDa|REG_DWORD|1\n"
        );
        let path = temp_journal(&content);
        let mut order = Vec::new();
        let mut warnings = Vec::new();
        play_back_with(&path, |entry| {
            order.push(entry.clone());
            restore_with(
                entry,
                |_, _| Ok(()),
                |prog, args| {
                    if prog == "reg" && (args.contains(&"TaskbarDa") || args.contains(&UC_KEY)) {
                        Err("reg add: Access is denied. (os error 5)".into())
                    } else {
                        Ok(())
                    }
                },
                |_, _| Ok(None),
                |what, r| warnings.push((what.to_string(), r)),
            )
        })
        .unwrap();
        assert_eq!(order, vec![
            reg(ADV_KEY, "TaskbarDa", Some(("REG_DWORD", "1"))),
            reg(UC_KEY, "ProgId", Some(("REG_SZ", "MSEdgeHTM"))),
            Entry::Svc { name: "WSearch".into(), mode: "delayed-auto".into() },
        ]);
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0].0, "TaskbarDa");
        assert_eq!(warnings[1].0, "ProgId");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn feeds_and_widgets_hklm_policies_delete_when_absent_and_restore_when_present() {
        let policies = [
            (r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Feeds", "EnableFeeds"),
            (r"HKLM\SOFTWARE\Policies\Microsoft\Dsh", "AllowNewsAndInterests"),
        ];
        for (key, name) in policies {
            // Absent beforehand (old: None): playback MUST delete the value, never write `1`.
            let path = temp_journal("");
            record_and_apply(&path, reg(key, name, None), || Ok(())).unwrap();
            let mut cmds = Vec::new();
            play_back_with(&path, |entry| {
                restore_with(
                    entry,
                    |_, _| panic!("set_start must not run on Entry::Reg"),
                    |prog, args| {
                        cmds.push((prog.to_string(), args.iter().map(|s| s.to_string()).collect::<Vec<_>>()));
                        Ok(())
                    },
                    |_, _| Ok(None),
                    |what, r| panic!("unexpected soft warning {what}: {r:?}"),
                )
            })
            .unwrap();
            assert_eq!(cmds, vec![("reg".into(), vec!["delete".into(), key.into(), "/v".into(), name.into(), "/f".into()])]);
            let _ = fs::remove_file(path);

            // Present beforehand (old: Some("REG_DWORD", "1")): playback restores the original DWORD.
            let path = temp_journal("");
            record_and_apply(&path, reg(key, name, Some(("REG_DWORD", "1"))), || Ok(())).unwrap();
            let mut cmds = Vec::new();
            play_back_with(&path, |entry| {
                restore_with(
                    entry,
                    |_, _| panic!("set_start must not run on Entry::Reg"),
                    |prog, args| {
                        cmds.push((prog.to_string(), args.iter().map(|s| s.to_string()).collect::<Vec<_>>()));
                        Ok(())
                    },
                    |_, _| panic!("reg_get must not run on old: Some"),
                    |what, r| panic!("unexpected soft warning {what}: {r:?}"),
                )
            })
            .unwrap();
            assert_eq!(cmds, vec![("reg".into(), vec!["add".into(), key.into(), "/v".into(), name.into(), "/t".into(), "REG_DWORD".into(), "/d".into(), "1".into(), "/f".into()])]);
            let _ = fs::remove_file(path);
        }
    }
}
