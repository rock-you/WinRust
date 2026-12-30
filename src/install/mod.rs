//! Install logic, shared by the window and the command line so both do exactly the same thing:
//! process/registry helpers, the embedded payload, and one file per plugin with its install/uninstall pair.
use crate::*;
mod butler;
mod explorer;
mod journal;
use winrust_common::install::owned;
mod put;
mod search;
mod session;
mod sid;
mod stage;
mod stage_dir;
mod sweep;
mod taskmgr;
mod tm_debugger;
mod tools;
mod topbar;
mod trial;
mod winreg;
mod wintools_links;
pub(crate) use {butler::*, explorer::*, journal::*, put::*, search::*, session::*, sid::*, taskmgr::*, tools::*, topbar::*, trial::*, winreg::*};

fn child_command(resolved: &str, args: &[String]) -> Command {
    let mut cmd = Command::new(resolved);
    cmd.args(args).creation_flags(0x0800_0000);
    let stem = Path::new(resolved).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if stem.eq_ignore_ascii_case("powershell") || stem.eq_ignore_ascii_case("pwsh") {
        cmd.env("PSModulePath", winrust_common::launch::system_modules());
    }
    cmd
}

/// True when a registry `add` or `delete` targets an Image File Execution Options (IFEO) key.
pub(crate) fn is_ifeo_mutation(op: &str, key: &str) -> bool {
    matches!(op, "add" | "delete") && key.contains("Image File Execution Options")
}

/// The hint appended when an IFEO (image-hijack) registry change is refused. Shared by `out` (the reg.exe path) and
/// `winreg::reg_err` (the native path that installs, uninstalls and journal replay take), so the two copies cannot drift (#1285, #4248).
pub(crate) fn ifeo_refusal_hint() -> &'static str {
    t!("Windows отказал в изменении ключа подмены изображений (IFEO). Если ошибка выше - «Отказано в доступе», её обычно блокирует антивирус (защита от подделки Defender, Huorong, 360) или политика рабочей/учебной сети: проверьте журнал блокировок, разрешите WinRust и попробуйте снова. Подробности: install.log.", "Windows refused this image-hijack (IFEO) key change. If the error above is 'access denied', security software (Defender tamper protection, Huorong, 360) or a work/school policy is usually blocking it: check its block log, allow WinRust, and try again. Details: install.log.", ar: "رفضت Windows تعديل مفتاح اختطاف الصور (IFEO). إذا كان الخطأ أعلاه «تم رفض الوصول»، فعادةً يمنع ذلك برنامج الأمان (حماية Defender من التلاعب، Huorong، 360) أو سياسة المؤسسة/المدرسة: افحص سجل المنع واسمح لـ WinRust ثم حاول مرة أخرى. التفاصيل في install.log.", ja: "Windows がイメージハイジャック(IFEO)キーの変更を拒否しました。上のエラーが「アクセスが拒否されました」の場合、セキュリティソフト（Defender の改ざん防止、Huorong、360）または組織のポリシーがブロックしている可能性が高いです。ブロックログを確認して WinRust を許可し、もう一度お試しください。詳細は install.log。", pt: "O Windows recusou esta alteração da chave de sequestro de imagem (IFEO). Se o erro acima for 'acesso negado', geralmente o software de segurança (proteção contra adulteração do Defender, Huorong, 360) ou uma política corporativa/escolar está bloqueando: verifique o registro de bloqueios, permita o WinRust e tente novamente. Detalhes: install.log.", zh: "Windows 拒绝修改映像劫持(IFEO)键值。如果上述错误为拒绝访问，通常是安全软件（Defender 篡改防护、火绒、360）或单位/学校策略在阻止：请检查拦截记录，允许 WinRust 后重试。详见 install.log。", es: "Windows rechazó este cambio en la clave de secuestro de imágenes (IFEO). Si el error anterior es 'acceso denegado', normalmente el software de seguridad (protección contra manipulación de Defender, Huorong, 360) o una política corporativa/escolar lo está bloqueando: consulta su registro de bloqueos, permite WinRust e inténtalo de nuevo. Detalles: install.log.", de: "Windows hat diese Änderung des IFEO-Schlüssels (Image-Hijack) abgelehnt. Wenn der Fehler oben 'Zugriff verweigert' lautet, blockiert sie meist Sicherheitssoftware (Defender-Manipulationsschutz, Huorong, 360) oder eine Firmen-/Schulrichtlinie: Prüfen Sie das Blockierungsprotokoll, erlauben Sie WinRust und versuchen Sie es erneut. Details: install.log.", fr: "Windows a refusé cette modification de clé d'étournement d'image (IFEO). Si l'erreur ci-dessus est « accès refusé », un logiciel de sécurité (protection anti-altération de Defender, Huorong, 360) ou une stratégie d'entreprise/école la bloque généralement : consultez son journal de blocages, autorisez WinRust puis réessayez. Détails : install.log.", tr: "Windows, görüntü ele geçirme (IFEO) anahtarındaki bu değişikliği reddetti. Yukarıdaki hata 'erişim reddedildi' ise, bunu genellikle güvenlik yazılımı (Defender kurcalama koruması, Huorong, 360) veya iş/okul politikası engelliyor: engelleme günlüğünü kontrol edip WinRust'a izin verin ve tekrar deneyin. Ayrıntılar: install.log.", tw: "Windows 拒絕修改映像劫持(IFEO)機碼。如果上述錯誤為存取拒絕，通常是安全性軟體（Defender 篡改防護、火絨、360）或公司/學校原則在封鎖：請檢查封鎖記錄，允許 WinRust 後重試。詳見 install.log。", uk: "Windows відмовив у зміні ключа підміни зображень (IFEO). Якщо помилка вище - «Відмовлено в доступі», її зазвичай блокують антивірус (захист від підробки Defender, Huorong, 360) або політика робочої/навчальної мережі: перевірте журнал блокувань, дайте дозвіл WinRust і спробуйте знову. Деталі: install.log.", pl: "Windows odmówił zmiany tego klucza przechwytywania programów (IFEO). Jeśli powyższy błąd to 'odmowa dostępu', blokuje go zwykle program zabezpieczający (ochrona przed naruszeniami w Defenderze, Huorong, 360) albo zasady w pracy lub szkole: sprawdź jego dziennik blokad, zezwól na WinRust i spróbuj ponownie. Szczegóły: install.log.", cs: "Windows odmítl změnu klíče IFEO (směrování spouštění programů). Pokud je výše uvedená chyba „Přístup odepřen“, blokuje ji obvykle bezpečnostní software (ochrana Defenderu před manipulací, Huorong, 360) nebo firemní/školní zásady: zkontrolujte jeho protokol blokování, povolte WinRust a zkuste to znovu. Podrobnosti: install.log.", ko: "Windows가 이미지 파일 실행 옵션(IFEO) 키 변경을 거부했습니다. 위 오류가 '액세스 거부됨'이라면 일반적으로 보안 소프트웨어(Defender 변조 방지, Huorong, 360) 또는 회사/학교 정책이 변경을 차단하는 것입니다: 차단 로그를 확인하여 WinRust를 허용하고 다시 시도하십시오. 세부 정보: install.log.")
}

