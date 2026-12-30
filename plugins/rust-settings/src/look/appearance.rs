//! Personal appearance overrides. The original style and its taskbar settings stay intact.
use crate::{Op, Row, note};
use winrust_common::style::{self as st, Style, atmos::{self, Config, NAMES}};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Appearance { Theme, Landscape, Transparency, Grain }
use Appearance::*;

// Preserve the original fine steps and all previous selections, then offer
// stronger levels without making the user scroll through 100 entries.
fn grain_levels() -> impl Iterator<Item = u16> {
    (0..=100).step_by(5).chain((125..=atmos::MAX_GRAIN).step_by(25))
}

pub(crate) fn appearance_rows() -> Vec<Row> {
    vec![
        Row::Header(t!("Оформление WinRust", "WinRust appearance", ar: "مظهر WinRust", ja: "WinRust の外観", pt: "Aparência do WinRust", zh: "WinRust 外观", cs: "Vzhled WinRustu", es: "Apariencia de WinRust", de: "WinRust-Darstellung", fr: "Apparence de WinRust", tr: "WinRust görünümü", tw: "WinRust 外觀", ko: "WinRust 모양", uk: "Вигляд WinRust", pl: "Wygląd WinRust").into()),
        Row::Cycle(t!("Тема", "Theme", ar: "السمة", ja: "テーマ", pt: "Tema", zh: "主题", cs: "Motiv", es: "Tema", de: "Design", fr: "Thème", tr: "Tema", tw: "佈景主題", ko: "테마", uk: "Тема", pl: "Motyw").into(), theme_name, Op::Appearance(Theme)),
        Row::Cycle(t!("Стиль WinRust", "WinRust style", ar: "نمط WinRust", ja: "WinRust のスタイル", pt: "Estilo WinRust", zh: "WinRust 风格", cs: "Styl WinRustu", es: "Estilo WinRust", de: "WinRust-Stil", fr: "Style WinRust", tr: "WinRust stili", tw: "WinRust 風格", ko: "WinRust 스타일", uk: "Стиль WinRust", pl: "Styl WinRust").into(), || st::style().title().into(), Op::Gallery),
        Row::Switch(t!("Пиксельный пейзаж", "Pixel landscape", ar: "منظر طبيعي بالبكسل", ja: "ドット絵の風景", pt: "Paisagem pixelada", zh: "像素风景", cs: "Pixelová krajina", es: "Paisaje pixelado", de: "Pixellandschaft", fr: "Paysage pixelisé", tr: "Piksel manzarası", tw: "像素風景", ko: "픽셀 풍경", uk: "Піксельний пейзаж", pl: "Pikselowy krajobraz").into(), || atmos::current().map(|_| atmos::config().scenery), Op::Appearance(Landscape)),
        Row::Cycle(t!("Прозрачность", "Transparency", ar: "الشفافية", ja: "透明度", pt: "Transparência", zh: "透明度", cs: "Průhlednost", es: "Transparencia", de: "Transparenz", fr: "Transparence", tr: "Saydamlık", tw: "透明度", ko: "투명도", uk: "Прозорість", pl: "Przezroczystość").into(), || percent(atmos::config().transparency), Op::Appearance(Transparency)),
        Row::Cycle(t!("Зернистость", "Glass grain", ar: "تحبب الزجاج", ja: "ガラスの粒状感", pt: "Granulação do vidro", zh: "磨砂颗粒", cs: "Zrnitost skla", es: "Grano del vidrio", de: "Glaskörnung", fr: "Grain du verre", tr: "Cam dokusu", tw: "磨砂顆粒", ko: "유리 입자감", uk: "Зернистість", pl: "Ziarnistość szkła").into(), || percent(atmos::config().grain), Op::Appearance(Grain)),
    ]
}

fn original() -> &'static str {
    t!("Исходная", "Original", ar: "الأصلية", ja: "元の設定", pt: "Original", zh: "原始", cs: "Původní", es: "Original", de: "Original", fr: "Origine", tr: "Özgün", tw: "原始", ko: "원래 설정", uk: "Початкова", pl: "Oryginalny")
}

