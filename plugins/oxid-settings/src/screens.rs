//! Which dock the pages set: the main bar's, or that of another display, which can have settings of its own.

use super::*;
use st::{Parts, ScreenDock};

/// The other displays with a bar and the one being set.
pub struct Screens {
    /// The number and the key of each.
    pub bars: Vec<(usize, String)>,
    /// 0: the main bar, else 1 + the place in `bars`.
    pub picked: usize,
    /// The picked display's dock has its own settings.
    pub own: bool,
    pub parts: Parts,
}

impl Screens {
    pub fn load() -> Self {
        Screens { bars: st::bar_screens(), picked: 0, own: false, parts: st::shared_parts() }
    }

    fn key(&self) -> Option<&String> {
        self.bars.get(self.picked.checked_sub(1)?).map(|b| &b.1)
    }
}

impl Glass {
    /// The pages set the main bar's dock (`n` 0) or that of the display `n` from now on.
    pub fn pick_screen(&mut self, n: usize) {
        self.screens.picked = n.min(self.screens.bars.len());
        let saved = self.saved_screen().filter(|s| s.own);
        self.screens.own = saved.is_some();
        self.screens.parts = saved.as_ref().map_or_else(st::shared_parts, |s| s.parts);
        let shared = if self.screens.picked == 0 { st::glass_cfg } else { st::shared_cfg };
        self.read(saved.map_or_else(shared, |s| s.cfg));
    }

    fn saved_screen(&self) -> Option<ScreenDock> {
        let key = self.screens.key()?;
        st::screen_docks().into_iter().find(|s| s.key.eq_ignore_ascii_case(key))
    }

    /// The picked display's own settings were switched on or off: it gets back what it had, or begins as it looks now.
    pub fn set_own(&mut self) {
        let Some(key) = self.screens.key().cloned() else { return };
        let first = ScreenDock { key, own: true, cfg: self.cfg, parts: st::shared_parts() };
        let _ = st::save_screen_dock(&ScreenDock { own: self.screens.own, ..self.saved_screen().unwrap_or(first) });
        self.pick_screen(self.screens.picked);
    }

    /// Writes the picked display's settings; false when the main bar is picked.
    pub fn save_screen(&self) -> bool {
        let Some(key) = self.screens.key() else { return false };
        let _ = st::save_screen_dock(&ScreenDock { key: key.clone(), own: self.screens.own, cfg: self.cfg, parts: self.screens.parts });
        true
    }
}

/// The card over the pages: which bar, and whether it has its own settings. Nothing with one bar.
pub fn picker(ui: &mut Ui, bars: &[(usize, String)], picked: &mut usize, own: &mut bool) {
    if bars.is_empty() {
        return;
    }
    let main = t!("Главная", "Main bar", ar: "الرئيسي", ja: "メイン", pt: "Principal", zh: "主任务栏", cs: "Hlavní", es: "Principal", de: "Hauptleiste", fr: "Principale", tr: "Ana çubuk", tw: "主工作列", ko: "기본", uk: "Головна", pl: "Pasek główny").to_string();
    let display = t!("Экран", "Display", ar: "العرض", ja: "ディスプレイ", pt: "Tela", zh: "显示器", cs: "Displej", es: "Pantalla", de: "Bildschirm", fr: "Écran", tr: "Ekran", tw: "顯示器", ko: "디스플레이", uk: "Екран", pl: "Ekran");
    let names: Vec<String> = std::iter::once(main).chain(bars.iter().map(|b| format!("{display} {}", b.0))).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    section(ui, t!("Панель", "Bar", ar: "الشريط", ja: "バー", pt: "Barra", zh: "任务栏", cs: "Lišta", es: "Barra", de: "Leiste", fr: "Barre", tr: "Çubuk", tw: "工作列", ko: "작업 표시줄", uk: "Панель", pl: "Pasek"), |ui| {
        ui.spacing = 4.0;
        let width = (names.len() as f32 * 120.0).min(ui.available_width());
        ui.add(Segmented::new(picked, &names).width(width));
        if *picked > 0 {
            ui.separator();
            SettingsRow::new(t!("Свои настройки у этой панели", "Its own settings for this bar", ar: "إعدادات خاصة بهذا الشريط", ja: "このバーだけの設定", pt: "Configurações próprias desta barra", zh: "此任务栏使用单独设置", cs: "Vlastní nastavení této lišty", es: "Ajustes propios de esta barra", de: "Eigene Einstellungen für diese Leiste", fr: "Réglages propres à cette barre", tr: "Bu çubuğun kendi ayarları", tw: "此工作列使用個別設定", ko: "이 표시줄만의 설정", uk: "Власні налаштування цієї панелі", pl: "Własne ustawienia tego paska")).icon(Icon::Window, Color::BLUE).show(ui, |ui| {
                ui.add(Toggle::new(own));
            });
            if !*own {
                ui.caption(t!("Эта панель выглядит как главная.", "This bar looks like the main one.", ar: "يبدو هذا الشريط مثل الشريط الرئيسي.", ja: "このバーはメインのバーと同じ外観です。", pt: "Esta barra é igual à principal.", zh: "此任务栏与主任务栏外观相同。", cs: "Tato lišta vypadá jako hlavní.", es: "Esta barra se ve como la principal.", de: "Diese Leiste sieht aus wie die Hauptleiste.", fr: "Cette barre ressemble à la barre principale.", tr: "Bu çubuk ana çubuk gibi görünür.", tw: "此工作列與主工作列外觀相同。", ko: "이 표시줄은 기본 표시줄과 같은 모양입니다.", uk: "Ця панель виглядає як головна.", pl: "Ten pasek wygląda jak główny."));
            }
        }
    });
}

