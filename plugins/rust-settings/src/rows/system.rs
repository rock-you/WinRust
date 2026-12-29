//! Row builders for apps, Windows Update, context menus, shortcuts, and dynamic page dispatch.

use super::*;

/// The registered size; a program without EstimatedSize gets the size of its install folder once the background
/// measurement has read it (#2080). 0: not known.
fn app_size(a: &ext::App) -> u32 {
    if a.kb != 0 { a.kb } else { ext::app_kb(&a.location).unwrap_or(0) }
}

/// Version, size and install date, whatever of them the program registered (#357).
pub(crate) fn app_info(a: &ext::App) -> String {
    super::app_meta::info_text(&a.version, app_size(a), &a.date)
}

pub(crate) fn normalize_app_query(text: &str) -> String {
    text.trim().chars().filter(|c| !c.is_control()).take(256).collect::<String>().trim().to_string()
}

pub(crate) fn filter_apps(a: &mut App, text: &str) {
    a.app_query = text.trim().to_lowercase();
    a.app_query_auto = false;
    // A different app can now occupy the same row. Require a fresh confirmation.
    (a.scroll, a.hover, a.armed) = (0, None, None);
}

/// Clears a pre-filled Apps search when the loaded list has no match, so the full list is shown (#3923).
/// Returns true when the search field text must also be cleared.
pub(crate) fn fallback_unmatched_auto_query(a: &mut App, apps: &[ext::App]) -> bool {
    if !a.app_query_auto {
        return false;
    }
    a.app_query_auto = false;
    if !a.app_query.is_empty() && !apps.iter().any(|p| p.search_name.contains(&a.app_query)) {
        a.app_query.clear();
        (a.scroll, a.hover, a.armed) = (0, None, None);
        return true;
    }
    false
}

pub(crate) fn apps_rows(apps: &[ext::App], query: &str, order: AppOrder) -> Vec<Row> {
    let mut list: Vec<_> = apps.iter().filter(|a| query.is_empty() || a.search_name.contains(query)).collect();
    let count = if query.is_empty() { apps.len().to_string() } else { format!("{} / {}", list.len(), apps.len()) };
    let mut rows = vec![Row::Header(tf!("Установленные программы: {}", "Installed programs: {}", ja: "インストール済みのプログラム: {}", pt: "Programas instalados: {}", zh: "已安装程序：{}", es: "Programas instalados: {}", de: "Installierte Programme: {}", fr: "Programmes installés\u{00a0}: {}", tr: "Kurulu programlar: {}", tw: "已安裝程式：{}", uk: "Установлені програми: {}", ar: "البرامج المثبّتة: {}", pl: "Zainstalowane programy: {}", count))];
    let label = match order {
        AppOrder::Date => t!("по дате установки", "install date", ja: "インストール日", pt: "data de instalação", zh: "安装日期", es: "fecha de instalación", de: "Installationsdatum", fr: "date d’installation", tr: "kurulum tarihi", tw: "安裝日期", uk: "за датою встановлення", ar: "تاريخ التثبيت", pl: "data instalacji"),
        AppOrder::Size => t!("по размеру", "size", ja: "サイズ", pt: "tamanho", zh: "大小", es: "tamaño", de: "Größe", fr: "taille", tr: "boyut", tw: "大小", uk: "за розміром", ar: "الحجم", pl: "rozmiar"),
        AppOrder::Name => t!("по имени", "name", ja: "名前", pt: "nome", zh: "名称", es: "nombre", de: "Name", fr: "nom", tr: "ad", tw: "名稱", uk: "за назвою", ar: "الاسم", pl: "nazwa"),
    };
    rows.push(Row::Item(t!("Сортировка", "Sort by", ja: "並べ替え", pt: "Classificar por", zh: "排序方式", es: "Ordenar por", de: "Sortieren nach", fr: "Trier par", tr: "Sırala", tw: "排序方式", uk: "Сортування", ar: "فرز حسب", pl: "Sortuj według").into(), label.into(), Cmd::AppsSort));
    if list.is_empty() && !query.is_empty() {
        rows.push(Row::Info(t!("Ничего не найдено", "No matching apps", ar: "لا توجد تطبيقات مطابقة", ja: "該当するアプリはありません", pt: "Nenhum aplicativo encontrado", zh: "没有匹配的应用", es: "No se encontraron aplicaciones", de: "Keine passenden Apps", fr: "Aucune application trouvée", tr: "Eşleşen uygulama yok", tw: "沒有符合的應用程式", ko: "일치하는 앱 없음", uk: "Нічого не знайдено", pl: "Brak pasujących aplikacji").into(), String::new()));
    }
    match order {
        AppOrder::Name => {} // the list comes sorted by name
        AppOrder::Date => list.sort_by_cached_key(|a| std::cmp::Reverse(super::app_meta::date_text(&a.date))), // newest first, undated last
        AppOrder::Size => list.sort_by_cached_key(|a| std::cmp::Reverse(app_size(a))), // largest first, unknown last
    }
    rows.extend(list.into_iter().map(|a| Row::Item(a.name.clone(), app_info(a), Cmd::Uninstall(a.uninstall.clone(), a.icon.clone()))));
    rows
}

