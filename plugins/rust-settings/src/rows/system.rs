//! Row builders for apps, Windows Update, context menus, shortcuts, and dynamic page dispatch.

use super::*;

/// Version, size and install date, whatever of them the program registered (#357).
pub(crate) fn app_info(a: &ext::App) -> String {
    let size = if a.kb == 0 { String::new() } else { format!("{:.1} MB", a.kb as f64 / 1024.0) };
    let d = &a.date;
    let date = if d.len() == 8 && d.bytes().all(|c| c.is_ascii_digit()) { format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]) } else { String::new() };
    [a.version.clone(), size, date].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub(crate) fn filter_apps(a: &mut App, text: &str) {
    a.app_query = text.trim().to_lowercase();
    // A different app can now occupy the same row. Require a fresh confirmation.
    (a.scroll, a.hover, a.armed) = (0, None, None);
}

pub(crate) fn apps_rows(apps: &[ext::App], query: &str, by_date: bool) -> Vec<Row> {
    let mut list: Vec<_> = apps.iter().filter(|a| query.is_empty() || a.search_name.contains(query)).collect();
    let count = if query.is_empty() { apps.len().to_string() } else { format!("{} / {}", list.len(), apps.len()) };
    let mut rows = vec![Row::Header(tf!("Установленные программы: {}", "Installed programs: {}", ja: "インストール済みのプログラム: {}", pt: "Programas instalados: {}", zh: "已安装程序：{}", es: "Programas instalados: {}", de: "Installierte Programme: {}", fr: "Programmes installés\u{00a0}: {}", tr: "Kurulu programlar: {}", tw: "已安裝程式：{}", uk: "Установлені програми: {}", count))];
    let order = if by_date { t!("по дате установки", "install date", ja: "インストール日", pt: "data de instalação", zh: "安装日期", es: "fecha de instalación", de: "nach Installationsdatum", fr: "date d’installation", tr: "kurulum tarihi", tw: "安裝日期", uk: "за датою встановлення") } else { t!("по имени", "name", ja: "名前", pt: "nome", zh: "名称", es: "nombre", de: "nach Name", fr: "nom", tr: "ad", tw: "名稱", uk: "за назвою") };
    rows.push(Row::Item(t!("Сортировка", "Sort by", ja: "並べ替え", pt: "Classificar por", zh: "排序方式", es: "Ordenar por", de: "Sortieren nach", fr: "Trier par", tr: "Sırala", tw: "排序方式", uk: "Сортування").into(), order.into(), Cmd::AppsSort));
    if list.is_empty() && !query.is_empty() {
        rows.push(Row::Info(t!("Ничего не найдено", "No matching apps", ja: "該当するアプリはありません", pt: "Nenhum aplicativo encontrado", zh: "没有匹配的应用", es: "No se encontraron aplicaciones", de: "Keine passenden Apps", fr: "Aucune application trouvée", tr: "Eşleşen uygulama yok", tw: "沒有符合的應用程式", ko: "일치하는 앱 없음", uk: "Нічого не знайдено").into(), String::new()));
    }
    if by_date {
        list.sort_by(|a, b| b.date.cmp(&a.date)); // newest first, undated last
    }
    rows.extend(list.into_iter().map(|a| Row::Item(a.name.clone(), app_info(a), Cmd::Uninstall(a.uninstall.clone(), a.icon.clone()))));
    rows
}

/// What Windows Update is doing or has found, in a few words.
pub(crate) fn wu_status(s: &wu::State) -> String {
    match (&s.busy, &s.found) {
        (Some(b), _) => b.clone(),
        (_, None) => t!("Ещё не проверялось", "Not checked yet", ja: "まだ確認していません", pt: "Ainda não verificado", zh: "尚未检查", es: "Aún sin comprobar", de: "Noch nicht geprüft", fr: "Pas encore vérifié", tr: "Henüz kontrol edilmedi", tw: "尚未檢查", uk: "Ще не перевірялося").into(),
        (_, Some(f)) if wu::available(f) == 0 => t!("Всё установлено", "Up to date", ja: "最新の状態です", pt: "Atualizado", zh: "已是最新", es: "Al día", de: "Auf dem neuesten Stand", fr: "À jour", tr: "Güncel", tw: "已是最新狀態", uk: "Усе встановлено").into(),
        (_, Some(f)) => tf!("Доступно обновлений: {}", "Updates available: {}", ja: "利用可能な更新プログラム: {}", pt: "Atualizações disponíveis: {}", zh: "可用更新：{}", es: "Actualizaciones disponibles: {}", de: "Verfügbare Updates: {}", fr: "Mises à jour disponibles\u{00a0}: {}", tr: "Mevcut güncellemeler: {}", tw: "有可用更新：{}", uk: "Доступно оновлень: {}", wu::available(f)),
    }
}

