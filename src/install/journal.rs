//! A plugin's change journal on disk (format and tests: common/src/journal.rs, file ops and playback tests: journal/ops.rs).
//! Lives in Program Files (admin-only): the elevated uninstall replays it, so a file a user could plant or edit would be a way to write any HKLM value.
use crate::*;
pub(crate) use i18n::journal::{Entry, svc_mode};

mod ops;

pub(crate) struct Journal(PathBuf);

pub(crate) fn svc_key(name: &str) -> String {
    format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{name}")
}

/// A value as the journal stores it: (type, data), DWORD data in decimal. None = no such value.
/// Err = the value may be there but could not be read: taken for absent, uninstall would delete it.
pub(crate) fn reg_get(key: &str, name: &str) -> Result<Option<(String, String)>, String> {
    i18n::reg::query_typed(key, name).map_err(|rc| format!("reg query {key} /v {name}: {}", std::io::Error::from_raw_os_error(rc as i32)))
}

impl Journal {
    /// Opens `plugin`'s journal. A missing one starts with `legacy()`: what a launcher from before the journal changed.
    pub(crate) fn open(plugin: &str, legacy: impl FnOnce() -> Vec<Entry>) -> Result<Journal, String> {
        let j = Journal(program_files().join(r"WinRust\journal").join(format!("{plugin}.txt")));
        ops::open_at(&j.0, legacy)?;
        Ok(j)
    }

    pub(crate) fn set_reg(&self, key: &str, name: &str, ty: &str, data: &str) -> Result<(), String> {
        let entry = Entry::Reg { key: key.into(), name: name.into(), old: reg_get(key, name)? };
        ops::record_and_apply(&self.0, entry, || reg_add_typed(key, name, ty, data))
    }

    /// Removes a value, recording what was there (ours from an earlier install, or another program's):
    /// uninstall puts it back, like with every other journaled write.
    pub(crate) fn del_reg(&self, key: &str, name: &str) -> Result<(), String> {
        let entry = Entry::Reg { key: key.into(), name: name.into(), old: reg_get(key, name)? };
        ops::record_and_apply(&self.0, entry, || reg_del_val(key, name))
    }

    pub(crate) fn set_svc(&self, name: &str, mode: &str) -> Result<(), String> {
        let k = svc_key(name);
        let old = svc_mode(reg_dword(&k, "Start"), reg_dword(&k, "DelayedAutostart")).ok_or(tf!("служба {name}: неизвестный тип запуска", "service {name}: unknown start type", ar: "الخدمة {name}: نوع بدء غير معروف", ja: "サービス {name}: 開始の種類が不明です", pt: "serviço {name}: tipo de início desconhecido", zh: "服务 {name}：未知的启动类型", es: "servicio {name}: tipo de inicio desconocido", de: "Dienst {name}: unbekannter Starttyp", fr: "service {name} : type de démarrage inconnu", tr: "servis {name}: bilinemeyen başlangıç tipi", tw: "服務 {name}：未知的啟動類型", uk: "служба {name}: невідомий тип запуску", pl: "usługa {name}: nieznany typ uruchamiania"))?;
        ops::record_and_apply(&self.0, Entry::Svc { name: name.into(), mode: old.into() }, || svc_config_start(name, mode))
    }

    /// Puts everything back while the plugin stays installed. The journal stays too, empty: a missing one would be taken
    /// for an install by a launcher from before the journal and be filled with Windows' defaults (`open`).
    pub(crate) fn give_back(&self) -> Result<(), String> {
        ops::play_back_with(&self.0, restore)?;
        ops::clear_file(&self.0)
    }

    /// Removes the journal file (and empty parent dir) only when uninstall cleanup succeeded and the binary is gone.
    pub(crate) fn finish_if(&self, clean: bool) {
        soft("journal", ops::remove_if_clean(&self.0, clean));
    }
}

fn restore(e: &Entry) -> Result<(), String> {
    ops::restore_with(
        e,
        i18n::svc::set_start_err,
        |prog, args| match (prog, args) {
            ("reg", ["delete", key, "/v", name, "/f"]) => reg_del_val(key, name),
            ("reg", ["add", key, "/v", name, "/t", ty, "/d", d, "/f"]) => reg_add_typed(key, name, ty, d),
            _ => run(prog, args),
        },
        reg_get,
        soft,
    )
}
