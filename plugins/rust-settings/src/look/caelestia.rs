//! The rows shown on Personalization only while the Caelestia style is on. They edit `caelestia.ini`.
use crate::{APP, Op, PERSONAL_PAGE, Row, note};
use winrust_common::style::{self as st, caelestia_ini};

/// The values of `mode=`, in the order of the list.
const MODES: [&str; 3] = ["auto", "light", "dark"];

fn labels() -> [&'static str; 3] {
    [
        t!("Авто", "Auto", ar: "تلقائي", ja: "自動", pt: "Automático", zh: "自动", cs: "Automaticky", es: "Auto", de: "Auto", fr: "Auto", tr: "Otomatik", tw: "自動", ko: "자동", uk: "Авто", pl: "Auto"),
        t!("Светлая", "Light", ar: "فاتح", ja: "ライト", pt: "Claro", zh: "浅色", cs: "Světlý", es: "Claro", de: "Hell", fr: "Clair", tr: "Açık", tw: "淺色", ko: "밝게", uk: "Світла", pl: "Jasny"),
        t!("Тёмная", "Dark", ar: "داكن", ja: "ダーク", pt: "Escuro", zh: "深色", cs: "Tmavý", es: "Oscuro", de: "Dunkel", fr: "Sombre", tr: "Koyu", tw: "深色", ko: "어둡게", uk: "Темна", pl: "Ciemny"),
    ]
}

/// Read from the file every time, so a choice shows at once.
fn current() -> usize {
    let text = caelestia_ini::path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let mode = caelestia_ini::value(&text, "mode");
    MODES.iter().position(|m| Some(*m) == mode.as_deref()).unwrap_or(0)
}

fn mode_name() -> String {
    labels()[current()].into()
}

pub(crate) fn choices() -> (Vec<String>, Option<usize>) {
    (labels().map(String::from).to_vec(), Some(current()))
}

pub(crate) fn choose(i: usize) {
    // every program showing the style sees the file change and recolors; the bar switches Windows too
    if MODES.get(i).is_some_and(|m| caelestia_ini::try_set("mode", m).is_err()) {
        note(t!("Не удалось сохранить caelestia.ini.", "Could not save caelestia.ini.", ar: "تعذر حفظ caelestia.ini.", ja: "caelestia.ini を保存できませんでした。", pt: "Não foi possível salvar o caelestia.ini.", zh: "无法保存 caelestia.ini。", cs: "Soubor caelestia.ini se nepodařilo uložit.", es: "No se pudo guardar caelestia.ini.", de: "caelestia.ini konnte nicht gespeichert werden.", fr: "Impossible d’enregistrer caelestia.ini.", tr: "caelestia.ini kaydedilemedi.", tw: "無法儲存 caelestia.ini。", ko: "caelestia.ini를 저장하지 못했습니다.", uk: "Не вдалося зберегти caelestia.ini.", pl: "Nie udało się zapisać caelestia.ini.").into());
    }
}

fn row() -> Row {
    Row::Hint(
        Box::new(Row::Cycle(t!("Динамическая цветовая схема", "Dynamic Color Scheme", ar: "نظام ألوان ديناميكي", ja: "ダイナミック配色", pt: "Esquema de cores dinâmico", zh: "动态配色方案", cs: "Dynamické barevné schéma", es: "Esquema de color dinámico", de: "Dynamisches Farbschema", fr: "Palette de couleurs dynamique", tr: "Dinamik renk düzeni", tw: "動態色彩配置", ko: "동적 색 구성표", uk: "Динамічна колірна схема", pl: "Dynamiczny schemat kolorów").into(), mode_name, Op::CaelestiaMode)),
        t!("«Авто» следует за обоями. С панелью меняется и Windows", "Auto follows the wallpaper. With the bar, Windows switches too", ar: "«تلقائي» يتبع الخلفية. مع الشريط يتغير Windows أيضًا", ja: "自動は壁紙に合わせます。バー使用時は Windows も切り替わります", pt: "Automático segue o papel de parede. Com a barra, o Windows também muda", zh: "自动模式跟随壁纸。使用任务栏时 Windows 也会切换", cs: "Automaticky se řídí tapetou. S lištou se přepne i Windows", es: "Auto sigue el fondo. Con la barra, Windows también cambia", de: "Auto richtet sich nach dem Hintergrund. Mit der Leiste wechselt auch Windows", fr: "Auto suit le fond d’écran. Avec la barre, Windows change aussi", tr: "Otomatik, duvar kâğıdını izler. Çubukla Windows da değişir", tw: "自動模式依桌布決定。使用工作列時 Windows 也會切換", ko: "자동은 배경 화면을 따릅니다. 작업 표시줄을 사용하면 Windows도 전환됩니다", uk: "«Авто» обирає за шпалерами. З панеллю змінюється і Windows", pl: "Auto dopasowuje się do tapety. Z paskiem zmienia się też Windows").into(),
    )
}

fn ours(r: &Row) -> bool {
    matches!(r, Row::Hint(inner, _) if matches!(inner.as_ref(), Row::Cycle(_, _, Op::CaelestiaMode)))
}

/// Adds or removes the row to match the style, right after the appearance rows.
fn set(rows: &mut Vec<Row>, on: bool) -> bool {
    let at = rows.iter().position(ours);
    match (on, at) {
        (true, None) => {
            let after = rows.iter().position(|r| matches!(r, Row::Cycle(_, _, Op::Appearance(super::Appearance::Grain))));
            let Some(after) = after else { return false };
            rows.insert(after + 1, row());
        }
        (false, Some(i)) => {
            rows.remove(i);
        }
        _ => return false,
    }
    true
}

/// For a page being built.
pub(crate) fn sync_rows(rows: &mut Vec<Row>) {
    set(rows, st::caelestia());
}

/// Brings the page up to date. `true` = rows were added or removed.
pub(crate) fn sync() -> bool {
    let on = st::caelestia();
    APP.with_borrow_mut(|a| {
        if !a.pages.get_mut(PERSONAL_PAGE).is_some_and(|p| set(&mut p.rows, on)) { return false; }
        if a.home || a.page != PERSONAL_PAGE { return false; }
        // the rows below have moved
        (a.hover, a.keyed, a.pick, a.found, a.armed) = (None, None, None, None, None);
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_is_added_once_and_removed() {
        let mut rows = super::super::appearance_rows();
        let len = rows.len();
        assert!(set(&mut rows, true));
        assert!(!set(&mut rows, true));
        assert_eq!(rows.len(), len + 1);
        assert!(set(&mut rows, false));
        assert_eq!(rows.len(), len);
    }
}
