//! Native Win32 registry and service helpers for the installer (replaces shelling out to reg.exe / sc.exe).
use crate::*;

fn reg_err(op: &str, key: &str, name: &str, rc: u32) -> String {
    let os = std::io::Error::from_raw_os_error(rc as i32);
    let mut e = if name.is_empty() { format!("reg {op} {key}: {os}") } else { format!("reg {op} {key} /v {name}: {os}") };
    if op == "add" && key.contains("Image File Execution Options") {
        e.push('\n');
        e.push_str(t!("Windows отказал в записи ключа подмены изображений (IFEO). «Отказано в доступе» обычно значит: запись блокируют антивирус (защита от подделки Defender, Huorong, 360) или политика рабочей/учебной сети — проверьте его журнал блокировок, разрешите и установите снова. Подробности: install.log", "Windows refused this image-hijack (IFEO) key write. Access denied usually means security software (Defender tamper protection, Huorong, 360) or a work/school policy blocks it: check its block log, allow it and install again. Details: install.log", ar: "رفضت Windows كتابة مفتاح اختطاف الصور (IFEO). «تم رفض الوصول» يعني عادةً أن برنامج الأمان (حماية Defender من التلاعب، Huorong، 360) أو سياسة المؤسسة/المدرسة يمنع الكتابة: افحص سجل المنع واسمح ثم أعد التثبيت. التفاصيل في install.log", ja: "Windows がイメージハイジャック(IFEO)キーの書き込みを拒否しました。「アクセスが拒否されました」は、セキュリティソフト（Defender の改ざん防止、Huorong、360）または組織のポリシーが書き込みをブロックしていることを示します。ブロックログを確認して許可し、再インストールしてください。詳細は install.log", pt: "O Windows recusou esta gravação da chave de sequestro de imagem (IFEO). 'Acesso negado' geralmente significa que o software de segurança (proteção contra adulteração do Defender, Huorong, 360) ou uma política corporativa/escolar bloqueia: verifique o registro de bloqueios, permita e instale novamente. Detalhes: install.log", zh: "Windows 拒绝写入映像劫持(IFEO)键值。拒绝访问通常表示安全软件（Defender 篡改防护、火绒、360）或单位/学校策略阻止了写入：请检查其拦截记录，允许后重新安装。详见 install.log", es: "Windows rechazó esta escritura de la clave de secuestro de imágenes (IFEO). 'Acceso denegado' suele significar que el software de seguridad (protección contra manipulación de Defender, Huorong, 360) o una política corporativa/escolar lo bloquea: consulta su registro de bloqueos, permítelo e instala de nuevo. Detalles: install.log", de: "Windows hat diese IFEO-Schreiboperation (Image-Hijack-Schlüssel) abgelehnt. 'Zugriff verweigert' bedeutet meist, dass Sicherheitssoftware (Defender-Schutz vor Manipulation, Huorong, 360) oder eine Firmen-/Schulrichtlinie blockiert: prüfen Sie das Blockierprotokoll, erlauben Sie den Zugriff und installieren Sie erneut. Details: install.log", fr: "Windows a refusé cette écriture de clé d'étournement d'image (IFEO). « Accès refusé » signifie généralement qu'un logiciel de sécurité (protection anti-altération de Defender, Huorong, 360) ou une stratégie d'entreprise/école le bloque : consultez son journal de blocages, autorisez puis réinstallez. Détails : install.log", tr: "Windows, görüntü ele geçirme (IFEO) anahtarının bu yazılmasını reddetti. 'Erişim reddedildi' genellikle güvenlik yazılımının (Defender kurcalama koruması, Huorong, 360) veya iş/okul politikasının yazmayı engellediğini gösterir: engelleme günlüğünü kontrol edip izin verin ve yeniden kurun. Ayrıntılar: install.log", tw: "Windows 拒絕寫入映像劫持(IFEO)機碼。存取拒絕通常表示安全性軟體（Defender 篡改防護、火絨、360）或公司/學校原則封鎖了寫入：請檢查其封鎖記錄，允許後重新安裝。詳見 install.log", uk: "Windows відмовив у записі ключа підміни зображень (IFEO). «Відмовлено в доступі» зазвичай означає, що запис блокують антивірус (захист від підробки Defender, Huorong, 360) або політика робочої/навчальної мережі: перевірте його журнал блокувань, дайте дозвіл і встановіть повторно. Деталі: install.log", pl: "Windows odmówił zapisu tego klucza przechwytywania programów (IFEO). Odmowa dostępu zwykle oznacza, że blokuje go program zabezpieczający (ochrona przed naruszeniami w Defenderze, Huorong, 360) albo zasady w pracy lub szkole: sprawdź jego dziennik blokad, zezwól na zapis i zainstaluj ponownie. Szczegóły: install.log"));
    }
    e
}

pub(crate) fn reg_create_key(key: &str) -> Result<(), String> {
    i18n::reg::create_key(key).map_err(|rc| reg_err("add", key, "", rc))
}

pub(crate) fn reg_add_str(key: &str, name: &str, data: &str) -> Result<(), String> {
    i18n::reg::set_str_err(key, name, data, false).map_err(|rc| reg_err("add", key, name, rc))
}

pub(crate) fn reg_add_dword(key: &str, name: &str, data: u32) -> Result<(), String> {
    i18n::reg::set_dword_err(key, name, data).map_err(|rc| reg_err("add", key, name, rc))
}

pub(crate) fn reg_add_typed(key: &str, name: &str, ty: &str, data: &str) -> Result<(), String> {
    match ty {
        "REG_SZ" => reg_add_str(key, name, data),
        "REG_EXPAND_SZ" => i18n::reg::set_str_err(key, name, data, true).map_err(|rc| reg_err("add", key, name, rc)),
        "REG_DWORD" => {
            let v: u32 = data.parse().map_err(|_| format!("reg add {key} /v {name}: invalid DWORD '{data}'"))?;
            reg_add_dword(key, name, v)
        }
        _ => run("reg", &["add", key, "/v", name, "/t", ty, "/d", data, "/f"]),
    }
}

pub(crate) fn reg_del_val(key: &str, name: &str) -> Result<(), String> {
    i18n::reg::delete_existing_value(key, name).map(|_| ()).map_err(|rc| reg_err("delete", key, name, rc))
}

pub(crate) fn reg_del_tree(key: &str) -> Result<(), String> {
    i18n::reg::delete_tree(key).map_err(|rc| reg_err("delete", key, "", rc))
}

pub(crate) fn svc_config_start(name: &str, mode: &str) -> Result<(), String> {
    if i18n::svc::set_start(name, mode) {
        Ok(())
    } else {
        Err(format!("sc config {name} start= {mode}: {}", std::io::Error::last_os_error()))
    }
}