/// What Windows Update is doing or has found, in a few words.
pub(crate) fn wu_status(s: &wu::State) -> String {
    match (&s.busy, &s.found) {
        (Some(b), _) => b.clone(),
        (_, None) => t!("Ещё не проверялось", "Not checked yet", ar: "لم يُتحقق بعد", ja: "まだ確認していません", pt: "Ainda não verificado", zh: "尚未检查", es: "Aún sin comprobar", de: "Noch nicht geprüft", fr: "Pas encore vérifié", tr: "Henüz kontrol edilmedi", tw: "尚未檢查", uk: "Ще не перевірялося", pl: "Jeszcze nie sprawdzono").into(),
        (_, Some(f)) if wu::available(f) == 0 && !f.is_empty() => tf!("Всё установлено, необязательных: {}", "Up to date, optional updates: {}", ar: "محدّث، التحديثات الاختيارية: {}", ja: "最新の状態です (オプション: {})", pt: "Atualizado, opcionais: {}", zh: "已是最新，可选更新：{}", cs: "Aktuální, volitelné: {}", es: "Al día, opcionales: {}", de: "Auf dem neuesten Stand, optional: {}", fr: "À jour, facultatives\u{00a0}: {}", tr: "Güncel, isteğe bağlı: {}", tw: "已是最新狀態，選用更新：{}", ko: "최신 상태, 선택적 업데이트: {}", uk: "Усе встановлено, необов'язкових: {}", pl: "Aktualne, opcjonalne: {}", f.len()),
        (_, Some(f)) if wu::available(f) == 0 => t!("Всё установлено", "Up to date", ar: "محدّث", ja: "最新の状態です", pt: "Atualizado", zh: "已是最新", es: "Al día", de: "Auf dem neuesten Stand", fr: "À jour", tr: "Güncel", tw: "已是最新狀態", uk: "Усе встановлено", pl: "Aktualne").into(),
        (_, Some(f)) => tf!("Доступно обновлений: {}", "Updates available: {}", ar: "التحديثات المتوفرة: {}", ja: "利用可能な更新プログラム: {}", pt: "Atualizações disponíveis: {}", zh: "可用更新：{}", es: "Actualizaciones disponibles: {}", de: "Verfügbare Updates: {}", fr: "Mises à jour disponibles\u{00a0}: {}", tr: "Mevcut güncellemeler: {}", tw: "有可用更新：{}", uk: "Доступно оновлень: {}", pl: "Dostępne aktualizacje: {}", wu::available(f)),
    }
}

pub(crate) fn wu_rows() -> Vec<Row> {
    wu_rows_of(&wu::state())
}