pub(crate) fn out(prog: &str, args: &[&str]) -> Result<String, String> {
    // reg.exe: HKCU means the signed-in user's, not the elevated account's (see session.rs)
    let owned: Vec<String> = if prog == "reg" { i18n::reg::user_args(args) } else { args.iter().map(|a| a.to_string()).collect() };
    let resolved = winrust_common::launch::system_program(prog);
    let o = child_command(&resolved, &owned).output().map_err(|e| format!("{prog}: {e}"))?;
    if o.status.success() {
        Ok(winrust_common::oem_to_utf8(&o.stdout))
    } else {
        // Windows console tools write the OEM code page to a pipe (#1285).
        let detail = format!("{}{}", winrust_common::oem_to_utf8(&o.stdout).trim(), winrust_common::oem_to_utf8(&o.stderr).trim());
        let mut e = format!("{prog} {}: {detail}", owned.join(" "));
        // an IFEO (image-hijack) change refused with access denied is a security-software or policy block, not a WinRust bug: say so (#1285, #4248)
        if prog == "reg" && owned.first().is_some_and(|op| owned.iter().skip(1).any(|a| is_ifeo_mutation(op, a))) {
            e.push('\n');
            e.push_str(ifeo_refusal_hint());
        }
        Err(e)
    }
}

pub(crate) fn run(prog: &str, args: &[&str]) -> Result<(), String> {
    out(prog, args).map(|_| ())
}

// Non-fatal failures of one install: shown as a count in the status line, spelled out in install.log.
pub(crate) static WARN: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(crate) fn soft(what: &str, r: Result<(), String>) {
    if let Err(e) = r {
        WARN.lock().unwrap().push(format!("{what}: {e}"));
    }
}

pub(crate) fn program_data() -> PathBuf {
    PathBuf::from(winrust_common::launch::program_data_dir())
}

/// Start Menu shortcut: search and the bar's Start panel list Start Menu shortcuts only.
pub(crate) fn start_lnk(name: &str) -> PathBuf {
    program_data().join(format!(r"Microsoft\Windows\Start Menu\Programs\{name}.lnk"))
}

