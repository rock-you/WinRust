//! Bar settings: section row dispatch and policy lock banner.

use super::*;

pub(super) unsafe fn rows(s: usize) -> Vec<Row> {
    let mut v = match s {
        0 => rows_look::theme_rows(),
        1 => rows_look::saved_looks_rows(),
        2 => rows_bar::position_rows(),
        3 => rows_bar::buttons_rows(),
        4 => rows_extra::windows_rows(),
        5 => rows_extra::island_rows(),
        6 => shot_rows(),
        7 => rows_extra::language_rows(),
        9 => rows_extra::barmenu_rows(),
        10 => clock_format::rows(),
        about::SECTION => about::rows(),
        _ => rows_extra::reset_rows(),
    };
    if s == 8 { v.splice(..0, snapshot::rows()); }
    if bar_settings_locked() && s != 7 && s != about::SECTION {
        v.insert(0, Row::new(t!("Настройки панели заблокированы политикой (NoSetTaskbar)", "Bar settings are locked by policy (NoSetTaskbar)", ar: "إعدادات الشريط مقفلة بموجب السياسة (NoSetTaskbar)", ja: "ポリシー (NoSetTaskbar) によりバー設定はロックされています", pt: "Configurações da barra bloqueadas pela política (NoSetTaskbar)", zh: "任务栏设置已被策略 (NoSetTaskbar) 锁定", es: "La configuración de la barra está bloqueada por directiva (NoSetTaskbar)", tw: "工作列設定已由原則 (NoSetTaskbar) 鎖定", uk: "Налаштування панелі заблоковано політикою (NoSetTaskbar)", fr: "Réglages de la barre verrouillés par une stratégie (NoSetTaskbar)", de: "Leisteneinstellungen sind per Richtlinie gesperrt (NoSetTaskbar)", tr: "Çubuk ayarları ilkeyle kilitli (NoSetTaskbar)", pl: "Ustawienia paska są zablokowane przez zasady (NoSetTaskbar)"), Kind::Note, |_| {}));
    }
    v
}

/// Start menu power/session button visibility switches (backed by the `Opt::HideStartPower` bitmask).
pub(super) fn start_power_rows() -> Vec<Row> {
    let mask = crate::opt(Opt::HideStartPower);
    let mut v = vec![head(t!(
        "Кнопки питания в меню Пуск",
        "Start menu power buttons",
        ja: "スタートメニューの電源ボタン",
        pt: "Botões de energia no menu Iniciar",
        zh: "开始菜单电源按钮",
        cs: "Tlačítka napájení v nabídce Start",
        es: "Botones de energía en el menú Inicio",
        de: "Ein/Aus-Schaltflächen im Startmenü",
        fr: "Boutons d’alimentation du menu Démarrer",
        tr: "Başlat menüsü güç düğmeleri",
        tw: "開始功能表電源按鈕",
        ko: "시작 메뉴 전원 단추",
        uk: "Кнопки живлення в меню Пуск", pl: "Przyciski zasilania w menu Start"
    ))];
    for &id in crate::fly::base_power_order() {
        let (_, label) = crate::fly::power_face(id);
        v.push(toggle(label, crate::start_power_shown(mask, id), move || {
            let next = crate::toggle_power_bit(crate::opt(Opt::HideStartPower), id);
            crate::set_opt(Opt::HideStartPower, next);
            crate::fly::preview_start_settings();
            unsafe { relook(false) };
        }));
    }
    v
}

