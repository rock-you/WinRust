//! Hardware/storage About rows and static page definitions.

use super::*;

/// The processor model from the registry ("" when Windows does not say).
pub(crate) fn cpu_name() -> String {
    sys::string(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").map(|s| s.trim().to_string()).unwrap_or_default()
}

/// RelationProcessorCore records among the relationships of a GetLogicalProcessorInformationEx buffer.
pub(crate) fn core_records(rels: &[i32]) -> u32 {
    rels.iter().filter(|&&r| r == RelationProcessorCore).count() as u32
}

/// Physical cores, counted from the RelationProcessorCore records (0 when the call fails).
pub(crate) fn cpu_cores() -> u32 {
    let mut len = 0u32;
    unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut len) };
    if len == 0 {
        return 0;
    }
    let mut buf = vec![0u8; len as usize];
    if unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, buf.as_mut_ptr().cast(), &mut len) } == 0 {
        return 0;
    }
    // records are as long as their Size says, shorter than the struct (a core's is 48 bytes, the struct 80): read only the
    // Relationship and Size at the head of each, or the last core is lost
    let (mut rels, mut off) = (vec![], 0usize);
    let field = |o: usize| u32::from_le_bytes(buf[o..o + 4].try_into().unwrap());
    while off + 8 <= len as usize {
        let size = field(off + 4) as usize;
        if size < 8 || off + size > len as usize {
            break;
        }
        rels.push(field(off) as i32);
        off += size;
    }
    core_records(&rels)
}

/// Logical processors on the machine, across all processor groups (0 when the call fails).
pub(crate) fn logical_processors() -> u32 {
    use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }
}

/// "Intel Core i7 (ядер: 8, логических процессоров: 16)"; a count the system did not give is left out.
pub(crate) fn cpu_text(name: &str, cores: u32, logical: u32) -> String {
    let name = if name.trim().is_empty() { "?" } else { name };
    match (cores, logical) {
        (0, 0) => name.to_string(),
        (c, 0) => tf!("{} (ядер: {})", "{} (cores: {})", ar: "{} (النوى: {})", ja: "{} (コア: {})", pt: "{} (núcleos: {})", zh: "{}（核心：{}）", es: "{} (núcleos: {})", de: "{} (Kerne: {})", fr: "{} (cœurs : {})", tr: "{} (çekirdek: {})", tw: "{}（核心：{}）", uk: "{} (ядер: {})", pl: "{} (rdzenie: {})", name, c),
        (0, l) => tf!("{} (логических процессоров: {})", "{} (logical processors: {})", ar: "{} (المعالجات المنطقية: {})", ja: "{} (論理プロセッサ: {})", pt: "{} (processadores lógicos: {})", zh: "{}（逻辑处理器：{}）", es: "{} (procesadores lógicos: {})", de: "{} (logische Prozessoren: {})", fr: "{} (processeurs logiques : {})", tr: "{} (mantıksal işlemci: {})", tw: "{}（邏輯處理器：{}）", uk: "{} (логічних процесорів: {})", pl: "{} (procesory logiczne: {})", name, l),
        (c, l) => tf!("{} (ядер: {}, логических процессоров: {})", "{} (cores: {}, logical processors: {})", ar: "{} (النوى: {}، المعالجات المنطقية: {})", ja: "{} (コア: {}、論理プロセッサ: {})", pt: "{} (núcleos: {}, processadores lógicos: {})", zh: "{}（核心：{}，逻辑处理器：{}）", es: "{} (núcleos: {}, procesadores lógicos: {})", de: "{} (Kerne: {}, logische Prozessoren: {})", fr: "{} (cœurs : {}, processeurs logiques : {})", tr: "{} (çekirdek: {}, mantıksal işlemci: {})", tw: "{}（核心：{}，邏輯處理器：{}）", uk: "{} (ядер: {}, логічних процесорів: {})", pl: "{} (rdzenie: {}, procesory logiczne: {})", name, c, l),
    }
}

/// "Диск C:", the name of a drive's row (System and About).
pub(super) fn drive_name(l: char) -> String {
    tf!("Диск {}:", "Drive {}:", ar: "محرك الأقراص {}:", ja: "ドライブ {}:", pt: "Unidade {}:", zh: "驱动器 {}:", es: "Unidad {}:", de: "Laufwerk {}:", fr: "Lecteur {}\u{00a0}:", tr: "Sürücü {}:", tw: "磁碟機 {}:", uk: "Диск {}:", pl: "Dysk {}:", l)
}

/// "300.0 GB из 500.0 GB занято" for one fixed drive.
pub(crate) fn drive_used(free: u64, total: u64) -> String {
    drive_used_text(&power::size(total.saturating_sub(free)), &power::size(total))
}