pub(crate) fn shortcut(lnk: &Path, target: &Path, args: &str) -> Result<(), String> {
    let lnk_s = lnk.display().to_string().replace('\'', "''");
    let target_s = target.display().to_string().replace('\'', "''");
    let args_s = args.replace('\'', "''");
    run("powershell", &["-NoProfile", "-Command", &format!("$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{lnk_s}'); $s.TargetPath='{target_s}'; $s.Arguments='{args_s}'; $s.Save()")])
}

pub(crate) fn log(s: &str) {
    let d = program_data().join("plugin-launcher");
    // SYSTEM and admins append here: a folder another user made first must not stay theirs (a link in place of the log
    // would send the lines anywhere). A junction is removed, not followed: its target is somebody else's folder.
    if fs::symlink_metadata(&d).is_ok_and(|m| m.file_type().is_symlink()) {
        let _ = fs::remove_dir(&d);
    }
    let _ = fs::create_dir_all(&d);
    static LOCK: std::sync::Once = std::sync::Once::new();
    LOCK.call_once(|| {
        let dir = d.display().to_string();
        let _ = run("icacls", &[&dir, "/setowner", "*S-1-5-32-544", "/Q"]);
        let _ = run("icacls", &[&dir, "/inheritance:r", "/grant:r", "*S-1-5-32-544:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-545:(OI)(CI)RX", "/Q"]);
    });
    let file = d.join("install.log");
    if fs::symlink_metadata(&file).is_ok_and(|m| m.file_type().is_symlink()) {
        let _ = fs::remove_file(&file);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(file) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = writeln!(f, "[{t}] {s}"); // shortcut: unix seconds, no date formatting; upgrade if the log gets read by humans a lot
    }
}

pub(crate) fn reg_dword(key: &str, name: &str) -> Option<u32> {
    i18n::reg::get_dword(key, name)
}

/// A REG_SZ (or any string-like) value as text.
pub(crate) fn reg_str(key: &str, name: &str) -> Option<String> {
    i18n::reg::get_text(key, name)
}

/// WER LocalDumps for our exes: when a crash escapes the process's own filter (`winrust_common::crash`) or the
/// filter cannot write to the user folder, Windows writes a minidump of its own into the same folder. Idempotent;
/// two plugins shipping the same image (rs-du) share one key, so uninstalling one may drop the other's key until
/// its next update — the in-process filter in every exe keeps writing dumps regardless. HKLM directly (machine
/// wide), no user_path translation: WER reads it for every user who runs the exe.
pub(crate) const WER_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps";

pub(crate) fn wer_dumps(exes: &[&str]) -> Result<(), String> {
    for exe in exes {
        let k = format!(r"{WER_KEY}\{exe}");
        // DumpFolder must be REG_EXPAND_SZ: %LOCALAPPDATA% is per user, expanded by WER at crash time; DumpType 1 = minidump.
        if i18n::reg::create_key(&k).is_err()
            || !i18n::reg::set_string(&k, "DumpFolder", r"%LOCALAPPDATA%\WinRust\crash", true)
            || !i18n::reg::set_dword(&k, "DumpCount", 10)
            || !i18n::reg::set_dword(&k, "DumpType", 1)
        {
            return Err(format!("{k}: WER LocalDumps registration failed"));
        }
    }
    Ok(())
}

/// Removes the per-exe WER subkeys (uninstall pairs call this; deleting a missing key is fine).
pub(crate) fn wer_dumps_clear(exes: &[&str]) {
    for exe in exes {
        let _ = reg_del_tree(&format!(r"{WER_KEY}\{exe}"));
    }
}

include!(concat!(env!("OUT_DIR"), "/payload.rs")); // PAYLOAD: the exes listed in payload.txt, embedded by build.rs

/// Update without rebuilding the launcher: from a cargo `target\release` build an exe in the repository's `payload\`
/// wins over the embedded copy (two levels up). Only that layout is trusted: a `payload\` next to the launcher could
/// be a user's Downloads folder, and an installer started from there must never unpack the user's exes into Program
/// Files and SYSTEM tasks.
pub(crate) fn disk_payload() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let d = exe.parent()?;
    d.ends_with(r"target\release").then(|| d.join(r"..\..\payload")).filter(|p| p.is_dir())
}

