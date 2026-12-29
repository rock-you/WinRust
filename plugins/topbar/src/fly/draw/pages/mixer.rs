#![allow(unsafe_op_in_unsafe_fn)]

use super::*;
use crate::fly::mixer::{
    devices::{self, Change, Page}, labels,
    APPS_CARD_TOP, MASTER_CARD_H, MASTER_OUT_H, MASTER_TOP,
    MIXER_APPS, MIXER_BACK, MIXER_READY, MIXER_SCROLL, app_row_y, clamp_scroll, current_metrics,
    icon_for, scrollbar_thumb, sound_settings_label, title,
};

#[allow(clippy::too_many_arguments)]
pub(in crate::fly::draw) unsafe fn paint_mixer(
    dc: HDC, k: Kind, w: i32,
    f_txt: HFONT, f_small: HFONT, f_glyph: HFONT,
    f_title: HFONT, f_semi: HFONT, f_gs: HFONT,
) {
    let glass = style().glass();
    let card = card();
    let over = OVER.get();
    let hot = |a: Act| over == Some(a);
    let g = |a: Act, rc: RECT, from: u32, to: u32, rad: i32| {
        if glass {
            if hot(a) {
                crate::mac::wash(dc, rc, 0.16, rad / 2);
            }
        } else {
            glow(dc, rc.top * 4096 + rc.left + 1_000_000, hot(a), rc, from, to, rad);
        }
    };
    let draw_card = |rc: RECT, rad: i32| {
        if glass {
            crate::mac::wash(dc, rc, 0.09, rad / 2);
        } else {
            panel(dc, rc, card, edge(card), rad);
        }
    };
    let line_col = if glass { crate::mac::hair() } else { mix(card, pal().text, 0.08) };
    let icon_dim = mix(pal().dim, pal().text, 0.5);

    // Header: accent-tinted icon tile on the left, centered title, and optional Back button on the right.
    let rs = rects(k);
    let badge = r(14, 12, 48, 46);
    if glass {
        crate::mac::wash(dc, badge, 0.14, sc(8));
    } else {
        fill(dc, badge, mix(pal().bg, pal().accent, 0.16), sc(10));
    }
    SelectObject(dc, f_glyph);
    let glyph = if winrust_common::style::icon_face() == "Segoe Fluent Icons" { "\u{F4C3}" } else { "\u{E9E9}" };
    crate::status::themes::control(dc, glyph, badge, pal().accent, DT_CENTER);
    let page = devices::PAGE.get();
    let has_back = MIXER_BACK.get() || page != Page::Apps;
    SelectObject(dc, f_title);
    let heading = r(60, 12, if has_back { w - 52 } else { w - 16 }, 46);
    if let Page::Route(id) = page {
        MIXER_APPS.with_borrow(|apps| {
            let name = apps.iter().find(|a| a.id == id).map_or("", |a| a.name.as_str());
            text(dc, &format!("{} · {name}", labels::output()), heading, pal().text, DT_LEFT | DT_END_ELLIPSIS);
        });
    } else { text(dc, title(), heading, pal().text, DT_LEFT | DT_END_ELLIPSIS); }
    if has_back {
        let back_rc = r(w - 46, 13, w - 14, 45);
        g(Act::MixerBack, back_rc, pal().bg, mix(pal().bg, pal().text, 0.08), sc(32));
        SelectObject(dc, f_glyph);
        text(dc, "\u{E72B}", back_rc, if hot(Act::MixerBack) { pal().text } else { icon_dim }, DT_CENTER);
    }

    // Master output card: active output device selector + master volume slider.
    draw_card(r(16, MASTER_TOP, w - 16, MASTER_TOP + MASTER_CARD_H), sc(20));
    if let Some(&(row, _)) = rs.iter().find(|(_, a)| *a == Act::MixerOutputs) {
        g(Act::MixerOutputs, row, card, mix(card, pal().text, 0.08), sc(12));
        SelectObject(dc, f_gs);
        crate::status::themes::control(dc, "\u{E7F5}", RECT { right: row.left + sc(30), ..row }, icon_dim, DT_CENTER);
        SelectObject(dc, f_txt);
        OUTPUT_NAME.with_borrow(|name| {
            let label = if name.is_empty() { output_title() } else { name.as_str() };
            text(dc, label, RECT { left: row.left + sc(32), right: row.right - sc(30), ..row }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
        });
        SelectObject(dc, f_gs);
        crate::status::themes::control(dc, "\u{E76C}", RECT { left: row.right - sc(30), ..row }, pal().dim, DT_CENTER);
    }
    let sep_y = MASTER_TOP + 4 + MASTER_OUT_H + 1;
    fill(dc, r(26, sep_y, w - 26, sep_y + 1), line_col, 0);

    let (vol, muted) = VOL.get();
    if let Some(&(mute_rc, _)) = rs.iter().find(|(_, a)| *a == Act::Mute) {
        g(Act::Mute, mute_rc, card, mix(card, pal().text, 0.08), sc(36));
        SelectObject(dc, f_glyph);
        let mg = if muted || vol <= 0 { "\u{E74F}" } else { "\u{E767}" };
        crate::status::themes::control(dc, mg, mute_rc, if muted { BAD } else { icon_dim }, DT_CENTER);
    }
    if let Some(&(vrc, _)) = rs.iter().find(|(_, a)| *a == Act::VolSlide) {
        let vpct = crate::slider::shown_volume((vol, muted));
        track(dc, vrc, vpct as f32 / 100.0);
        SelectObject(dc, f_semi);
        text(dc, &format!("{vpct}%"), RECT { left: vrc.right - sc(SL_PCT_W), right: vrc.right - sc(4), ..vrc }, pal().dim, DT_RIGHT);
    }

    // Apps section caption + card (omitted when a tiny work area leaves no room for the apps viewport).
    let m = current_metrics();
    let scroll = clamp_scroll(MIXER_SCROLL.get(), m.max_scroll);
    if m.apps_h > 0 {
        for (tab, label) in [(Page::Apps, labels::apps()), (Page::Output, labels::output()), (Page::Input, labels::input())] {
            let action = Act::MixerPage(tab);
            let Some(&(rc, _)) = rs.iter().find(|(_, a)| *a == action) else { continue };
            let selected = tab == page || (page.route() && tab == Page::Apps);
            if selected {
                if glass { crate::mac::wash(dc, rc, 0.16, sc(8)); }
                else { fill(dc, rc, mix(pal().bg, pal().accent, 0.14), sc(14)); }
                fill(dc, RECT { left: rc.left + sc(42), right: rc.right - sc(42), top: rc.bottom - sc(3), bottom: rc.bottom }, pal().accent, sc(3));
            } else {
                g(action, rc, pal().bg, mix(pal().bg, pal().text, 0.07), sc(14));
            }
            SelectObject(dc, if selected { f_semi } else { f_txt });
            text(dc, label, rc, if selected { pal().text } else { icon_dim }, DT_CENTER | DT_END_ELLIPSIS);
        }

        let apps_card = r(16, APPS_CARD_TOP, w - 16, APPS_CARD_TOP + m.apps_h);
        draw_card(apps_card, sc(20));

        let ready = MIXER_READY.get();
        let pad_r = if m.max_scroll > 0 { 26 } else { 22 };
        let clip = inset(apps_card, sc(2));
        if clip.bottom > clip.top {
            winrust_common::dwrite::flush_text_frame();
            let saved = SaveDC(dc);
            IntersectClipRect(dc, clip.left, clip.top, clip.right, clip.bottom);

            if page != Page::Apps {
                paint_devices(dc, page, w - pad_r, scroll, APPS_CARD_TOP + m.apps_h, line_col, glass, [f_semi, f_small, f_glyph]);
            } else { MIXER_APPS.with_borrow(|apps| {
                if apps.is_empty() {
                    SelectObject(dc, f_txt);
                    let msg = if !ready {
                        t!(
                            "Загрузка…",
                            "Loading…",
                            ar: "جارٍ التحميل…",
                            ja: "読み込み中…",
                            pt: "Carregando…",
                            zh: "正在加载…",
                            cs: "Načítání…",
                            es: "Cargando…",
                            de: "Wird geladen…",
                            fr: "Chargement…",
                            tr: "Yükleniyor…",
                            tw: "正在載入…",
                            ko: "불러오는 중…",
                            uk: "Завантаження…",
                            pl: "Ładowanie…"
                        )
                    } else {
                        t!(
                            "Нет приложений со звуком",
                            "No apps playing sound",
                            ar: "لا توجد تطبيقات تُشغّل الصوت",
                            ja: "音を再生しているアプリはありません",
                            pt: "Nenhum app reproduzindo som",
                            zh: "没有正在播放声音的应用",
                            cs: "Žádné aplikace nepřehrávají zvuk",
                            es: "No hay aplicaciones reproduciendo sonido",
                            de: "Keine Apps geben Ton wieder",
                            fr: "Aucune application ne diffuse de son",
                            tr: "Ses çalan uygulama yok",
                            tw: "沒有正在播放音效的應用程式",
                            ko: "소리를 재생 중인 앱이 없습니다",
                            uk: "Немає програм зі звуком",
                            pl: "Brak aplikacji odtwarzających dźwięk"
                        )
                    };
                    text(dc, msg, RECT { left: apps_card.left + sc(16), right: apps_card.right - sc(16), ..apps_card }, pal().dim, DT_LEFT);
                    return;
                }
                let vp_top = APPS_CARD_TOP;
                let vp_bot = APPS_CARD_TOP + m.apps_h;
                for (i, app) in apps.iter().enumerate() {
                    let (rt, rb) = app_row_y(i, scroll);
                    if rb <= vp_top || rt >= vp_bot {
                        continue;
                    }
                    if i > 0 {
                        fill(dc, r(26, rt, w - pad_r, rt + 1), line_col, 0);
                    }
                    // Top line: app icon + name.
                    let icon_rc = r(26, rt + 8, 42, rt + 24);
                    let ic = icon_for(&app.exe);
                    if !ic.is_null() {
                        if !glass || !crate::mac::draw_icon_temp(dc, ic, icon_rc.left as f32, icon_rc.top as f32, sc(16) as f32) {
                            DrawIconEx(dc, icon_rc.left, icon_rc.top, ic, sc(16), sc(16), 0, null_mut(), DI_NORMAL);
                        }
                    } else {
                        SelectObject(dc, f_gs);
                        let gch = if app.id == 0 { "\u{E7F3}" } else { "\u{E767}" };
                        text(dc, gch, r(24, rt + 7, 44, rt + 25), if app.id == 0 { pal().accent } else { icon_dim }, DT_CENTER);
                    }
                    SelectObject(dc, f_semi);
                    let route = devices::routable(app);
                    let end = w - pad_r;
                    text(dc, &app.name, r(48, rt + 6, if route { end - 90 } else { end - 4 }, rt + 26), pal().text, DT_LEFT | DT_END_ELLIPSIS);
                    if route {
                        let ink = if hot(Act::MixerPage(Page::Route(app.id))) { pal().text } else { pal().accent };
                        SelectObject(dc, f_small);
                        text(dc, labels::output(), r(end - 86, rt + 4, end - 20, rt + 26), ink, DT_RIGHT | DT_END_ELLIPSIS);
                        SelectObject(dc, f_gs);
                        crate::status::themes::control(dc, "\u{E76C}", r(end - 18, rt + 4, end, rt + 26), ink, DT_CENTER);
                    }

                    // Bottom line: per-app mute toggle + volume slider + percentage.
                    let sy = rt + 26;
                    let mute_rc = r(22, sy + 2, 56, sy + 34);
                    let mute_act = Act::AppMute(app.id);
                    g(mute_act, mute_rc, card, mix(card, pal().text, 0.08), sc(32));
                    SelectObject(dc, f_glyph);
                    crate::status::themes::speaker_level(dc, mute_rc, if app.muted { BAD } else { icon_dim }, app.vol, app.muted);

                    let slide_rc = r(58, sy, w - pad_r, sy + 36);
                    let pct = crate::slider::shown_volume((app.vol, app.muted));
                    track(dc, slide_rc, pct as f32 / 100.0);
                    SelectObject(dc, f_semi);
                    text(dc, &format!("{pct}%"), RECT { left: slide_rc.right - sc(SL_PCT_W), right: slide_rc.right - sc(4), ..slide_rc }, pal().dim, DT_RIGHT);
                }
            }); }

            winrust_common::dwrite::flush_text_frame();
            RestoreDC(dc, saved);
        }

        // Subtle scrollbar thumb when the app list overflows the card.
        if let Some((tt, tb)) = scrollbar_thumb(scroll, m.content_h, m.apps_h, APPS_CARD_TOP + 8, m.apps_h - 16) {
            let col = if glass { mix(pal().text, pal().dim, 0.5) } else { mix(card, pal().text, 0.25) };
            fill(dc, r(w - 22, tt, w - 19, tb), col, sc(3));
        }
    }

    // Footer link to Sound settings, matching Wi-Fi and Bluetooth flyouts.
    if let Some(&(lr, la)) = rs.iter().find(|(_, a)| matches!(a, Act::Settings(_))) {
        g(la, lr, pal().bg, mix(pal().bg, pal().text, 0.05), sc(10));
        SelectObject(dc, f_txt);
        let failed = devices::failed();
        let label = if failed { labels::error() } else if devices::busy() { "…" } else { sound_settings_label() };
        text(dc, label, RECT { left: lr.left + sc(8), right: lr.right - sc(34), ..lr }, if failed { BAD } else { pal().accent }, DT_LEFT | DT_END_ELLIPSIS);
        SelectObject(dc, f_gs);
        crate::status::themes::control(dc, "\u{E76C}", RECT { left: lr.right - sc(34), ..lr }, pal().dim, DT_CENTER);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_devices(dc: HDC, page: Page, right: i32, scroll: i32, bottom: i32, line: u32, glass: bool,
    [name, small, glyph]: [HFONT; 3]) {
    use winrust_common::audio::EndpointState;
    let hot = OVER.get();
    let tint = |rc: RECT, active: bool, danger: bool| {
        if glass { crate::mac::wash(dc, rc, if active { 0.20 } else { 0.09 }, sc(8)); }
        else { fill(dc, rc, mix(card(), if danger { BAD } else { pal().accent }, if active { 0.20 } else { 0.09 }), sc(12)); }
    };
    devices::LIST.with_borrow(|s| {
        if s.rows.is_empty() {
            SelectObject(dc, small);
            let msg = if devices::failed() { labels::error() } else if MIXER_READY.get() { labels::empty() } else { "…" };
            text(dc, msg, r(30, APPS_CARD_TOP, right, bottom), pal().dim, DT_CENTER | DT_END_ELLIPSIS);
            return;
        }
        for (i, dev) in s.rows.iter().enumerate() {
            let (t, b) = app_row_y(i, scroll);
            if b <= APPS_CARD_TOP || t >= bottom { continue; }
            if i > 0 { fill(dc, r(26, t, right - 4, t + 1), line, 0); }
            let id = devices::key(dev);
            let action = Act::Endpoint(id, Change::Choose);
            let button = devices::toggle(dev).filter(|_| !page.route());
            let end = if button.is_some() { right - 96 } else { right };
            let active = dev.state == EndpointState::Active;
            if hot == Some(action) && active { tint(r(22, t + 3, end, b - 3), true, false); }
            SelectObject(dc, glyph);
            let symbol = if dev.default { "\u{E73E}" } else if page == Page::Input { "\u{E720}" } else { "\u{E7F5}" };
            crate::status::themes::control(dc, symbol, r(24, t, 50, b), if dev.default { pal().accent } else { pal().dim }, DT_CENTER);
            let status = match dev.state {
                EndpointState::Disabled => labels::disabled(),
                EndpointState::Unplugged => labels::unplugged(),
                EndpointState::Missing => labels::missing(),
                EndpointState::Active if page.route() => if dev.default { labels::selected() } else { "" },
                EndpointState::Active => if dev.default { labels::default() } else { labels::make_default() },
            };
            SelectObject(dc, name);
            let label = if status.is_empty() { r(54, t, end - 4, b) } else { r(54, t + 8, end - 4, t + 30) };
            text(dc, &dev.name, label, if active { pal().text } else { pal().dim }, DT_LEFT | DT_END_ELLIPSIS);
            SelectObject(dc, small);
            text(dc, status, r(54, t + 30, end - 4, b - 8), if active { pal().accent } else { pal().dim }, DT_LEFT | DT_END_ELLIPSIS);
            if let Some(change) = button {
                let armed = devices::CONFIRM.get() == Some(id) && change == Change::Disable;
                let rc = r(right - 92, t + 14, right, b - 14);
                tint(rc, armed || hot == Some(Act::Endpoint(id, change)), armed);
                let label = if armed { labels::confirm() } else if change == Change::Enable { labels::enable() } else { labels::disable() };
                text(dc, label, inset(rc, sc(3)), if armed { BAD } else { pal().text }, DT_CENTER | DT_END_ELLIPSIS);
            }
        }
    });
}