pub(super) unsafe fn start_logo_row() -> Row {
    let logos = [
        (0u32, t!("Как в теме", "Follow theme", ja: "テーマに従う", pt: "Seguir tema", zh: "跟随主题", cs: "Podle motivu", es: "Seguir tema", de: "Design folgen", fr: "Selon le thème", tr: "Temaya göre", tw: "跟隨佈景主題", ko: "테마에 따름", uk: "Як у темі", pl: "Zgodnie z motywem").to_string()),
        (1, t!("Windows 10", "Windows 10", ja: "Windows 10", pt: "Windows 10", zh: "Windows 10", cs: "Windows 10", es: "Windows 10", de: "Windows 10", fr: "Windows 10", tr: "Windows 10", tw: "Windows 10", ko: "Windows 10", uk: "Windows 10", pl: "Windows 10").to_string()),
        (2, t!("Windows 11", "Windows 11", ja: "Windows 11", pt: "Windows 11", zh: "Windows 11", cs: "Windows 11", es: "Windows 11", de: "Windows 11", fr: "Windows 11", tr: "Windows 11", tw: "Windows 11", ko: "Windows 11", uk: "Windows 11", pl: "Windows 11").to_string()),
        (3, t!("Свой…", "Custom…", ar: "مخصص…", ja: "カスタム…", pt: "Personalizado…", zh: "自定义…", cs: "Vlastní…", es: "Personalizado…", de: "Benutzerdefiniert…", fr: "Personnalisé…", tr: "Özel…", tw: "自訂…", ko: "사용자 지정…", uk: "Власний…", pl: "Własne…").to_string()),
    ];
    let cur = crate::paint::StartLogoStyle::from_opt(crate::opt(Opt::StartLogo)) as u32;
    choice(
        t!("Логотип кнопки «Пуск»", "Start button logo", ja: "スタート ボタンのロゴ", pt: "Logotipo do botão Iniciar", zh: "开始按钮图标", cs: "Logo tlačítka Start", es: "Logotipo del botón Inicio", de: "Logo der Start-Schaltfläche", fr: "Logo du bouton Démarrer", tr: "Başlat düğmesi logosu", tw: "「開始」按鈕圖示", ko: "시작 버튼 로고", uk: "Логотип кнопки «Пуск»", pl: "Logo przycisku Start"),
        &logos,
        cur,
        |v| {
            if v == crate::paint::StartLogoStyle::Custom as u32 {
                let label = t!(
                    "Изображения",
                    "Images",
                    ar: "الصور",
                    ja: "画像",
                    pt: "Imagens",
                    zh: "图片",
                    cs: "Obrázky",
                    es: "Imágenes",
                    de: "Bilder",
                    fr: "Images",
                    tr: "Görseller",
                    tw: "圖片",
                    ko: "이미지",
                    uk: "Зображення",
                    pl: "Obrazy"
                );
                let filter = format!("{label}\0*.ico;*.png;*.bmp;*.jpg;*.jpeg;*.gif\0");
                let Some(picked) = dialogs::pick_file(WIN.get(), false, &filter, "png", "") else { return; };
                if crate::paint::start_icon::install_from(std::path::Path::new(&picked)).is_none() {
                    return;
                }
            }
            crate::set_opt(Opt::StartLogo, v);
            second::invalidate();
            relook(false);
        },
    )
}