/// Unpacks the `need`ed bundled plugins, runs `f` on them, deletes them. The folder is under
/// `%ProgramFiles%\WinRust` (admin-only writable), not %TEMP% and not the Program Files root: a user-level
/// process must not be able to swap an exe that is about to be installed as a SYSTEM task, and creating a
/// folder at the root needs create rights on the root itself, which debloat/AME tweaks and security
/// software often deny or mangle while the existing WinRust folder stays writable (#3657).
pub(crate) fn with_payload<T>(need: &[&str], f: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
    let home = i18n::install::home();
    let home_existed = fs::symlink_metadata(&home).is_ok();
    fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    stage::require_plain(&home)?;
    stage::sweep_staging(&home, &program_files());
    let d = stage::fresh_dir(&home)?;
    let disk = disk_payload();
    let unpack = |n: &&str| -> Result<(), String> {
        let bytes = PAYLOAD.iter().find(|(m, _)| m == n).ok_or(tf!("нет {n} в сборке", "{n} is missing from the build", ar: "{n} مفقود من الإصدار", ja: "{n} がビルドに含まれていません", pt: "{n} não está na compilação", zh: "构建中缺少 {n}", es: "falta {n} en la compilación", de: "{n} fehlt im Build", fr: "{n} est absent de la compilation", tr: "Derlemede {n} eksik", tw: "組建中缺少 {n}", uk: "{n} відсутній у збірці", pl: "w kompilacji brakuje {n}"))?.1;
        match disk.as_ref().map(|p| p.join(n)).filter(|p| p.is_file()) {
            Some(src) => {
                log(&tf!("{n}: из {}", "{n}: from {}", ar: "{n}: من {}", ja: "{n}: {} から", pt: "{n}: de {}", zh: "{n}：来自 {}", es: "{n}: desde {}", de: "{n}: aus {}", fr: "{n} : depuis {}", tr: "{n}: buradan {}", tw: "{n}：來自 {}", uk: "{n}: з {}", pl: "{n}: z {}", src.display()));
                fs::copy(src, d.join(n)).map(|_| ())
            }
            None => fs::write(d.join(n), bytes),
        }
        .map_err(|e| tf!("распаковка {n}: {e}", "unpacking {n}: {e}", ar: "فك ضغط {n}: {e}", ja: "{n} を展開中: {e}", pt: "descompactando {n}: {e}", zh: "正在解压 {n}：{e}", es: "desempaquetando {n}: {e}", de: "Entpacken von {n}: {e}", fr: "décompression de {n} : {e}", tr: "çıkarılıyor {n}: {e}", tw: "正在解壓縮 {n}：{e}", uk: "розпакування {n}: {e}", pl: "rozpakowywanie {n}: {e}"))
    };
    let r = need.iter().try_for_each(unpack).and_then(|_| f(&d));
    stage::discard(&d);
    stage::discard_new_home(&home, home_existed);
    r
}

pub(crate) fn program_files() -> PathBuf {
    PathBuf::from(winrust_common::launch::program_files_dir())
}

// shortcut: Windows makes at most one restore point per 24 h and it needs System Protection on; failures are ignored.
pub(crate) fn checkpoint() -> Result<(), String> {
    // a stuck System Restore must not hold the whole install (#331); powershell is left to finish on its own
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(run("powershell", &["-NoProfile", "-Command", "Checkpoint-Computer -Description 'Plugin Launcher' -RestorePointType MODIFY_SETTINGS"])));
    rx.recv_timeout(std::time::Duration::from_secs(120)).unwrap_or_else(|_| Err("Checkpoint-Computer: > 120 s".into()))
}

pub(crate) fn not_admin_msg() -> &'static str {
    t!("Нет прав администратора: запустите от имени администратора", "Not an administrator: run the installer as administrator", ar: "لست مسؤولًا: شغّل المثبّت كمسؤول", ja: "管理者ではありません: 管理者として実行してください", pt: "Sem direitos de administrador: execute como administrador", zh: "没有管理员权限：请以管理员身份运行", es: "Sin permisos de administrador: ejecuta el instalador como administrador", de: "Kein Administrator: Starten Sie das Setup als Administrator", fr: "Vous n’êtes pas administrateur : relancez l’installeur en tant qu’administrateur", tr: "Yönetici izni yok: kurucuyu yönetici olarak aç", tw: "沒有系統管理員權限：請以系統管理員身分執行安裝程式", ko: "관리자 권한이 없습니다. 설치 프로그램을 관리자 권한으로 실행하세요.", uk: "Немає прав адміністратора: запустіть від імені адміністратора", pl: "Brak uprawnień administratora: uruchom instalator jako administrator")
}

pub(crate) fn require_admin() -> Result<(), String> {
    if winrust_common::proc::elevated() { Ok(()) } else { Err(not_admin_msg().into()) }
}

