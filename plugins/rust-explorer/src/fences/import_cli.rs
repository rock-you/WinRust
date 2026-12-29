use super::*;

// ---------- import command line ----------

pub(crate) struct ImportArgs {
    pub(crate) path: Option<PathBuf>,
    pub(crate) preview: bool,
}

/// Pure: the import command line, or None when `--import-fences` is absent.
pub(crate) fn parse_import_args(args: &[String]) -> Option<ImportArgs> {
    let (mut found, mut path, mut preview) = (false, None, false);
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        if let Some(p) = a.strip_prefix("--import-fences=") {
            found = true;
            path = Some(PathBuf::from(p));
        } else if a == "--import-fences" {
            found = true;
            path = it.peek().filter(|s| !s.starts_with("--")).map(|s| PathBuf::from(s.as_str()));
            if path.is_some() { it.next(); }
        } else if a == "--preview" || a == "--dry-run" {
            preview = true;
        }
    }
    found.then_some(ImportArgs { path, preview })
}

fn usage_text() -> String {
    t!("Использование: rust-explorer --import-fences <файл> [--preview]",
       "Usage: rust-explorer --import-fences <file> [--preview]",
       ar: "الاستخدام: rust-explorer --import-fences <ملف> [--preview]",
       ja: "使い方: rust-explorer --import-fences <ファイル> [--preview]",
       pt: "Uso: rust-explorer --import-fences <arquivo> [--preview]",
       zh: "用法：rust-explorer --import-fences <文件> [--preview]",
       cs: "Použití: rust-explorer --import-fences <soubor> [--preview]",
       es: "Uso: rust-explorer --import-fences <archivo> [--preview]",
       de: "Verwendung: rust-explorer --import-fences <Datei> [--preview]",
       fr: "Utilisation : rust-explorer --import-fences <fichier> [--preview]",
       tr: "Kullanım: rust-explorer --import-fences <dosya> [--preview]",
       tw: "用法：rust-explorer --import-fences <檔案> [--preview]",
       ko: "사용법: rust-explorer --import-fences <파일> [--preview]",
       uk: "Використання: rust-explorer --import-fences <файл> [--preview]",
       pl: "Użycie: rust-explorer --import-fences <plik> [--preview]").to_string()
}

fn preview_line(p: &Preview) -> String {
    let (fences, tabs, items, matched, unmatched) = (p.fences.len(), p.tabs, p.items, p.matched, p.unmatched.len());
    tf!("Предпросмотр файла-источника: групп {fences}, вкладок {tabs}, элементов {items}; найдено {matched}, не найдено {unmatched}. Файл не изменён.",
        "Preview of the source file: {fences} fences, {tabs} tabs, {items} items; {matched} matched, {unmatched} unmatched. Nothing was written.",
        ar: "معاينة ملف المصدر: {fences} مجموعات، {tabs} علامات تبويب، {items} عناصر؛ تمت مطابقة {matched}، غير مطابق {unmatched}. لم يُكتب أي شيء.",
        ja: "ソースファイルのプレビュー: フェンス {fences}、タブ {tabs}、項目 {items}、一致 {matched}、不一致 {unmatched}。何も書き込まれていません。",
        pt: "Pré-visualização do arquivo de origem: {fences} grupos, {tabs} abas, {items} itens; {matched} encontrados, {unmatched} não encontrados. Nada foi gravado.",
        zh: "源文件预览：{fences} 个收纳格，{tabs} 个标签，{items} 个项目；已匹配 {matched}，未匹配 {unmatched}。未写入任何内容。",
        cs: "Náhled zdrojového souboru: {fences} skupin, {tabs} karet, {items} položek; {matched} nalezeno, {unmatched} nenalezeno. Nic nebylo zapsáno.",
        es: "Vista previa del archivo de origen: {fences} grupos, {tabs} pestañas, {items} elementos; {matched} encontrados, {unmatched} no encontrados. No se escribió nada.",
        de: "Vorschau der Quelldatei: {fences} Gruppen, {tabs} Registerkarten, {items} Elemente; {matched} gefunden, {unmatched} nicht gefunden. Nichts wurde geschrieben.",
        fr: "Aperçu du fichier source : {fences} groupes, {tabs} onglets, {items} éléments ; {matched} trouvés, {unmatched} introuvables. Rien n’a été écrit.",
        tr: "Kaynak dosya önizlemesi: {fences} grup, {tabs} sekme, {items} öğe; {matched} eşleşti, {unmatched} eşleşmedi. Hiçbir şey yazılmadı.",
        tw: "來源檔案預覽：{fences} 個收納格，{tabs} 個分頁，{items} 個項目；已符合 {matched}，未符合 {unmatched}。未寫入任何內容。",
        ko: "원본 파일 미리보기: 펜스 {fences}개, 탭 {tabs}개, 항목 {items}개; 일치 {matched}, 불일치 {unmatched}. 아무것도 쓰지 않았습니다.",
        uk: "Попередній перегляд файлу-джерела: груп {fences}, вкладок {tabs}, елементів {items}; знайдено {matched}, не знайдено {unmatched}. Файл не змінено.",
        pl: "Podgląd pliku źródłowego: {fences} grup, {tabs} kart, {items} elementów; znaleziono {matched}, nie znaleziono {unmatched}. Nic nie zapisano.")
}