pub(crate) fn drive_used_text(used: &str, total: &str) -> String {
    tf!("{} из {} занято", "{} of {} used", ar: "{} من {} مستخدم", ja: "{1} 中 {0} を使用", pt: "{} de {} usado", zh: "已用 {} / 共 {}", es: "{} de {} en uso", de: "{} von {} belegt", fr: "{} sur {} utilisés", tr: "{} dolu / {} toplam", tw: "已用 {} / 共 {}", uk: "{} із {} зайнято", pl: "zajęte {} z {}", used, total)
}

/// The Storage section of About: one row per fixed drive with how much of it is used.
pub(crate) fn about_storage_rows() -> Vec<Row> {
    let drives = power::drives();
    if drives.is_empty() {
        return vec![];
    }
    let mut rows = vec![Row::Header(t!("Хранилище", "Storage", ar: "التخزين", ja: "ストレージ", pt: "Armazenamento", zh: "存储", es: "Almacenamiento", de: "Speicher", fr: "Stockage", tr: "Depolama", tw: "儲存空間", uk: "Сховище", pl: "Pamięć masowa").into())];
    rows.extend(drives.into_iter().map(|(l, free, total)| Row::Info(drive_name(l), drive_used(free, total))));
    rows
}

/// Windows details are safe to share on their own; leave device name and hardware outside the copy.
fn windows_rows(edition: String, version: String, build: String) -> Vec<Row> {
    let mut rows = vec![
        Row::Info(t!("Выпуск", "Edition", ar: "الطبعة", ja: "エディション", pt: "Edição", zh: "发行版", es: "Edición", fr: "Édition", tr: "Sürüm", tw: "發行版本", uk: "Випуск", de: "Edition", pl: "Wydanie").into(), edition),
        Row::Info(t!("Версия", "Version", ar: "الإصدار", ja: "バージョン", pt: "Versão", zh: "版本", cs: "Verze", es: "Versión", de: "Version", fr: "Version", tr: "Sürüm", tw: "版本", ko: "버전", uk: "Версія", pl: "Wersja").into(), version),
        Row::Info(t!("Сборка", "Build", ar: "البنية", ja: "ビルド", pt: "Compilação", zh: "内部版本", es: "Compilación", fr: "Numéro de build", tr: "Derleme", tw: "組建", uk: "Збірка", de: "Build", pl: "Kompilacja").into(), build),
    ];
    let text = rows.iter().filter_map(|r| match r {
        Row::Info(label, value) => Some(format!("{label}: {value}")),
        _ => None,
    }).collect::<Vec<_>>().join("\r\n");
    rows.push(Row::Item(t!("Копировать сведения о Windows", "Copy Windows details", ar: "نسخ تفاصيل Windows", ja: "Windows の詳細をコピー", pt: "Copiar detalhes do Windows", zh: "复制 Windows 详细信息", cs: "Kopírovat údaje o Windows", es: "Copiar detalles de Windows", de: "Windows-Details kopieren", fr: "Copier les informations Windows", tr: "Windows bilgilerini kopyala", tw: "複製 Windows 詳細資料", ko: "Windows 정보 복사", uk: "Копіювати відомості про Windows", pl: "Kopiuj informacje o Windows").into(), String::new(), Cmd::CopyWindowsInfo(text)));
    rows
}

#[cfg(test)]
mod windows_rows_tests {
    use super::*;

    #[test]
    fn copy_contains_exactly_the_three_displayed_windows_fields() {
        let rows = windows_rows("Windows 11 Pro".into(), "24H2".into(), "26100".into());
        let [Row::Info(edition_label, edition), Row::Info(version_label, version), Row::Info(build_label, build), Row::Item(_, _, Cmd::CopyWindowsInfo(text))] = rows.as_slice() else {
            panic!("expected three details and one copy action");
        };
        assert_eq!((edition.as_str(), version.as_str(), build.as_str()), ("Windows 11 Pro", "24H2", "26100"));
        assert_eq!(text, &format!("{edition_label}: {edition}\r\n{version_label}: {version}\r\n{build_label}: {build}"));
        assert_eq!(text.lines().count(), 3);
    }
}

pub(crate) fn pages() -> Vec<Page> {
    pages_for(|_| true)
}