/// What another display's bar shows, and when it hides.
pub fn parts(ui: &mut Ui, p: &mut Parts) {
    section(ui, t!("На этой панели", "On this bar", ar: "على هذا الشريط", ja: "このバーに表示", pt: "Nesta barra", zh: "此任务栏显示", cs: "Na této liště", es: "En esta barra", de: "Auf dieser Leiste", fr: "Sur cette barre", tr: "Bu çubukta", tw: "此工作列顯示", ko: "이 표시줄에 표시", uk: "На цій панелі", pl: "Na tym pasku"), |ui| {
        ui.spacing = 4.0;
        let rows = [
            (t!("Кнопка «Пуск»", "Start button", ar: "زر ابدأ", ja: "スタート ボタン", pt: "Botão Iniciar", zh: "开始按钮", cs: "Tlačítko Start", es: "Botón Inicio", de: "Start-Schaltfläche", fr: "Bouton Démarrer", tr: "Başlat düğmesi", tw: "「開始」按鈕", ko: "시작 버튼", uk: "Кнопка «Пуск»", pl: "Przycisk Start"), Icon::Home, Color::BLUE, &mut p.start),
            (t!("Незапущенные закреплённые приложения", "Unopened pinned apps", ar: "التطبيقات المثبّتة غير المفتوحة", ja: "開いていないピン留めアプリ", pt: "Apps fixados não abertos", zh: "未打开的固定应用", cs: "Neotevřené připnuté aplikace", es: "Apps ancladas sin abrir", de: "Nicht geöffnete angeheftete Apps", fr: "Apps épinglées non ouvertes", tr: "Açık olmayan sabitlenmiş uygulamalar", tw: "未開啟的釘選應用程式", ko: "실행되지 않은 고정 앱", uk: "Незапущені закріплені програми", pl: "Nieotwarte przypięte aplikacje"), Icon::Star, Color::YELLOW, &mut p.pins),
            (t!("Значки трея", "Tray icons", ar: "أيقونات منطقة الإعلام", ja: "トレイ アイコン", pt: "Ícones da bandeja", zh: "托盘图标", cs: "Ikony v oznamovací oblasti", es: "Iconos de la bandeja", de: "Infobereichsymbole", fr: "Icônes de notification", tr: "Sistem tepsisi simgeleri", tw: "系統匣圖示", ko: "트레이 아이콘", uk: "Значки трея", pl: "Ikony zasobnika"), Icon::Grid, Color::TEAL, &mut p.tray),
            (t!("Виджеты", "Widgets", ar: "الأدوات المصغّرة", ja: "ウィジェット", pt: "Widgets", zh: "小组件", cs: "Widgety", es: "Widgets", de: "Widgets", fr: "Widgets", tr: "Araçlar", tw: "小工具", ko: "위젯", uk: "Віджети", pl: "Widżety"), Icon::Layers, Color::GREEN, &mut p.widgets),
            (t!("Часы", "Clock", ar: "الساعة", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계", uk: "Годинник", pl: "Zegar"), Icon::Calendar, Color::RED, &mut p.clock),
        ];
        for (name, icon, color, on) in rows {
            SettingsRow::new(name).icon(icon, color).show(ui, |ui| {
                ui.add(Toggle::new(on));
            });
            ui.separator();
        }
        let mut mode = st::AUTOHIDES.iter().position(|&m| m == p.hide).unwrap_or(0);
        SettingsRow::new(t!("Прятать панель", "Hide the bar", ar: "إخفاء الشريط", ja: "バーを隠す", pt: "Esconder a barra", zh: "隐藏任务栏", cs: "Skrýt lištu", es: "Ocultar la barra", de: "Leiste ausblenden", fr: "Masquer la barre", tr: "Çubuğu gizle", tw: "隱藏工作列", ko: "표시줄 숨기기", uk: "Ховати панель", pl: "Ukrywaj pasek")).icon(Icon::Eye, Color::PURPLE).show(ui, |ui| {
            ui.add(Segmented::new(&mut mode, &[t!("Никогда", "Never", ar: "أبدًا", ja: "なし", pt: "Nunca", zh: "从不", cs: "Nikdy", es: "Nunca", de: "Nie", fr: "Jamais", tr: "Asla", tw: "永不", ko: "안 함", uk: "Ніколи", pl: "Nigdy"), t!("Под окном", "Under windows", ar: "أسفل النوافذ", ja: "重なる時", pt: "Sob janelas", zh: "被遮挡时", cs: "Pod oknem", es: "Bajo ventanas", de: "Unter Fenstern", fr: "Sous fenêtre", tr: "Pencerede", tw: "被遮擋時", ko: "창에 가릴 때", uk: "Під вікном", pl: "Pod oknami"), t!("Всегда", "Always", ar: "دائمًا", ja: "常に", pt: "Sempre", zh: "始终", cs: "Vždy", es: "Siempre", de: "Immer", fr: "Toujours", tr: "Her zaman", tw: "一律", ko: "항상", uk: "Завжди", pl: "Zawsze")]).width(310.0));
        });
        p.hide = st::AUTOHIDES[mode.min(2)];
    });
}
