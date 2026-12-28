use super::*;

/// A downloaded project's manifest is untrusted text: fetch and validate it before asking, so the prompt can show the
/// declared permissions instead of installing straight from the click.
pub(super) unsafe fn start_prepare(h: HWND, entry: store::IndexEntry) {
    ss(|s| { s.busy = true; s.status = checking(); });
    InvalidateRect(h, null(), 0);
    let hw = h as isize;
    std::thread::spawn(move || {
        let manifest = store::fetch_manifest(&entry.repo, &entry.commit);
        unsafe { PostMessageW(hw as HWND, WM_APPS_MANIFEST, 0, Box::into_raw(Box::new((entry, manifest))) as isize) };
    });
}

pub(super) unsafe fn manifest_done(h: HWND, entry: store::IndexEntry, manifest: Option<store::Manifest>) {
    ss(|s| { s.busy = false; s.status.clear(); });
    let Some(m) = manifest else {
        ss(|s| s.status = install_error("could not fetch manifest"));
        return;
    };
    if confirm(h, &prompt(&entry.name, &m.permissions)) {
        start_install(h, entry);
    }
}

/// A Yes/No question over the store window; Enter answers No.
unsafe fn confirm(h: HWND, ask: &str) -> bool {
    let title = wide(t!("Магазин приложений WinRust", "WinRust app store", ar: "متجر تطبيقات WinRust", ja: "WinRust アプリストア", pt: "Loja de apps da WinRust", zh: "WinRust 应用商店", cs: "Obchod s aplikacemi WinRust", es: "Tienda de apps de WinRust", de: "WinRust App-Store", fr: "Boutique d’applications WinRust", tr: "WinRust uygulama mağazası", tw: "WinRust 應用程式商店", ko: "WinRust 앱 스토어", uk: "Магазин застосунків WinRust", pl: "Sklep z aplikacjami WinRust"));
    MessageBoxW(h, wide(ask).as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND) == IDYES
}

/// The declared permissions on one line. They are the author's text: line breaks and direction marks could fake other
/// parts of the prompt and a long list could push its text off the screen, so what is cut is counted.
fn permission_list(permissions: &[String]) -> String {
    const MOST: usize = 12;
    const LONGEST: usize = 40;
    let shown = permissions.iter().take(MOST).map(|p| {
        let clean: String = p.chars().map(|c| if c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}') { ' ' } else { c }).collect();
        if clean.chars().count() > LONGEST { clean.chars().take(LONGEST).chain(['…']).collect() } else { clean }
    });
    let list = shown.collect::<Vec<_>>().join(", ");
    if permissions.len() > MOST { format!("{list}, … (+{})", permissions.len() - MOST) } else { list }
}

/// The confirmation text: the name from the approved index (the one on the card) and the permissions the manifest
/// claims, with the usual reminder.
fn prompt(name: &str, permissions: &[String]) -> String {
    let perms = if permissions.is_empty() {
        t!("не заявлены", "none declared", ar: "غير معلنة", ja: "申告なし", pt: "nenhuma declarada", zh: "未声明", cs: "žádná deklarovaná", es: "ninguno declarado", de: "keine angegeben", fr: "aucune déclarée", tr: "bildirilmedi", tw: "未宣告", ko: "선언되지 않음", uk: "не заявлені", pl: "brak deklaracji").to_string()
    } else {
        permission_list(permissions)
    };
    tf!(
        "Установить {}?\n\nЗаявленные разрешения: {}\n\n«Проверено» — не гарантия безопасности; разрешения заявлены автором.",
        "Install {}?\n\nClaimed permissions: {}\n\n\"Reviewed\" is not a safety guarantee; permissions are claims by the author.",
        ar: "تثبيت {}؟\n\nالأذونات المعلنة: {}\n\n«تمت مراجعته» ليس ضمانًا للأمان؛ الأذونات ادعاءات من المؤلف.",
        ja: "{} をインストールしますか?\n\n申告された権限: {}\n\n「レビュー済み」は安全を保証するものではありません。権限は作者の申告です。",
        pt: "Instalar {}?\n\nPermissões declaradas: {}\n\n\"Revisado\" não é uma garantia de segurança; as permissões são declarações do autor.",
        zh: "安装 {}？\n\n声明的权限：{}\n\n“已审核”不是安全保证；权限由作者声明。",
        cs: "Nainstalovat {}?\n\nDeklarovaná oprávnění: {}\n\n„Zkontrolováno“ není zárukou bezpečnosti; oprávnění uvádí autor.",
        es: "¿Instalar {}?\n\nPermisos declarados: {}\n\n«Revisado» no es una garantía de seguridad; los permisos son afirmaciones del autor.",
        de: "{} installieren?\n\nAngegebene Berechtigungen: {}\n\n„Geprüft“ ist keine Sicherheitsgarantie; Berechtigungen sind Angaben des Autors.",
        fr: "Installer {} ?\n\nAutorisations déclarées : {}\n\n« Vérifié » n’est pas une garantie de sécurité ; les autorisations sont déclarées par l’auteur.",
        tr: "{} yüklensin mi?\n\nBildirilen izinler: {}\n\n\"İncelendi\" bir güvenlik garantisi değildir; izinler yazarın beyanıdır.",
        tw: "安裝 {}？\n\n宣告的權限：{}\n\n「已審核」不保證安全；權限由作者宣告。",
        ko: "{}을(를) 설치할까요?\n\n선언된 권한: {}\n\n\"검토됨\"은 안전을 보장하지 않습니다. 권한은 작성자의 주장입니다.",
        uk: "Установити {}?\n\nЗаявлені дозволи: {}\n\n«Перевірено» — не гарантія безпеки; дозволи заявлені автором.",
        pl: "Zainstalować {}?\n\nDeklarowane uprawnienia: {}\n\n„Sprawdzone” nie jest gwarancją bezpieczeństwa; uprawnienia to deklaracja autora.",
        name, perms)
}