/// Every page with its title; the rows only of those `build` asks for: reading all of them was a third of the start.
pub(crate) fn pages_for(build: impl Fn(usize) -> bool) -> Vec<Page> {
    let rows = |i: usize, read: &dyn Fn() -> Vec<Row>| if build(i) { read() } else { vec![] };
    let reg = |n| sys::string(HKEY_LOCAL_MACHINE, NT, n).unwrap_or_default();
    let build: u32 = reg("CurrentBuild").parse().unwrap_or(0);
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    let ram = if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 { gb(mem.ullTotalPhys) } else { "?".into() };
    let cpu = cpu_text(&cpu_name(), cpu_cores(), logical_processors());
    let head = |s: &str| Row::Header(s.into());
    vec![
        Page { title: t!("Экран", "Display", ja: "ディスプレイ", pt: "Tela", zh: "显示器", es: "Pantalla", de: "Bildschirm", fr: "Écran", tr: "Ekran", tw: "顯示器", ko: "디스플레이", uk: "Екран", ar: "العرض", pl: "Ekran").into(), rows: rows(0, &display_rows) },
        Page { title: t!("Звук", "Sound", ja: "サウンド", pt: "Som", zh: "声音", es: "Sonido", fr: "Son", tr: "Ses", tw: "音效", ko: "소리", uk: "Звук", ar: "الصوت", de: "Sound", pl: "Dźwięk").into(), rows: rows(1, &sound_rows) },
        Page { title: t!("Питание и диски", "Power & storage", ja: "電源とストレージ", pt: "Energia e armazenamento", zh: "电源和存储", es: "Energía y almacenamiento", de: "Energie und Speicher", fr: "Alimentation et stockage", tr: "Güç ve depolama", tw: "電源與儲存空間", ko: "전원 및 저장소", uk: "Живлення та диски", ar: "الطاقة والتخزين", pl: "Zasilanie i dyski").into(), rows: rows(2, &power_rows) },
        Page { title: t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크", uk: "Мережа", ar: "الشبكة", pl: "Sieć").into(), rows: rows(NET_PAGE, &network_rows) },
        Page { title: "Bluetooth".into(), rows: rows(BT_PAGE, &bt_rows) },
        Page { title: t!("Приложения", "Apps", ja: "アプリ", pt: "Apps", zh: "应用", es: "Aplicaciones", fr: "Applications", tr: "Uygulamalar", tw: "應用程式", ko: "앱", uk: "Програми", ar: "التطبيقات", de: "Apps", pl: "Aplikacje").into(), rows: vec![] }, // read when the page opens
        Page { title: t!("Приложения по умолчанию", "Default apps", ja: "既定のアプリ", pt: "Aplicativos padrão", zh: "默认应用", es: "Aplicaciones predeterminadas", de: "Standard-Apps", fr: "Applications par défaut", tr: "Varsayılan uygulamalar", tw: "預設應用程式", ko: "기본 앱", uk: "Програми за замовчуванням", ar: "التطبيقات الافتراضية", pl: "Aplikacje domyślne").into(), rows: vec![] }, // read live
        Page { title: t!("Центр обновления Windows", "Windows Update", ja: "Windows Update", pt: "Windows Update", zh: "Windows 更新", cs: "Windows Update", es: "Windows Update", ko: "Windows 업데이트", tw: "Windows Update", uk: "Центр оновлення Windows", ar: "Windows Update", fr: "Windows Update", de: "Windows Update", tr: "Windows Update", pl: "Windows Update").into(), rows: rows(WU_PAGE, &wu_rows) },
        Page {
            title: t!("Персонализация", "Personalization", ja: "個人用設定", pt: "Personalização", zh: "个性化", es: "Personalización", de: "Personalisierung", fr: "Personnalisation", tr: "Kişiselleştirme", tw: "個人化", ko: "개인 설정", uk: "Персоналізація", ar: "التخصيص", pl: "Personalizacja").into(),
            rows: rows(PERSONAL_PAGE, &personalization_rows),
        },
        Page {
            title: t!("Обои", "Wallpapers", ar: "الخلفيات", ja: "壁紙", pt: "Papéis de parede", zh: "壁纸", es: "Fondos", de: "Hintergründe", fr: "Fonds d’écran", tr: "Duvar kâğıtları", tw: "桌布", ko: "배경 화면", uk: "Шпалери", pl: "Tapety").into(),
            rows: rows(WALL_PAGE, &|| {
                let mut rows = vec![head(t!("Фон рабочего стола", "Desktop background", ar: "خلفية سطح المكتب", ja: "デスクトップの背景", pt: "Plano de fundo", zh: "桌面背景", es: "Fondo de escritorio", de: "Desktophintergrund", fr: "Arrière-plan du bureau", tr: "Masaüstü arka planı", tw: "桌面背景", ko: "바탕 화면 배경", uk: "Тло робочого стола", pl: "Tło pulpitu"))];
            rows.extend((0..4).map(Row::Preview));
            rows.extend(backdrop::row());
            rows.extend([
                Row::Item(t!("Выбрать картинку…", "Choose a picture…", ar: "اختيار صورة…", ja: "画像を選択…", pt: "Escolher imagem…", zh: "选择图片…", es: "Elegir una imagen…", de: "Bild auswählen …", fr: "Choisir une image…", tr: "Bir resim seç…", tw: "選擇圖片…", ko: "사진 선택…", uk: "Вибрати зображення…", pl: "Wybierz obraz…").into(), String::new(), Cmd::Wallpaper),
                backdrop::fit_row(),
                Row::Cycle(t!("Сплошной цвет…", "Solid color…", ar: "لون ثابت…", ja: "単色…", pt: "Cor sólida…", zh: "纯色…", es: "Color sólido…", de: "Volltonfarbe …", fr: "Couleur unie…", tr: "Düz renk…", tw: "純色…", ko: "단색…", uk: "Суцільний колір…", pl: "Jednolity kolor…").into(), wall::color_text, Op::DeskColor),
            ]);
            rows.extend(wall::link::rows());
            rows.extend(wall::lock::rows());
                rows.extend(live::rows());
                rows
            }),
        },
        Page { title: t!("Панель задач", "Taskbar", ar: "شريط المهام", ja: "タスクバー", pt: "Barra de tarefas", zh: "任务栏", cs: "Hlavní panel", es: "Barra de tareas", de: "Taskleiste", fr: "Barre des tâches", tr: "Görev çubuğu", tw: "工作列", ko: "작업 표시줄", uk: "Панель завдань", pl: "Pasek zadań").into(), rows: rows(TOPBAR_PAGE, &topbar_opts::rows) },
        Page { title: t!("Контекстное меню Проводника", "Explorer context menu", ar: "قائمة سياق المستكشف", ja: "エクスプローラーの右クリックメニュー", pt: "Menu de contexto do Explorador", zh: "资源管理器右键菜单", cs: "Kontextová nabídka Průzkumníka", es: "Menú contextual del Explorador", de: "Explorer-Kontextmenü", fr: "Menu contextuel de l’Explorateur", tr: "Gezgin bağlam menüsü", tw: "檔案總管右鍵選單", ko: "탐색기 컨텍스트 메뉴", uk: "Контекстне меню Провідника", pl: "Menu kontekstowe Eksploratora").into(), rows: rows(MENU_PAGE, &menu_rows) },
        Page { title: t!("Безопасность", "Security", ar: "الأمان", ja: "セキュリティ", pt: "Segurança", zh: "安全", es: "Seguridad", de: "Sicherheit", fr: "Sécurité", tr: "Güvenlik", tw: "安全性", ko: "보안", uk: "Безпека", pl: "Bezpieczeństwo").into(), rows: rows(SECURITY_PAGE, &security::rows) },
        Page { title: t!("Горячие клавиши", "Shortcuts", ar: "الاختصارات", ja: "ショートカット", pt: "Atalhos", zh: "快捷键", es: "Atajos", tw: "快速鍵", uk: "Гарячі клавіші", fr: "Raccourcis", de: "Tastenkürzel", tr: "Kısayollar", pl: "Skróty klawiszowe").into(), rows: rows(SHORTCUTS_PAGE, &shortcuts_rows) },
        Page { title: t!("Обновления WinRust", "WinRust Updates", ar: "تحديثات WinRust", ja: "WinRust 更新", pt: "Atualizações do WinRust", zh: "WinRust 更新", es: "Actualizaciones de WinRust", de: "WinRust-Updates", fr: "Mises à jour WinRust", tr: "WinRust Güncellemeleri", tw: "WinRust 更新", ko: "WinRust 업데이트", uk: "Оновлення WinRust", pl: "Aktualizacje WinRust").into(), rows: rows(WINRUST_UPDATE_PAGE, &winrust_update_rows) },
        Page {
            title: t!("О системе", "About", ja: "バージョン情報", pt: "Sobre", zh: "关于", es: "Acerca de", de: "Info", fr: "À propos", tr: "Hakkında", tw: "關於", ko: "정보", uk: "Про систему", ar: "حول", pl: "Informacje").into(),
            rows: rows(ABOUT_PAGE, &|| {
                let mut rows = vec![
                    head(t!("Устройство", "Device", ja: "デバイス", pt: "Dispositivo", zh: "设备", es: "Dispositivo", de: "Gerät", fr: "Appareil", tr: "Aygıt", tw: "裝置", uk: "Пристрій", ar: "الجهاز", pl: "Urządzenie")),
                    Row::Info(t!("Имя компьютера", "Computer name", ja: "コンピューター名", pt: "Nome do computador", zh: "计算机名", es: "Nombre del equipo", de: "Computername", fr: "Nom de l’ordinateur", tr: "Bilgisayar adı", tw: "電腦名稱", uk: "Ім'я комп'ютера", ar: "اسم الكمبيوتر", pl: "Nazwa komputera").into(), std::env::var("COMPUTERNAME").unwrap_or_default()),
                    Row::Info(t!("Процессор", "Processor", ja: "プロセッサ", pt: "Processador", zh: "处理器", es: "Procesador", de: "Prozessor", fr: "Processeur", tr: "İşlemci", tw: "處理器", uk: "Процесор", ar: "المعالج", pl: "Procesor").into(), cpu.clone()),
                    Row::Info(t!("Оперативная память", "Memory", ja: "メモリ", pt: "Memória", zh: "内存", es: "Memoria", de: "Arbeitsspeicher", fr: "Mémoire", tr: "Bellek", tw: "記憶體", uk: "Оперативна пам'ять", ar: "الذاكرة", pl: "Pamięć").into(), ram.clone()),
                ];
                rows.extend(about_storage_rows());
                rows.extend([
                    head("Windows"),
                ]);
                rows.extend(windows_rows(os_name(&reg("ProductName"), build), reg("DisplayVersion"), reg("CurrentBuild")));
                rows.extend([
                    head("WinRust"),
                    Row::Info(t!("Версия", "Version", ar: "الإصدار", ja: "バージョン", pt: "Versão", zh: "版本", cs: "Verze", es: "Versión", de: "Version", fr: "Version", tr: "Sürüm", tw: "版本", ko: "버전", uk: "Версія", pl: "Wersja").into(), winrust_version()),
                    // About keeps installed version visible; update controls live on the WinRust Updates page.
                ]);
                rows
            }),
        },
    ]
}

/// The topbar is installed: only it reads the list of displays without a taskbar and exposes its page.
pub(crate) fn topbar_installed() -> bool {
    std::path::PathBuf::from(std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into())).join(r"topbar\topbar.exe").is_file()
}