// Shared by the window and the command line, so both do exactly the same thing.
pub(crate) fn install_plugin(i: usize) -> Result<String, String> {
    let p = &PLUGINS[i];
    let (inst, uninst) = p.actions.ok_or(t!("установка недоступна", "installation is not available", ar: "التثبيت غير متوفر", ja: "インストールは利用できません", pt: "a instalação não está disponível", zh: "安装不可用", es: "la instalación no está disponible", de: "Installation nicht verfügbar", fr: "l’installation n’est pas disponible", tr: "yükleme maalesef mevcut değil", tw: "安裝功能無法使用", uk: "установлення недоступне", pl: "instalacja jest niedostępna"))?;
    require_admin()?;
    init().inspect_err(|e| log(&tf!("{}: ОШИБКА {e}", "{}: ERROR {e}", ar: "{}: خطأ {e}", ja: "{}: エラー {e}", pt: "{}: ERRO {e}", zh: "{}：错误 {e}", es: "{}: ERROR {e}", de: "{}: FEHLER {e}", fr: "{} : ERREUR {e}", tr: "{}: HATA {e}", tw: "{}：錯誤 {e}", uk: "{}: ПОМИЛКА {e}", pl: "{}: BŁĄD {e}", p.name)))?; // before anything is written: no user, no install
    let was = (p.installed)(); // already installed = an update: a failure must not remove the working copy
    WARN.lock().unwrap().clear();
    // one per run is enough: Windows keeps at most one a day, and each try starts PowerShell
    static POINT: AtomicBool = AtomicBool::new(false);
    if !POINT.swap(true, Relaxed) {
        soft(t!("точка восстановления не создана", "restore point was not created", ar: "لم تُنشأ نقطة استعادة", ja: "復元ポイントを作成できませんでした", pt: "o ponto de restauração não foi criado", zh: "未创建还原点", es: "no se creó el punto de restauración", de: "Wiederherstellungspunkt wurde nicht erstellt", fr: "le point de restauration n’a pas été créé", tr: "geri yükleme noktası oluşturulmadı", tw: "未建立還原點", uk: "точку відновлення не створено", pl: "nie utworzono punktu przywracania"), checkpoint());
    }
    if let Err(e) = inst() {
        log(&tf!("{}: ОШИБКА {e}", "{}: ERROR {e}", ar: "{}: خطأ {e}", ja: "{}: エラー {e}", pt: "{}: ERRO {e}", zh: "{}：错误 {e}", es: "{}: ERROR {e}", de: "{}: FEHLER {e}", fr: "{} : ERREUR {e}", tr: "{}: HATA {e}", tw: "{}：錯誤 {e}", uk: "{}: ПОМИЛКА {e}", pl: "{}: BŁĄD {e}", p.name));
        if was {
            return Err(e);
        }
        let rollback = match uninst() {
            Ok(()) => t!("автоматический откат завершён", "automatic rollback completed", ar: "اكتمل التراجع التلقائي", ja: "自動ロールバックが完了しました", pt: "reversão automática concluída", zh: "自动回滚已完成", es: "reversión automática completada", de: "automatisches Zurücksetzen abgeschlossen", fr: "la restauration automatique est terminée", tr: "otomatik geri yüklersin diye halletik", tw: "自動復原已完成", uk: "автоматичний відкат завершено", pl: "ukończono automatyczne wycofanie zmian").to_string(),
            Err(u) => tf!("ошибка автоматического отката: {u}", "automatic rollback failed: {u}", ar: "فشل التراجع التلقائي: {u}", ja: "自動ロールバックに失敗しました: {u}", pt: "a reversão automática falhou: {u}", zh: "自动回滚失败：{u}", es: "falló la reversión automática: {u}", de: "automatisches Zurücksetzen fehlgeschlagen: {u}", fr: "échec de la restauration automatique : {u}", tr: "otomatik yüklersin diye yapacaktık hata aldık: {u}", tw: "自動復原失敗：{u}", uk: "помилка автоматичного відкату: {u}", pl: "automatyczne wycofanie zmian nie powiodło się: {u}"),
        };
        log(&format!("{}: {rollback}", p.name));
        return Err(format!("{e} ({rollback})"));
    }
    updater_sync(); // first install: the WinRust-update task appears (a failure is a warning)
    let w = WARN.lock().unwrap().clone();
    log(&format!("{}: {} {}", p.name, if was { t!("обновлён", "updated", ar: "محدّث", ja: "更新済み", pt: "atualizado", zh: "已更新", es: "actualizado", de: "aktualisiert", fr: "mis à jour", tr: "güncellendi", tw: "已更新", uk: "оновлено", pl: "zaktualizowano") } else { t!("установлен", "installed", ar: "مثبّت", ja: "インストール済み", pt: "instalado", zh: "已安装", es: "instalado", de: "installiert", fr: "installé", tr: "yüklendi", tw: "已安裝", uk: "установлено", pl: "zainstalowano") }, w.join(" | ")));
    let note = if w.is_empty() { String::new() } else { tf!(" Предупреждений: {} (см. %ProgramData%\\plugin-launcher\\install.log).", " Warnings: {} (see %ProgramData%\\plugin-launcher\\install.log).", ar: " التحذيرات: {} (راجع %ProgramData%\\plugin-launcher\\install.log).", ja: " 警告: {} 件 (%ProgramData%\\plugin-launcher\\install.log を参照)。", pt: " Avisos: {} (veja %ProgramData%\\plugin-launcher\\install.log).", zh: " 警告：{}（见 %ProgramData%\\plugin-launcher\\install.log）。", es: " Advertencias: {} (consulta %ProgramData%\\plugin-launcher\\install.log).", de: " Warnungen: {} (siehe %ProgramData%\\plugin-launcher\\install.log).", fr: " Avertissements : {} (voir %ProgramData%\\plugin-launcher\\install.log).", tr: " Uyarılar: {} (bkz. %ProgramData%\\plugin-launcher\\install.log).", tw: " 警告：{}（請參閱 %ProgramData%\\plugin-launcher\\install.log）。", uk: " Попереджень: {} (див. %ProgramData%\\plugin-launcher\\install.log).", pl: " Ostrzeżenia: {} (zobacz %ProgramData%\\plugin-launcher\\install.log).", w.len()) };
    Ok(format!("{} {}.{note}", p.name, if was { t!("обновлён", "updated", ar: "محدّث", ja: "更新済み", pt: "atualizado", zh: "已更新", es: "actualizado", de: "aktualisiert", fr: "mis à jour", tr: "güncellendi", tw: "已更新", uk: "оновлено", pl: "zaktualizowano") } else { t!("установлен", "installed", ar: "مثبّت", ja: "インストール済み", pt: "instalado", zh: "已安装", es: "instalado", de: "installiert", fr: "installé", tr: "yüklendi", tw: "已安裝", uk: "установлено", pl: "zainstalowano") }))
}