pub(crate) fn wu_rows() -> Vec<Row> {
    let s = wu::state();
    let found = s.found.clone().unwrap_or_default();
    let status = wu_status(&s);
    let mut rows = vec![Row::Header(t!("Центр обновления Windows", "Windows Update", ja: "Windows Update", pt: "Windows Update", zh: "Windows 更新", es: "Windows Update", tw: "Windows Update", uk: "Центр оновлення Windows").into()), Row::Info(t!("Состояние", "Status", ja: "状態", pt: "Status", zh: "状态", es: "Estado", fr: "État", tr: "Durum", tw: "狀態", uk: "Стан").into(), status)];
    if !s.note.is_empty() {
        rows.push(Row::Info(t!("Результат", "Result", ja: "結果", pt: "Resultado", zh: "结果", es: "Resultado", de: "Ergebnis", fr: "Résultat", tr: "Sonuç", tw: "結果", uk: "Результат").into(), s.note.clone()));
    }
    for f in found.iter().filter(|f| !f.optional).take(30) {
        rows.push(Row::Info(t!("Обновление", "Update", ja: "更新", pt: "Atualizar", zh: "更新", es: "Actualizar", fr: "Mettre à jour", tr: "Güncelle", tw: "更新", uk: "Оновлення").into(), f.title.clone()));
    }
    let idle = s.busy.is_none();
    if idle {
        rows.push(Row::Item(t!("Проверить наличие обновлений", "Check for updates", ja: "更新プログラムのチェック", pt: "Verificar atualizações", zh: "检查更新", es: "Buscar actualizaciones", de: "Nach Updates suchen", fr: "Rechercher des mises à jour", tr: "Güncellemeleri denetle", tw: "檢查更新", uk: "Перевірити наявність оновлень").into(), String::new(), Cmd::Check));
        if wu::available(&found) > 0 {
            rows.push(Row::Item(t!("Скачать и установить", "Download and install", ja: "ダウンロードしてインストール", pt: "Baixar e instalar", zh: "下载并安装", es: "Descargar e instalar", de: "Herunterladen und installieren", fr: "Télécharger et installer", tr: "İndir ve yükle", tw: "下載並安裝", uk: "Завантажити та встановити").into(), t!("нужны права администратора", "needs administrator rights", ja: "管理者権限が必要です", pt: "requer direitos de administrador", zh: "需要管理员权限", es: "necesita permisos de administrador", de: "erfordert Administratorrechte", fr: "droits d’administrateur requis", tr: "yönetici izni gerekiyor", tw: "需要系統管理員權限", uk: "потрібні права адміністратора").into(), Cmd::Install));
        }
    }
    // the optional ones, as the Settings app's "Optional updates": nothing is picked until the user picks it
    let group = |driver: bool| found.iter().filter(move |f| f.optional && f.driver == driver);
    for (driver, name) in [(true, t!("Обновления драйверов", "Driver updates", ja: "ドライバー更新プログラム", pt: "Atualizações de driver", zh: "驱动程序更新", es: "Actualizaciones de controladores", tw: "驅動程式更新", uk: "Оновлення драйверів")), (false, t!("Другие обновления", "Other updates", ja: "その他の更新プログラム", pt: "Outras atualizações", zh: "其他更新", es: "Otras actualizaciones", tw: "其他更新", uk: "Інші оновлення"))] {
        let n = group(driver).count();
        if n > 0 {
            rows.push(Row::Header(format!("{name} ({n})")));
            rows.extend(group(driver).take(30).map(|f| Row::Optional(f.id.clone(), f.title.clone(), s.picked.contains(&f.id))));
        }
    }
    if idle && found.iter().any(|f| f.optional) {
        let picked = s.picked.len();
        let label = t!("Установить выбранные", "Install selected", ja: "選択した項目をインストール", pt: "Instalar selecionadas", zh: "安装所选更新", es: "Instalar seleccionadas", tw: "安裝所選項目", uk: "Установити вибрані");
        rows.push(if picked == 0 {
            Row::Info(label.into(), t!("отметьте нужные обновления", "select the updates you want", ja: "インストールする更新プログラムを選択してください", pt: "selecione as atualizações desejadas", zh: "选择要安装的更新", es: "selecciona las actualizaciones que quieras", tw: "勾選您要安裝的更新", uk: "виберіть потрібні оновлення").into())
        } else {
            Row::Item(label.into(), tf!("выбрано: {}", "selected: {}", ja: "選択: {}", pt: "selecionadas: {}", zh: "已选择：{}", es: "seleccionadas: {}", tw: "已選取：{}", uk: "вибрано: {}", picked), Cmd::InstallPicked)
        });
    }
    rows
}