pub(crate) fn page_visible_with(page: usize, has_topbar: bool) -> bool {
    page != TOPBAR_PAGE || has_topbar
}

pub(crate) fn page_visible(page: usize) -> bool {
    page_visible_with(page, topbar_installed())
}

fn personalization_rows() -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    let mut rows = look::appearance_rows();
    look::caelestia::sync_rows(&mut rows);
    rows.extend(look::colors::rows());
    rows.push(head(t!("Панель и рабочий стол WinRust", "WinRust bar & desktop", ar: "شريط وسطح مكتب WinRust", ja: "WinRust バーとデスクトップ", pt: "Barra e área de trabalho do WinRust", zh: "WinRust 任务栏与桌面", cs: "Lišta a plocha WinRust", es: "Barra y escritorio de WinRust", de: "WinRust-Leiste & Desktop", fr: "Barre et bureau WinRust", tr: "WinRust çubuğu ve masaüstü", tw: "WinRust 工作列與桌面", ko: "WinRust 표시줄 및 바탕 화면", uk: "Панель і робочий стіл WinRust", pl: "Pasek i pulpit WinRust")));
    rows.extend(look::personal_rows());
    rows.push(topbar_opts::tiler::row());
    rows.push(hinted(Row::Switch(t!("Кнопка «Мини» (Ctrl+M)", "Show Mini button (Ctrl+M)", ar: "إظهار زر العرض المصغّر (Ctrl+M)", ja: "ミニボタンを表示 (Ctrl+M)", pt: "Mostrar botão Mini (Ctrl+M)", zh: "显示迷你按钮 (Ctrl+M)", cs: "Zobrazit tlačítko Mini (Ctrl+M)", es: "Mostrar botón Mini (Ctrl+M)", de: "Mini-Schaltfläche anzeigen (Strg+M)", fr: "Afficher le bouton Mini (Ctrl+M)", tr: "Mini düğmesini göster (Ctrl+M)", tw: "顯示迷你按鈕 (Ctrl+M)", ko: "미니 버튼 표시 (Ctrl+M)", uk: "Кнопка «Міні» (Ctrl+M)", pl: "Pokazuj przycisk Mini (Ctrl+M)").into(), || Some(crate::mini::button_visible()), Op::MiniButton),
                    t!("Показывает кнопку компактного окна настроек в заголовке", "Shows the compact Mini window toggle in the title bar", ar: "يعرض زر التبديل إلى النافذة المصغرة في شريط العنوان", ja: "タイトルバーにコンパクトなミニウィンドウ切替ボタンを表示します", pt: "Mostra o botão da janela compacta Mini na barra de título", zh: "在标题栏显示紧凑迷你窗口切换按钮", es: "Muestra el botón de la ventana compacta Mini en la barra de título", de: "Zeigt die Schaltfläche für das kompakte Mini-Fenster in der Titelleiste", fr: "Affiche le bouton de fenêtre compacte Mini dans la barre de titre", tr: "Başlık çubuğunda kompakt Mini pencere düğmesini gösterir", tw: "在標題列顯示精簡迷你視窗切換按鈕", ko: "제목 표시줄에 컴팩트 미니 창 전환 버튼을 표시합니다", uk: "Показує кнопку компактного вікна налаштувань у заголовку", pl: "Pokazuje przycisk kompaktowego okna Mini na pasku tytułu")));
    rows.extend(startmenu_rows::rows());
    crate::deskicon_rows::append(&mut rows); // desktop icons controlled by Windows' desktop icon settings
    rows.extend([
        head(t!("Тема Windows", "Windows theme", ar: "سمة Windows", ja: "Windows テーマ", pt: "Tema do Windows", zh: "Windows 主题", cs: "Motiv Windows", es: "Tema de Windows", de: "Windows-Design", fr: "Thème Windows", tr: "Windows teması", tw: "Windows 佈景主題", ko: "Windows 테마", uk: "Тема Windows", pl: "Motyw Windows")),
        hinted(toggle_row(t!("Тёмная тема для приложений", "Dark theme for apps", ar: "السمة الداكنة للتطبيقات", ja: "アプリのダーク テーマ", pt: "Tema escuro para apps", zh: "应用深色主题", es: "Tema oscuro para las aplicaciones", de: "Dunkles Design für Apps", fr: "Thème sombre pour les applications", tr: "Uygulamalar için koyu tema", tw: "應用程式深色主題", ko: "앱에 어두운 테마 사용", uk: "Темна тема для програм", pl: "Ciemny motyw aplikacji"), PERSONALIZE, "AppsUseLightTheme", 0, 1),
                    t!("Меняет светлую и тёмную тему в окнах приложений и Проводнике", "Switches light or dark mode inside app windows and File Explorer", ar: "يبدّل بين الوضع الفاتح والداكن داخل نوافذ التطبيقات ومستكشف الملفات", ja: "アプリウィンドウとエクスプローラーのライト・ダーク表示を切り替えます", pt: "Alterna o modo claro ou escuro nas janelas de apps e no Explorador", zh: "切换应用窗口和文件资源管理器的浅色或深色模式", es: "Cambia entre modo claro y oscuro en ventanas de apps y el Explorador", de: "Wechselt hellen oder dunklen Modus in App-Fenstern und im Explorer", fr: "Bascule entre mode clair et sombre dans les fenêtres d’apps et l’Explorateur", tr: "Uygulama pencerelerinde ve Dosya Gezgini'nde açık veya koyu modu değiştirir", tw: "切換應用程式視窗與檔案總管的淺色或深色模式", ko: "앱 창과 파일 탐색기의 밝은 모드 또는 어두운 모드를 전환합니다", uk: "Перемикає світлу або темну тему у вікнах програм і Провіднику", pl: "Przełącza jasny lub ciemny motyw w oknach aplikacji i Eksploratorze")),
        hinted(toggle_row(t!("Тёмная тема для системы", "Dark theme for the system", ar: "السمة الداكنة للنظام", ja: "システムのダーク テーマ", pt: "Tema escuro para o sistema", zh: "系统深色主题", es: "Tema oscuro para el sistema", de: "Dunkles Design für das System", fr: "Thème sombre pour le système", tr: "Sistem için koyu tema", tw: "系統深色主題", ko: "시스템에 어두운 테마 사용", uk: "Темна тема для системи", pl: "Ciemny motyw systemu"), PERSONALIZE, "SystemUsesLightTheme", 0, 1),
                    t!("Меняет тему панели задач, меню «Пуск» и системных панелей Windows", "Switches light or dark mode for the taskbar, Start menu, and Windows shell", ar: "يبدّل الوضع الفاتح أو الداكن لشريط المهام وقائمة ابدأ وواجهة Windows", ja: "タスクバー、スタートメニュー、Windows シェルの表示を切り替えます", pt: "Alterna o modo claro ou escuro na barra de tarefas, menu Iniciar e shell", zh: "切换任务栏、开始菜单和 Windows 外壳的浅色或深色模式", es: "Cambia el modo claro u oscuro en la barra de tareas, Inicio y shell de Windows", de: "Wechselt hellen oder dunklen Modus für Taskleiste, Startmenü und Shell", fr: "Bascule le mode clair ou sombre pour la barre des tâches, Démarrer et le shell", tr: "Görev çubuğu, Başlat menüsü ve Windows kabuğu için açık veya koyu modu değiştirir", tw: "切換工作列、開始功能表與 Windows 介面外殼的淺色或深色模式", ko: "작업 표시줄, 시작 메뉴 및 Windows 셸의 밝은/어두운 모드를 전환합니다", uk: "Перемикає тему панелі завдань, меню «Пуск» та оболонки Windows", pl: "Przełącza motyw paska zadań, menu Start i powłoki Windows")),
        hinted(toggle_row(t!("Эффекты прозрачности", "Transparency effects", ar: "تأثيرات الشفافية", ja: "透明効果", pt: "Efeitos de transparência", zh: "透明效果", es: "Efectos de transparencia", de: "Transparenzeffekte", fr: "Effets de transparence", tr: "Saydamlık efektleri", tw: "透明效果", ko: "투명 효과", uk: "Ефекти прозорості", pl: "Efekty przezroczystości"), PERSONALIZE, "EnableTransparency", 1, 1),
                    t!("Полупрозрачный размытый фон (Mica и Acrylic) для окон и панелей", "Translucent blur (Mica and Acrylic) behind windows, menus, and panels", ar: "تمويه شبه شفاف (Mica وAcrylic) خلف النوافذ والقوائم واللوحات", ja: "ウィンドウやメニュー、パネルの背後に半透明のぼかし効果 (Mica/Acrylic) を適用します", pt: "Desfoque translúcido (Mica e Acrylic) atrás de janelas, menus e painéis", zh: "在窗口、菜单和面板后启用半透明模糊效果（Mica 和 Acrylic）", es: "Desenfoque translúcido (Mica y Acrylic) detrás de ventanas, menús y paneles", de: "Durchscheinende Unschärfe (Mica und Acrylic) hinter Fenstern, Menüs und Leisten", fr: "Flou translucide (Mica et Acrylic) derrière les fenêtres, menus et panneaux", tr: "Pencereler, menüler ve paneller arkasında yarı saydam bulanıklık (Mica ve Acrylic)", tw: "在視窗、功能表與面板後方啟用半透明模糊效果（Mica 與 Acrylic）", ko: "창, 메뉴, 패널 뒤에 반투명 흐림 효과(Mica 및 Acrylic)를 적용합니다", uk: "Напівпрозоре розмиття (Mica та Acrylic) для вікон, меню та панелей", pl: "Półprzezroczyste rozmycie (Mica i Acrylic) za oknami, menu i panelami")),
        hinted(toggle_row(t!("Акцентный цвет на заголовках окон", "Accent color on title bars", ar: "لون التمييز على أشرطة العناوين", ja: "タイトル バーにアクセント カラーを表示", pt: "Cor de destaque nas barras de título", zh: "标题栏上的强调色", es: "Color de énfasis en las barras de título", de: "Akzentfarbe auf Titelleisten", fr: "Couleur d’accentuation des barres de titre", tr: "Başlık çubuklarında vurgu rengi", tw: "標題列上的輔色", uk: "Колір акценту на заголовках вікон", pl: "Kolor akcentu na paskach tytułu"), r"Software\Microsoft\Windows\DWM", "ColorPrevalence", 1, 0),
                    t!("Окрашивает заголовки активных окон и рамки в акцентный цвет Windows", "Tints active window title bars and borders with your Windows accent color", ar: "يلوّن أشرطة عناوين النوافذ النشطة وحدودها بلون تمييز Windows", ja: "アクティブなウィンドウのタイトルバーと枠にアクセントカラーを適用します", pt: "Aplica a cor de destaque do Windows nas barras de título e bordas ativas", zh: "使用 Windows 强调色为活动窗口的标题栏和边框着色", es: "Tiñe las barras de título y bordes de las ventanas activas con tu color de énfasis", de: "Färbt Titelleisten und Rahmen aktiver Fenster in deiner Windows-Akzentfarbe", fr: "Colore les barres de titre et bordures des fenêtres actives avec la couleur d’accentuation", tr: "Etkin pencere başlık çubuklarını ve kenarlıklarını Windows vurgu rengiyle boyar", tw: "使用 Windows 輔色為使用中視窗的標題列與框線著色", ko: "활성 창의 제목 표시줄과 테두리에 Windows 강조 색을 적용합니다", uk: "Забарвлює заголовки активних вікон і рамки в акцентний колір Windows", pl: "Barwi paski tytułu i obramowania aktywnych okien kolorem akcentu Windows")),
        head(t!("Шрифт интерфейса", "Interface font", ar: "خط الواجهة", ja: "インターフェース フォント", pt: "Fonte da interface", zh: "界面字体", cs: "Písmo rozhraní", es: "Fuente de la interfaz", de: "Schriftart der Oberfläche", fr: "Police de l’interface", tr: "Arayüz yazı tipi", tw: "介面字型", ko: "인터페이스 글꼴", uk: "Шрифт інтерфейсу", pl: "Czcionka interfejsu")),
        Row::Item(t!("Шрифт интерфейса…", "UI font…", ar: "خط واجهة المستخدم…", ja: "UI フォント…", pt: "Fonte da interface…", zh: "界面字体…", es: "Fuente de la interfaz…", de: "UI-Schriftart …", fr: "Police de l’interface…", tr: "Arayüz yazı tipi…", tw: "介面字型…", ko: "UI 글꼴…", uk: "Шрифт інтерфейсу…", pl: "Czcionka interfejsu…").into(), winrust_common::style::ui_face().to_string(), Cmd::UiFont),
        Row::Item(t!("Сбросить шрифт интерфейса", "Reset UI font", ar: "إعادة تعيين خط واجهة المستخدم", ja: "UI フォントをリセット", pt: "Redefinir fonte da interface", zh: "重置界面字体", es: "Restablecer fuente de la interfaz", de: "UI-Schriftart zurücksetzen", fr: "Réinitialiser la police de l’interface", tr: "Arayüz yazı tipini sıfırla", tw: "重設介面字型", ko: "UI 글꼴 재설정", uk: "Скинути шрифт інтерфейсу", pl: "Przywróć czcionkę interfejsu").into(), t!("По умолчанию", "Default", ar: "افتراضي", ja: "既定", pt: "Padrão", zh: "默认", cs: "Výchozí", es: "Predeterminado", de: "Standard", fr: "Par défaut", tr: "Varsayılan", tw: "預設", ko: "기본값", uk: "За замовчуванням", pl: "Domyślne").into(), Cmd::ResetUiFont),
        head(t!("Язык", "Language", ar: "اللغة", ja: "言語", pt: "Idioma", zh: "语言", es: "Idioma", de: "Sprache", fr: "Langue", tr: "Dil", tw: "語言", ko: "언어", uk: "Мова", pl: "Język")),
        Row::Cycle(t!("Язык интерфейса", "Interface language", ar: "لغة الواجهة", ja: "表示言語", pt: "Idioma da interface", zh: "界面语言", es: "Idioma de la interfaz", de: "Sprache der Oberfläche", fr: "Langue de l’interface", tr: "Arayüz dili", tw: "介面語言", ko: "인터페이스 언어", uk: "Мова інтерфейсу", pl: "Język interfejsu").into(), lang_text, Op::UiLang),
    ]);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personalization_sections_have_headers_in_order_and_keep_every_row() {
        let rows = personalization_rows();
        assert!(matches!(rows.first(), Some(Row::Header(_))));
        let headers: Vec<usize> = rows.iter().enumerate().filter_map(|(i, r)| matches!(r, Row::Header(_)).then_some(i)).collect();
        assert_eq!(headers.len(), 8);
        assert!(headers.windows(2).all(|w| w[1] > w[0] + 1), "every section must have at least one row");
        let pos = |pred: fn(&Row) -> bool| rows.iter().position(pred).expect("missing expected row");
        let order = [
            pos(|r| matches!(r, Row::Cycle(_, _, Op::Gallery))),
            pos(|r| matches!(r, Row::Swatches(0) | Row::Info(..))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Switch(_, _, Op::Aurora)))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Switch(_, _, Op::Terminal)))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Cycle(_, _, Op::Look(7))))),
            pos(|r| matches!(r, Row::Cycle(_, _, Op::Look(10)))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Cycle(_, _, Op::Look(8))))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Cycle(_, _, Op::Look(9))))),
            pos(|r| matches!(r, Row::Switch(_, _, Op::BarFlag(_)))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Switch(_, _, Op::MiniButton)))),
            pos(|r| matches!(r, Row::Switch(_, _, Op::StartList))),
            pos(|r| matches!(r, Row::Switch(_, _, Op::StartGroups))),
            pos(|r| matches!(r, Row::Item(_, _, Cmd::ThemesPage))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Toggle { name: "AppsUseLightTheme", .. }))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Toggle { name: "SystemUsesLightTheme", .. }))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Toggle { name: "EnableTransparency", .. }))),
            pos(|r| matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Toggle { name: "ColorPrevalence", .. }))),
            pos(|r| matches!(r, Row::Item(_, _, Cmd::UiFont))),
            pos(|r| matches!(r, Row::Item(_, _, Cmd::ResetUiFont))),
            pos(|r| matches!(r, Row::Cycle(_, _, Op::UiLang))),
        ];
        assert!(order.windows(2).all(|w| w[0] < w[1]), "rows out of expected order: {order:?}");
    }
}