pub(crate) fn uninstall_plugin(i: usize) -> Result<String, String> {
    let p = &PLUGINS[i];
    let (_, uninst) = p.actions.ok_or(t!("удаление недоступно", "uninstall is not available", ar: "إلغاء التثبيت غير متوفر", ja: "アンインストールは利用できません", pt: "a desinstalação não está disponível", zh: "卸载不可用", es: "la desinstalación no está disponible", de: "Deinstallation nicht verfügbar", fr: "la désinstallation n’est pas disponible", tr: "gerikaldırma'n mümkün değil", tw: "解除安裝功能無法使用", uk: "видалення недоступне", pl: "odinstalowanie jest niedostępne"))?;
    require_admin()?;
    WARN.lock().unwrap().clear();
    init_soft();
    uninst().inspect_err(|e| log(&tf!("{}: ОШИБКА удаления {e}", "{}: uninstall ERROR {e}", ar: "{}: خطأ في إلغاء التثبيت {e}", ja: "{}: アンインストール エラー {e}", pt: "{}: ERRO ao desinstalar {e}", zh: "{}：卸载错误 {e}", es: "{}: ERROR al desinstalar {e}", de: "{}: FEHLER bei der Deinstallation {e}", fr: "{} : ERREUR de désinstallation {e}", tr: "{}: kaldırma HATASI {e}", tw: "{}：解除安裝錯誤 {e}", uk: "{}: ПОМИЛКА видалення {e}", pl: "{}: BŁĄD odinstalowywania {e}", p.name)))?;
    updater_sync();
    let w = WARN.lock().unwrap().clone();
    log(&format!("{}: {} {}", p.name, t!("удалён", "removed", ar: "أُزيل", ja: "削除済み", pt: "removido", zh: "已移除", es: "quitado", de: "entfernt", fr: "supprimé", tr: "kaldırıldı", tw: "已移除", uk: "видалено", pl: "usunięto"), w.join(" | ")));
    let note = if w.is_empty() { String::new() } else { tf!(" Предупреждений: {} (см. %ProgramData%\\plugin-launcher\\install.log).", " Warnings: {} (see %ProgramData%\\plugin-launcher\\install.log).", ar: " التحذيرات: {} (راجع %ProgramData%\\plugin-launcher\\install.log).", ja: " 警告: {} 件 (%ProgramData%\\plugin-launcher\\install.log を参照)。", pt: " Avisos: {} (veja %ProgramData%\\plugin-launcher\\install.log).", zh: " 警告：{}（见 %ProgramData%\\plugin-launcher\\install.log）。", es: " Advertencias: {} (consulta %ProgramData%\\plugin-launcher\\install.log).", de: " Warnungen: {} (siehe %ProgramData%\\plugin-launcher\\install.log).", fr: " Avertissements : {} (voir %ProgramData%\\plugin-launcher\\install.log).", tr: " Uyarılar: {} (bkz. %ProgramData%\\plugin-launcher\\install.log).", tw: " 警告：{}（請參閱 %ProgramData%\\plugin-launcher\\install.log）。", uk: " Попереджень: {} (див. %ProgramData%\\plugin-launcher\\install.log).", pl: " Ostrzeżenia: {} (zobacz %ProgramData%\\plugin-launcher\\install.log).", w.len()) };
    Ok(tf!("{} удалён.{note}", "{} removed.{note}", ar: "أُزيل {}.{note}", ja: "{} を削除しました。{note}", pt: "{} removido.{note}", zh: "{} 已移除。{note}", es: "{} quitado.{note}", de: "{} entfernt.{note}", fr: "{} supprimé.{note}", tr: "{} kaldırıldı.{note}", tw: "{} 已移除。{note}", uk: "{} видалено.{note}", pl: "Usunięto {}.{note}", p.name))
}