fn wu_rows_of(s: &wu::State) -> Vec<Row> {
    let found = s.found.clone().unwrap_or_default();
    let status = wu_status(s);
    let mut rows = vec![Row::Header(t!("Центр обновления Windows", "Windows Update", ar: "Windows Update", ja: "Windows Update", pt: "Windows Update", zh: "Windows 更新", es: "Windows Update", tw: "Windows Update", uk: "Центр оновлення Windows", fr: "Windows Update", de: "Windows Update", tr: "Windows Update", pl: "Windows Update").into()), Row::Info(t!("Состояние", "Status", ar: "الحالة", ja: "状態", pt: "Status", zh: "状态", es: "Estado", fr: "État", tr: "Durum", tw: "狀態", uk: "Стан", de: "Status", pl: "Stan").into(), status)];
    if !s.note.is_empty() {
        rows.push(Row::Info(t!("Результат", "Result", ar: "النتيجة", ja: "結果", pt: "Resultado", zh: "结果", es: "Resultado", de: "Ergebnis", fr: "Résultat", tr: "Sonuç", tw: "結果", uk: "Результат", pl: "Wynik").into(), s.note.clone()));
    }
    for (f, o) in &s.results {
        rows.push(Row::Hint(Box::new(Row::State(f.title.clone(), o.text().into(), if o.installed() { Tone::Good } else { Tone::Todo })), o.why()));
    }
    // the ones that failed just now stand above, with the reason
    for f in found.iter().filter(|f| !f.optional && !s.results.iter().any(|(r, _)| r.id == f.id)) {
        rows.push(Row::Info(t!("Обновление", "Update", ar: "التحديث", ja: "更新", pt: "Atualizar", zh: "更新", es: "Actualizar", fr: "Mettre à jour", tr: "Güncelle", tw: "更新", uk: "Оновлення", de: "Update", pl: "Aktualizacja").into(), f.title.clone()));
    }
    let idle = s.busy.is_none();
    let optional = found.iter().filter(|f| f.optional).count();
    if idle {
        rows.push(Row::Item(t!("Проверить наличие обновлений", "Check for updates", ar: "التحقق من وجود تحديثات", ja: "更新プログラムのチェック", pt: "Verificar atualizações", zh: "检查更新", es: "Buscar actualizaciones", de: "Nach Updates suchen", fr: "Rechercher des mises à jour", tr: "Güncellemeleri denetle", tw: "檢查更新", uk: "Перевірити наявність оновлень", pl: "Sprawdź aktualizacje").into(), String::new(), Cmd::Check));
        if wu::available(&found) > 0 {
            rows.push(Row::Item(t!("Скачать и установить", "Download and install", ar: "التنزيل والتثبيت", ja: "ダウンロードしてインストール", pt: "Baixar e instalar", zh: "下载并安装", es: "Descargar e instalar", de: "Herunterladen und installieren", fr: "Télécharger et installer", tr: "İndir ve yükle", tw: "下載並安裝", uk: "Завантажити та встановити", pl: "Pobierz i zainstaluj").into(), t!("нужны права администратора", "needs administrator rights", ar: "يحتاج إلى حقوق المسؤول", ja: "管理者権限が必要です", pt: "requer direitos de administrador", zh: "需要管理员权限", es: "necesita permisos de administrador", de: "erfordert Administratorrechte", fr: "droits d’administrateur requis", tr: "yönetici izni gerekiyor", tw: "需要系統管理員權限", uk: "потрібні права адміністратора", pl: "wymaga uprawnień administratora").into(), Cmd::Install(wu::Which::Available)));
        }
        // with no optional update "Download and install" already takes everything
        if optional > 0 {
            rows.push(Row::Item(t!("Установить всё сейчас", "Install all now", ar: "تثبيت الكل الآن", ja: "今すぐすべてインストール", pt: "Instalar tudo agora", zh: "立即全部安装", cs: "Nainstalovat vše nyní", es: "Instalar todo ahora", de: "Jetzt alle installieren", fr: "Tout installer maintenant", tr: "Tümünü şimdi yükle", tw: "立即全部安裝", ko: "지금 모두 설치", uk: "Установити все зараз", pl: "Zainstaluj wszystko teraz").into(), tf!("обновлений: {}, вместе с необязательными", "updates: {}, including the optional ones", ar: "التحديثات: {}، بما فيها الاختيارية", ja: "更新プログラム: {} (オプションを含む)", pt: "atualizações: {}, incluindo as opcionais", zh: "更新：{}（包括可选更新）", cs: "aktualizace: {}, včetně volitelných", es: "actualizaciones: {}, incluidas las opcionales", de: "Updates: {}, einschließlich der optionalen", fr: "mises à jour : {}, facultatives comprises", tr: "güncellemeler: {}, isteğe bağlı olanlar dahil", tw: "更新：{}（包括選用更新）", ko: "업데이트: {}(선택적 업데이트 포함)", uk: "оновлень: {}, разом із необов'язковими", pl: "aktualizacje: {}, łącznie z opcjonalnymi", found.len()), Cmd::Install(wu::Which::All)));
        }
    }
    if optional > 1 {
        rows.push(Row::Optional(Cmd::PickAllUpdates, t!("Выбрать все необязательные обновления", "Select all optional updates", ar: "تحديد كل التحديثات الاختيارية", ja: "オプションの更新プログラムをすべて選択", pt: "Selecionar todas as atualizações opcionais", zh: "选择所有可选更新", cs: "Vybrat všechny volitelné aktualizace", es: "Seleccionar todas las actualizaciones opcionales", de: "Alle optionalen Updates auswählen", fr: "Sélectionner toutes les mises à jour facultatives", tr: "Tüm isteğe bağlı güncellemeleri seç", tw: "選取所有選用更新", ko: "선택적 업데이트 모두 선택", uk: "Вибрати всі необов'язкові оновлення", pl: "Zaznacz wszystkie aktualizacje opcjonalne").into(), s.all_picked()));
    }
    // the optional ones, as the Settings app's "Optional updates": nothing is picked until the user picks it
    let group = |driver: bool| found.iter().filter(move |f| f.optional && f.driver == driver);
    for (driver, name) in [(true, t!("Обновления драйверов", "Driver updates", ar: "تحديثات برامج التشغيل", ja: "ドライバー更新プログラム", pt: "Atualizações de driver", zh: "驱动程序更新", es: "Actualizaciones de controladores", tw: "驅動程式更新", uk: "Оновлення драйверів", fr: "Mises à jour de pilotes", de: "Treiberupdates", tr: "Sürücü güncellemeleri", pl: "Aktualizacje sterowników")), (false, t!("Другие обновления", "Other updates", ar: "تحديثات أخرى", ja: "その他の更新プログラム", pt: "Outras atualizações", zh: "其他更新", es: "Otras actualizaciones", tw: "其他更新", uk: "Інші оновлення", fr: "Autres mises à jour", de: "Andere Updates", tr: "Diğer güncellemeler", pl: "Inne aktualizacje"))] {
        let n = group(driver).count();
        if n > 0 {
            rows.push(Row::Header(format!("{name} ({n})")));
            rows.extend(group(driver).map(|f| Row::Optional(Cmd::PickUpdate(f.id.clone()), f.title.clone(), s.picked.contains(&f.id))));
        }
    }
    if idle && optional > 0 {
        let picked = s.picked.len();
        let label = t!("Установить выбранные", "Install selected", ar: "تثبيت المحدد", ja: "選択した項目をインストール", pt: "Instalar selecionadas", zh: "安装所选更新", es: "Instalar seleccionadas", tw: "安裝所選項目", uk: "Установити вибрані", fr: "Installer la sélection", de: "Ausgewählte installieren", tr: "Seçilenleri yükle", pl: "Zainstaluj wybrane");
        rows.push(if picked == 0 {
            Row::Info(label.into(), t!("отметьте нужные обновления", "select the updates you want", ja: "インストールする更新プログラムを選択してください", pt: "selecione as atualizações desejadas", zh: "选择要安装的更新", es: "selecciona las actualizaciones que quieras", tw: "勾選您要安裝的更新", uk: "виберіть потрібні оновлення", ar: "حدّد التحديثات التي تريدها", fr: "sélectionnez les mises à jour voulues", de: "wählen Sie die gewünschten Updates aus", tr: "istediğiniz güncellemeleri seçin", pl: "wybierz aktualizacje, które chcesz zainstalować").into())
        } else {
            Row::Item(label.into(), tf!("выбрано: {}", "selected: {}", ar: "المحدد: {}", ja: "選択: {}", pt: "selecionadas: {}", zh: "已选择：{}", es: "seleccionadas: {}", tw: "已選取：{}", uk: "вибрано: {}", fr: "sélection : {}", de: "ausgewählt: {}", tr: "seçilen: {}", pl: "wybrano: {}", picked), Cmd::Install(wu::Which::Picked))
        });
    }
    rows
}

