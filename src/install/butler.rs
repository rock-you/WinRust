//! rs-butler: the resident assistant. One exe in its own Program Files folder and a logon task at the desktop user's normal
//! rights (watching needs no administrator, and the butler's own allowlist is written for a process without them). The only
//! thing it registers while running, its toast identity under HKCU, is removed on uninstall.
use crate::*;

pub(crate) const BL_TASK: &str = "rs-butler";
const BL_TOAST_KEY: &str = r"HKCU\Software\Classes\AppUserModelId\WinRust.Butler";

pub(crate) fn bl_dir() -> PathBuf {
    program_files().join("rs-butler")
}

pub(crate) fn bl_installed() -> bool {
    bl_dir().join("rs-butler.exe").is_file()
}

pub(crate) fn bl_install() -> Result<(), String> {
    with_payload(&["rs-butler.exe"], |d| {
        let dst = bl_dir().join("rs-butler.exe");
        i18n::proc::kill_exe(&dst); // an update: a running exe cannot be overwritten
        fs::create_dir_all(bl_dir()).map_err(|e| e.to_string())?;
        put(&d.join("rs-butler.exe"), &dst)?;
        wer_dumps(&["rs-butler.exe"])?;
        soft(t!("задача rs-butler не создана, помощник не начнёт работу при входе", "the rs-butler task was not created: the butler will not start at sign-in", ar: "لم تُنشأ مهمة rs-butler، لن يبدأ المساعد العمل عند تسجيل الدخول", ja: "rs-butler タスクを作成できませんでした。サインイン時にバトラーが起動しません", pt: "a tarefa rs-butler não foi criada: o mordomo não começará a trabalhar no início da sessão", zh: "rs-butler 任务未创建，管家不会在登录时开始工作", es: "la tarea rs-butler no se creó: el mayordomo no empezará al iniciar sesión", de: "die rs-butler-Aufgabe wurde nicht erstellt: der Butler beginnt bei der Anmeldung nicht", fr: "la tâche rs-butler n’a pas été créée : le majordome ne démarrera pas à l’ouverture de session", tr: "rs-butler görevi oluşturulmadı: uşak oturum açıldığında çalışmaya başlamayacak", tw: "未建立 rs-butler 工作，管家不會在登入時開始運作", uk: "завдання rs-butler не створено: дворецький не почне роботу при вході", pl: "nie utworzono zadania rs-butler: kamerdyner nie rozpocznie pracy po logowaniu"), user_task(BL_TASK, &dst, "", false, crate::task::When::Logon));
        soft(t!("rs-butler не запущен", "rs-butler was not started", ar: "لم يبدأ rs-butler", ja: "rs-butler を起動できませんでした", pt: "rs-butler não foi iniciado", zh: "rs-butler 未启动", es: "rs-butler no se inició", de: "rs-butler wurde nicht gestartet", fr: "rs-butler n’a pas été démarré", tr: "rs-butler başlatılmadı", tw: "rs-butler 未啟動", uk: "rs-butler не запущено", pl: "rs-butler nie został uruchomiony"), crate::task::run(BL_TASK));
        Ok(())
    })
}

pub(crate) fn bl_uninstall() -> Result<(), String> {
    let _ = crate::task::delete(BL_TASK);
    tool_remove("rs-butler")?;
    // HKCU through reg.exe means the signed-in user's (session.rs), whoever answered UAC
    let _ = run("reg", &["delete", BL_TOAST_KEY, "/f"]);
    let _ = fs::remove_dir(bl_dir()); // only succeeds when empty
    Ok(())
}
