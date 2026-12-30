//! Bar settings rows for simultaneous extra panels on other edges of the main bar's monitor (#4243).

use super::*;
use crate::panels::{self, MAX_EXTRA_PANELS, Panel};
use crate::workarea::Edge;

fn edge_to_side(edge: Edge) -> i18n::style::Side {
    match edge {
        Edge::Bottom => i18n::style::Side::Bottom,
        Edge::Top => i18n::style::Side::Top,
        Edge::Left => i18n::style::Side::Left,
        Edge::Right => i18n::style::Side::Right,
    }
}

fn update_panel(idx: usize, edit: impl FnOnce(&mut Panel)) {
    let mut list = panels::list();
    if let Some(p) = list.get_mut(idx) {
        edit(p);
        panels::save(&list);
        unsafe {
            second::invalidate();
            relook(true);
        }
    }
}

pub(super) unsafe fn rows() -> Vec<Row> {
    let mut out = vec![
        head(t!(
            "Дополнительные панели",
            "Extra panels",
            ar: "لوحات إضافية",
            ja: "追加パネル",
            pt: "Painéis extras",
            zh: "额外面板",
            cs: "Další panely",
            es: "Paneles adicionales",
            de: "Zusätzliche Leisten",
            fr: "Panneaux supplémentaires",
            tr: "Ek paneller",
            tw: "額外面板",
            ko: "추가 패널",
            uk: "Додаткові панелі",
            pl: "Dodatkowe panele"
        )),
        Row::new(
            t!(
                "Дополнительные панели на других краях этого монитора со своими модулями.",
                "Additional panels on other edges of this monitor, each with its own modules.",
                ar: "لوحات إضافية على حواف أخرى من هذه الشاشة، لكل منها وحداتها الخاصة.",
                ja: "同じモニターの別の端に表示する追加パネルです。モジュールを個別に選べます。",
                pt: "Painéis extras em outras bordas deste monitor, cada um com seus módulos.",
                zh: "在同一显示器的其他边缘显示额外面板，可分别配置模块。",
                cs: "Další panely na jiných okrajích tohoto monitoru s vlastními moduly.",
                es: "Paneles adicionales en otros bordes de este monitor, cada uno con sus módulos.",
                de: "Zusätzliche Leisten an anderen Rändern dieses Monitors mit eigenen Modulen.",
                fr: "Panneaux supplémentaires sur d'autres bords de cet écran, avec leurs propres modules.",
                tr: "Bu ekranın diğer kenarlarında kendi modüllerine sahip ek paneller.",
                tw: "在同一顯示器的其他邊緣顯示額外面板，可分別設定模組。",
                ko: "같은 모니터의 다른 가장자리에 표시할 추가 패널입니다. 모듈을 따로 설정할 수 있습니다.",
                uk: "Додаткові панелі на інших краях цього монітора зі своїми модулями.",
                pl: "Dodatkowe panele na innych krawędziach tego monitora z własnymi modułami."
            ),
            Kind::Note,
            |_| {},
        ),
    ];

    let list = panels::list();
    let main_edge = second::current_edge();
    let edge_opts: Vec<(Edge, String)> = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom]
        .into_iter()
        .map(|e| (e, side_name(edge_to_side(e)).to_string()))
        .collect();

    for (idx, panel) in list.iter().copied().enumerate() {
        let num = idx + 1;
        let edge_label = tf!(
            "Панель {} · край",
            "Panel {} edge",
            ar: "حافة اللوحة {}",
            ja: "パネル {} の位置",
            pt: "Borda do painel {}",
            zh: "面板 {} 边缘",
            cs: "Okraj panelu {}",
            es: "Borde del panel {}",
            de: "Rand von Leiste {}",
            fr: "Bord du panneau {}",
            tr: "Panel {} kenarı",
            tw: "面板 {} 邊緣",
            ko: "패널 {} 위치",
            uk: "Панель {} · край",
            pl: "Krawędź panelu {}",
            num
        );
        let edge_row = choice(&edge_label, &edge_opts, panel.edge, move |new_edge| {
            let mut cur = panels::list();
            if cur.iter().enumerate().any(|(i, p)| i != idx && p.edge == new_edge) {
                return;
            }
            if let Some(p) = cur.get_mut(idx) {
                p.edge = new_edge;
                panels::save(&cur);
                unsafe {
                    second::invalidate();
                    relook(true);
                }
            }
        });
        out.push(edge_row);
        if panel.edge == main_edge {
            out.push(Row::new(
                t!(
                    "Совпадает с основной панелью: выберите другой край",
                    "Matches the main bar: pick another edge",
                    ar: "يطابق الشريط الرئيسي: اختر حافة أخرى",
                    ja: "メインバーと同じ端です。別の端を選んでください",
                    pt: "Igual à barra principal: escolha outra borda",
                    zh: "与主任务栏重叠：请选择其他边缘",
                    cs: "Shoduje se s hlavním panelem: vyberte jiný okraj",
                    es: "Coincide con la barra principal: elige otro borde",
                    de: "Gleich wie die Hauptleiste: anderen Rand wählen",
                    fr: "Identique à la barre principale : choisissez un autre bord",
                    tr: "Ana çubukla aynı: başka bir kenar seçin",
                    tw: "與主工作列重疊：請選擇其他邊緣",
                    ko: "기본 표시줄과 같은 위치입니다. 다른 가장자리를 선택하세요",
                    uk: "Збігається з основною панеллю: оберіть інший край",
                    pl: "Pokrywa się z głównym paskiem: wybierz inną krawędź"
                ),
                Kind::Note,
                |_| {},
            ));
        }

        let enabled_label = tf!(
            "Панель {} включена",
            "Panel {} enabled",
            ar: "تفعيل اللوحة {}",
            ja: "パネル {} を有効にする",
            pt: "Painel {} ativado",
            zh: "启用面板 {}",
            cs: "Panel {} zapnutý",
            es: "Panel {} activado",
            de: "Leiste {} aktiv",
            fr: "Panneau {} activé",
            tr: "Panel {} etkin",
            tw: "啟用面板 {}",
            ko: "패널 {} 사용",
            uk: "Панель {} увімкнена",
            pl: "Panel {} włączony",
            num
        );
        out.push(toggle(enabled_label, panel.enabled, move || update_panel(idx, |p| p.enabled = !p.enabled)));

        if panel.enabled {
            let m = panel.modules;
            let prefix = tf!(
                "Панель {}",
                "Panel {}",
                ar: "اللوحة {}",
                ja: "パネル {}",
                pt: "Painel {}",
                zh: "面板 {}",
                cs: "Panel {}",
                es: "Panel {}",
                de: "Leiste {}",
                fr: "Panneau {}",
                tr: "Panel {}",
                tw: "面板 {}",
                ko: "패널 {}",
                uk: "Панель {}",
                pl: "Panel {}",
                num
            );
            let mod_label = |name: &str| format!("{prefix} · {name}");
            out.push(toggle(mod_label(t!("Кнопка «Пуск»", "Start button", ar: "زر ابدأ", ja: "スタート ボタン", pt: "Botão Iniciar", zh: "开始按钮", cs: "Tlačítko Start", es: "Botón Inicio", de: "Start-Schaltfläche", fr: "Bouton Démarrer", tr: "Başlat düğmesi", tw: "「開始」按鈕", ko: "시작 단추", uk: "Кнопка «Пуск»", pl: "Przycisk Start")), m.start, move || update_panel(idx, |p| p.modules.start = !p.modules.start)));
            out.push(toggle(mod_label(t!("Закреплённые приложения", "Pinned apps", ar: "التطبيقات المثبّتة", ja: "ピン留めアプリ", pt: "Aplicativos fixados", zh: "固定应用", cs: "Připnuté aplikace", es: "Aplicaciones ancladas", de: "Angeheftete Apps", fr: "Applications épinglées", tr: "Sabitlenmiş uygulamalar", tw: "釘選應用程式", ko: "고정된 앱", uk: "Закріплені програми", pl: "Przypięte aplikacje")), m.pins, move || update_panel(idx, |p| p.modules.pins = !p.modules.pins)));
            out.push(toggle(mod_label(t!("Открытые окна", "Open windows", ar: "النوافذ المفتوحة", ja: "開いているウィンドウ", pt: "Janelas abertas", zh: "打开的窗口", cs: "Otevřená okna", es: "Ventanas abiertas", de: "Geöffnete Fenster", fr: "Fenêtres ouvertes", tr: "Açık pencereler", tw: "開啟的視窗", ko: "열린 창", uk: "Відкриті вікна", pl: "Otwarte okna")), m.windows, move || update_panel(idx, |p| p.modules.windows = !p.modules.windows)));
            out.push(toggle(mod_label(t!("Поиск", "Search", ar: "البحث", ja: "検索", pt: "Pesquisar", zh: "搜索", cs: "Hledat", es: "Buscar", de: "Suche", fr: "Rechercher", tr: "Ara", tw: "搜尋", ko: "검색", uk: "Пошук", pl: "Wyszukiwanie")), m.search, move || update_panel(idx, |p| p.modules.search = !p.modules.search)));
            out.push(toggle(mod_label(t!("Трей и системные значки", "Tray and system icons", ar: "علبة النظام والأيقونات", ja: "トレイとシステムアイコン", pt: "Bandeja e ícones do sistema", zh: "托盘与系统图标", cs: "Oznamovací oblast a ikony systému", es: "Bandeja e iconos del sistema", de: "Infobereich und Systemsymbole", fr: "Zone de notification et icônes système", tr: "Tepsi ve sistem simgeleri", tw: "系統匣與系統圖示", ko: "트레이 및 시스템 아이콘", uk: "Трей і системні значки", pl: "Zasobnik i ikony systemowe")), m.tray, move || update_panel(idx, |p| p.modules.tray = !p.modules.tray)));
            out.push(toggle(mod_label(t!("Часы", "Clock", ar: "الساعة", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계", uk: "Годинник", pl: "Zegar")), m.clock, move || update_panel(idx, |p| p.modules.clock = !p.modules.clock)));
            if !panel.edge.is_vert() {
                out.push(toggle(mod_label(t!("Виджеты", "Widgets", ar: "الأدوات المصغّرة", ja: "ウィジェット", pt: "Widgets", zh: "小组件", cs: "Widgety", es: "Widgets", de: "Widgets", fr: "Widgets", tr: "Araçlar", tw: "小工具", ko: "위젯", uk: "Віджети", pl: "Widżety")), m.widgets, move || update_panel(idx, |p| p.modules.widgets = !p.modules.widgets)));
            }
        }

        let remove_label = tf!(
            "Удалить панель {}",
            "Remove panel {}",
            ar: "إزالة اللوحة {}",
            ja: "パネル {} を削除",
            pt: "Remover painel {}",
            zh: "移除面板 {}",
            cs: "Odebrat panel {}",
            es: "Eliminar panel {}",
            de: "Leiste {} entfernen",
            fr: "Supprimer le panneau {}",
            tr: "Panel {} kaldır",
            tw: "移除面板 {}",
            ko: "패널 {} 제거",
            uk: "Видалити панель {}",
            pl: "Usuń panel {}",
            num
        );
        out.push(Row::new(remove_label, Kind::Danger, move |_| {
            let mut cur = panels::list();
            if idx < cur.len() {
                cur.remove(idx);
                panels::save(&cur);
                unsafe {
                    second::invalidate();
                    relook(true);
                }
            }
        }));
    }

    if list.len() < MAX_EXTRA_PANELS && panels::next_free_edge(&list, main_edge).is_some() {
        out.push(Row::new(
            t!(
                "Добавить дополнительную панель",
                "Add extra panel",
                ar: "إضافة لوحة إضافية",
                ja: "追加パネルを増やす",
                pt: "Adicionar painel extra",
                zh: "添加额外面板",
                cs: "Přidat další panel",
                es: "Añadir panel adicional",
                de: "Zusätzliche Leiste hinzufügen",
                fr: "Ajouter un panneau supplémentaire",
                tr: "Ek panel ekle",
                tw: "新增額外面板",
                ko: "추가 패널 만들기",
                uk: "Додати додаткову панель",
                pl: "Dodaj dodatkowy panel"
            ),
            Kind::Action,
            move |_| {
                let mut cur = panels::list();
                if let Some(edge) = panels::next_free_edge(&cur, second::current_edge()) {
                    cur.push(Panel::new(edge));
                    panels::save(&cur);
                    unsafe {
                        second::invalidate();
                        relook(true);
                    }
                }
            },
        ));
    }
    out
}