fn applied_line(a: &Added) -> String {
    let (fences, tabs, items) = (a.fences, a.tabs, a.items);
    tf!("Импортировано: новых групп {fences}, вкладок {tabs}, элементов {items}.",
        "Imported: {fences} new fences, {tabs} tabs, {items} items.",
        ar: "تم الاستيراد: {fences} مجموعات جديدة، {tabs} علامات تبويب، {items} عناصر.",
        ja: "インポートしました: 新しいフェンス {fences}、タブ {tabs}、項目 {items}。",
        pt: "Importado: {fences} grupos novos, {tabs} abas, {items} itens.",
        zh: "已导入：{fences} 个新收纳格，{tabs} 个标签，{items} 个项目。",
        cs: "Importováno: {fences} nových skupin, {tabs} karet, {items} položek.",
        es: "Importado: {fences} grupos nuevos, {tabs} pestañas, {items} elementos.",
        de: "Importiert: {fences} neue Gruppen, {tabs} Registerkarten, {items} Elemente.",
        fr: "Importé : {fences} nouveaux groupes, {tabs} onglets, {items} éléments.",
        tr: "İçe aktarıldı: {fences} yeni grup, {tabs} sekme, {items} öğe.",
        tw: "已匯入：{fences} 個新收納格，{tabs} 個分頁，{items} 個項目。",
        ko: "가져옴: 새 펜스 {fences}개, 탭 {tabs}개, 항목 {items}개.",
        uk: "Імпортовано: нових груп {fences}, вкладок {tabs}, елементів {items}.",
        pl: "Zaimportowano: nowych grup {fences}, kart {tabs}, elementów {items}.")
}

