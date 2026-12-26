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
        v.insert(0, Row::new(t!("Настройки панели заблокированы политикой (NoSetTaskbar)", "Bar settings are locked by policy (NoSetTaskbar)", ar: "إعدادات الشريط مقفلة بموجب السياسة (NoSetTaskbar)", ja: "ポリシー (NoSetTaskbar) によりバー設定はロックされています", pt: "Configurações da barra bloqueadas pela política (NoSetTaskbar)", zh: "任务栏设置已被策略 (NoSetTaskbar) 锁定", es: "La configuración de la barra está bloqueada por directiva (NoSetTaskbar)", tw: "工作列設定已由原則 (NoSetTaskbar) 鎖定", uk: "Налаштування панелі заблоковано політикою (NoSetTaskbar)", fr: "Réglages de la barre verrouillés par une stratégie (NoSetTaskbar)", de: "Leisteneinstellungen sind per Richtlinie gesperrt (NoSetTaskbar)", tr: "Çubuk ayarları ilkeyle kilitli (NoSetTaskbar)"), Kind::Note, |_| {}));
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
        uk: "Кнопки живлення в меню Пуск"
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