pub(crate) fn menu_rows() -> Vec<Row> {
    let mut rows = vec![
        Row::Header(t!("Пункты программ в меню правой кнопки", "What programs add to the right-click menu", ar: "ما تضيفه البرامج إلى قائمة النقر بزر الماوس الأيمن", ja: "プログラムが右クリック メニューに追加する項目", pt: "O que os programas adicionam ao menu do botão direito", zh: "程序添加到右键菜单的项目", es: "Lo que los programas añaden al menú contextual", de: "Was Programme zum Rechtsklick-Menü hinzufügen", fr: "Quels programmes ajoutent des éléments au menu contextuel", tr: "Programların sağ tık menüsüne ekledikleri", tw: "程式新增至右鍵選單的項目", uk: "Пункти програм у меню правої кнопки", pl: "Co programy dodają do menu prawego przycisku").into()),
        Row::Info(t!("Когда подействует", "Takes effect", ar: "يسري مفعوله", ja: "反映されるタイミング", pt: "Quando vale", zh: "生效时间", es: "Se aplica", de: "Wirksam", fr: "Prise en compte", tr: "Şu zaman uygulanır", tw: "生效時機", uk: "Коли подіє", pl: "Kiedy zadziała").into(), t!("после перезапуска проводника или входа", "after the file manager restarts or you sign in again", ar: "بعد إعادة تشغيل مدير الملفات أو تسجيل الدخول مرة أخرى", ja: "ファイル マネージャーの再起動か再サインイン後", pt: "após reiniciar o gerenciador de arquivos ou entrar de novo", zh: "重启文件管理器或重新登录后", es: "cuando se reinicia el administrador de archivos o vuelves a iniciar sesión", de: "nach einem Neustart des Dateimanagers oder erneuter Anmeldung", fr: "après le redémarrage du gestionnaire de fichiers ou une nouvelle ouverture de session", tr: "dosya yöneticisi yeniden başlayınca veya tekrar oturum açınca", tw: "重新啟動檔案管理器或重新登入後", uk: "після перезапуску Провідника або повторного входу", pl: "po ponownym uruchomieniu menedżera plików lub ponownym zalogowaniu").into()),
    ];
    for e in menu::entries() {
        let open = menu::is_open(&e.clsid);
        let details = e.details.clone();
        rows.push(Row::Menu(e));
        if open {
            rows.extend(details.into_iter().map(Row::Detail));
        }
    }
    rows
}