fn desktop_running_text() -> String {
    t!("Рабочий стол WinRust запущен. Закройте его или выйдите из системы и войдите снова, затем повторите импорт — fences.txt не изменён.",
      "The WinRust desktop is running. Close it or sign out and back in, then repeat the import; fences.txt was not changed.",
      ar: "سطح مكتب WinRust قيد التشغيل. أغلقه أو سجّل الخروج ثم الدخول مجددًا ثم أعد الاستيراد؛ لم يتغير fences.txt.",
      ja: "WinRust デスクトップが実行中です。閉じるか、サインアウトして再度サインインしてからインポートをやり直してください。fences.txt は変更されていません。",
      pt: "A área de trabalho do WinRust está em execução. Feche-a ou saia e entre novamente e repita a importação; fences.txt não foi alterado.",
      zh: "WinRust 桌面正在运行。请关闭它或注销后重新登录，然后重新导入；fences.txt 未更改。",
      cs: "Plocha WinRust je spuštěná. Zavřete ji nebo se odhlaste a přihlaste znovu a import zopakujte; fences.txt se nezměnil.",
      es: "El escritorio de WinRust está en ejecución. Ciérrelo o cierre y vuelva a iniciar sesión y repita la importación; fences.txt no se modificó.",
      de: "Der WinRust-Desktop läuft. Schließen Sie ihn oder melden Sie sich ab und erneut an und wiederholen Sie den Import; fences.txt wurde nicht geändert.",
      fr: "Le bureau WinRust est en cours d’exécution. Fermez-le ou déconnectez-vous puis reconnectez-vous et relancez l’import ; fences.txt n’a pas été modifié.",
      tr: "WinRust masaüstü çalışıyor. Kapatın veya oturumu kapatıp yeniden açın ve içe aktarmayı yineleyin; fences.txt değiştirilmedi.",
      tw: "WinRust 桌面正在執行。請關閉它或登出後重新登入，然後重新匯入；fences.txt 未變更。",
      ko: "WinRust 데스크톱이 실행 중입니다. 닫거나 로그아웃한 뒤 다시 로그인하여 가져오기를 반복하세요. fences.txt는 변경되지 않았습니다.",
      uk: "Робочий стіл WinRust запущено. Закрийте його або вийдіть із системи та увійдіть знову, потім повторіть імпорт — fences.txt не змінено.",
      pl: "Pulpit WinRust jest uruchomiony. Zamknij go lub wyloguj się i zaloguj ponownie, a potem powtórz import; fences.txt nie został zmieniony.").to_string()
}

fn unmatched_line(u: &Unmatched) -> String {
    let (group, sheet, item) = (&u.group, &u.sheet, &u.item);
    tf!("Не найдено: группа «{group}», вкладка «{sheet}»: {item} — файл не тронут",
        "Unmatched: fence \"{group}\", tab \"{sheet}\": {item} (file left untouched)",
        ar: "غير مطابق: المجموعة \"{group}\"، علامة التبويب \"{sheet}\": {item} (لم يُمس الملف)",
        ja: "不一致: フェンス「{group}」、タブ「{sheet}」: {item}（ファイルは変更していません）",
        pt: "Não encontrado: grupo \"{group}\", aba \"{sheet}\": {item} (arquivo não alterado)",
        zh: "未匹配：收纳格「{group}」，标签「{sheet}」：{item}（文件未改动）",
        cs: "Nenalezeno: skupina \"{group}\", karta \"{sheet}\": {item} (soubor beze změny)",
        es: "No encontrado: grupo \"{group}\", pestaña \"{sheet}\": {item} (archivo sin tocar)",
        de: "Nicht gefunden: Gruppe \"{group}\", Registerkarte \"{sheet}\": {item} (Datei unverändert)",
        fr: "Introuvable : groupe « {group} », onglet « {sheet} » : {item} (fichier inchangé)",
        tr: "Eşleşmedi: grup \"{group}\", sekme \"{sheet}\": {item} (dosyaya dokunulmadı)",
        tw: "未符合：收納格「{group}」，分頁「{sheet}」：{item}（檔案未更動）",
        ko: "불일치: 펜스 \"{group}\", 탭 \"{sheet}\": {item} (파일은 변경되지 않음)",
        uk: "Не знайдено: група «{group}», вкладка «{sheet}»: {item} — файл не змінено",
        pl: "Nie znaleziono: grupa \"{group}\", karta \"{sheet}\": {item} (plik nietknięty)")
}

fn desktop_names_unavailable() -> String {
    t!("Папки рабочего стола недоступны (сбой COM или системных папок)",
      "Desktop folders are unavailable (COM or known folders failed)",
      ar: "مجلدات سطح المكتب غير متاحة (فشل COM أو المجلدات المعروفة)",
      ja: "デスクトップ フォルダーを取得できません（COM または既知のフォルダーの失敗）",
      pt: "As pastas da área de trabalho não estão disponíveis (falha de COM ou pastas conhecidas)",
      zh: "无法访问桌面文件夹（COM 或已知文件夹失败）",
      cs: "Složky plochy nejsou dostupné (selhání COM nebo známých složek)",
      es: "Las carpetas del escritorio no están disponibles (fallo de COM o carpetas conocidas)",
      de: "Desktop-Ordner sind nicht verfügbar (COM- oder bekannte Ordner fehlgeschlagen)",
      fr: "Les dossiers du bureau sont indisponibles (échec de COM ou des dossiers connus)",
      tr: "Masaüstü klasörleri kullanılamıyor (COM veya bilinen klasörler başarısız oldu)",
      tw: "無法使用桌面資料夾（COM 或已知資料夾失敗）",
      ko: "데스크톱 폴더를 사용할 수 없습니다(COM 또는 알려진 폴더 실패)",
      uk: "Папки робочого стола недоступні (збій COM або відомих папок)",
      pl: "Foldery pulpitu są niedostępne (błąd COM lub znanych folderów)").to_string()
}

