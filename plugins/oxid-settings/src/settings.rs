use crate::accent::swatches;
use crate::{Glass, screens};
use rust_glass::prelude::*;
use winrust_common::style as st;

/// Reflects an external custom font (`ui-font.txt`) only when no local edit is waiting to be saved.
pub(crate) fn sync_custom_font(font: &mut usize, pending_save: bool, has_custom_font: bool) {
    if !pending_save && *font != 3 && has_custom_font {
        *font = 3;
    }
}

impl Glass {
    /// The settings: a sidebar, the page it picks and the dock's preview under it.
    /// Returns `true` when switching to Start & Clock already flushed pending edits and switched to the main bar.
    pub(crate) fn settings(&mut self, ctx: &mut Context) -> bool {
        let screen = ctx.screen;
        // the sidebar
        let side = rect(16.0, 16.0, 200.0, screen.height() - 32.0);
        Panel::new("side", side).padding(14.0).show(ctx, |ui| {
            ui.space(6.0);
            if let Some(id) = self.logo_id {
                ui.image(id, vec2(54.0, 54.0), 0.0);
                ui.space(8.0);
            }
            ui.heading("Oxid");
            ui.secondary(t!("Liquid Glass для WinRust", "Liquid Glass for WinRust", ar: "Liquid Glass لـ WinRust", zh: "WinRust 液态玻璃停靠栏", es: "Vidrio líquido para WinRust", tw: "適用於 WinRust 的液態玻璃", uk: "Liquid Glass для WinRust", de: "Liquid Glass für WinRust", pl: "Liquid Glass dla WinRust"));
            ui.space(14.0);
            nav_list(ui, &mut self.page, &[(Icon::Drop, t!("Оформление", "Appearance", ar: "المظهر", zh: "主题", es: "Apariencia", tw: "外觀", uk: "Оформлення", de: "Aussehen", pl: "Wygląd")), (Icon::Grid, t!("Док", "Dock", ar: "شريط الإرساء", zh: "停靠栏", es: "Dock", tw: "Dock", uk: "Док", de: "Dock", pl: "Dok")), (Icon::Home, t!("Пуск и часы", "Start & Clock", ar: "ابدأ والساعة", zh: "开始菜单与时钟", es: "Inicio y reloj", tw: "開始與時鐘", uk: "Пуск і годинник", de: "Start und Uhr", pl: "Start i zegar"))]);
            ui.space(10.0);
            if ui.link(t!("Приветствие", "Welcome page", ar: "صفحة الترحيب", zh: "返回欢迎页", es: "Página de bienvenida", tw: "歡迎頁面", uk: "Привітання", de: "Willkommensseite", pl: "Ekran powitalny")).clicked() {
                self.welcome = true;
                ui.ctx.request_relayout();
            }
        });

        let main = Rect { min: vec2(side.max.x + 16.0, 16.0), max: vec2(screen.max.x - 16.0, screen.max.y - 16.0) };
        let preview_h = 150.0;
        let content = Rect { min: main.min, max: vec2(main.max.x, main.max.y - preview_h) };
        let mut cfg = self.cfg;
        sync_custom_font(&mut self.font, self.debounce.is_pending(), st::custom_ui_font().is_some());
        let (mut tint, mut clarity, mut appearance, mut round, mut font, mut icon, mut accent) = (self.tint, self.clarity, self.appearance, self.round, self.font, self.icon, self.accent);
        let (mut search, mut fill, mut float, mut kbd) = (self.search, self.fill, self.float, self.kbd);
        // the apps to offer: the ones on the dock now, and the ones already chosen
        if let Some(seen) = self.bg.poll_seen() {
            self.seen = seen;
        }
        if !self.shot {
            self.bg.maybe_refresh_seen(std::time::Instant::now(), &self.seen, ctx.waker());
        }
        let mut offer = self.seen.clone();
        for a in &self.apps {
            if !offer.iter().any(|x| &x.0 == a) {
                offer.push((a.clone(), a.trim_end_matches(".exe").to_string()));
            }
        }
        let mut apps = self.apps.clone();
        let page = self.page;
        let mut switched_screen = false;
        if page == 2 && self.screens.picked != 0 {
            self.flush_pending();
            self.pick_screen(0); // Start and the clock are one for all bars
            switched_screen = true;
            cfg = self.cfg;
            (tint, clarity, appearance, round, icon) = (self.tint, self.clarity, self.appearance, self.round, self.icon);
            (search, fill, float, kbd) = (self.search, self.fill, self.float, self.kbd);
        }
        let (mut picked, mut own, mut parts) = (self.screens.picked, self.screens.own, self.screens.parts);
        let bars = &self.screens.bars;
        let main_bar = picked == 0;
        Panel::new("main", content).padding(18.0).show(ctx, |ui| {
            ScrollArea::new().show(ui, |ui| match page {
                0 | 1 if !main_bar && !own => screens::picker(ui, bars, &mut picked, &mut own),
                0 => {
                    screens::picker(ui, bars, &mut picked, &mut own);
                    section(ui, t!("Материал", "Material", ar: "الخامة", zh: "材质", es: "Material", tw: "材質", uk: "Матеріал", de: "Material", pl: "Materiał"), |ui| {
                        ui.spacing = 4.0;
                        SettingsRow::new(t!("Жидкое стекло", "Liquid Glass", zh: "液态玻璃", es: "Vidrio líquido", tw: "液態玻璃", uk: "Рідке скло", ar: "زجاج سائل", de: "Liquid Glass", pl: "Płynne szkło")).icon(Icon::Drop, Color::TEAL).show(ui, |ui| {
                            ui.add(Toggle::new(&mut cfg.liquid));
                        });
                        ui.separator();
                        SettingsRow::new(t!("Тема", "Appearance", zh: "外观", es: "Apariencia", tw: "外觀", uk: "Вигляд", ar: "المظهر", de: "Design", pl: "Motyw")).icon(Icon::Moon, Color::PURPLE).show(ui, |ui| {
                            ui.add(Segmented::new(&mut appearance, &[t!("Светлая", "Light", zh: "浅色", es: "Claro", tw: "淺色", uk: "Світла", ar: "فاتح", de: "Hell", pl: "Jasny"), t!("Тёмная", "Dark", zh: "深色", es: "Oscuro", tw: "深色", uk: "Темна", ar: "داكن", de: "Dunkel", pl: "Ciemny"), t!("Авто", "Auto", zh: "自动", es: "Automático", tw: "自動", uk: "Авто", ar: "تلقائي", de: "Auto", pl: "Auto")]).width(250.0));
                        });
                        ui.separator();
                        SettingsRow::new(t!("Оттенок", "Tint", zh: "着色", es: "Tinte", tw: "色調", uk: "Відтінок", ar: "الصبغة", de: "Färbung", pl: "Odcień")).icon(Icon::Layers, Color::INDIGO).show(ui, |ui| {
                            ui.add(Slider::new(&mut tint, 0.0..=1.0).width(200.0));
                        });
                        ui.separator();
                        SettingsRow::new(t!("Прозрачность", "Clarity", ar: "الوضوح", zh: "清晰度", es: "Claridad", tw: "清晰度", uk: "Прозорість", de: "Klarheit", pl: "Przejrzystość")).icon(Icon::Eye, Color::BLUE).show(ui, |ui| {
                            ui.add(Slider::new(&mut clarity, 0.0..=1.0).width(200.0));
                        });
                        if cfg.liquid {
                            ui.separator();
                            SettingsRow::new(t!("Обновление", "Refresh", zh: "刷新频率", es: "Actualizar", tw: "更新頻率", uk: "Оновлення", ar: "التحديث", de: "Aktualisierung", pl: "Odświeżanie")).icon(Icon::Layers, Color::GREEN).show(ui, |ui| {
                                const EVERY: [u8; 5] = [0, 1, 2, 5, 10];
                                let was = EVERY.iter().rposition(|&s| s <= cfg.look).unwrap_or(0);
                                let mut pick = was;
                                ui.add(Segmented::new(&mut pick, &[t!("Выкл", "Off", ar: "إيقاف", zh: "关闭", es: "Desactivado", tw: "關閉", uk: "Вимк", de: "Aus", pl: "Wył."), t!("1 с", "1 s", ar: "1 ث", zh: "1 秒", es: "1 s", tw: "1 秒", uk: "1 с", de: "1 s", pl: "1 s"), t!("2 с", "2 s", ar: "2 ث", zh: "2 秒", es: "2 s", tw: "2 秒", uk: "2 с", de: "2 s", pl: "2 s"), t!("5 с", "5 s", ar: "5 ث", zh: "5 秒", es: "5 s", tw: "5 秒", uk: "5 с", de: "5 s", pl: "5 s"), t!("10 с", "10 s", ar: "10 ث", zh: "10 秒", es: "10 s", tw: "10 秒", uk: "10 с", de: "10 s", pl: "10 s")]).width(280.0));
                                if pick != was {
                                    cfg.look = EVERY[pick];
                                }
                            });
                            ui.caption(match cfg.look {
                                0 => t!("Стекло обновляет фон только когда окно появляется, исчезает или двигается под доком.", "The glass looks at what is behind it only when a window comes, goes or moves under the dock.", zh: "仅当停靠栏后方有窗口出现、关闭或移动时，才更新玻璃背景。", es: "El vidrio mira lo que hay detrás solo cuando una ventana aparece, desaparece o se mueve bajo el dock.", tw: "僅在視窗於 Dock 下方開啟、關閉或移動時，液態玻璃才會更新背景。", uk: "Скло оновлює тло лише тоді, коли вікно з'являється, зникає або рухається під доком.", ar: "ينظر الزجاج إلى ما خلفه فقط عندما تأتي نافذة أو تذهب أو تتحرك أسفل شريط الإرساء.", de: "Das Glas aktualisiert den Hintergrund nur, wenn ein Fenster unter dem Dock erscheint, verschwindet oder sich dort bewegt.", pl: "Szkło sprawdza, co jest za nim, tylko gdy okno pojawia się, znika lub przesuwa pod dokiem."),
                                1 => t!("Стекло обновляет фон каждую секунду, пока под доком есть окно, плавно переходя к новому кадру. Больше всего нагружает процессор.", "The glass looks at what is behind it every second while a window lies under the dock, and blends each look into the next: it never stands still. Uses the most processor time.", zh: "停靠栏后方有窗口时，每秒刷新背景并平滑过渡。此模式占用的处理器资源最多。", es: "El vidrio mira lo que hay detrás cada segundo mientras una ventana está bajo el dock y funde cada mirada con la siguiente: nunca se queda quieto. Es lo que más tiempo de procesador usa.", tw: "當 Dock 下方有視窗時，液態玻璃每秒都會更新背景並平滑過渡至下一個畫面，始終保持動態。此模式耗用最多處理器資源。", uk: "Скло оновлює тло щосекунди, поки під доком є вікно, плавно переходячи до нового кадру. Найбільше навантажує процесор.", ar: "ينظر الزجاج إلى ما خلفه كل ثانية أثناء وجود نافذة أسفل شريط الإرساء، ويمزج كل نظرة في التالية: فلا يثبت أبدًا. ويستهلك أكبر قدر من وقت المعالج.", de: "Das Glas aktualisiert den Hintergrund jede Sekunde, solange ein Fenster unter dem Dock liegt, und blendet fließend zum nächsten Bild über: Es steht nie still. Verbraucht am meisten Prozessorzeit.", pl: "Szkło co sekundę sprawdza, co jest za nim, gdy pod dokiem leży okno, i płynnie przechodzi do nowego obrazu: nigdy nie stoi w miejscu. Zużywa najwięcej czasu procesora."),
                                _ => t!("Как часто стекло обновляет фон, пока под доком есть окно. Каждый новый кадр плавно проявляется за секунду.", "How often the glass looks at what is behind it while a window lies under the dock. Each new look is blended in over a second.", zh: "停靠栏后方有窗口时，按选定间隔刷新背景。每次刷新会在一秒内平滑过渡。", es: "Cada cuánto mira el vidrio lo que hay detrás mientras una ventana está bajo el dock. Cada nueva mirada se funde durante un segundo.", tw: "當 Dock 下方有視窗時，液態玻璃更新背景的頻率。每次新畫面都會在 1 秒內平滑過渡。", uk: "Як часто скло оновлює фон, доки під доком є вікно. Кожен новий кадр плавно проявляється за секунду.", ar: "كم مرة ينظر الزجاج إلى ما خلفه أثناء وجود نافذة أسفل شريط الإرساء. وتُمزج كل نظرة جديدة تدريجيًا خلال ثانية.", de: "Wie oft das Glas den Hintergrund aktualisiert, während ein Fenster unter dem Dock liegt. Jedes neue Bild wird innerhalb einer Sekunde weich eingeblendet.", pl: "Jak często szkło sprawdza, co jest za nim, gdy pod dokiem leży okno. Każdy nowy obraz pojawia się płynnie w ciągu sekundy."),
                            });
                        }
                    });
                    if !main_bar {
                        return; // the accent and the font are one for all bars
                    }
                    section(ui, t!("Акцент", "Accent", ar: "لون التمييز", zh: "强调色", es: "Énfasis", tw: "強調色", uk: "Акцент", de: "Akzent", pl: "Akcent"), |ui| {
                        ui.horizontal(|ui| swatches(ui, &mut accent));
                    });
                    section(ui, t!("Шрифт", "Font", ar: "الخط", zh: "字体", es: "Fuente", tw: "字型", uk: "Шрифт", de: "Schriftart", pl: "Czcionka"), |ui| {
                        ui.add(Segmented::new(&mut font, &["Inter", "Segoe UI Variable", "Segoe UI", t!("Другой", "Other", ar: "أخرى", zh: "其他", es: "Otros", tw: "其他", uk: "Інший", de: "Sonstige", pl: "Inne")]).fit());
                        if font == 3 {
                            let name = st::custom_ui_font().unwrap_or_default();
                            if name.is_empty() {
                                ui.caption(t!("Выберите шрифт в настройках WinRust (Персонализация → Оформление).", "Choose a custom font in WinRust Settings (Personalization → Appearance).", zh: "请在 WinRust 设置的“个性化 → 外观”中选择自定义字体。", es: "Elija una fuente personalizada en Configuración de WinRust (Personalización → Apariencia).", tw: "請在 WinRust 設定（個人化 → 外觀）中選擇自訂字型。", uk: "Виберіть шрифт у налаштуваннях WinRust (Персоналізація → Оформлення).", ar: "اختر خطًا مخصصًا في إعدادات WinRust (التخصيص → المظهر).", de: "Eigene Schriftart in den WinRust-Einstellungen wählen (Personalisierung → Aussehen).", pl: "Wybierz własną czcionkę w Ustawieniach WinRust (Personalizacja → Wygląd)."));
                            } else {
                                let note = format!("{}: {name}", t!("Выбрано в настройках WinRust", "Selected in WinRust Settings", ar: "محدّد في إعدادات WinRust", zh: "已在 WinRust 设置中选择", es: "Seleccionada en Configuración de WinRust", tw: "已於 WinRust 設定中選取", uk: "Вибрано в налаштуваннях WinRust", de: "In den WinRust-Einstellungen gewählt", pl: "Wybrana w Ustawieniach WinRust"));
                                ui.caption(&note);
                            }
                        } else {
                            ui.caption(t!("Inter: открытый шрифт, наиболее близкий к шрифту macOS.", "Inter is the open font closest to the Mac's own.", ar: "خط Inter هو الخط المفتوح الأقرب إلى خط Mac نفسه.", zh: "Inter 是一款接近 macOS 系统字体的开源字体。", es: "Inter es la fuente abierta más parecida a la del Mac.", tw: "Inter 是最接近 macOS 內建字型的開放字型。", uk: "Inter: відкритий шрифт, найближчий до шрифту macOS.", de: "Inter ist die quelloffene Schrift, die der Schrift von macOS am nächsten kommt.", pl: "Inter to otwarta czcionka najbardziej zbliżona do tej z Maca."));
                        }
                    });
                }
                1 => {
                    screens::picker(ui, bars, &mut picked, &mut own);
                    if !main_bar {
                        screens::parts(ui, &mut parts);
                    }
                    section(ui, t!("Док", "Dock", ar: "شريط الإرساء", zh: "停靠栏", es: "Dock", tw: "Dock", uk: "Док", de: "Dock", pl: "Dok"), |ui| {
                        ui.spacing = 4.0;
                        let mut height = st::nearest_size(&st::DOCK_HEIGHTS, cfg.dock as f32);
                        SettingsRow::new(t!("Размер дока", "Dock size", ar: "حجم شريط الإرساء", zh: "停靠栏大小", es: "Tamaño del dock", tw: "Dock 大小", uk: "Розмір дока", de: "Dockgröße", pl: "Rozmiar doku")).icon(Icon::Window, Color::TEAL).show(ui, |ui| {
                            ui.add(Segmented::new(&mut height, &["XS", "S", "M", "L", "XL"]).width(230.0));
                        });
                        cfg.dock = st::DOCK_HEIGHTS[height.min(4)];
                        ui.separator();
                        SettingsRow::new(t!("Размер значков", "Icon size", ar: "حجم الأيقونة", zh: "图标大小", es: "Tamaño de los iconos", tw: "圖示大小", uk: "Розмір значків", de: "Symbolgröße", pl: "Rozmiar ikon")).icon(Icon::Grid, Color::BLUE).show(ui, |ui| {
                            ui.add(Segmented::new(&mut icon, &["XS", "S", "M", "L", "XL"]).width(230.0));
                        });
                        ui.caption(t!("Часы и значки состояния подстраиваются под высоту дока. У значков остаётся отступ сверху и снизу, поэтому на небольшом доке они меньше.", "The clock and the status symbols follow the dock size. An icon keeps a little air above and below, so a small dock holds a smaller icon.", ar: "تتبع الساعة ورموز الحالة حجم شريط الإرساء. وتحتفظ الأيقونة بقليل من الفراغ فوقها وأسفلها، لذا يحمل شريط الإرساء الصغير أيقونة أصغر.", zh: "时钟和状态图标会随停靠栏高度调整。图标上下会留出空隙，停靠栏较小时图标也会相应缩小。", es: "El reloj y los símbolos de estado siguen el tamaño del dock. Un icono deja un poco de aire arriba y abajo, así que un dock pequeño lleva un icono más pequeño.", tw: "時鐘與狀態符號會隨 Dock 大小調整。圖示上下會保留間距，因此較小的 Dock 會顯示較小的圖示。", uk: "Годинник і значки стану підлаштовуються під висоту дока. У значків залишається відступ зверху й знизу, тому на невеликому доці вони менші.", de: "Uhr und Statussymbole richten sich nach der Dockgröße. Ein Symbol braucht etwas Luft oben und unten, daher hat ein kleines Dock ein kleineres Symbol.", pl: "Zegar i symbole stanu dopasowują się do rozmiaru doku. Ikona zachowuje trochę miejsca u góry i u dołu, więc mały dok mieści mniejszą ikonę."));
                        ui.separator();
                        SettingsRow::new(t!("Скругление", "Roundness", ar: "الاستدارة", zh: "圆角大小", es: "Redondeo", tw: "圓角", uk: "Заокруглення", de: "Rundung", pl: "Zaokrąglenie")).icon(Icon::Window, Color::PURPLE).show(ui, |ui| {
                            ui.add(Slider::new(&mut round, 0.0..=1.0).width(200.0));
                        });
                    });
                    section(ui, t!("Развёрнутые окна", "Maximized apps", zh: "最大化窗口", es: "Aplicaciones maximizadas", tw: "最大化視窗", uk: "Розгорнуті вікна", ar: "التطبيقات المكبّرة", de: "Maximierte Apps", pl: "Zmaksymalizowane okna"), |ui| {
                        ui.spacing = 4.0;
                        ui.add(Segmented::new(&mut fill, &[t!("Над доком", "With the dock below", zh: "停靠栏下方显示", es: "Con el dock debajo", tw: "停留在 Dock 上方", uk: "Над доком", ar: "مع شريط الإرساء أسفله", de: "Mit Dock darunter", pl: "Z dokiem poniżej"), t!("Во весь экран", "Full screen", zh: "全屏显示", es: "Pantalla completa", tw: "全螢幕", uk: "На весь екран", ar: "ملء الشاشة", de: "Vollbild", pl: "Pełny ekran")]).fit());
                        if !main_bar {
                            return; // the apps and the notch are one for all bars
                        }
                        ui.caption(if fill == 1 { t!("Развёрнутые окна занимают весь экран. Выбранные ниже приложения останавливаются над доком.", "Maximized apps take the whole screen. The apps switched on below keep the dock under them instead.", zh: "最大化窗口默认铺满屏幕。下方单独开启的应用会为停靠栏留出空间。", es: "Las aplicaciones maximizadas ocupan toda la pantalla. Las aplicaciones activadas abajo dejan el dock debajo de ellas.", tw: "最大化視窗會佔滿整個螢幕。下方開啟的應用程式則會改為停留在 Dock 上方。", uk: "Розгорнуті вікна займають увесь екран. Вибрані нижче програми зупиняються над доком.", ar: "تشغل التطبيقات المكبّرة الشاشة كلها. أما التطبيقات المفعّلة أدناه فتُبقي شريط الإرساء أسفلها بدلًا من ذلك.", de: "Maximierte Apps nehmen den ganzen Bildschirm ein. Bei den unten aktivierten Apps bleibt das Dock darunter.", pl: "Zmaksymalizowane aplikacje zajmują cały ekran. Aplikacje włączone poniżej zostawiają pod sobą dok.") } else { t!("Развёрнутые окна останавливаются над доком. Выбранные ниже приложения занимают весь экран.", "Maximized apps stop above the dock. The apps switched on below take the whole screen instead.", zh: "最大化窗口默认停在停靠栏上方。下方单独开启的应用会铺满屏幕。", es: "Las aplicaciones maximizadas se detienen encima del dock. Las aplicaciones activadas abajo ocupan toda la pantalla.", tw: "最大化視窗會停留在 Dock 上方。下方開啟的應用程式則會改為佔滿整個螢幕。", uk: "Розгорнуті вікна зупиняються над доком. Вибрані нижче програми займають увесь екран.", ar: "تتوقف التطبيقات المكبّرة فوق شريط الإرساء. أما التطبيقات المفعّلة أدناه فتشغل الشاشة كلها بدلًا من ذلك.", de: "Maximierte Apps enden über dem Dock. Bei den unten aktivierten Apps nehmen sie stattdessen den ganzen Bildschirm ein.", pl: "Zmaksymalizowane aplikacje kończą się nad dokiem. Aplikacje włączone poniżej zajmują cały ekran.") });
                        ui.separator();
                        SettingsRow::new(t!("Док поверх полноэкранного окна", "Dock over a full-screen app", zh: "全屏应用上的停靠栏", es: "Dock sobre una aplicación en pantalla completa", tw: "全螢幕視窗上的 Dock", uk: "Док поверх повноекранного вікна", ar: "شريط الإرساء فوق تطبيق بملء الشاشة", de: "Dock über einer Vollbild-App", pl: "Dok nad aplikacją pełnoekranową")).icon(Icon::Eye, Color::TEAL).show(ui, |ui| {
                            ui.add(Segmented::new(&mut float, &[t!("Выступ", "Notch", zh: "底部收起", es: "Muesca", tw: "底座", uk: "Виступ", ar: "النتوء", de: "Notch", pl: "Wcięcie"), t!("Скрыт", "Hides", zh: "自动隐藏", es: "Se oculta", tw: "隱藏", uk: "Приховано", ar: "يختفي", de: "Ausblenden", pl: "Ukryty"), t!("Поверх", "Stays", zh: "始终显示", es: "Se queda", tw: "保持顯示", uk: "Поверх", ar: "يبقى", de: "Bleibt", pl: "Na wierzchu")]).width(280.0));
                        });
                        ui.caption(match float {
                            0 => t!("Док сворачивается в компактный выступ у нижнего края с запущенными приложениями и часами. Наведите на него, чтобы поднять док.", "The dock folds into a small notch on the bottom edge with the running apps and the clock. It stands up when you point at it.", ar: "ينطوي شريط الإرساء إلى نتوء صغير عند الحافة السفلية يضم التطبيقات قيد التشغيل والساعة. ويظهر عند الإشارة إليه.", zh: "停靠栏收至屏幕底边，保留正在运行的应用和时钟。将鼠标移到上面即可展开。", es: "El dock se pliega en una pequeña muesca en el borde inferior con las aplicaciones abiertas y el reloj. Se levanta al apuntarlo.", tw: "Dock 會收合為螢幕底部的精簡底座，顯示執行中的應用程式與時鐘。將滑鼠游標移至 Dock 上即可展開。", uk: "Док згортається в компактний виступ біля нижнього краю із запущеними програмами та годинником. Наведіть на нього, щоб підняти док.", de: "Das Dock zieht sich am unteren Rand zu einer kleinen Notch mit den laufenden Apps und der Uhr zusammen. Es klappt hoch, wenn Sie darauf zeigen.", pl: "Dok zwija się do małego wcięcia przy dolnej krawędzi z uruchomionymi aplikacjami i zegarem. Rozwija się po wskazaniu go myszą."),
                            1 => t!("Док полностью скрывается, пока курсор не коснётся нижнего края экрана.", "The dock hides completely until the pointer reaches the bottom edge of the screen.", ar: "يختفي شريط الإرساء تمامًا حتى يصل المؤشر إلى الحافة السفلية للشاشة.", zh: "停靠栏完全隐藏，将鼠标移至屏幕底边时显示。", es: "El dock se oculta por completo hasta que el puntero llega al borde inferior de la pantalla.", tw: "Dock 會完全隱藏，直到滑鼠游標移至螢幕底部邊緣才會顯示。", uk: "Док повністю ховається, доки курсор не торкнеться нижнього краю екрана.", de: "Das Dock ist vollständig ausgeblendet, bis der Zeiger die Unterkante des Bildschirms erreicht.", pl: "Dok ukrywa się całkowicie, dopóki wskaźnik nie dotknie dolnej krawędzi ekranu."),
                            _ => t!("Док остаётся видимым поверх полноэкранных приложений.", "The dock stays visible over full-screen apps.", ar: "يبقى شريط الإرساء ظاهرًا فوق التطبيقات بملء الشاشة.", zh: "停靠栏始终显示在全屏应用上方。", es: "El dock permanece visible sobre las aplicaciones en pantalla completa.", tw: "Dock 會持續顯示於全螢幕應用程式上方。", uk: "Док залишається видимим поверх повноекранних програм.", de: "Das Dock bleibt über Vollbild-Apps sichtbar.", pl: "Dok pozostaje widoczny nad aplikacjami pełnoekranowymi."),
                        });
                        for (exe, name) in &offer {
                            ui.separator();
                            let mut on = apps.contains(exe);
                            let display_name = match exe.as_str() {
                                "explorer.exe" => t!("Проводник", "File Explorer", zh: "文件资源管理器", es: "Explorador de archivos", tw: "檔案總管", uk: "Провідник", ar: "مستكشف الملفات", de: "Datei-Explorer", pl: "Eksplorator plików"),
                                "chrome.exe" => t!("Google Chrome", "Google Chrome", zh: "Google Chrome", es: "Google Chrome", tw: "Google Chrome", uk: "Google Chrome", ar: "Google Chrome", de: "Google Chrome", pl: "Google Chrome"),
                                "msedge.exe" => t!("Microsoft Edge", "Microsoft Edge", zh: "Microsoft Edge", es: "Microsoft Edge", tw: "Microsoft Edge", uk: "Microsoft Edge", ar: "Microsoft Edge", de: "Microsoft Edge", pl: "Microsoft Edge"),
                                "notepad.exe" => t!("Блокнот", "Notepad", zh: "记事本", es: "Bloc de notas", tw: "記事本", uk: "Блокнот", ar: "المفكرة", de: "Editor", pl: "Notatnik"),
                                _ => name.as_str(),
                            };
                            SettingsRow::new(display_name).icon(Icon::Window, if on { Color::BLUE } else { Color::gray(0.45) }).show(ui, |ui| {
                                ui.add(Toggle::new(&mut on));
                            });
                            if on != apps.contains(exe) {
                                if on { apps.push(exe.clone()) } else { apps.retain(|a| a != exe) }
                            }
                        }
                    });
                    section(ui, t!("На доке", "On the dock", ar: "على شريط الإرساء", zh: "停靠栏内容", es: "En el dock", tw: "Dock 項目", uk: "На доці", de: "Auf dem Dock", pl: "W doku"), |ui| {
                        ui.spacing = 4.0;
                        SettingsRow::new(t!("Поиск", "Search", ar: "البحث", zh: "搜索", es: "Buscar", tw: "搜尋", uk: "Пошук", de: "Suchen", pl: "Szukaj")).icon(Icon::Search, Color::ORANGE).show(ui, |ui| {
                            ui.add(Segmented::new(&mut search, &[t!("Выкл", "Off", ar: "إيقاف", zh: "关闭", es: "Desactivado", tw: "關閉", uk: "Вимк", de: "Aus", pl: "Wył."), t!("Значок", "Icon", ar: "الأيقونة", zh: "图标", es: "Icono", tw: "圖示", uk: "Значок", de: "Symbol", pl: "Ikona"), t!("Поле", "Pill", ar: "كبسولة", zh: "搜索框", es: "Píldora", tw: "搜尋列", uk: "Поле", de: "Suchfeld", pl: "Pole")]).width(240.0));
                        });
                        ui.separator();
                        SettingsRow::new(t!("Представление задач и рабочие столы", "Task View and desktops", zh: "任务视图与虚拟桌面", es: "Vista de tareas y escritorios", tw: "工作檢視與虛擬桌面", uk: "Подання завдань і робочі столи", ar: "عرض المهام وأسطح المكتب", de: "Aufgabenansicht und Desktops", pl: "Widok zadań i pulpity")).icon(Icon::Layers, Color::INDIGO).show(ui, |ui| {
                            ui.add(Toggle::new(&mut cfg.taskview));
                        });
                        ui.separator();
                        SettingsRow::new(t!("Уведомления", "Notifications", ar: "الإشعارات", zh: "通知", es: "Notificaciones", tw: "通知", uk: "Сповіщення", de: "Benachrichtigungen", pl: "Powiadomienia")).icon(Icon::Bell, Color::RED).show(ui, |ui| {
                            ui.add(Toggle::new(&mut cfg.bell));
                        });
                        ui.separator();
                        SettingsRow::new(t!("Индикаторы запущенных приложений", "Show running apps", zh: "显示运行中的应用指示点", es: "Mostrar aplicaciones abiertas", tw: "顯示執行中的應用程式指示點", uk: "Індикатори запущених програм", ar: "إظهار التطبيقات قيد التشغيل", de: "Laufende Apps anzeigen", pl: "Wskaźniki uruchomionych aplikacji")).icon(Icon::Flash, Color::GREEN).show(ui, |ui| {
                            ui.add(Toggle::new(&mut cfg.dots));
                        });
                    });
                }
                _ => {
                    section(ui, t!("Пуск", "Start", ar: "ابدأ", zh: "开始菜单", es: "Iniciar", tw: "開始", uk: "Пуск", de: "Start", pl: "Start"), |ui| {
                        ui.spacing = 4.0;
                        SettingsRow::new(t!("Быстрый доступ", "Quick access", ar: "الوصول السريع", zh: "快速访问", es: "Acceso rápido", tw: "快速存取", uk: "Швидкий доступ", de: "Schnellzugriff", pl: "Szybki dostęp")).icon(Icon::Star, Color::YELLOW).show(ui, |ui| {
                            ui.add(Toggle::new(&mut cfg.favorites));
                        });
                        if cfg.favorites {
                            SettingsRow::new(t!("Строки", "Rows", ar: "الصفوف", zh: "显示行数", es: "Filas", tw: "列數", uk: "Рядки", de: "Zeilen", pl: "Wiersze")).show(ui, |ui| {
                                let mut rows = (cfg.rows as usize).clamp(1, 4) - 1;
                                ui.add(Segmented::new(&mut rows, &["1", "2", "3", "4"]).width(200.0));
                                cfg.rows = rows as u8 + 1;
                            });
                            SettingsRow::new(t!("Заполнять часто открываемыми приложениями", "Fill up with the apps you open most", ar: "املأه بالتطبيقات التي تفتحها أكثر", zh: "用常用应用补满空位", es: "Rellenar con las aplicaciones que más abre", tw: "以最常使用的應用程式填滿", uk: "Заповнювати часто відкриваними програмами", de: "Mit den am häufigsten geöffneten Apps auffüllen", pl: "Uzupełniaj najczęściej otwieranymi aplikacjami")).show(ui, |ui| {
                                ui.add(Toggle::new(&mut cfg.mostused));
                            });
                        }
                        ui.caption(if cfg.mostused {
                            t!("По шесть приложений в строке: закреплённые в Пуске, затем часто открываемые. Если закреплено больше, добавляется строка. Правый клик по плитке закрепляет или открепляет её.", "Six apps a row: the ones pinned to Start, then the ones you open most. More pins than the rows hold add a row. Right-click a tile to pin it or take it off.", zh: "每行显示六个应用，先显示固定到开始菜单的应用，再显示常用应用。固定项超出时会自动增加行数。右击图标即可固定或取消固定。", es: "Seis aplicaciones por fila: las ancladas a Inicio y luego las que más abre. Más ancladas de las que caben en las filas añaden una fila. Haga clic derecho en un mosaico para anclarlo o quitarlo.", tw: "每列顯示六個應用程式：先顯示釘選至「開始」的項目，再顯示最常使用的項目。若釘選數量超過列數上限會自動增加一列。在磚塊上按右鍵可釘選或取消釘選。", uk: "По шість програм у рядку: закріплені в Пуску, а потім ті, що відкриваються найчастіше. Якщо закріплено більше, додається рядок. Правий клік по плитці закріплює або відкріплює її.", ar: "ستة تطبيقات في الصف: المثبّتة في قائمة ابدأ، ثم التي تفتحها أكثر. وإذا زادت المثبّتات عما تتسع له الصفوف أُضيف صف. انقر بزر الماوس الأيمن على مربع لتثبيته أو إزالته.", de: "Sechs Apps pro Zeile: die an Start angehefteten, dann die am häufigsten geöffneten. Sind mehr Apps angeheftet, als in die Zeilen passen, wird eine Zeile hinzugefügt. Rechtsklick auf eine Kachel heftet sie an oder löst sie.", pl: "Sześć aplikacji w wierszu: najpierw przypięte do menu Start, potem najczęściej otwierane. Gdy przypiętych jest więcej, niż mieszczą wiersze, dochodzi kolejny wiersz. Kliknij kafelek prawym przyciskiem, aby go przypiąć lub usunąć.")
                        } else {
                            t!("По шесть приложений в строке: только закреплённые в Пуске. Если закреплено больше, добавляется строка. Правый клик по приложению в списке закрепляет его.", "Six apps a row: only the ones pinned to Start. More pins than the rows hold add a row. Right-click an app in the list to pin it.", zh: "每行显示六个应用，仅显示固定到开始菜单的应用。固定项超出时会自动增加行数。右击列表中的应用即可固定。", es: "Seis aplicaciones por fila: solo las ancladas a Inicio. Más ancladas de las que caben en las filas añaden una fila. Haga clic derecho en una aplicación de la lista para anclarla.", tw: "每列顯示六個應用程式：僅顯示釘選至「開始」的項目。若釘選數量超過列數上限會自動增加一列。在清單中的應用程式按右鍵即可釘選。", uk: "По шість програм у рядку: лише закріплені в Пуску. Якщо закріплено більше, додається рядок. Правий клік по програмі у списку закріплює її.", ar: "ستة تطبيقات في الصف: المثبّتة في قائمة ابدأ فقط. وإذا زادت المثبّتات عما تتسع له الصفوف أُضيف صف. انقر بزر الماوس الأيمن على تطبيق في القائمة لتثبيته.", de: "Sechs Apps pro Zeile: nur die an Start angehefteten. Sind mehr Apps angeheftet, als in die Zeilen passen, wird eine Zeile hinzugefügt. Rechtsklick auf eine App in der Liste heftet sie an.", pl: "Sześć aplikacji w wierszu: tylko przypięte do menu Start. Gdy przypiętych jest więcej, niż mieszczą wiersze, dochodzi kolejny wiersz. Kliknij aplikację na liście prawym przyciskiem, aby ją przypiąć.")
                        });
                        ui.separator();
                        SettingsRow::new(t!("Кнопка экранной клавиатуры", "On-screen keyboard button", ja: "スクリーンキーボードボタン", pt: "Botão de teclado virtual", zh: "屏幕键盘按钮", cs: "Tlačítko klávesnice na obrazovce", es: "Botón de teclado en pantalla", de: "Bildschirmtastatur-Taste", fr: "Bouton du clavier visuel", tr: "Ekran klavyesi düğmesi", tw: "螢幕小鍵盤按鈕", ko: "화상 키보드 버튼", uk: "Кнопка екранної клавіатури", ar: "زر لوحة المفاتيح على الشاشة", pl: "Przycisk klawiatury ekranowej")).icon(Icon::Search, Color::TEAL).show(ui, |ui| {
                            ui.add(Segmented::new(&mut kbd, &[t!("Авто", "Auto", ja: "自動", pt: "Automático", zh: "自动", cs: "Automaticky", es: "Automático", de: "Auto", fr: "Auto", tr: "Otomatik", tw: "自動", ko: "자동", uk: "Авто", ar: "تلقائي", pl: "Auto"), t!("Всегда", "Always", ja: "常に表示", pt: "Sempre", zh: "始终显示", cs: "Vždy", es: "Siempre", de: "Immer", fr: "Toujours", tr: "Her zaman", tw: "一律顯示", ko: "항상", uk: "Завжди", ar: "دائمًا", pl: "Zawsze"), t!("Никогда", "Never", ja: "表示しない", pt: "Nunca", zh: "从不显示", cs: "Nikdy", es: "Nunca", de: "Nie", fr: "Jamais", tr: "Asla", tw: "永不顯示", ko: "안 함", uk: "Ніколи", ar: "أبدًا", pl: "Nigdy")]).width(240.0));
                        });
                    });
                    section(ui, t!("Список приложений", "App list", ar: "قائمة التطبيقات", zh: "应用列表", es: "Lista de aplicaciones", tw: "應用程式清單", uk: "Список програм", de: "App-Liste", pl: "Lista aplikacji"), |ui| {
                        ui.spacing = 4.0;
                        SettingsRow::new(t!("Недавние приложения сверху", "Recent apps first", zh: "最近使用的应用优先", es: "Aplicaciones recientes primero", tw: "優先顯示最近使用的應用程式", uk: "Нещодавні програми згори", ar: "التطبيقات الحديثة أولًا", de: "Zuletzt genutzte Apps zuerst", pl: "Najpierw ostatnie aplikacje")).icon(Icon::Layers, Color::BLUE).show(ui, |ui| {
                            let mut pick = match cfg.recent { 0 => 0, 1..=4 => 1, 5..=6 => 2, _ => 3 };
                            ui.add(Segmented::new(&mut pick, &[t!("Выкл", "Off", ar: "إيقاف", zh: "关闭", es: "Desactivado", tw: "關閉", uk: "Вимк", de: "Aus", pl: "Wył."), "4", "6", "8"]).width(200.0));
                            cfg.recent = [0, 4, 6, 8][pick];
                        });
                        ui.caption(if cfg.recent == 0 { t!("Список идёт по алфавиту.", "The list runs from A to Z.", zh: "应用列表按字母顺序排列。", es: "La lista va de la A a la Z.", tw: "清單會依字母順序排列。", uk: "Список іде за абеткою.", ar: "تمتد القائمة من A إلى Z.", de: "Die Liste läuft von A bis Z.", pl: "Lista jest ułożona od A do Z.") } else { t!("Сначала идут недавно установленные приложения (пока вы их не откроете), затем последние открытые. Остальные по алфавиту.", "Apps you just installed lead the list until you open them, then the ones you used last. The rest follows from A to Z.", zh: "尚未打开过的新安装应用排在最前，其次是最近使用的应用，其余应用按字母顺序排列。", es: "Las aplicaciones recién instaladas encabezan la lista hasta que las abre; luego, las usadas por última vez. El resto sigue de la A a la Z.", tw: "剛安裝的應用程式會排在最前面（直到開啟為止），其次是最近使用的項目，其餘則依字母順序排列。", uk: "Спочатку йдуть нещодавно встановлені програми (поки ви їх не відкриєте), далі — останні відкриті. Решта — за абеткою.", ar: "التطبيقات التي ثبّتّها للتو تتصدّر القائمة حتى تفتحها، ثم التي استخدمتها أخيرًا. ويلي الباقي من A إلى Z.", de: "Kürzlich installierte Apps stehen oben in der Liste, bis Sie sie öffnen, danach die zuletzt genutzten. Der Rest folgt von A bis Z.", pl: "Świeżo zainstalowane aplikacje są na początku listy, dopóki ich nie otworzysz, potem ostatnio używane. Reszta jest ułożona od A do Z.") });
                        ui.separator();
                        SettingsRow::new(t!("Магазин модов", "Mod store", ar: "متجر الإضافات", zh: "模组商店", es: "Tienda de mods", tw: "模組商店", uk: "Магазин модів", de: "Mod-Store", pl: "Sklep z modami")).icon(Icon::Download, Color::PURPLE).show(ui, |ui| {
                            ui.add(Toggle::new(&mut cfg.store));
                        });
                        ui.caption(t!("Строка магазина модов WinRust вверху меню Пуск. Требует поиск WinRust.", "A row for WinRust's mod store at the top of Start. It needs WinRust's search.", ar: "صف لمتجر إضافات WinRust أعلى ابدأ. يحتاج إلى بحث WinRust.", zh: "在开始菜单顶部显示一行 WinRust 模组商店入口。需要安装 WinRust 搜索。", es: "Una fila para la tienda de mods de WinRust en la parte superior de Inicio. Necesita la búsqueda de WinRust.", tw: "在「開始」頂端顯示 WinRust 模組商店列。需搭配 WinRust 搜尋使用。", uk: "Рядок крамниці модів WinRust угорі меню «Пуск». Потребує пошуку WinRust.", de: "Eine Zeile für den Mod-Store von WinRust oben in Start. Er benötigt die WinRust-Suche.", pl: "Wiersz sklepu z modami WinRust na górze menu Start. Wymaga wyszukiwarki WinRust."));
                    });
                    section(ui, t!("Боковой список", "Side list", ar: "القائمة الجانبية", zh: "侧边栏", es: "Lista lateral", tw: "側邊清單", uk: "Бічний список", de: "Seitenliste", pl: "Lista boczna"), |ui| {
                        ui.spacing = 4.0;
                        SettingsRow::new(t!("Папки и инструменты рядом со списком", "Places and tools beside the list", zh: "在列表旁显示常用位置和工具", es: "Lugares y herramientas junto a la lista", tw: "清單旁的資料夾與工具", uk: "Теки й інструменти поруч зі списком", ar: "الأماكن والأدوات بجانب القائمة", de: "Orte und Werkzeuge neben der Liste", pl: "Miejsca i narzędzia obok listy")).icon(Icon::Folder, Color::TEAL).show(ui, |ui| {
                            let mut on = cfg.links != 0;
                            ui.add(Toggle::new(&mut on));
                            if on != (cfg.links != 0) {
                                cfg.links = if on { st::START_LINKS_DEFAULT } else { 0 };
                            }
                        });
                        if cfg.links != 0 {
                            let half = st::START_LINKS.len().div_ceil(2);
                            let mut links = cfg.links;
                            ui.grid(2, 16.0, |ui, col| {
                                for (i, link) in st::START_LINKS.iter().enumerate().filter(|(i, _)| (*i >= half) == (col == 1)) {
                                    let mut on = links & (1 << i) != 0;
                                    ui.checkbox(&mut on, winrust_common::tables::extra(link.2, t!(link.1, link.2, ja: link.3, pt: link.4, zh: link.5)));
                                    links = links & !(1 << i) | (on as u32) << i;
                                }
                            });
                            cfg.links = links;
                            ui.caption(t!("Показываются в этом порядке. В Пуске помещается десять пунктов. Во время ввода их заменяют результаты поиска.", "Shown in this order. Start has room for ten. Search results take their place while you type.", zh: "按此顺序显示。开始菜单最多容纳十项。输入时，这些项目会被搜索结果替代。", es: "Se muestran en este orden. Inicio tiene sitio para diez. Los resultados de búsqueda ocupan su lugar mientras escribe.", tw: "依此順序顯示。「開始」最多可容納十個項目，輸入時會由搜尋結果取代。", uk: "Показуються в цьому порядку. У Пуску вміщується десять пунктів. Під час введення їх замінюють результати пошуку.", ar: "تُعرض بهذا الترتيب. تتسع قائمة ابدأ لعشرة. وتحل نتائج البحث محلها أثناء الكتابة.", de: "In dieser Reihenfolge angezeigt. In Start ist Platz für zehn. Bei der Eingabe nehmen Suchergebnisse ihren Platz ein.", pl: "Wyświetlane w tej kolejności. W menu Start mieści się dziesięć. Podczas pisania zastępują je wyniki wyszukiwania."));
                        }
                    });
                    section(ui, t!("Часы", "Clock", ar: "الساعة", zh: "时钟", es: "Reloj", tw: "時鐘", uk: "Годинник", de: "Uhr", pl: "Zegar"), |ui| {
                        ui.spacing = 4.0;
                        SettingsRow::new(t!("Показывать секунды", "Show seconds", ar: "إظهار الثواني", zh: "显示秒数", es: "Mostrar segundos", tw: "顯示秒數", uk: "Показувати секунди", de: "Sekunden anzeigen", pl: "Pokaż sekundy")).icon(Icon::Calendar, Color::RED).show(ui, |ui| {
                            ui.add(Toggle::new(&mut cfg.seconds));
                        });
                    });
                }
            });
        });
        (self.screens.picked, self.screens.own, self.screens.parts) = (picked, own, parts);
        self.cfg = cfg;
        (self.tint, self.clarity, self.appearance, self.round, self.font, self.icon, self.accent) = (tint, clarity, appearance, round, font, icon, accent);
        (self.search, self.fill, self.float, self.kbd) = (search, fill, float, kbd);
        if apps != self.apps {
            st::set_dock_apps(&apps);
            self.apps = apps;
        }

        let area = Rect { min: vec2(main.min.x, main.max.y - preview_h), max: main.max };
        self.preview(ctx, area);
        switched_screen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_font_change_is_not_overwritten_before_debounce_flushes() {
        let mut font = 0; // user just picked Inter while ui-font.txt is still on disk
        sync_custom_font(&mut font, true, true);
        assert_eq!(font, 0);

        // Once no save is pending, an externally set custom font is reflected.
        sync_custom_font(&mut font, false, true);
        assert_eq!(font, 3);

        // Without ui-font.txt, the selected preset stays untouched.
        font = 1;
        sync_custom_font(&mut font, false, false);
        assert_eq!(font, 1);
    }
}