pub(crate) fn shortcuts_rows() -> Vec<Row> {
    use winrust_common::shortcuts::{self as sc, TOOLS};
    let installed = sc::tool_exe().is_some();
    let custom = sc::ALL.iter().filter(|&&a| sc::get(a) != a.default()).count();
    let status = if custom == 0 {
        t!("По умолчанию", "Defaults", ar: "الافتراضيات", ja: "既定", pt: "Padrão", zh: "默认", es: "Predeterminados", tw: "預設", uk: "За замовчуванням", fr: "Valeurs par défaut", de: "Standardwerte", tr: "Varsayılanlar", pl: "Domyślne").into()
    } else {
        tf!("Изменено: {}", "Modified: {}", ar: "تاريخ التعديل: {}", ja: "変更: {}", pt: "Alterados: {}", zh: "已修改：{}", es: "Modificados: {}", tw: "已修改：{}", uk: "Змінено: {}", fr: "Modifiés : {}", de: "Geändert: {}", tr: "Değiştirilen: {}", pl: "Zmienione: {}", custom)
    };
    let action_label = if installed {
        t!("Открыть настройку клавиш…", "Open WinRust Shortcuts…", ar: "فتح اختصارات WinRust…", ja: "ショートカット設定を開く…", pt: "Abrir Atalhos da WinRust…", zh: "打开快捷键设置工具…", es: "Abrir Atajos de WinRust…", tw: "開啟 WinRust 快速鍵…", uk: "Відкрити налаштування клавіш…", fr: "Ouvrir les raccourcis WinRust…", de: "WinRust-Tastenkürzel öffnen…", tr: "WinRust Kısayolları'nı aç…", pl: "Otwórz Skróty WinRust…")
    } else {
        t!("Открыть shortcuts.txt в Блокноте…", "Edit shortcuts.txt in Notepad…", ar: "تحرير shortcuts.txt في Notepad…", ja: "メモ帳で shortcuts.txt を編集…", pt: "Editar shortcuts.txt no Bloco de Notas…", zh: "用记事本编辑 shortcuts.txt…", es: "Editar shortcuts.txt en el Bloc de notas…", tw: "以記事本編輯 shortcuts.txt…", uk: "Відкрити shortcuts.txt у Блокноті…", fr: "Modifier shortcuts.txt dans le Bloc-notes…", de: "shortcuts.txt im Editor bearbeiten…", tr: "shortcuts.txt dosyasını Not Defteri'nde düzenle…", pl: "Edytuj shortcuts.txt w Notatniku…")
    };
    let mut rows = vec![
        Row::Item(action_label.into(), status, Cmd::OpenShortcuts(None)),
        Row::Info(
            t!("Когда подействует", "Takes effect", ar: "يسري مفعوله", ja: "反映されるタイミング", pt: "Quando vale", zh: "生效时间", es: "Cuándo surte efecto", tw: "生效時機", uk: "Коли подіє", fr: "Prise en compte", de: "Wirksam", tr: "Şu zaman uygulanır", pl: "Kiedy zadziała").into(),
            t!("сразу в запущенных инструментах, перезапуск не нужен", "immediately in running tools, no restart needed", ar: "فورًا في الأدوات قيد التشغيل، دون حاجة إلى إعادة التشغيل", ja: "実行中のツールに即座に反映（再起動不要）", pt: "imediatamente nas ferramentas abertas, sem reiniciar", zh: "在运行中的工具里立即生效，无需重启", es: "inmediatamente en las herramientas abiertas, sin reiniciar", tw: "立即套用至執行中的工具，無需重新啟動", uk: "одразу в запущених інструментах, перезапуск не потрібен", fr: "immédiate dans les programmes ouverts, sans redémarrage", de: "sofort in laufenden Programmen, ohne Neustart", tr: "çalışan programlarda hemen, yeniden başlatmaya gerek yok", pl: "od razu w działających narzędziach, bez ponownego uruchamiania").into(),
        ),
    ];
    let tools: Vec<_> = TOOLS.into_iter().filter(|t| t.is_installed()).collect();
    if tools.is_empty() {
        rows.push(Row::Info(t!("Установленные инструменты", "Installed tools", ar: "الأدوات المثبّتة", ja: "インストール済みツール", pt: "Ferramentas instaladas", zh: "已安装工具", es: "Herramientas instaladas", tw: "已安裝的工具", uk: "Установлені інструменти", fr: "Programmes installés", de: "Installierte Programme", tr: "Yüklü programlar", pl: "Zainstalowane narzędzia").into(), t!("Не найдены", "None found", ar: "لم يُعثر على شيء", ja: "見つかりません", pt: "Nenhuma encontrada", zh: "未找到", es: "No se encontró ninguna", tw: "找不到項目", uk: "Не знайдено", fr: "Aucun trouvé", de: "Keine gefunden", tr: "Bulunamadı", pl: "Nie znaleziono").into()));
        return rows;
    }
    for tool in tools {
        rows.push(Row::Header(tool.name().into()));
        for &act in &sc::ALL {
            if act.tool() == tool {
                rows.push(Row::Item(act.label().into(), sc::get(act).display(), Cmd::OpenShortcuts(Some(tool.id()))));
            }
        }
    }
    rows
}