fn desktop_dirs_unreadable() -> String {
    t!("Не удалось прочитать ни папку рабочего стола пользователя, ни общую папку рабочего стола",
      "Neither the user nor the public desktop folder can be read",
      ar: "تعذرت قراءة مجلد سطح مكتب المستخدم ولا مجلد سطح المكتب العام",
      ja: "ユーザーのデスクトップ フォルダーもパブリック デスクトップ フォルダーも読み取れません",
      pt: "Não foi possível ler a pasta da área de trabalho do usuário nem a pública",
      zh: "无法读取用户桌面文件夹和公用桌面文件夹",
      cs: "Nelze přečíst složku plochy uživatele ani veřejnou složku plochy",
      es: "No se puede leer ni la carpeta del escritorio del usuario ni la pública",
      de: "Weder der Benutzer- noch der öffentliche Desktop-Ordner kann gelesen werden",
      fr: "Ni le dossier du bureau de l’utilisateur ni le dossier public ne peuvent être lus",
      tr: "Ne kullanıcı ne de genel masaüstü klasörü okunabildi",
      tw: "無法讀取使用者桌面資料夾或公用桌面資料夾",
      ko: "사용자 데스크톱 폴더와 공용 데스크톱 폴더를 읽을 수 없습니다",
      uk: "Не вдалося прочитати ні папку робочого стола користувача, ні спільну папку робочого стола",
      pl: "Nie można odczytać ani folderu pulpitu użytkownika, ani folderu publicznego").to_string()
}

fn desktop_names() -> Result<Vec<String>, String> {
    let dirs = sh::desktop_dirs();
    if dirs.is_empty() { return Err(desktop_names_unavailable()); }
    let mut names = Vec::new();
    let mut readable = 0;
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        readable += 1;
        names.extend(rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()));
    }
    if readable == 0 { return Err(desktop_dirs_unreadable()); }
    Ok(names)
}

/// True when a WinRust desktop owns its single-instance mutex or its `Progman`/`rs-desktop` window exists. That
/// desktop keeps fences in memory and saves them on later changes, which would overwrite an import written now.
fn desktop_running() -> bool {
    let h = unsafe { windows_sys::Win32::System::Threading::OpenMutexW(0x0010_0000 /* SYNCHRONIZE */, 0, w(r"Local\WinRust-RustExplorer-Desktop").as_ptr()) };
    if !h.is_null() {
        unsafe { CloseHandle(h) };
        return true;
    }
    !unsafe { FindWindowW(w("Progman").as_ptr(), w("rs-desktop").as_ptr()) }.is_null()
}

fn output() -> Box<dyn std::io::Write> {
    let h = unsafe { windows_sys::Win32::System::Console::GetStdHandle(windows_sys::Win32::System::Console::STD_OUTPUT_HANDLE) };
    if !h.is_null() && h != INVALID_HANDLE_VALUE { return Box::new(std::io::stdout()); }
    unsafe { windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS) };
    winrust_common::utf8_console();
    match fs::OpenOptions::new().write(true).open("CONOUT$") {
        Ok(f) => Box::new(f),
        Err(_) => Box::new(std::io::sink()),
    }
}

