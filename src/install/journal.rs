//! A plugin's change journal on disk (format and tests: common/src/journal.rs). Lives in Program Files (admin-only): the elevated
//! uninstall replays it, so a file a user could plant or edit would be a way to write any HKLM value.
use crate::*;
pub(crate) use i18n::journal::{Entry, svc_mode};

pub(crate) struct Journal(PathBuf);

pub(crate) fn svc_key(name: &str) -> String {
    format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{name}")
}

/// A value as the journal stores it: (type, data), DWORD data in decimal. None = no such value.
/// Err = the value may be there but could not be read: taken for absent, uninstall would delete it.
pub(crate) fn reg_get(key: &str, name: &str) -> Result<Option<(String, String)>, String> {
    let path = i18n::reg::user_path(key);
    match i18n::reg::get_typed(&path, name) {
        Some(v) => Ok(Some(v)),
        // the value exists (raw read sees it) but the type or text cannot be decoded: never take it for absent
        None if i18n::reg::exists(&path, Some(name)) => Err(format!("the value cannot be read: {key}\\{name}")),
        None => Ok(None),
    }
}

impl Journal {
    /// Opens `plugin`'s journal. A missing one starts with `legacy()`: what a launcher from before the journal changed.
    pub(crate) fn open(plugin: &str, legacy: impl FnOnce() -> Vec<Entry>) -> Result<Journal, String> {
        let j = Journal(program_files().join(r"WinRust\journal").join(format!("{plugin}.txt")));
        match fs::metadata(&j.0) {
            Ok(_) => {
                j.entries()?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir_all(j.0.parent().unwrap()).map_err(|e| e.to_string())?;
                let text: String = legacy().iter().filter_map(Entry::line).map(|l| l + "\n").collect();
                let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&j.0)
                    .map_err(|e| format!("{}: {e}", j.0.display()))?;
                f.write_all(text.as_bytes()).and_then(|_| f.sync_all())
                    .map_err(|e| format!("{}: {e}", j.0.display()))?;
            }
            Err(e) => return Err(format!("{}: {e}", j.0.display())),
        }
        Ok(j)
    }

    fn entries(&self) -> Result<Vec<Entry>, String> {
        let path = self.0.display();
        let text = fs::read_to_string(&self.0).map_err(|e| format!("{path}: {e}"))?;
        i18n::journal::parse_all(&text)
            .map_err(|line| tf!("{path}: повреждена строка журнала {line}", "{path}: invalid journal record on line {line}", ja: "{path}: {line} 行目のジャーナル レコードが無効です", pt: "{path}: registro de diário inválido na linha {line}", zh: "{path}：第 {line} 行的日志记录无效", es: "{path}: registro del diario no válido en la línea {line}", de: "{path}: ungültiger Journaleintrag in Zeile {line}", fr: "{path} : enregistrement de journal invalide à la ligne {line}", tr: "{path}: {line} satırında geçersiz günlük kaydı", tw: "{path}：第 {line} 行的異動日誌記錄無效", uk: "{path}: пошкоджений рядок журналу {line}"))
    }

    /// Writes `e` down before the change it describes; a value already in the journal keeps its original.
    fn record(&self, e: Entry) -> Result<(), String> {
        if self.entries()?.iter().any(|x| x.same(&e)) {
            return Ok(());
        }
        let line = e.line().ok_or(tf!("не могу сохранить старое значение: {e:?}", "cannot save the old value: {e:?}", ja: "古い値を保存できません: {e:?}", pt: "não foi possível salvar o valor antigo: {e:?}", zh: "无法保存旧值：{e:?}", es: "no se puede guardar el valor anterior: {e:?}", de: "Der alte Wert kann nicht gespeichert werden: {e:?}", fr: "impossible d’enregistrer l’ancienne valeur : {e:?}", tr: "Eski değer kaydedilemiyor: {e:?}", tw: "無法儲存舊值：{e:?}", uk: "не вдалося зберегти старе значення: {e:?}"))?;
        let mut f = fs::OpenOptions::new().append(true).open(&self.0).map_err(|e| format!("{}: {e}", self.0.display()))?;
        writeln!(f, "{line}").and_then(|_| f.sync_all()).map_err(|e| format!("{}: {e}", self.0.display()))
    }

    pub(crate) fn set_reg(&self, key: &str, name: &str, ty: &str, data: &str) -> Result<(), String> {
        self.record(Entry::Reg { key: key.into(), name: name.into(), old: reg_get(key, name)? })?;
        i18n::reg::set_typed(&i18n::reg::user_path(key), name, ty, data)
}

    pub(crate) fn set_svc(&self, name: &str, mode: &str) -> Result<(), String> {
        let old = i18n::svc::start_mode(name).ok_or(tf!("служба {name}: неизвестный тип запуска", "service {name}: unknown start type", ja: "サービス {name}: 開始の種類が不明です", pt: "serviço {name}: tipo de início desconhecido", zh: "服务 {name}：未知的启动类型", es: "servicio {name}: tipo de inicio desconocido", de: "Dienst {name}: unbekannter Starttyp", fr: "service {name} : type de démarrage inconnu", tr: "servis {name}: bilinemeyen başlangıç tipi", tw: "服務 {name}：未知的啟動類型", uk: "служба {name}: невідомий тип запуску"))?;
        self.record(Entry::Svc { name: name.into(), mode: old.into() })?;
        if i18n::svc::set_start(name, mode) {
            Ok(())
        } else {
            Err(tf!("служба {name}: не удалось установить режим {mode}", "service {name}: could not set start mode {mode}", ja: "サービス {name}: 開始モード {mode} を設定できませんでした", pt: "serviço {name}: não foi possível definir o modo {mode}", zh: "服务 {name}：无法设置启动模式 {mode}"))
        }
    }

    /// Puts everything back, newest first. Nothing is taken out of the journal here, so a retry can finish.
    fn play_back(&self) -> Result<(), String> {
        let errs: Vec<String> = self.entries()?.iter().rev().filter_map(|e| restore(e).err()).collect();
        if !errs.is_empty() {
            return Err(errs.join("; "));
        }
        Ok(())
    }

    /// Puts everything back while the plugin stays installed. The journal stays too, empty: a missing one would be taken
    /// for an install by a launcher from before the journal and be filled with Windows' defaults (`open`).
    pub(crate) fn give_back(&self) -> Result<(), String> {
        self.play_back()?;
        fs::write(&self.0, "").map_err(|e| format!("{}: {e}", self.0.display()))
    }

    /// Puts everything back for an uninstall. The journal is deleted only when every entry was restored.
    pub(crate) fn undo(&self) -> Result<(), String> {
        self.play_back()?;
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_dir(self.0.parent().unwrap()); // only when empty
        Ok(())
    }
}