/// The rows of the pages that change by themselves; the others are built once.
pub(crate) fn dynamic(page: usize, apps: &mut Option<Vec<ext::App>>) -> Option<Vec<Row>> {
    match page {
        0 => Some(display_rows()),
        1 => Some(sound_rows()),
        2 => Some(power_rows()),
        NET_PAGE => Some(network_rows()),
        BT_PAGE => Some(bt_rows()),
        APPS_PAGE => {
            if let Some(list) = ext::take_programs() { *apps = Some(list); }
            let Some(list) = apps else {
                return Some(vec![Row::Header(t!("Загрузка…", "Loading…", ar: "جارٍ التحميل…", ja: "読み込み中…", pt: "Carregando…", zh: "正在加载…", es: "Cargando…", de: "Wird geladen …", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…", uk: "Завантаження…", pl: "Ładowanie…").into())]);
            };
            if APP.with_borrow_mut(|a| fallback_unmatched_auto_query(a, list)) {
                let h = MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
                if !h.is_null() {
                    unsafe { set_app_search_text(h, "") };
                }
            }
            ext::measure_app_sizes(list, ping);
            let order = APP_ORDER.lock().map_or(AppOrder::Name, |o| *o);
            Some(APP.with_borrow(|a| apps_rows(list, &a.app_query, order)))
        }
        WU_PAGE => Some(wu_rows()),
        DEFAULT_APPS_PAGE => Some(default_apps::rows()),
        TOPBAR_PAGE => Some(topbar_opts::rows()),
        MENU_PAGE => Some(menu_rows()),
        SECURITY_PAGE => Some(security::rows()),
        SHORTCUTS_PAGE => Some(shortcuts_rows()),
        WINRUST_UPDATE_PAGE => Some(winrust_update_rows()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wu::Which::{All, Available, Picked};

    /// `available` updates that Windows installs by itself and `optional` ones, the first two of these picked.
    fn waiting(available: usize, optional: usize) -> wu::State {
        let update = |i: usize| wu::Found { id: i.to_string(), title: String::new(), optional: i < optional, driver: false };
        wu::State { found: Some((0..available + optional).map(update).collect()), picked: (0..optional.min(2)).map(|i| i.to_string()).collect(), ..Default::default() }
    }

    /// What the install rows of the page install, from the top, and the "select all" switch.
    fn buttons(s: &wu::State) -> (Vec<wu::Which>, Option<bool>) {
        let rows = wu_rows_of(s);
        let installs = rows.iter().filter_map(|r| match r { Row::Item(_, _, Cmd::Install(w)) => Some(*w), _ => None }).collect();
        (installs, rows.iter().find_map(|r| match r { Row::Optional(Cmd::PickAllUpdates, _, on) => Some(*on), _ => None }))
    }

    #[test]
    fn install_all_and_select_all_appear_only_when_they_add_something() {
        assert_eq!(buttons(&waiting(1, 0)), (vec![Available], None), "\"Download and install\" takes everything");
        assert_eq!(buttons(&waiting(1, 1)), (vec![Available, All, Picked], None), "one update has its own switch");
        assert_eq!(buttons(&waiting(1, 2)), (vec![Available, All, Picked], Some(true)));
        assert_eq!(buttons(&waiting(1, 3)), (vec![Available, All, Picked], Some(false)), "one is not picked");
        assert_eq!(buttons(&waiting(0, 2)), (vec![All, Picked], Some(true)));
        let busy = wu::State { busy: Some(String::new()), ..waiting(1, 2) };
        assert_eq!(buttons(&busy), (vec![], Some(true)), "no second install while one runs");
    }

    #[test]
    fn every_update_that_a_button_installs_is_on_the_page() {
        let rows = wu_rows_of(&waiting(40, 50));
        assert_eq!(rows.iter().filter(|r| matches!(r, Row::Optional(Cmd::PickUpdate(_), ..))).count(), 50);
        let empty = wu_rows_of(&waiting(0, 50));
        assert_eq!(rows.len() - empty.len(), 40 + 1, "40 updates and \"Download and install\"");
    }

    #[test]
    fn each_update_of_the_last_install_shows_what_became_of_it() {
        let mut s = waiting(2, 1);
        let list = s.found.clone().unwrap();
        let failed = wu::Outcome::Failed(windows::core::HRESULT(0x8024_0016_u32 as i32));
        s.results = vec![(list[1].clone(), failed), (wu::Found { id: "gone".into(), title: "gone".into(), optional: false, driver: false }, wu::Outcome::Installed)];
        let rows = wu_rows_of(&s);
        let shown: Vec<_> = rows.iter().filter_map(|r| match r { Row::Hint(r, why) => Some((matches!(**r, Row::State(_, _, Tone::Good)), why.contains("0x80240016"))), _ => None }).collect();
        assert_eq!(shown, [(false, true), (true, false)]);
        assert_eq!(rows.len(), wu_rows_of(&waiting(2, 1)).len() + 1, "the one that failed is not listed a second time");
    }

    #[test]
    fn the_status_counts_the_optional_updates_when_only_these_wait() {
        let up_to_date = wu_status(&waiting(0, 0));
        assert!(wu_status(&waiting(0, 8)).contains('8'));
        assert_ne!(wu_status(&waiting(0, 8)), up_to_date);
        assert!(wu_status(&waiting(3, 8)).contains('3') && !wu_status(&waiting(3, 8)).contains('8'));
    }
}