fn theme_name() -> String {
    if st::style() != Style::Normal {
        return t!("Нужен стиль «Обычный»", "Requires Normal style", ar: "يتطلب النمط العادي", ja: "通常スタイルが必要です", pt: "Requer o estilo Normal", zh: "需要普通风格", cs: "Vyžaduje normální styl", es: "Requiere estilo Normal", de: "Stil Normal erforderlich", fr: "Style Normal requis", tr: "Normal stil gerekir", tw: "需要一般風格", ko: "일반 스타일 필요", uk: "Потрібен стиль «Звичайний»", pl: "Wymaga stylu Zwykły").into();
    }
    let preset = atmos::config().preset as usize;
    preset.checked_sub(1).and_then(|i| NAMES.get(i)).copied().unwrap_or_else(original).into()
}

fn percent(v: impl std::fmt::Display) -> String {
    if atmos::current().is_some() { format!("{v} %") } else { "—".into() }
}

impl Appearance {
    pub(crate) fn listed(self) -> bool {
        match self {
            Theme => st::style() == Style::Normal,
            Transparency | Grain => atmos::current().is_some(),
            _ => false,
        }
    }

    fn picker(self, cfg: Config) -> Option<(Vec<String>, Option<usize>)> {
        match self {
            Theme => {
                let labels = std::iter::once(original()).chain(NAMES).map(String::from).collect();
                Some((labels, Some(cfg.preset as usize)))
            }
            Transparency => Some(((0..=atmos::MAX_TRANSPARENCY).map(|v| format!("{v} %")).collect(), Some(cfg.transparency as usize))),
            Grain => Some((grain_levels().map(|v| format!("{v} %")).collect(), grain_levels().position(|v| v == cfg.grain))),
            Landscape => None,
        }
    }

    pub(crate) fn choices(self) -> Option<(Vec<String>, Option<usize>)> {
        if !self.listed() { return None; }
        self.picker(atmos::config())
    }

    fn change(self, mut cfg: Config, index: Option<usize>) -> Option<Config> {
        if self != Theme && cfg.preset == 0 { return None; }
        match (self, index) {
            (Theme, Some(i)) if i <= NAMES.len() => cfg.preset = i as u8,
            (Transparency, Some(i)) if i <= atmos::MAX_TRANSPARENCY as usize => cfg.transparency = i as u8,
            (Grain, Some(i)) => cfg.grain = grain_levels().nth(i)?,
            (Landscape, None) => cfg.scenery = !cfg.scenery,
            _ => return None,
        }
        Some(cfg)
    }

    pub(crate) fn apply(self, index: Option<usize>) {
        // A style broadcast can arrive while a picker in this window is open.
        if st::style() != Style::Normal {
            note(theme_name());
            return;
        }
        let Some(next) = self.change(atmos::config(), index) else {
            note(t!("Сначала выберите тему WinRust.", "Choose a WinRust theme first.", ar: "اختر سمة WinRust أولاً.", ja: "先に WinRust のテーマを選択してください。", pt: "Escolha um tema do WinRust primeiro.", zh: "请先选择 WinRust 主题。", cs: "Nejprve vyberte motiv WinRustu.", es: "Primero elige un tema de WinRust.", de: "Wählen Sie zuerst ein WinRust-Design.", fr: "Choisissez d’abord un thème WinRust.", tr: "Önce bir WinRust teması seçin.", tw: "請先選取 WinRust 佈景主題。", ko: "먼저 WinRust 테마를 선택하세요.", uk: "Спочатку виберіть тему WinRust.", pl: "Najpierw wybierz motyw WinRust.").into());
            return;
        };
        if atmos::set_config(next).is_err() {
            note(t!("Не удалось сохранить оформление WinRust.", "Could not save WinRust appearance settings.", ar: "تعذر حفظ إعدادات مظهر WinRust.", ja: "WinRust の外観を保存できませんでした。", pt: "Não foi possível salvar a aparência do WinRust.", zh: "无法保存 WinRust 外观。", cs: "Nastavení vzhledu WinRustu se nepodařilo uložit.", es: "No se pudo guardar la apariencia de WinRust.", de: "WinRust-Darstellung konnte nicht gespeichert werden.", fr: "Impossible d’enregistrer l’apparence de WinRust.", tr: "WinRust görünümü kaydedilemedi.", tw: "無法儲存 WinRust 外觀。", ko: "WinRust 모양을 저장하지 못했습니다.", uk: "Не вдалося зберегти вигляд WinRust.", pl: "Nie udało się zapisać ustawień wyglądu WinRust.").into());
        }
    }
}