fn starts_at_logon(name: &str, exe: &Path, args: &str) -> bool {
    i18n::reg::get_text(RUN_KEY, name).is_some_and(|s| s.eq_ignore_ascii_case(&format!("\"{}\"{args}", exe.display())))
}

/// Something of the plugin is still there although its main exe is gone (an antivirus took it): it must stay removable.
pub(crate) fn leftovers(name: &str) -> bool {
    match name {
        "rust-search" => program_files().join(r"WinRust\journal\rust-search.txt").is_file(),
        "rust-explorer" => rx_leftovers(),
        "rtaskmgr-win32" => tm_leftovers(),
        "topbar" | "wiztree" | "photoview" | "rust-settings" | "rust-shortcuts" | "rust-explorer-app" | "wintools" | "debloat" | "purge" | "rs-butler" => {
            tool_files(name).is_ok_and(|files| !files.is_empty()) || tool_link(name).is_some() || match name {
                "topbar" => program_files().join(r"WinRust\journal\topbar.txt").is_file() || ["topbar", "reshell"].iter().any(|n| {
                    let exe = bar_dir().join(format!("{n}.exe"));
                    starts_at_logon(n, &exe, "") || crate::task::launches(n, &exe)
                }),
                "rust-settings" => starts_at_logon("WinRustWallpaper", &st_dir().join("rs-wallpaper.exe"), "")
                    || starts_at_logon("WinRustNightLight", &st_dir().join("rust-settings.exe"), " --nightlight"),
                "wintools" => wt_leftovers(),
                "photoview" => i18n::reg::exists(r"HKLM\SOFTWARE\WinRust\PhotoView\Capabilities", Some("ApplicationName")),
                _ => false,
            }
        }
        _ => false,
    }
}

/// What happens to the settings of the user when everything is removed.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Settings {
    Keep,
    Delete,
    Ask,
}

/// After the last plugin: its files in the user's folders. Done as the user, who could have put a link there. Undo data
/// (debloat, purge, the cleaner's quarantine) is not touched: it may still be needed.
fn sweep(what: Settings) {
    let (Some(roaming), Some(local)) = (user_roaming_appdata(), user_local_appdata()) else { return };
    let d = sweep::Folders { roaming, temp: local.join("Temp"), local };
    let fail = |f: Option<Vec<String>>| f.into_iter().flatten().for_each(|e| WARN.lock().unwrap().push(e));
    fail(winrust_common::launch::as_user(|| sweep::delete(&d, &sweep::traces(&d))));
    let ask = || {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let text = t!("Удалить и ваши настройки WinRust, напоминания и историю поиска? Моды, несохранённый текст Блокнота и копии реестра останутся.", "Delete your WinRust settings, reminders and search history too? Mods, unsaved Notepad text and registry backups stay.", ar: "هل تريد أيضًا حذف إعدادات WinRust والتذكيرات وسجل البحث؟ ستبقى التعديلات ونصوص المفكرة غير المحفوظة ونسخ السجل الاحتياطية.", ja: "WinRust の設定、リマインダー、検索履歴も削除しますか? Mod、メモ帳の未保存テキスト、レジストリのバックアップは残ります。", pt: "Excluir também as configurações, os lembretes e o histórico de pesquisa do WinRust? Mods, texto não salvo do Bloco de Notas e backups do registro permanecem.", zh: "是否同时删除 WinRust 的设置、提醒和搜索历史？模组、记事本中未保存的文本和注册表备份会保留。", es: "¿Eliminar también los ajustes, recordatorios e historial de búsqueda de WinRust? Los mods, el texto sin guardar del Bloc de notas y las copias del registro se conservan.", de: "Auch Ihre WinRust-Einstellungen, Erinnerungen und den Suchverlauf löschen? Mods, nicht gespeicherter Editor-Text und Registrierungssicherungen bleiben.", fr: "Supprimer aussi vos réglages WinRust, vos rappels et l’historique de recherche ? Les mods, le texte non enregistré du Bloc-notes et les sauvegardes du registre restent.", tr: "WinRust ayarlarınız, anımsatıcılarınız ve arama geçmişiniz de silinsin mi? Modlar, kaydedilmemiş Not Defteri metni ve kayıt defteri yedekleri kalır.", tw: "是否一併刪除 WinRust 的設定、提醒與搜尋記錄？模組、記事本中未儲存的文字與登錄備份會保留。", uk: "Видалити також ваші налаштування WinRust, нагадування та історію пошуку? Моди, незбережений текст Блокнота й копії реєстру залишаться.", pl: "Usunąć też Twoje ustawienia WinRust, przypomnienia i historię wyszukiwania? Mody, niezapisany tekst w Notatniku i kopie rejestru zostaną.");
        unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide("WinRust").as_ptr(), MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION | MB_SETFOREGROUND) == IDYES }
    };
    if what == Settings::Keep || what == Settings::Ask && !ask() {
        return;
    }
    fail(winrust_common::launch::as_user(|| sweep::delete(&d, &sweep::settings(&d))));
    for key in [r"HKCU\Software\WinRust", r"HKCU\Software\rs-shell"] {
        soft(key, reg_del_tree(key));
    }
    let shared = program_data().join("WinRust");
    soft(&shared.display().to_string(), sweep::remove(&shared).map_err(|e| e.to_string()));
}

