use super::*;

// The original DWORDs are saved in the installer's HKLM state key before changing them.
const RX_SVCS: [(&str, u32); 5] = [("PcaSvc", 4), ("InventorySvc", 4), ("lfsvc", 4), ("cbdhsvc", 4), ("DoSvc", 3)];
const SPLIT_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control";
const SPLIT_VALUE: &str = "SvcHostSplitThresholdInKB";

pub(super) fn trim_subkey(key: &str) -> Vec<u16> {
    wide(key.strip_prefix(r"HKLM\").expect("service settings live under HKLM"))
}

pub(super) fn trim_registry_error(key: &str, name: &str, code: u32) -> String {
    format!(r"{key}\{name}: {}", std::io::Error::from_raw_os_error(code as i32))
}

pub(super) fn trim_read((key, name): Dword<'_>) -> Result<Option<u32>, String> {
    let subkey = trim_subkey(key);
    let value_name = wide(name);
    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    let code = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), value_name.as_ptr(), RRF_RT_REG_DWORD,
            null_mut(), (&mut value as *mut u32).cast(), &mut len)
    };
    match code {
        ERROR_SUCCESS if len == size_of::<u32>() as u32 => Ok(Some(value)),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        ERROR_SUCCESS => Err(trim_registry_error(key, name, ERROR_INVALID_DATA)),
        _ => Err(trim_registry_error(key, name, code)),
    }
}

pub(super) fn trim_write((key, name): Dword<'_>, value: u32) -> Result<(), String> {
    let subkey = trim_subkey(key);
    let value_name = wide(name);
    let mut handle = null_mut();
    // Open an existing key so a removed service is not recreated during uninstall.
    let code = unsafe {
        RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_QUERY_VALUE | KEY_SET_VALUE, &mut handle)
    };
    if code != ERROR_SUCCESS {
        return Err(trim_registry_error(key, name, code));
    }
    let bytes = value.to_le_bytes();
    let mut code = unsafe { RegSetValueExW(handle, value_name.as_ptr(), 0, REG_DWORD, bytes.as_ptr(), bytes.len() as u32) };
    if code == ERROR_SUCCESS && key == RX_STATE {
        // The backup and the service setting are in different hives. Persist the backup first.
        code = unsafe { RegFlushKey(handle) };
    }
    unsafe { RegCloseKey(handle) };
    if code != ERROR_SUCCESS {
        return Err(trim_registry_error(key, name, code));
    }
    if trim_read((key, name))? != Some(value) {
        return Err(tf!("{key}: не удалось подтвердить запись {name}", "{key}: could not verify the write to {name}", ja: "{key}: {name} への書き込みを確認できませんでした", pt: "{key}: não foi possível verificar a gravação em {name}", zh: "{key}：无法确认对 {name} 的写入", es: "{key}: no se pudo verificar la escritura en {name}", de: "{key}: Schreibvorgang auf {name} konnte nicht überprüft werden", fr: "{key} : impossible de vérifier l’écriture de {name}", tr: "{key}: yazma işlemi tamamlanamadı {name}", tw: "{key}：無法驗證寫入至 {name} 的結果", uk: "{key}: не вдалося підтвердити запис {name}"));
    }
    Ok(())
}

fn saved_service_state(name: &str) -> Result<Option<ServiceState>, String> {
    let Some(value) = trim_read((RX_STATE, &format!("{name}State")))? else { return Ok(None) };
    ServiceState::from_status(value).map(Some).ok_or_else(|| tf!("{name}: неверное сохранённое состояние {value}",
        "{name}: invalid saved service state {value}", es: "{name}: estado guardado del servicio no válido {value}", de: "{name}: ungültiger gespeicherter Dienstzustand {value}", fr: "{name} : état de service enregistré invalide {value}", tr: "{name}: geçersiz kayıtlı hizmet durumu {value}", tw: "{name}：已儲存的服務狀態 {value} 無效", uk: "{name}: неприпустимий збережений стан {value}"))
}

fn write_service_start(name: &str, start: u32) -> Result<(), String> {
    change_start(name, start)?;
    if trim_read((&svc_key(name), "Start"))? != Some(start) {
        return Err(tf!("{name}: не удалось подтвердить тип запуска", "{name}: could not verify the startup mode", es: "{name}: no se pudo comprobar el tipo de inicio", de: "{name}: Starttyp konnte nicht überprüft werden", fr: "{name} : impossible de vérifier le mode de démarrage", tr: "{name}: başlangıç modu doğrulanamadı", tw: "{name}：無法驗證啟動模式", uk: "{name}: не вдалося підтвердити тип запуску"));
    }
    Ok(())
}