fn restore(e: &Entry) -> Result<(), String> {
    match e {
        // the change itself may have failed: a value that is not there is already restored
        // the delete itself may have failed for another reason: the value truly gone is success
        Entry::Reg { key, name, old: None } => reg_del_val(key, name).or_else(|e| if matches!(reg_get(key, name), Ok(None)) { Ok(()) } else { Err(e) }),
        Entry::Reg { key, name, old: Some((ty, d)) } => i18n::reg::set_typed(&i18n::reg::user_path(key), name, ty, d).or_else(|e| {
            // UCPD denies this cosmetic value: never block uninstall (#299)
            if name != "SearchboxTaskbarMode" { return Err(e); }
            soft(name, Err(e));
            Ok(())
        }),
        // stripped builds may have lost the service since: nothing to restore
        Entry::Svc { name, mode } => {
            if i18n::svc::set_start(name, mode) || !i18n::svc::exists(name) {
                Ok(())
            } else {
                Err(tf!("служба {name}: не удалось восстановить режим {mode}", "service {name}: could not restore start mode {mode}", ja: "サービス {name}: 開始モード {mode} を復元できませんでした", pt: "serviço {name}: não foi possível restaurar o modo {mode}", zh: "服务 {name}：无法恢复启动模式 {mode}"))
            }
        }
    }
}