/// The `--import-fences` command: preview or append the documented layout file to the saved fences.
pub(crate) fn import_command() -> Option<i32> {
    let args: Vec<String> = winrust_common::launch::args().skip(1).collect();
    let opts = parse_import_args(&args)?;
    sh::init();
    ui::init_scale();
    Some(run_import(&opts))
}

fn run_import(opts: &ImportArgs) -> i32 {
    let mut out = output();
    run_import_in(opts, &file(), desktop_names(), desktop_running(), &mut *out)
}

fn run_import_in(opts: &ImportArgs, fences_file: &Path, desktop: Result<Vec<String>, String>, desktop_running: bool, out: &mut dyn std::io::Write) -> i32 {
    let mut say = |line: &str| { let _ = writeln!(out, "{line}"); };
    let Some(path) = opts.path.as_ref() else { say(&usage_text()); return 2; };
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => { say(&format!("{}: {e}", path.display())); return 1; }
    };
    let desktop = match desktop {
        Ok(d) => d,
        Err(e) => { say(&e); return 1; }
    };
    let p = match preview_import(&text, &desktop) {
        Ok(p) => p,
        Err(e) => { say(&format!("{}: {e}", path.display())); return 1; }
    };
    if opts.preview {
        say(&preview_line(&p));
    } else {
        if desktop_running { say(&desktop_running_text()); return 1; }
        let existing = match fs::read_to_string(fences_file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => { say(&format!("{}: {e}", fences_file.display())); return 1; }
        };
        let (merged, added) = apply_import(&existing, &p.fences);
        if added.fences > 0 {
            if let Some(dir) = fences_file.parent() { let _ = fs::create_dir_all(dir); }
            if let Err(e) = fs::write(fences_file, merged) {
                say(&format!("{}: {e}", fences_file.display()));
                return 1;
            }
        }
        say(&applied_line(&added));
    }
    for u in &p.unmatched { say(&unmatched_line(u)); }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> { list.iter().map(|s| s.to_string()).collect() }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rx-fence-import-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_import(dir: &Path) -> PathBuf {
        let p = dir.join("layout.txt");
        fs::write(&p, "fence\t10\t20\t340\t280\nsheet\tWork\nitem\tFresh.lnk\nitem\tGone.lnk\n").unwrap();
        p
    }

    fn run_in(dir: &Path, opts: ImportArgs, desktop: Result<Vec<String>, String>, running: bool) -> (i32, String, PathBuf) {
        let fences = dir.join("WinRust").join("fences.txt");
        let mut out: Vec<u8> = Vec::new();
        let code = run_import_in(&opts, &fences, desktop, running, &mut out);
        (code, String::from_utf8_lossy(&out).into_owned(), fences)
    }

    #[test]
    fn run_import_preview_writes_nothing_even_when_the_desktop_runs() {
        let dir = temp_dir("preview");
        let src = write_import(&dir);
        let fences = dir.join("WinRust").join("fences.txt");
        fs::create_dir_all(fences.parent().unwrap()).unwrap();
        fs::write(&fences, "old\n").unwrap();
        let desktop = names(&["Fresh.lnk"]);
        let expected = preview_import(&fs::read_to_string(&src).unwrap(), &desktop).unwrap();
        let opts = ImportArgs { path: Some(src), preview: true };
        let (code, out, path) = run_in(&dir, opts, Ok(desktop), true);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains(&preview_line(&expected)), "{out}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "old\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_import_appends_and_skips_duplicates_on_a_second_run() {
        let dir = temp_dir("write");
        let src = write_import(&dir);
        let opts = ImportArgs { path: Some(src), preview: false };
        let (code, out, fences) = run_in(&dir, opts, Ok(names(&["Fresh.lnk"])), false);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains(&applied_line(&Added { fences: 1, tabs: 1, items: 1 })), "{out}");
        let first = fs::read_to_string(&fences).unwrap();
        let back = load_text(&first);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].sheets[0].items, ["Fresh.lnk"]);
        // Exists now: a second run adds no duplicate and leaves the file byte-identical.
        let src = dir.join("layout.txt");
        let (code, out, _) = run_in(&dir, ImportArgs { path: Some(src), preview: false }, Ok(names(&["Fresh.lnk"])), false);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains(&applied_line(&Added { fences: 0, tabs: 0, items: 0 })), "{out}");
        assert_eq!(fs::read_to_string(&fences).unwrap(), first);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_import_reports_only_added_fences_on_partial_and_full_dedup() {
        let dir = temp_dir("dedup");
        let src = write_import(&dir);
        let desktop = names(&["Fresh.lnk", "Other.lnk"]);
        let (code, out, fences) = run_in(&dir, ImportArgs { path: Some(src), preview: false }, Ok(desktop.clone()), false);
        assert_eq!(code, 0, "{out}");
        let one = fs::read_to_string(&fences).unwrap();
        // Source repeats the saved fence and adds a second one with two tabs and three matched items.
        let two_fences = "fence\t10\t20\t340\t280\nsheet\tWork\nitem\tFresh.lnk\nitem\tGone.lnk\n\
            fence\t500\t100\t340\t280\nsheet\tTools\nitem\tFresh.lnk\nitem\tOther.lnk\nsheet\tMore\nitem\tFresh.lnk\n";
        fs::write(dir.join("layout.txt"), two_fences).unwrap();
        let (code, out, _) = run_in(&dir, ImportArgs { path: Some(dir.join("layout.txt")), preview: false }, Ok(desktop.clone()), false);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains(&applied_line(&Added { fences: 1, tabs: 2, items: 3 })), "{out}");
        let after_partial = fs::read_to_string(&fences).unwrap();
        let back = load_text(&after_partial);
        assert_eq!(back.len(), 2);
        assert_ne!(after_partial, one);
        // Full dedup: nothing added, stats say so, and the file is not rewritten.
        let (code, out, _) = run_in(&dir, ImportArgs { path: Some(dir.join("layout.txt")), preview: false }, Ok(desktop), false);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains(&applied_line(&Added { fences: 0, tabs: 0, items: 0 })), "{out}");
        assert_eq!(fs::read_to_string(&fences).unwrap(), after_partial);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_import_aborts_without_writing_when_existing_fences_cannot_be_read() {
        let dir = temp_dir("badread");
        let src = write_import(&dir);
        let fences = dir.join("WinRust").join("fences.txt");
        fs::create_dir_all(fences.parent().unwrap()).unwrap();
        let broken = [0xffu8, 0xfe, 0x00, 0x80];
        fs::write(&fences, broken).unwrap();
        let (code, out, path) = run_in(&dir, ImportArgs { path: Some(src), preview: false }, Ok(names(&["Fresh.lnk"])), false);
        assert_eq!(code, 1, "{out}");
        assert_eq!(fs::read(&path).unwrap(), broken);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_import_refuses_to_write_while_the_desktop_runs_and_on_missing_desktop_folders() {
        let dir = temp_dir("running");
        let src = write_import(&dir);
        let (code, out, fences) = run_in(&dir, ImportArgs { path: Some(src.clone()), preview: false }, Ok(names(&["Fresh.lnk"])), true);
        assert_eq!(code, 1, "{out}");
        assert!(!fences.exists());
        let (code, out, fences) = run_in(&dir, ImportArgs { path: Some(src), preview: false }, Err("desktop folders are unavailable".into()), false);
        assert_eq!(code, 1, "{out}");
        assert!(!fences.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_args_need_the_flag_and_parse_the_path_and_preview() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(parse_import_args(&args(&["C:\\"])).is_none());
        assert!(parse_import_args(&args(&["--preview"])).is_none());
        let a = parse_import_args(&args(&["--import-fences", "layout.txt", "--preview"])).unwrap();
        assert_eq!(a.path, Some(PathBuf::from("layout.txt")));
        assert!(a.preview);
        let b = parse_import_args(&args(&["--preview", "--import-fences=C:\\a b\\x.txt"])).unwrap();
        assert_eq!(b.path, Some(PathBuf::from(r"C:\a b\x.txt")));
        let c = parse_import_args(&args(&["--import-fences", "--preview"])).unwrap();
        assert_eq!(c.path, None);
        assert!(c.preview);
    }
}