/// The never-combine switch as a three-way choice: off (one icon-only button per app), a titled button per
/// window, or an icon-only button per window. The file keeps 0/1/2, 1 being what the old toggle wrote.
pub(super) unsafe fn combine_row() -> Row {
    choice(t!("Не группировать окна", "Never combine taskbar buttons", ar: "عدم دمج أزرار شريط المهام", ja: "タスクバーのボタンを結合しない", pt: "Nunca combinar botões", zh: "不合并任务栏按钮", es: "No combinar los botones de la barra", tw: "不合併工作列按鈕", uk: "Не групувати кнопки", fr: "Ne jamais combiner les boutons", de: "Schaltflächen nie gruppieren", tr: "Düğmeleri hiç birleştirme", ko: "작업 표시줄 단추를 합치지 않음", cs: "Neslučovat tlačítka", pl: "Nigdy nie łącz przycisków"), &[
        (0u32, t!("Выкл. (объединять)", "Off (combine)", ar: "إيقاف (دمج)", ja: "オフ（結合）", pt: "Desativado (combinar)", zh: "关（合并）", es: "Desactivado (combinar)", tw: "關（合併）", uk: "Вимк. (об'єднувати)", fr: "Désactivé (combiner)", de: "Aus (gruppieren)", tr: "Kapalı (birleştir)", ko: "끔 (결합)", cs: "Vypnuto (sloučit)", pl: "Wył. (łącz)").to_string()),
        (1u32, t!("Заголовки", "Titles", ar: "التسميات", ja: "タイトル", pt: "Títulos", zh: "标题", es: "Títulos", tw: "標題", uk: "Заголовки", fr: "Titres", de: "Beschriftungen", tr: "Başlıklar", ko: "제목", cs: "Popisky", pl: "Etykiety").to_string()),
        (2u32, t!("Значки", "Icons", ar: "الأيقونات", ja: "アイコン", pt: "Ícones", zh: "图标", es: "Iconos", tw: "圖示", uk: "Значки", fr: "Icônes", de: "Symbole", tr: "Simgeler", ko: "아이콘", cs: "Ikony", pl: "Ikony").to_string()),
    ], crate::button_mode() as u32, |v| {
        crate::set_opt(Opt::NeverCombine, v);
        refresh_buttons();
        second::invalidate();
        relook(true);
    }).hint(t!("Выкл.: окна одной программы — одна кнопка-значок; Заголовки: у каждого окна своя кнопка с заголовком; Значки: у каждого окна своя кнопка, только значок", "Off: the windows of one app share one icon button · Titles: every window gets its own button with its title · Icons: every window gets its own button, icon only", ar: "إيقاف: نوافذ التطبيق الواحد في زر أيقونة واحد؛ التسميات: لكل نافذة زر خاص مع تسميتها؛ الأيقونات: لكل نافذة زر خاص بأيقونتها فقط", ja: "オフ: 同じアプリのウィンドウを 1 つのアイコン ボタンに結合；タイトル: ウィンドウごとのタイトル付きボタン；アイコン: ウィンドウごとのアイコンだけのボタン", pt: "Desativado: as janelas de um app compartilham um botão de ícone; Títulos: cada janela tem seu botão com título; Ícones: cada janela tem seu botão, só o ícone", zh: "关：同一程序的窗口合并为一个只显示图标的按钮；标题：每个窗口单独一个按钮并显示标题；图标：每个窗口单独一个按钮，只显示图标", es: "Desactivado: las ventanas de una app comparten un botón de icono; Títulos: cada ventana tiene su botón con título; Iconos: cada ventana tiene su botón, solo el icono", tw: "關：同一程式的視窗合併為一個只顯示圖示的按鈕；標題：每個視窗單獨一個按鈕並顯示標題；圖示：每個視窗單獨一個按鈕，只顯示圖示", uk: "Вимк.: вікна однієї програми — одна кнопка-значок; Заголовки: у кожного вікна своя кнопка із заголовком; Значки: у кожного вікна своя кнопка, лише значок", fr: "Désactivé : les fenêtres d’une app partagent un bouton icône ; Titres : chaque fenêtre a son bouton avec son titre ; Icônes : chaque fenêtre a son bouton, à l’icône seule", de: "Aus: Fenster eines Programms teilen sich eine Symbol-Schaltfläche; Beschriftungen: jedes Fenster hat seine eigene Schaltfläche mit Titel; Symbole: jedes Fenster hat seine eigene Schaltfläche, nur mit Symbol", tr: "Kapalı: bir uygulamanın pencereleri tek simge düğmesinde; Başlıklar: her pencere başlıklı kendi düğmesini alır; Simgeler: her pencere yalnızca simgesi olan düğmesini alır", ko: "끔: 같은 앱의 창을 아이콘 단추 하나로 결합; 제목: 창마다 제목이 있는 단추; 아이콘: 창마다 아이콘만 있는 단추", cs: "Vypnuto: okna jedné aplikace mají jedno tlačítko s ikonou; Popisky: každé okno má vlastní tlačítko s popiskem; Ikony: každé okno má vlastní tlačítko, jen s ikonou", pl: "Wył.: okna jednej aplikacji mają jeden przycisk z ikoną; Etykiety: każde okno ma własny przycisk z etykietą; Ikony: każde okno ma własny przycisk, tylko z ikoną"))
}