fn apply_service_setting(name: &str, start: u32) -> Result<(), String> {
    let key = svc_key(name);
    let changed = backup_and_set((&key, "Start"), (RX_STATE, name), start, trim_read, |address, value| {
        if address.0 == RX_STATE {
            return trim_write(address, value);
        }
        if saved_service_state(name)?.is_none() {
            let original = current_state(name)?;
            trim_write((RX_STATE, &format!("{name}State")), original as u32)?;
        }
        write_service_start(name, value)
    })?;
    if changed && start == 4 {
        ensure_state(name, ServiceState::Stopped)?;
    }
    Ok(())
}

fn restore_service_setting(name: &str) -> Result<bool, String> {
    let Some(start) = trim_read((RX_STATE, name))? else { return Ok(false) };
    let key = svc_key(name);
    let Some(state) = saved_service_state(name)? else {
        return restore((&key, "Start"), (RX_STATE, name), trim_read, trim_write);
    };
    let needs_temporary_enable = || {
        if trim_read((&key, "Start"))? == Some(4) {
            return is_stopped(name);
        }
        Ok(false)
    };
    restore_start_and_state(start, state, needs_temporary_enable, |start| {
        if trim_read((&key, "Start"))? != Some(start) {
            write_service_start(name, start)?;
        }
        Ok(())
    }, |state| ensure_state(name, state))?;
    Ok(true)
}

/// Still restored on uninstall (older versions turned them off), never turned off any more: cbdhsvc is the clipboard history
/// (Win+V), PcaSvc the compatibility assistant older games lean on (#102), lfsvc the location Windows 11 24H2 needs to list
/// Wi-Fi networks (#279).
const NO_LONGER_TRIMMED: [&str; 3] = ["cbdhsvc", "PcaSvc", "lfsvc"];

/// An update gives back what an older version turned off.
pub(super) fn give_back_services() {
    for name in NO_LONGER_TRIMMED {
        soft(name, restore_service_setting(name).map(|_| ()));
    }
}

pub(super) fn apply_service_trim() {
    for (name, start) in RX_SVCS.into_iter().filter(|(name, _)| !NO_LONGER_TRIMMED.contains(name)) {
        soft(name, apply_service_setting(name, start));
    }
    soft(SPLIT_VALUE, backup_and_set((SPLIT_KEY, SPLIT_VALUE), (RX_STATE, SPLIT_VALUE),
        0x4000000, trim_read, trim_write).map(|_| ()));
}

pub(super) fn restore_service_trim() -> Result<(), String> {
    let mut restored = false;
    let mut errors = Vec::new();
    for result in RX_SVCS.into_iter().map(|(name, _)| restore_service_setting(name))
        .chain(std::iter::once_with(|| restore((SPLIT_KEY, SPLIT_VALUE), (RX_STATE, SPLIT_VALUE), trim_read, trim_write)))
    {
        match result {
            Ok(saved) => restored |= saved,
            Err(e) => errors.push(e),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    if !restored && rx_dir().join("rust-explorer.exe").is_file() {
        WARN.lock().unwrap().push(t!(
            "исходные настройки служб не сохранены; текущие значения оставлены как есть",
            "no service settings were backed up; the current values were left in place", ja: "サービス設定のバックアップがありません。現在の値はそのままにしました", pt: "nenhuma configuração de serviço foi salva em backup; os valores atuais foram mantidos", zh: "未备份服务设置；已保留当前值", es: "no se guardó copia de la configuración de los servicios; se dejaron los valores actuales", de: "Es wurden keine Dienst-Einstellungen gesichert; die aktuellen Werte bleiben unverändert", fr: "aucun paramètre de service n’a été sauvegardé ; les valeurs actuelles ont été conservées", tr: "hiçbir hizmet ayarı yedeklenmedi; mevcut değerler olduğu gibi bırakıldı", tw: "未備份任何服務設定；已保留目前的值", uk: "початкові налаштування служб не збережено; поточні значення залишено як є"
        ).into());
    }
    Ok(())
}
