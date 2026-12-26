//! rust-explorer: the views of a folder window, named as in Explorer: extra large, large, medium and small icons, details.

use super::*;

/// The picture of "Small icons": a 16 px icon with the name beside it, no thumbnail.
pub(super) const SMALL: i32 = 16;
/// Menu ids: `FIRST + i` is `VIEWS[i]`, then Details and the View toggles (kept strictly below `ownstyle::FIRST`
/// and disjoint from `desktop/menu.rs`'s 1..=99 ids; `CHECKS` stays last so `FIRST..=CHECKS` covers all View items).
pub(super) const FIRST: usize = 200;
pub(super) const DETAILS: usize = FIRST + VIEWS.len();
/// Menu id of "Decrease space between items (compact view)" (#1786).
pub(super) const COMPACT_VIEW: usize = DETAILS + 1;
/// Menu id of "Alternating row colors" (#2773).
pub(super) const ZEBRA_ROWS: usize = COMPACT_VIEW + 1;
/// Menu id of "Smooth scrolling" (#2773).
pub(super) const SMOOTH_SCROLL: usize = ZEBRA_ROWS + 1;
/// Menu id of "Colored icons in the left pane".
pub(super) const NAV_ICONS: usize = SMOOTH_SCROLL + 1;
/// Menu id of "Item check boxes" (#2759).
pub(super) const CHECKS: usize = NAV_ICONS + 1;
/// Picture sizes of the named icon views, in logical pixels.
const VIEWS: [i32; 4] = [256, 96, 48, SMALL];

static SMALL_ON: AtomicBool = AtomicBool::new(false);
/// The icon view shows small icons (no pictures).
pub(super) fn small() -> bool { SMALL_ON.load(Relaxed) }
/// The icon view's picture size, in logical pixels, is now `size`.
pub(super) fn size_set(size: i32) { SMALL_ON.store(size == SMALL, Relaxed); }

/// Which named view a picture of `size` logical pixels is: Ctrl+wheel also stops between the named sizes.
fn named(size: i32) -> usize {
    match size { 192.. => 0, 81.. => 1, 17.. => 2, _ => 3 }
}

pub(super) fn title() -> &'static str { t!("Просмотр", "View", ar: "عرض", ja: "表示", pt: "Exibir", zh: "查看", es: "Ver", de: "Ansicht", fr: "Affichage", tr: "Görünüm", tw: "檢視", ko: "보기", uk: "Перегляд") }
pub(super) fn large_label() -> &'static str { t!("Крупные значки", "Large icons", ar: "أيقونات كبيرة", ja: "大きいアイコン", pt: "Ícones grandes", zh: "大图标", es: "Íconos grandes", de: "Große Symbole", fr: "Grandes icônes", tr: "Büyük simgeler", tw: "大圖示", ko: "큰 아이콘", uk: "Великі значки") }
pub(super) fn medium_label() -> &'static str { t!("Обычные значки", "Medium icons", ar: "أيقونات متوسطة", ja: "中アイコン", pt: "Ícones médios", zh: "中等图标", es: "Íconos medianos", de: "Mittelgroße Symbole", fr: "Icônes moyennes", tr: "Orta boy simgeler", tw: "中圖示", ko: "보통 아이콘", uk: "Звичайні значки") }
pub(super) fn small_label() -> &'static str { t!("Мелкие значки", "Small icons", ar: "أيقونات صغيرة", ja: "小さいアイコン", pt: "Ícones pequenos", zh: "小图标", es: "Íconos pequeños", de: "Kleine Symbole", fr: "Petites icônes", tr: "Küçük simgeler", tw: "小圖示", ko: "작은 아이콘", uk: "Дрібні значки") }