pub(super) fn colors_locked() -> bool {
    if atmos::current().is_none() { return false; }
    note(t!("Ваши цвета сохранены. Для их изменения выберите тему «Исходная».", "Your colors are preserved. Select Original to edit them.", ar: "ألوانك محفوظة. اختر السمة الأصلية لتعديلها.", ja: "色は保持されています。編集するには元の設定を選んでください。", pt: "Suas cores estão salvas. Selecione Original para editá-las.", zh: "已保留自定义颜色。选择原始主题即可编辑。", cs: "Vaše barvy jsou uložené. Chcete-li je upravit, vyberte motiv Původní.", es: "Se conservan tus colores. Elige Original para editarlos.", de: "Ihre Farben bleiben erhalten. Wählen Sie zum Bearbeiten Original.", fr: "Vos couleurs sont conservées. Sélectionnez Origine pour les modifier.", tr: "Renkleriniz korunuyor. Düzenlemek için Özgün seçin.", tw: "已保留自訂色彩。選取原始佈景主題即可編輯。", ko: "색상은 유지됩니다. 편집하려면 원래 설정을 선택하세요.", uk: "Кольори збережено. Виберіть тему «Початкова», щоб змінити їх.", pl: "Twoje kolory są zachowane. Aby je edytować, wybierz motyw Oryginalny.").into());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landscape_switch_only_changes_the_scenery() {
        let rows = appearance_rows();
        assert!(matches!(rows[3], Row::Switch(_, _, Op::Appearance(Landscape))));
        let cfg = Config { preset: 2, ..Config::default() };
        assert_eq!(Landscape.change(cfg, None), Some(Config { scenery: !cfg.scenery, ..cfg }));
    }

    #[test]
    fn selecting_original_preserves_choices_and_rejects_late_popup_answers() {
        let cfg = Config { preset: 4, transparency: 15, grain: 60, ..Config::default() };
        let off = Theme.change(cfg, Some(0)).unwrap();
        assert_eq!(off.preset, 0);
        assert!(Transparency.change(off, Some(0)).is_none());
        assert!(Grain.change(off, Some(0)).is_none());
        assert!(Landscape.change(off, None).is_none());
        assert_eq!(Theme.change(off, Some(4)), Some(cfg));
    }

    #[test]
    fn picker_ranges_and_selected_indices_round_trip() {
        let cfg = Config { preset: 1, ..Config::default() };
        for (setting, len) in [(Theme, NAMES.len() + 1), (Transparency, 36), (Grain, 37)] {
            let (options, _) = setting.picker(cfg).unwrap();
            assert_eq!(options.len(), len);
            for i in 0..len {
                let changed = setting.change(cfg, Some(i)).unwrap();
                assert_eq!(setting.picker(changed).unwrap().1, Some(i));
                if setting == Transparency { assert_eq!(changed.transparency as usize, i); }
                if setting == Grain {
                    let value = if i <= 20 { i*5 } else { 100+(i-20)*25 };
                    assert_eq!(changed.grain as usize, value);
                    assert_eq!(options.get(i), Some(&format!("{value} %")));
                }
            }
            assert!(setting.change(cfg, Some(len)).is_none());
        }
    }
}
