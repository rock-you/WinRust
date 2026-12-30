use super::*;

pub(in crate::fly::draw) fn night_title() -> &'static str {
    t!("Ночной свет", "Night light", ar: "الإضاءة الليلية", ja: "夜間モード", pt: "Luz noturna", zh: "去蓝光模式", cs: "Noční osvětlení", es: "Luz nocturna", de: "Nachtlicht", fr: "Éclairage nocturne", tr: "Gece ışığı", tw: "夜間光線", ko: "야간 모드", uk: "Нічне світло", pl: "Tryb nocny")
}

pub(in crate::fly::draw) fn night_label(on: Option<bool>, k: Option<u32>) -> Option<String> {
    k.filter(|_| on == Some(true)).map(|k| format!("{k} K"))
}

pub(in crate::fly::draw) unsafe fn paint_night(dc: HDC, w: i32, glyph: HFONT, title: HFONT, semi: HFONT, small: HFONT) {
    let (back, label, switch, slider) = night_rects(w);
    let state = QUICK_CACHE.get();
    let card = card();
    glow(dc, 1_500_003, OVER.get() == Some(Act::NightBack), back, card, mix(card, pal().text, 0.1), sc(32));
    SelectObject(dc, glyph);
    text(dc, "\u{E72B}", back, pal().text, DT_CENTER);
    SelectObject(dc, title);
    text(dc, night_title(), label, pal().text, DT_LEFT | DT_END_ELLIPSIS);
    detail_switch(dc, switch, card, state.night_light == Some(true), 1_500_002);

    panel(dc, r(12, 56, w - 12, 162), card, edge(card), sc(20));
    SelectObject(dc, semi);
    let strength = t!("Интенсивность", "Strength", ar: "الشدة", ja: "強さ", pt: "Intensidade", zh: "强度", cs: "Intenzita", es: "Intensidad", de: "Stärke", fr: "Intensité", tr: "Yoğunluk", tw: "強度", ko: "강도", uk: "Інтенсивність", pl: "Intensywność");
    text(dc, strength, r(26, 65, w - 120, 89), pal().text, DT_LEFT | DT_END_ELLIPSIS);
    let Some(k) = state.night_k else {
        text(dc, "—", r(w - 110, 65, w - 26, 89), pal().dim, DT_RIGHT);
        return;
    };
    text(dc, &format!("{k} K"), r(w - 110, 65, w - 26, 89), pal().text, DT_RIGHT);
    draw_track(dc, slider, night_span(slider), winrust_common::night_light::fraction(k));
    SelectObject(dc, small);
    text(dc, "0%", r(26, 129, w / 2, 151), pal().dim, DT_LEFT);
    text(dc, "100%", r(w / 2, 129, w - 26, 151), pal().dim, DT_RIGHT);
}

#[test]
fn night_label_keeps_exact_kelvin_only_when_enabled() {
    assert_eq!(night_label(Some(true), Some(2500)).as_deref(), Some("2500 K"));
    assert_eq!(night_label(Some(false), Some(2500)), None);
    assert_eq!(night_label(Some(true), None), None);
}