pub(crate) fn rollback(settings: Settings) -> Result<String, String> { rollback_with(settings, |_, _| {}) }

pub(crate) fn rollback_with(settings: Settings, mut on_result: impl FnMut(usize, Result<(), &str>)) -> Result<String, String> {
    require_admin()?;
    WARN.lock().unwrap().clear();
    init_soft();
    // reverse install order: rust-explorer (which switched Explorer off) goes before topbar, else the session is left with no panel and no shell
    let mut errs = Vec::new();
    let mut failed_removals: Vec<&'static str> = Vec::new();
    for (i, p) in PLUGINS.iter().enumerate().rev() {
        if !((p.installed)() || leftovers(p.name)) { continue; }
        let Some((_, uninst)) = p.actions else { continue };
        if let Some(dep) = blocked_by_failed_removal(p.name, &failed_removals) {
            let e = format!("skipped because {dep} failed to uninstall");
            log(&format!("{}: {e}", p.name));
            on_result(i, Err(&e));
            errs.push(format!("{}: {e}", p.name));
            failed_removals.push(p.name);
            continue;
        }
        match uninst() {
            Ok(()) => on_result(i, Ok(())),
            Err(e) => {
                log(&format!("{}: {e}", p.name));
                on_result(i, Err(&e));
                errs.push(format!("{}: {e}", p.name));
                failed_removals.push(p.name);
            }
        }
    }
    updater_sync(); // nothing left: the update task and the installer copy go too
    if errs.is_empty() && !PLUGINS.iter().any(|p| (p.installed)() || leftovers(p.name)) {
        sweep(settings);
    }
    let warnings = WARN.lock().unwrap().join(" | ");
    let note = if warnings.is_empty() { "" } else {
        log(&format!("rollback: {warnings}"));
        t!(" Есть предупреждения (см. %ProgramData%\\plugin-launcher\\install.log).", " See warnings in %ProgramData%\\plugin-launcher\\install.log.", ar: " راجع التحذيرات في %ProgramData%\\plugin-launcher\\install.log.", ja: " 警告は %ProgramData%\\plugin-launcher\\install.log を参照してください。", pt: " Veja os avisos em %ProgramData%\\plugin-launcher\\install.log.", zh: " 警告请见 %ProgramData%\\plugin-launcher\\install.log。", es: " Consulta las advertencias en %ProgramData%\\plugin-launcher\\install.log.", de: " Warnungen siehe %ProgramData%\\plugin-launcher\\install.log.", fr: " Voir les avertissements dans %ProgramData%\\plugin-launcher\\install.log.", tr: " %ProgramData%\\plugin-launcher\\install.log dosyasındaki uyarıları inceleyin.", tw: " 請參閱 %ProgramData%\\plugin-launcher\\install.log 中的警告。", uk: " Див. попередження у %ProgramData%\\plugin-launcher\\install.log.", pl: " Zobacz ostrzeżenia w %ProgramData%\\plugin-launcher\\install.log.")
    };
    if errs.is_empty() {
        Ok(tf!("Все плагины удалены.{note}", "All plugins removed.{note}", ar: "أُزيلت كل المكونات الإضافية.{note}", ja: "すべてのプラグインを削除しました。{note}", pt: "Todos os plugins foram removidos.{note}", zh: "所有插件已移除。{note}", es: "Se quitaron todos los plugins.{note}", de: "Alle Plugins entfernt.{note}", fr: "Tous les composants ont été supprimés.{note}", tr: "Bütün pluginler yok edildi 💥.{note}", tw: "所有外掛程式已移除。{note}", uk: "Усі плагіни видалено.{note}", pl: "Usunięto wszystkie wtyczki.{note}"))
    } else {
        Err(format!("{}{note}", errs.join("; ")))
    }
}