pub(crate) fn menu_rows() -> Vec<Row> {
    let list = menu::entries();
    let mut rows = vec![
        Row::Header(t!("Пункты программ в меню правой кнопки", "What programs add to the right-click menu", ja: "プログラムが右クリック メニューに追加する項目", pt: "O que os programas adicionam ao menu do botão direito", zh: "程序添加到右键菜单的项目", es: "Lo que los programas añaden al menú contextual", de: "Was Programme zum Rechtsklick-Menü hinzufügen", fr: "Quels programmes ajoutent des éléments au menu contextuel", tr: "Programların sağ tık menüsüne ekledikleri", tw: "程式新增至右鍵選單的項目", uk: "Пункти програм у меню правої кнопки").into()),
        Row::Info(t!("Когда подействует", "Takes effect", ja: "反映されるタイミング", pt: "Quando vale", zh: "生效时间", es: "Se aplica", de: "Wirksam", fr: "Prise en compte", tr: "Şu zaman uygulanır", tw: "生效時機", uk: "Коли подіє").into(), t!("после перезапуска проводника или входа", "after the file manager restarts or you sign in again", ja: "ファイル マネージャーの再起動か再サインイン後", pt: "após reiniciar o gerenciador de arquivos ou entrar de novo", zh: "重启文件管理器或重新登录后", es: "cuando se reinicia el administrador de archivos o vuelves a iniciar sesión", de: "nach einem Neustart des Dateimanagers oder erneuter Anmeldung", fr: "après le redémarrage du gestionnaire de fichiers ou une nouvelle ouverture de session", tr: "dosya yöneticisi yeniden başlayınca veya tekrar oturum açınca", tw: "重新啟動檔案管理器或重新登入後", uk: "після перезапуску Провідника або повторного входу").into()),
    ];
    rows.extend(list.into_iter().map(Row::Menu));
    rows
}

pub(crate) fn shortcuts_rows() -> Vec<Row> {
    use winrust_common::shortcuts::{self as sc, TOOLS};
    let installed = sc::tool_exe().is_some();
    let custom = sc::ALL.iter().filter(|&&a| sc::get(a) != a.default()).count();
    let status = if custom == 0 {
        t!("По умолчанию", "Defaults", ja: "既定", pt: "Padrão", zh: "默认", es: "Predeterminados", tw: "預設", uk: "За замовчуванням").into()
    } else {
        tf!("Изменено: {}", "Modified: {}", ja: "変更: {}", pt: "Alterados: {}", zh: "已修改：{}", es: "Modificados: {}", tw: "已修改：{}", uk: "Змінено: {}", custom)
    };
    let action_label = if installed {
        t!("Открыть настройку клавиш…", "Open WinRust Shortcuts…", ja: "ショートカット設定を開く…", pt: "Abrir Atalhos da WinRust…", zh: "打开快捷键设置工具…", es: "Abrir Atajos de WinRust…", tw: "開啟 WinRust 快速鍵…", uk: "Відкрити налаштування клавіш…")
    } else {
        t!("Открыть shortcuts.txt в Блокноте…", "Edit shortcuts.txt in Notepad…", ja: "メモ帳で shortcuts.txt を編集…", pt: "Editar shortcuts.txt no Bloco de Notas…", zh: "用记事本编辑 shortcuts.txt…", es: "Editar shortcuts.txt en el Bloc de notas…", tw: "以記事本編輯 shortcuts.txt…", uk: "Відкрити shortcuts.txt у Блокноті…")
    };
    let mut rows = vec![
        Row::Item(action_label.into(), status, Cmd::OpenShortcuts(None)),
        Row::Info(
            t!("Когда подействует", "Takes effect", ja: "反映されるタイミング", pt: "Quando vale", zh: "生效时间", es: "Cuándo surte efecto", tw: "生效時機", uk: "Коли подіє").into(),
            t!("сразу в запущенных инструментах, перезапуск не нужен", "immediately in running tools, no restart needed", ja: "実行中のツールに即座に反映（再起動不要）", pt: "imediatamente nas ferramentas abertas, sem reiniciar", zh: "在运行中的工具里立即生效，无需重启", es: "inmediatamente en las herramientas abiertas, sin reiniciar", tw: "立即套用至執行中的工具，無需重新啟動", uk: "одразу в запущених інструментах, перезапуск не потрібен").into(),
        ),
    ];
    let tools: Vec<_> = TOOLS.into_iter().filter(|t| t.is_installed()).collect();
    if tools.is_empty() {
        rows.push(Row::Info(t!("Установленные инструменты", "Installed tools", ja: "インストール済みツール", pt: "Ferramentas instaladas", zh: "已安装工具", es: "Herramientas instaladas", tw: "已安裝的工具", uk: "Установлені інструменти").into(), t!("Не найдены", "None found", ja: "見つかりません", pt: "Nenhuma encontrada", zh: "未找到", es: "No se encontró ninguna", tw: "找不到項目", uk: "Не знайдено").into()));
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
                return Some(vec![Row::Header(t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "正在加载…", es: "Cargando…", de: "Wird geladen …", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…", uk: "Завантаження…").into())]);
            };
            Some(APP.with_borrow(|a| apps_rows(list, &a.app_query, BY_DATE.load(std::sync::atomic::Ordering::Relaxed))))
        }
        WU_PAGE => Some(wu_rows()),
        DEFAULT_APPS_PAGE => Some(default_apps::rows()),
        MENU_PAGE => Some(menu_rows()),
        SECURITY_PAGE => Some(security::rows()),
        SHORTCUTS_PAGE => Some(shortcuts_rows()),
        WINRUST_UPDATE_PAGE => Some(winrust_update_rows()),
        _ => None,
    }
}
