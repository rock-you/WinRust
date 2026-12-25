//! Desktop background right-click menu.
use crate::*;
use super::{bin_hidden, bin_hidden_marker, desktop_label_size, desktop_scale, icons_hidden, set_desktop_label_size, set_desktop_scale, set_icons_hidden, desktop_menu_theme, DESKTOP_SIZES, LABEL_SIZES};

/// Right click on empty space: the folder's own menu.
#[allow(unsafe_op_in_unsafe_fn)]
pub(crate) unsafe fn bg_menu(h: HWND, at: Option<POINT>) {
    if this_pc(&cur_dir()) {
        let menu = CreatePopupMenu();
        menu::item(menu, 1, "\u{E72C}", t!("Обновить", "Refresh", ja: "最新の情報に更新", pt: "Atualizar", zh: "刷新", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理", uk: "Оновити"), false);
        if menu::track(h, menu) == 1 { ui::nav_refresh(); reload(h); }
        return;
    }
    let m = CreatePopupMenu();
    let mut layouts_menu = layouts::Menu::default();
    let mut apps = super::app_menu::Menu::default();
    // One row per family: two kinds of "new", five ways to open a terminal here, six switches of how the desktop looks.
    // A column of nineteen equal rows is read from the top every time; each family is a submenu now.
    let disk = env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"winrust-disk\wiztree.exe")).filter(|p| p.is_file());
    let paste_lbl = t!("Вставить", "Paste", ja: "貼り付け", pt: "Colar", zh: "粘贴", es: "Pegar", de: "Einfügen", fr: "Coller", tr: "Yapıştır", tw: "貼上", uk: "Вставити");
    let new = CreatePopupMenu();
    let choices = newfile::populate(new);
    menu::submenu(m, "\u{E710}", new_label(), new);
    // Nothing usable on the clipboard: omit the paste rows instead of leaving dead grey entries at the top.
    if sh::can_paste() { menu::item(m, 3, "\u{E77F}", paste_lbl, false); }
    // Explorer's "Paste shortcut": a .lnk to each copied file or folder, right under Paste
    if sh::can_paste_link() && !in_zip() { menu::item(m, 48, "\u{E71B}", paste_shortcut_label(), false); }
    if console_dir(&cur_dir()) {
        let term = CreatePopupMenu();
        menu::item(term, 17, "\u{E756}", t!("Открыть командную строку здесь", "Open cmd here", ja: "ここでコマンド プロンプトを開く", pt: "Abrir cmd aqui", zh: "在此处打开命令提示符", es: "Abrir cmd aquí", de: "Eingabeaufforderung hier öffnen", fr: "Ouvrir l’invite de commandes ici", tr: "cmd'yi burada aç", tw: "在此處開啟命令提示字元", uk: "Відкрити командний рядок тут"), false);
        menu::item(term, 33, "\u{E7EF}", cmd_admin_label(), false);
        menu::item(term, 34, "\u{E7EF}", ps_admin_label(), false);
        if wt().is_some() { menu::item(term, 18, "\u{E756}", term_label(), false); }
        if code().is_some() { menu::item(term, 19, "\u{E943}", code_label(), false); }
        menu::submenu(m, "\u{E756}", t!("Терминал", "Terminal", ja: "ターミナル", pt: "Terminal", zh: "在终端中打开", es: "Terminal", de: "Terminal", fr: "Terminal", tr: "Terminal", tw: "在終端機中開啟", uk: "Термінал"), term);
    }
    menu::sep(m);
    if !desk() {
        let sort = CreatePopupMenu();
        let (col, asc) = (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
        // columns of sort_rows: 0 name, 1 modified, 2 type, 3 size
        let cols = [
            (0usize, "\u{E8D2}", t!("По имени", "Name", ja: "名前", pt: "Nome", zh: "名称", es: "Nombre", fr: "Nom", tr: "Ad", tw: "名稱", uk: "За назвою")),
            (1, "\u{E787}", t!("По дате изменения", "Date modified", ja: "更新日時", pt: "Data de modificação", zh: "修改日期", es: "Fecha de modificación", de: "Änderungsdatum", fr: "Date de modification", tr: "Değiştirilme tarihi", tw: "修改日期", uk: "За датою зміни")),
            (2, "\u{E7C3}", t!("По типу", "Type", ja: "種類", pt: "Tipo", zh: "类型", es: "Tipo", de: "Typ", tr: "Tür", tw: "類型", uk: "За типом")),
            (3, "\u{E9D9}", t!("По размеру", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小", es: "Tamaño", de: "Größe", fr: "Taille", tr: "Boyut", tw: "大小", uk: "За розміром")),
        ];
        for (c, glyph, lbl) in cols { menu::item(sort, 20 + c, glyph, lbl, col == c); }
        menu::sep(sort);
        menu::item(sort, 30, "\u{E74A}", t!("По возрастанию", "Ascending", ja: "昇順", pt: "Crescente", zh: "升序", es: "Ascendente", de: "Aufsteigend", fr: "Croissant", tr: "Artan", tw: "遞增", uk: "За зростанням"), asc);
        menu::item(sort, 31, "\u{E74B}", t!("По убыванию", "Descending", ja: "降順", pt: "Decrescente", zh: "降序", es: "Descendente", de: "Absteigend", fr: "Décroissant", tr: "Azalan", tw: "遞減", uk: "За спаданням"), !asc);
        menu::sep(sort);
        menu::item(sort, 14, "\u{E8B7}", t!("Папки сверху", "Folders first", ja: "フォルダーを先頭に表示", pt: "Pastas primeiro", zh: "文件夹优先", es: "Carpetas primero", de: "Ordner zuerst", fr: "Dossiers en premier", tr: "Önce klasörler", tw: "資料夾優先", uk: "Теки зверху"), !mixed_marker().exists());
        if !this_pc(&cur_dir()) {
            let views = CreatePopupMenu();
            viewmode::append(views);
            menu::submenu(m, "\u{E890}", viewmode::title(), views);
        }
        menu::submenu(m, "\u{E8CB}", t!("Сортировка", "Sort by", ja: "並べ替え", pt: "Classificar por", zh: "排序方式", es: "Ordenar por", de: "Sortieren nach", fr: "Trier par", tr: "Sırala", tw: "排序方式", uk: "Сортування"), sort);
        menu::item(m, 15, "\u{E91B}", t!("Предпросмотр при наведении", "Preview on hover", ja: "ポイントしてプレビュー", pt: "Pré-visualizar ao passar o mouse", zh: "悬停预览", es: "Vista previa al pasar el ratón", de: "Vorschau beim Zeigen", fr: "Aperçu au survol", tr: "Üzerine gelince önizle", tw: "滑鼠游標停留時預覽", uk: "Попередній перегляд при наведенні"), !preview::off_marker().exists());
        // the same switch as Ctrl+H, here because nobody finds the shortcut (#264)
        menu::item(m, 16, "\u{E7B3}", t!("Скрытые элементы", "Hidden items", ja: "隠しファイル", pt: "Itens ocultos", zh: "隐藏的项目", es: "Elementos ocultos", de: "Ausgeblendete Elemente", fr: "Éléments masqués", tr: "Gizli öğeler", tw: "隱藏的項目", uk: "Приховані елементи"), SHOW_HIDDEN.load(Relaxed));
        menu::item(m, 13, "\u{E81C}", t!("Группировать по дате", "Group by date", ja: "日付でグループ化", pt: "Agrupar por data", zh: "按日期分组", es: "Agrupar por fecha", de: "Nach Datum gruppieren", fr: "Grouper par date", tr: "Tarihe göre grupla", tw: "依日期分組", uk: "Групувати за датою"), group_by(&cur_dir()) == Some(Group::Date));
        menu::item(m, 58, "\u{E7C3}", t!("Группировать по типу", "Group by type", ja: "種類でグループ化", pt: "Agrupar por tipo", zh: "按类型分组", es: "Agrupar por tipo", de: "Nach Typ gruppieren", fr: "Grouper par type", tr: "Türe göre grupla", tw: "依類型分組", ko: "유형별로 그룹화", uk: "Групувати за типом"), group_by(&cur_dir()) == Some(Group::Type));
        menu::item(m, 32, "\u{E737}", t!("Все папки в одном окне", "All folders in one window", ja: "すべてのフォルダーを 1 つのウィンドウで", pt: "Todas as pastas em uma janela", zh: "所有文件夹使用同一窗口", es: "Todas las carpetas en una ventana", de: "Alle Ordner in einem Fenster", fr: "Tous les dossiers dans une seule fenêtre", tr: "Tüm klasörler tek pencerede", tw: "所有資料夾使用同一視窗", uk: "Усі теки в одному вікні"), single_marker().exists());
        menu::item(m, 47, "\u{E9D9}", t!("Автовычисление размеров папок", "Auto-calculate folder sizes", ja: "フォルダーサイズを自動計算", pt: "Calcular tamanho das pastas automaticamente", zh: "自动计算文件夹大小", es: "Calcular tamaño de carpetas automáticamente", de: "Ordnergrößen automatisch berechnen", fr: "Calculer automatiquement la taille des dossiers", tr: "Klasör boyutlarını otomatik hesapla", tw: "自動計算資料夾大小", ko: "폴더 크기 자동 계산", cs: "Automaticky počítat velikost složek", uk: "Автоматично обчислювати розміри тек"), auto_sizes_marker().exists());
        menu::item(m, 49, "\u{E8B7}", t!("Открывать .zip файлы приложением по умолчанию", "Open .zip files with the default app", ja: ".zip ファイルを既定のアプリで開く", pt: "Abrir arquivos .zip com o aplicativo padrão", zh: "使用默认应用打开 .zip 文件", cs: "Otevírat soubory .zip ve výchozí aplikaci", es: "Abrir archivos .zip con la aplicación predeterminada", de: ".zip-Dateien mit der Standard-App öffnen", fr: "Ouvrir les fichiers .zip avec l’application par défaut", tr: ".zip dosyalarını varsayılan uygulamayla aç", tw: "使用預設應用程式開啟 .zip 檔案", ko: "기본 앱으로 .zip 파일 열기", uk: "Відкривати .zip файли програмою за замовчуванням"), zip_default_app());
        menu::item(m, 63, "\u{E74D}", ask_delete::label(), ask_delete::on());
        menu::item(m, 57, "\u{E712}", full_menu_label(), full_menu_marker().exists());
        menu::sep(m);
        if can_calc_folder_sizes(&cur_dir()) && ST.with_borrow(|st| st.rows.iter().chain(st.hidden.iter().flatten()).any(|r| r.dir && !r.hdr)) {
            menu::item(m, 46, "\u{E9D9}", calc_all_sizes_label(), false);
        }
        menu::item(m, 4, "\u{E72C}", t!("Обновить", "Refresh", ja: "最新の情報に更新", pt: "Atualizar", zh: "刷新", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理", uk: "Оновити"), false);
        if disk.is_some() { menu::item(m, 6, "\u{EDA2}", t!("Занятое место (WinRust Disk)", "Disk usage (WinRust Disk)", ja: "ディスク使用量 (WinRust Disk)", pt: "Uso do disco (WinRust Disk)", zh: "磁盘占用（WinRust Disk）", es: "Uso del disco (WinRust Disk)", de: "Speicherbelegung (WinRust Disk)", fr: "Utilisation du disque (WinRust Disk)", tr: "Disk kullanımı (WinRust Disk)", tw: "磁碟使用量（WinRust Disk）", uk: "Зайняте місце (WinRust Disk)"), false); }
        menu::item(m, 5, "\u{E946}", t!("Свойства", "Properties", ja: "プロパティ", pt: "Propriedades", zh: "属性", es: "Propiedades", de: "Eigenschaften", fr: "Propriétés", tr: "Özellikler", tw: "內容", uk: "Властивості"), false);
    } else {
        let sort = CreatePopupMenu();
        menu::item(sort, 8, "\u{E8D2}", t!("Упорядочить значки по имени", "Sort icons by name", ja: "名前順にアイコンを並べ替え", pt: "Classificar ícones por nome", zh: "按名称排列图标", es: "Ordenar íconos por nombre", de: "Symbole nach Name sortieren", fr: "Trier les icônes par nom", tr: "Simgeleri ada göre sırala", tw: "依名稱排列圖示", uk: "Упорядкувати значки за назвою"), false);
        menu::item(sort, 9, "\u{E787}", t!("Упорядочить значки по дате", "Sort icons by date", ja: "日付順にアイコンを並べ替え", pt: "Classificar ícones por data", zh: "按日期排列图标", es: "Ordenar íconos por fecha", de: "Symbole nach Datum sortieren", fr: "Trier les icônes par date", tr: "Simgeleri tarihe göre sırala", tw: "依日期排列圖示", uk: "Упорядкувати значки за датою"), false);
        menu::item(sort, 12, "\u{E7C3}", t!("Упорядочить значки по типу", "Sort icons by type", ja: "種類順にアイコンを並べ替え", pt: "Classificar ícones por tipo", zh: "按类型排列图标", cs: "Seřadit ikony podle typu", es: "Ordenar íconos por tipo", de: "Symbole nach Typ sortieren", fr: "Trier les icônes par type", tr: "Simgeleri türe göre sırala", tw: "依類型排列圖示", ko: "종류별로 아이콘 정렬", uk: "Упорядкувати значки за типом"), false);
        menu::item(sort, 10, "\u{E9D9}", t!("Упорядочить значки по размеру", "Sort icons by size", ja: "サイズ順にアイコンを並べ替え", pt: "Classificar ícones por tamanho", zh: "按大小排列图标", es: "Ordenar íconos por tamaño", de: "Symbole nach Größe sortieren", fr: "Trier les icônes par taille", tr: "Simgeleri boyuta göre sırala", tw: "依大小排列圖示", uk: "Упорядкувати значки за розміром"), false);
        menu::submenu(m, "\u{E8CB}", t!("Сортировка", "Sort by", ja: "並べ替え", pt: "Classificar por", zh: "排序方式", es: "Ordenar por", de: "Sortieren nach", fr: "Trier par", tr: "Sırala", tw: "排序方式", uk: "Сортування"), sort);
        let view = CreatePopupMenu();
        let sizes = CreatePopupMenu();
        // Explorer's three names, plus the step between that only we have
        for (id, size, name) in [(43usize, 125, Some(viewmode::large_label())), (42, 100, Some(viewmode::medium_label())), (41, 85, None), (40, 75, Some(viewmode::small_label()))] {
            menu::item(sizes, id, "\u{E8A9}", &name.map_or_else(|| format!("{size}%"), |n| format!("{n} ({size}%)")), desktop_scale() == size);
        }
        menu::submenu(view, "\u{E8A9}", t!("Размер значков рабочего стола", "Desktop icon size", ja: "デスクトップ アイコンのサイズ", pt: "Tamanho dos ícones da área de trabalho", zh: "桌面图标大小", es: "Tamaño de los iconos del escritorio", de: "Größe der Desktopsymbole", fr: "Taille des icônes du bureau", tr: "Masaüstü simge boyutu", tw: "桌面圖示大小", uk: "Розмір значків робочого стола"), sizes);
        let labels = CreatePopupMenu();
        for (id, size, name) in [
            (62usize, 125, t!("Крупный", "Large", ja: "大", pt: "Grande", zh: "大", cs: "Velká", es: "Grande", de: "Groß", fr: "Grande", tr: "Büyük", tw: "大", ko: "크게", uk: "Великий")),
            (61, 100, t!("Обычный", "Normal", ja: "標準", pt: "Normal", zh: "正常", cs: "Normální", es: "Normal", de: "Normal", fr: "Normale", tr: "Normal", tw: "標準", ko: "보통", uk: "Звичайний")),
            (60, 85, t!("Мелкий", "Small", ja: "小", pt: "Pequeno", zh: "小", cs: "Malá", es: "Pequeño", de: "Klein", fr: "Petite", tr: "Küçük", tw: "小", ko: "작게", uk: "Дрібний")),
        ] {
            menu::item(labels, id, "\u{E8D2}", name, desktop_label_size() == size);
        }
        menu::submenu(view, "\u{E8D2}", t!("Размер подписей значков", "Icon label size", ja: "アイコン名の文字サイズ", pt: "Tamanho do texto dos ícones", zh: "图标文字大小", cs: "Velikost popisků ikon", es: "Tamaño del texto de los iconos", de: "Größe der Symbolbeschriftung", fr: "Taille du texte des icônes", tr: "Simge yazısı boyutu", tw: "圖示文字大小", ko: "아이콘 글자 크기", uk: "Розмір підписів значків"), labels);
        menu::item(view, 11, "\u{E80A}", t!("Выровнять значки", "Arrange icons", ja: "アイコンの整列", pt: "Alinhar ícones", zh: "排列图标", es: "Organizar íconos", de: "Symbole anordnen", fr: "Organiser les icônes", tr: "Simgeleri düzenle", tw: "排列圖示", uk: "Упорядкувати значки"), false);
        let lbl = if icons_hidden() { t!("Показать значки рабочего стола", "Show desktop icons", ja: "デスクトップ アイコンを表示", pt: "Mostrar ícones da área de trabalho", zh: "显示桌面图标", es: "Mostrar íconos del escritorio", de: "Desktopsymbole anzeigen", fr: "Afficher les icônes du bureau", tr: "Masaüstü simgelerini göster", tw: "顯示桌面圖示", uk: "Показувати значки робочого стола") } else { t!("Скрыть значки рабочего стола", "Hide desktop icons", ja: "デスクトップ アイコンを非表示", pt: "Ocultar ícones da área de trabalho", zh: "隐藏桌面图标", es: "Ocultar íconos del escritorio", de: "Desktopsymbole ausblenden", fr: "Masquer les icônes du bureau", tr: "Masaüstü simgelerini gizle", tw: "隱藏桌面圖示", uk: "Приховати значки робочого стола") };
        menu::item(view, 7, "\u{E7B3}", lbl, false);
        menu::item(view, 45, "\u{E74D}", t!("Показать корзину", "Show Recycle Bin", ja: "ごみ箱を表示", pt: "Mostrar Lixeira", zh: "显示回收站", es: "Mostrar Papelera de reciclaje", de: "Papierkorb anzeigen", fr: "Afficher la Corbeille", tr: "Geri Dönüşüm Kutusu'nu göster", tw: "顯示資源回收筒", ko: "휴지통 표시", uk: "Показати Кошик"), !bin_hidden());
        menu::item(view, 63, "\u{E74D}", ask_delete::label(), ask_delete::on());
        menu::item(view, 44, "\u{E790}", t!("Стиль WinRust для меню значков", "Use WinRust theme for icon menus",
            ja: "アイコンのメニューに WinRust テーマを使う", pt: "Usar o tema WinRust nos menus dos ícones",
            zh: "图标右键菜单使用 WinRust 主题", es: "Usar el tema de WinRust para los menús de iconos",
            de: "WinRust-Design für Symbolmenüs verwenden", fr: "Utiliser le thème WinRust pour les menus d’icônes",
            tr: "Simge menüleri için WinRust temasını kullan", tw: "圖示選單使用 WinRust 佈景主題",
            ko: "아이콘 메뉴에 WinRust 테마 사용", uk: "Стиль WinRust для меню значків"), desktop_menu_theme().exists());
        let program = folder_program();
        menu::item(view, 64, "\u{E8B7}", &folder_program_label(program.as_deref()), program.is_some());
        menu::item(view, 57, "\u{E712}", full_menu_label(), full_menu_marker().exists());
        menu::submenu(m, "\u{E890}", t!("Просмотр", "View", ja: "表示", pt: "Exibir", zh: "查看", es: "Ver", de: "Ansicht", fr: "Affichage", tr: "Görünüm", tw: "檢視", uk: "Перегляд"), view);
        layouts_menu.append(m, layouts::Store::local());
        apps.append(m);
        menu::sep(m);
        menu::item(m, 4, "\u{E72C}", t!("Обновить", "Refresh", ja: "最新の情報に更新", pt: "Atualizar", zh: "刷新", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理", uk: "Оновити"), false);
        if disk.is_some() { menu::item(m, 6, "\u{EDA2}", t!("Занятое место (WinRust Disk)", "Disk usage (WinRust Disk)", ja: "ディスク使用量 (WinRust Disk)", pt: "Uso do disco (WinRust Disk)", zh: "磁盘占用（WinRust Disk）", es: "Uso del disco (WinRust Disk)", de: "Speicherbelegung (WinRust Disk)", fr: "Utilisation du disque (WinRust Disk)", tr: "Disk kullanımı (WinRust Disk)", tw: "磁碟使用量（WinRust Disk）", uk: "Зайняте місце (WinRust Disk)"), false); }
        menu::item(m, 5, "\u{E946}", t!("Свойства", "Properties", ja: "プロパティ", pt: "Propriedades", zh: "属性", es: "Propiedades", de: "Eigenschaften", fr: "Propriétés", tr: "Özellikler", tw: "內容", uk: "Властивості"), false);
        menu::sep(m);
        menu::item(m, 35, "\u{E7F4}", t!("Параметры экрана", "Display settings", ja: "ディスプレイ設定", pt: "Configurações de exibição", zh: "显示设置", es: "Configuración de pantalla", de: "Anzeigeeinstellungen", fr: "Paramètres d’affichage", tr: "Ekran ayarları", tw: "顯示設定", uk: "Параметри екрана"), false);
        menu::item(m, 36, "\u{E771}", t!("Персонализация", "Personalize", ja: "個人用設定", pt: "Personalizar", zh: "个性化", es: "Personalizar", de: "Anpassen", fr: "Personnaliser", tr: "Kişiselleştir", tw: "個人化", uk: "Персоналізація"), false);
    }
    let id = menu::track_at(h, m, at);
    if apps.run(h, id) || choices.run_at(h, id, at) { return; }
    let dir = cur_dir();
    match id {
        90 | 91 | 1000.. if desk() => return layouts_menu.run(h, id),
        7 => return set_icons_hidden(!icons_hidden()), // the list is still filled: no reload (#267)
        46 => { calc_dir_folder_sizes(h, false, None); return; }
        47 => {
            flip_marker(&auto_sizes_marker());
            if auto_sizes_marker().exists() {
                maybe_auto_calc_folder_sizes(h, &dir);
            } else {
                cancel_dir_sizes();
            }
            return;
        }
        45 => flip_marker(&bin_hidden_marker()), // the reload below adds or removes the Recycle Bin row (#1073)
        50..=55 => return viewmode::pick(h, id as usize),
        _ if (ownstyle::FIRST..=ownstyle::LAST).contains(&(id as usize)) => return ownstyle::pick(h, id as usize),
        44 => return flip_marker(&desktop_menu_theme()),
        49 => return flip_marker(&zip_default_marker()),
        63 => return ask_delete::flip(),
        57 => return flip_marker(&full_menu_marker()),
        64 => return switch_folder_program(h),
        16 => toggle_show_hidden(), // the reload below lists them
        17 => open_cmd(&dir),
        33 | 34 => return open_admin(h, &dir, id == 34),
        35 => return winrust_common::settings::open("ms-settings:display"),
        36 => return winrust_common::settings::open("ms-settings:personalization"),
        20..=23 => { SORT_COL.store(id as usize - 20, Relaxed); folders::remember_sort(h, &dir); } // the reload below sorts again
        30 | 31 => { SORT_ASC.store(id == 30, Relaxed); folders::remember_sort(h, &dir); }
        13 => flip_group(&dir, Group::Date),
        58 => flip_group(&dir, Group::Type),
        14 => flip_marker(&mixed_marker()),
        15 => flip_marker(&preview::off_marker()),
        18 => open_term(h, &dir),
        19 => open_code(h, std::slice::from_ref(&dir)),
        32 => flip_marker(&single_marker()),
        40..=43 => set_desktop_scale(DESKTOP_SIZES[id as usize - 40]), // keep saved icon positions, mapped to the new grid
        60..=62 if desk() => set_desktop_label_size(LABEL_SIZES[id as usize - 60]),
        8..=12 => { // the saved cells are dropped: reload lays every icon out again, down the columns in sort order
            let list = ST.with_borrow(|st| st.list);
            let before = desk::snapshot(list).0;
            if !layouts::before_arrange(h) { return; }
            if let Some(col) = listing::desk_sort_col(id) { SORT_COL.store(col, Relaxed); SORT_ASC.store(true, Relaxed); }
            reload(h);
            let after = desk::snapshot(list).0;
            super::undo::record_layout(before, after);
            return;
        }
        6 => { // wiztree takes the drive letter and asks for admin rights itself
            let drive: String = dir.to_string_lossy().chars().take(2).collect();
            if let Some(exe) = disk { let _ = std::process::Command::new(exe).arg(drive).spawn(); }
        }
        3 => paste(h, &dir),
        48 => {
            let made = paste_shortcuts(h, &dir);
            reload(h);
            if !desk() && !made.is_empty() { select_paths(&made); }
            return;
        }
        5 => properties(&dir),
        _ => {}
    }
    if id != 0 { reload(h); }
    if id == 23 && !desk() { calc_dir_folder_sizes(h, true, None); }
}

