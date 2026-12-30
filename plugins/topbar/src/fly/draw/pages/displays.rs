#![allow(unsafe_op_in_unsafe_fn)]

use super::*;
use crate::fly::displays::{self, CARD_TOP};

#[allow(clippy::too_many_arguments)]
pub(in crate::fly::draw) unsafe fn paint_displays(
    dc: HDC, k: Kind, w: i32,
    f_txt: HFONT, _f_small: HFONT, f_glyph: HFONT, f_title: HFONT, f_semi: HFONT, f_gs: HFONT,
) {
    let glass = style().glass();
    let card = card();
    let over = OVER.get();
    let hot = |a: Act| over == Some(a);
    let g = |a: Act, rc: RECT, from: u32, to: u32, rad: i32| {
        if glass {
            if hot(a) { crate::mac::wash(dc, rc, 0.16, rad / 2); }
        } else {
            glow(dc, rc.top * 4096 + rc.left + 1_000_000, hot(a), rc, from, to, rad);
        }
    };
    let draw_card = |rc: RECT, rad: i32| {
        if glass { crate::mac::wash(dc, rc, 0.09, rad / 2); }
        else { panel(dc, rc, card, edge(card), rad); }
    };
    let line_col = if glass { crate::mac::hair() } else { mix(card, pal().text, 0.08) };
    let icon_dim = mix(pal().dim, pal().text, 0.5);

    let rs = rects(k);
    let badge = r(14, 12, 48, 46);
    if glass {
        crate::mac::wash(dc, badge, 0.14, sc(8));
    } else {
        fill(dc, badge, mix(pal().bg, pal().accent, 0.16), sc(10));
    }
    SelectObject(dc, f_glyph);
    crate::status::themes::control(dc, "\u{E706}", badge, pal().accent, DT_CENTER);
    let has_back = displays::BACK.get();
    SelectObject(dc, f_title);
    text(dc, t!("Яркость дисплеев", "Display brightness", ar: "سطوع الشاشات", ja: "ディスプレイの明るさ", pt: "Brilho das telas", zh: "显示器亮度", cs: "Jas displejů", es: "Brillo de las pantallas", de: "Display-Helligkeit", fr: "Luminosité des écrans", tr: "Ekran parlaklığı", tw: "顯示器亮度", ko: "디스플레이 밝기", uk: "Яскравість дисплеїв", pl: "Jasność ekranów"), r(60, 12, if has_back { w - 52 } else { w - 16 }, 46), pal().text, DT_LEFT | DT_END_ELLIPSIS);
    if has_back {
        let back_rc = r(w - 46, 13, w - 14, 45);
        g(Act::BrightBack, back_rc, pal().bg, mix(pal().bg, pal().text, 0.08), sc(32));
        SelectObject(dc, f_glyph);
        text(dc, "\u{E72B}", back_rc, if hot(Act::BrightBack) { pal().text } else { icon_dim }, DT_CENTER);
    }

    let list = displays::list();
    let m = displays::current_metrics();
    let scroll = displays::clamp_scroll(displays::SCROLL.get(), m.max_scroll);
    let b = BRIGHT.get();
    if b >= 0 {
        let master = r(16, displays::MASTER_TOP, w - 16, displays::MASTER_TOP + displays::MASTER_H);
        draw_card(master, sc(20));
        SelectObject(dc, f_glyph);
        crate::status::themes::control(dc, "\u{E706}", r(24, displays::MASTER_TOP + 8, 48, displays::MASTER_TOP + 30), icon_dim, DT_CENTER);
        SelectObject(dc, f_semi);
        text(dc, t!("Все дисплеи", "All displays", ar: "كل الشاشات", ja: "すべてのディスプレイ", pt: "Todas as telas", zh: "所有显示器", cs: "Všechny displeje", es: "Todas las pantallas", de: "Alle Displays", fr: "Tous les écrans", tr: "Tüm ekranlar", tw: "所有顯示器", ko: "모든 디스플레이", uk: "Усі дисплеї", pl: "Wszystkie ekrany"), r(54, displays::MASTER_TOP + 6, w - 24, displays::MASTER_TOP + 30), pal().text, DT_LEFT | DT_END_ELLIPSIS);
        let slide_rc = r(22, displays::MASTER_TOP + 34, w - 22, displays::MASTER_TOP + 74);
        track(dc, slide_rc, b as f32 / 100.0);
        SelectObject(dc, f_semi);
        text(dc, &format!("{}%", b.clamp(0, 100)), RECT { left: slide_rc.right - sc(SL_PCT_W), right: slide_rc.right - sc(4), ..slide_rc }, pal().dim, DT_RIGHT);
    }
    let card_rc = r(16, CARD_TOP, w - 16, CARD_TOP + m.rows_h);
    draw_card(card_rc, sc(20));
    let pad_r = if m.max_scroll > 0 { 26 } else { 22 };
    let clip = inset(card_rc, sc(2));
    if clip.bottom > clip.top {
        winrust_common::dwrite::flush_text_frame();
        let saved = SaveDC(dc);
        IntersectClipRect(dc, clip.left, clip.top, clip.right, clip.bottom);
        if list.is_empty() {
            SelectObject(dc, f_txt);
            text(dc, t!("Нет управляемых дисплеев", "No controllable displays", ar: "لا توجد شاشات قابلة للتحكم", ja: "操作できるディスプレイがありません", pt: "Nenhuma tela controlável", zh: "没有可控制的显示器", cs: "Žádné ovladatelné displeje", es: "No hay pantallas controlables", de: "Keine steuerbaren Displays", fr: "Aucun écran contrôlable", tr: "Denetlenebilir ekran yok", tw: "沒有可控制的顯示器", ko: "제어할 수 있는 디스플레이 없음", uk: "Немає керованих дисплеїв", pl: "Brak ekranów z regulacją jasności"), RECT { left: card_rc.left + sc(16), right: card_rc.right - sc(16), ..card_rc }, pal().dim, DT_LEFT);
        } else {
            let vp_top = CARD_TOP;
            let vp_bot = CARD_TOP + m.rows_h;
            for (i, d) in list.iter().enumerate() {
                let (rt, rb) = displays::row_y(i, scroll);
                if rb <= vp_top || rt >= vp_bot {
                    continue;
                }
                if i > 0 {
                    fill(dc, r(26, rt, w - pad_r, rt + 1), line_col, 0);
                }
                let (glyph, ink) = match d.kind {
                    Some(true) => ("\u{E7F8}", icon_dim), // laptop panel
                    Some(false) => ("\u{E7F4}", icon_dim), // external monitor
                    None => ("", icon_dim),
                };
                if !glyph.is_empty() {
                    SelectObject(dc, f_glyph);
                    crate::status::themes::control(dc, glyph, r(24, rt + 5, 50, rt + 27), ink, DT_CENTER);
                }
                SelectObject(dc, f_semi);
                text(dc, &d.name, r(54, rt + 4, w - pad_r - 4, rt + 26), pal().text, DT_LEFT | DT_END_ELLIPSIS);
                let slide_rc = r(22, rt + 28, w - pad_r, rt + 60);
                let pct = d.level.clamp(0, 100);
                track(dc, slide_rc, pct as f32 / 100.0);
                SelectObject(dc, f_semi);
                text(dc, &format!("{pct}%"), RECT { left: slide_rc.right - sc(SL_PCT_W), right: slide_rc.right - sc(4), ..slide_rc }, pal().dim, DT_RIGHT);
            }
        }
        winrust_common::dwrite::flush_text_frame();
        RestoreDC(dc, saved);
    }
    if let Some((tt, tb)) = scrollbar_thumb(scroll, m.content_h, m.rows_h, CARD_TOP + 8, m.rows_h - 16) {
        let col = if glass { mix(pal().text, pal().dim, 0.5) } else { mix(card, pal().text, 0.25) };
        fill(dc, r(w - 22, tt, w - 19, tb), col, sc(3));
    }
    if let Some(&(lr, la)) = rs.iter().find(|(_, a)| matches!(a, Act::Settings(_))) {
        g(la, lr, pal().bg, mix(pal().bg, pal().text, 0.05), sc(10));
        SelectObject(dc, f_txt);
        text(dc, t!("Параметры экрана", "Display settings", ar: "إعدادات العرض", ja: "ディスプレイ設定", pt: "Configurações de exibição", zh: "显示设置", cs: "Nastavení zobrazení", es: "Configuración de pantalla", de: "Anzeigeeinstellungen", fr: "Paramètres d’affichage", tr: "Ekran ayarları", tw: "顯示設定", ko: "디스플레이 설정", uk: "Параметри екрана", pl: "Ustawienia ekranu"), RECT { left: lr.left + sc(8), right: lr.right - sc(34), ..lr }, pal().accent, DT_LEFT | DT_END_ELLIPSIS);
        SelectObject(dc, f_gs);
        crate::status::themes::control(dc, "\u{E76C}", RECT { left: lr.right - sc(34), ..lr }, pal().dim, DT_CENTER);
    }
}

fn scrollbar_thumb(scroll: i32, content_h: i32, vp_h: i32, track_top: i32, track_h: i32) -> Option<(i32, i32)> {
    let max_scroll = content_h - vp_h;
    if max_scroll <= 0 || track_h <= 0 || content_h <= 0 {
        return None;
    }
    let thumb_h = ((track_h as f32 * vp_h as f32 / content_h as f32).round() as i32).clamp(24.min(track_h), track_h);
    let travel = (track_h - thumb_h).max(0);
    let top = track_top + ((scroll.clamp(0, max_scroll) as f32 / max_scroll as f32) * travel as f32).round() as i32;
    Some((top, top + thumb_h))
}