/// Adds the views to menu `m`, the one shown now ticked.
pub(super) unsafe fn append(m: HMENU) {
    let size = view_size();
    let now = if ST.with_borrow(|st| st.thumbs) { FIRST + named(size) } else { DETAILS };
    let rows = [
        (0, "\u{E91B}", t!("Огромные значки", "Extra large icons", ar: "أيقونات كبيرة جدًا", ja: "特大アイコン", pt: "Ícones extra grandes", zh: "超大图标", es: "Íconos muy grandes", de: "Extra große Symbole", fr: "Très grandes icônes", tr: "Çok büyük simgeler", tw: "超大圖示", ko: "아주 큰 아이콘", uk: "Величезні значки")),
        (1, "\u{E80A}", large_label()),
        (2, "\u{E8A9}", medium_label()),
        (3, "\u{E8FD}", small_label()),
        (4, "\u{EA37}", t!("Таблица", "Details", ar: "التفاصيل", ja: "詳細", pt: "Detalhes", zh: "详细信息", es: "Detalles", de: "Details", fr: "Détails", tr: "Ayrıntılar", tw: "詳細資料", ko: "자세히", uk: "Таблиця")),
    ];
    for (i, glyph, label) in rows { unsafe { menu::item(m, FIRST + i, glyph, &format!("{label}\tCtrl+Shift+{}", if i == 4 { 6 } else { i + 1 }), FIRST + i == now) }; }
    unsafe {
        menu::sep(m);
        menu::item(m, COMPACT_VIEW, "\u{E8A9}", compact_label(), compact::on());
        menu::item(m, CHECKS, "\u{E73A}", ui::checks::label(), ui::checks::on());
        menu::item(m, ZEBRA_ROWS, "\u{E700}", ui::zebra::label(), ui::zebra::on());
        menu::item(m, SMOOTH_SCROLL, "\u{E962}", ui::smooth_scroll::label(), ui::smooth_scroll::on());
        menu::item(m, NAV_ICONS, "\u{E790}", ui::nav_icons::label(), ui::nav_icons::on());
        ownstyle::append(m);
    }
}

/// Explorer's Folder Options switch for tighter rows and gaps (#1786).
fn compact_label() -> &'static str { t!("Уменьшить интервал между элементами (компактный вид)", "Decrease space between items (compact view)", ar: "تقليل المسافة بين العناصر (عرض مضغوط)", ja: "項目の間隔を縮小 (コンパクト表示)", pt: "Diminuir o espaçamento entre itens (exibição compacta)", zh: "减小项目间距（紧凑视图）", es: "Disminuir el espacio entre elementos (vista compacta)", de: "Abstand zwischen Elementen verringern (kompakte Ansicht)", fr: "Réduire l’espacement entre les éléments (affichage compact)", tr: "Öğeler arasındaki boşluğu azalt (kompakt görünüm)", tw: "減少項目間的間距（精簡檢視）", ko: "항목 사이의 간격 줄이기(간단히 보기)", cs: "Zmenšit mezery mezi položkami (kompaktní zobrazení)", uk: "Зменшити проміжок між елементами (компактний вигляд)") }

/// The view picked as menu id `id`.
pub(super) fn pick(h: HWND, id: usize) {
    if id == COMPACT_VIEW { return toggle_compact(); }
    if id == ZEBRA_ROWS { return ui::zebra::toggle(); }
    if id == SMOOTH_SCROLL { return ui::smooth_scroll::toggle(); }
    if id == NAV_ICONS { return ui::nav_icons::toggle(); }
    if id == CHECKS { return ui::checks::toggle(); }
    match id.checked_sub(FIRST).and_then(|i| VIEWS.get(i)) {
        Some(&size) => set_thumb_size(h, size),
        None => set_thumbs(h, false),
    }
}

/// The toolbar's View button: its menu under it.
pub(super) fn drop_down(h: HWND) {
    let id = unsafe {
        let m = CreatePopupMenu();
        append(m);
        menu::track_at(h, m, ui::view_menu_anchor())
    };
    if id as usize >= ownstyle::FIRST { ownstyle::pick(h, id as usize) } else if id > 0 { pick(h, id as usize); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_has_a_name() {
        assert_eq!(VIEWS.map(named), [0, 1, 2, 3]);
        assert_eq!(THUMB_SIZES.map(named), [3, 2, 2, 2, 1, 1, 1, 0, 0]);
        assert!(VIEWS.iter().all(|s| THUMB_SIZES.contains(s)));
    }

    #[test]
    fn view_menu_ids_are_covered_and_disjoint_from_ownstyle() {
        let range = FIRST..=CHECKS;
        for id in [FIRST, DETAILS, COMPACT_VIEW, ZEBRA_ROWS, SMOOTH_SCROLL, NAV_ICONS, CHECKS] {
            assert!(range.contains(&id), "{id} must stay inside FIRST..=CHECKS");
        }
        const { assert!(CHECKS < ownstyle::FIRST, "View menu ids must stay below ownstyle::FIRST") };
        const { assert!(FIRST >= 100, "View menu ids must not collide with folder menu ids 1..=99") };
    }
}