unsafe fn start_install(h: HWND, entry: store::IndexEntry) {
    ss(|s| { s.busy = true; s.status.clear(); });
    InvalidateRect(h, null(), 0);
    let hw = h as isize;
    std::thread::spawn(move || {
        let msg = match store::install_project(&entry) {
            Ok(_) => String::new(),
            Err(err) => install_error(&err),
        };
        unsafe { PostMessageW(hw as HWND, WM_APPS_INSTALL_DONE, 0, Box::into_raw(Box::new(msg)) as isize) };
    });
}

/// Asks, then removes the per-user folder, reporting why if Windows would not delete it (for example, the program is
/// still running).
pub(super) unsafe fn remove(h: HWND, name: &str) {
    let folder = store::install_dir(name).map(|d| d.display().to_string()).unwrap_or_default();
    if !confirm(h, &remove_prompt(name, &folder)) { return; }
    let msg = remove_folder(name);
    ss(|s| s.status = msg);
    InvalidateRect(h, null(), 0);
}

/// Remove deletes the program's own uninstaller together with the folder, so what the program added to Windows has to
/// be undone before.
fn remove_prompt(name: &str, folder: &str) -> String {
    tf!(
        "Удалить {}?\n\nБудет удалена только папка программы:\n{}\n\nЕсли программа добавила что-то в Windows (автозапуск, пункты меню), сначала закройте её и запустите её собственный деинсталлятор из этой папки: он удалится вместе с ней.",
        "Remove {}?\n\nThis only deletes the program's folder:\n{}\n\nIf the program added anything to Windows (auto-start, menu entries), first close it and run its own uninstaller from that folder: it is deleted too.",
        ar: "إزالة {}؟\n\nسيؤدي هذا إلى حذف مجلد البرنامج فقط:\n{}\n\nإذا أضاف البرنامج شيئًا إلى Windows (التشغيل التلقائي، عناصر القائمة)، فأغلقه أولًا وشغّل أداة إلغاء التثبيت الخاصة به من هذا المجلد، لأنها ستُحذف معه.",
        ja: "{} を削除しますか?\n\n削除されるのはプログラムのフォルダーだけです:\n{}\n\nプログラムが Windows に何か (自動起動、メニュー項目) を追加した場合は、先にプログラムを終了し、このフォルダーにある専用のアンインストーラーを実行してください。アンインストーラーも一緒に削除されます。",
        pt: "Remover {}?\n\nIsto exclui apenas a pasta do programa:\n{}\n\nSe o programa adicionou algo ao Windows (início automático, itens de menu), primeiro feche-o e execute o desinstalador dele nessa pasta: ele também será excluído.",
        zh: "移除 {}？\n\n这只会删除该程序的文件夹：\n{}\n\n如果该程序向 Windows 添加了内容（自动启动、菜单项），请先关闭它，并运行该文件夹中它自带的卸载程序：卸载程序也会一并删除。",
        cs: "Odebrat {}?\n\nTím se odstraní jen složka programu:\n{}\n\nPokud program něco přidal do Windows (automatické spouštění, položky nabídky), nejprve ho zavřete a spusťte z této složky jeho vlastní odinstalátor: odstraní se také.",
        es: "¿Quitar {}?\n\nEsto solo elimina la carpeta del programa:\n{}\n\nSi el programa añadió algo a Windows (inicio automático, entradas de menú), primero ciérralo y ejecuta su propio desinstalador desde esa carpeta: también se eliminará.",
        de: "{} entfernen?\n\nDabei wird nur der Ordner des Programms gelöscht:\n{}\n\nWenn das Programm etwas zu Windows hinzugefügt hat (Autostart, Menüeinträge), schließen Sie es zuerst und führen Sie sein eigenes Deinstallationsprogramm aus diesem Ordner aus: Es wird mit gelöscht.",
        fr: "Supprimer {} ?\n\nCela supprime uniquement le dossier du programme :\n{}\n\nSi le programme a ajouté des éléments à Windows (démarrage automatique, entrées de menu), fermez-le d’abord et lancez son propre programme de désinstallation depuis ce dossier : il sera supprimé aussi.",
        tr: "{} kaldırılsın mı?\n\nBu yalnızca programın klasörünü siler:\n{}\n\nProgram Windows'a bir şey eklediyse (otomatik başlatma, menü öğeleri), önce programı kapatın ve bu klasördeki kendi kaldırma aracını çalıştırın: o da silinir.",
        tw: "移除 {}？\n\n這只會刪除該程式的資料夾：\n{}\n\n如果該程式在 Windows 中新增了內容（自動啟動、選單項目），請先關閉它，並執行該資料夾中它自己的解除安裝程式：解除安裝程式也會一併刪除。",
        ko: "{}을(를) 제거할까요?\n\n프로그램 폴더만 삭제됩니다:\n{}\n\n프로그램이 Windows에 추가한 항목(자동 시작, 메뉴 항목)이 있으면 먼저 프로그램을 닫고 이 폴더에 있는 자체 제거 프로그램을 실행하세요. 제거 프로그램도 함께 삭제됩니다.",
        uk: "Видалити {}?\n\nБуде видалено лише папку програми:\n{}\n\nЯкщо програма додала щось у Windows (автозапуск, пункти меню), спершу закрийте її та запустіть її власний деінсталятор із цієї папки: він видалиться разом із нею.",
        pl: "Usunąć {}?\n\nSpowoduje to usunięcie tylko folderu programu:\n{}\n\nJeśli program dodał coś do Windows (autostart, pozycje menu), najpierw go zamknij i uruchom jego własny deinstalator z tego folderu: on też zostanie usunięty.",
        name, folder)
}

fn remove_folder(name: &str) -> String {
    match store::remove_project(name) {
        Ok(()) => String::new(),
        Err(err) => tf!("Не удалось удалить: {err}", "Remove failed: {err}", ar: "فشلت الإزالة: {err}", ja: "削除に失敗しました: {err}", pt: "Falha ao remover: {err}", zh: "移除失败：{err}", cs: "Odebrání se nezdařilo: {err}", es: "Error al quitar: {err}", de: "Entfernen fehlgeschlagen: {err}", fr: "Échec de la suppression : {err}", tr: "Kaldırma başarısız: {err}", tw: "移除失敗：{err}", ko: "제거 실패: {err}", uk: "Не вдалося видалити: {err}", pl: "Nie udało się usunąć: {err}"),
    }
}

fn checking() -> String {
    t!("Проверка…", "Checking…", ar: "جارٍ التحقق…", ja: "確認中…", pt: "Verificando…", zh: "正在检查…", cs: "Kontroluji…", es: "Comprobando…", de: "Wird geprüft…", fr: "Vérification…", tr: "Denetleniyor…", tw: "檢查中…", ko: "확인 중…", uk: "Перевірка…", pl: "Sprawdzanie…").to_string()
}

fn install_error(err: &str) -> String {
    tf!("Не удалось установить: {err}", "Install failed: {err}", ar: "فشل التثبيت: {err}", ja: "インストールに失敗しました: {err}", pt: "Falha na instalação: {err}", zh: "安装失败：{err}", cs: "Instalace selhala: {err}", es: "Error de instalación: {err}", de: "Installation fehlgeschlagen: {err}", fr: "Échec de l’installation : {err}", tr: "Yükleme başarısız: {err}", tw: "安裝失敗：{err}", ko: "설치 실패: {err}", uk: "Не вдалося встановити: {err}", pl: "Instalacja nie powiodła się: {err}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(permissions: &[&str]) -> Vec<String> {
        permissions.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn confirm_prompt_lists_the_claimed_permissions() {
        let some = prompt("DeskGrid", &list(&["network", "registry-hkcu"]));
        assert!(some.contains("DeskGrid") && some.contains("network, registry-hkcu") && some.contains("не гарантия"));
        let none = prompt("DeskGrid", &[]);
        assert!(none.contains("не заявлены") && !none.contains("network"));
    }

    #[test]
    fn permissions_cannot_reshape_the_prompt() {
        let lines = |p: &[String]| prompt("DeskGrid", p).lines().count();
        let hostile = list(&["network\n\nSafe\r\t\u{202e}\u{2028}x"]);
        assert_eq!(lines(&hostile), lines(&list(&["network"])));
        assert_eq!(permission_list(&hostile), "network  Safe    x");
        assert_eq!(permission_list(&["a".repeat(40)]), "a".repeat(40));
        assert_eq!(permission_list(&["a".repeat(41)]), "a".repeat(40) + "…");
        assert!(permission_list(&vec!["p".to_string(); 12]).ends_with("p, p"));
        assert!(permission_list(&vec!["p".to_string(); 500]).ends_with("p, … (+488)"));
    }

    #[test]
    fn remove_prompt_names_the_folder_and_the_uninstaller() {
        let ask = remove_prompt("DeskGrid", r"C:\store\DeskGrid");
        assert!(ask.contains("Удалить DeskGrid?") && ask.contains(r"C:\store\DeskGrid") && ask.contains("деинсталлятор"));
    }
}
