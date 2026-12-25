//! Painting the Security home card grid.

use super::cards::{card_rect, shown_cards};
use super::icons::draw_card_art;
use super::*;

thread_local! {
    static CARD_TITLE_FONT: std::cell::Cell<(i32, bool, isize)> = const { std::cell::Cell::new((0, false, 0)) };
}

fn card_title_font(dpi: i32, mono: bool) -> isize {
    CARD_TITLE_FONT.with(|cell| {
        let (d, m, f) = cell.get();
        if f != 0 && d == dpi && m == mono {
            return f;
        }
        if f != 0 {
            unsafe { DeleteObject(f as _) };
        }
        let face = winrust_common::style::ui_face();
        let nf = unsafe { CreateFontW(-((13.5 * dpi as f32 / 96.0).round() as i32), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr()) as isize };
        cell.set((dpi, mono, nf));
        nf
    })
}


pub(crate) fn subtitle() -> &'static str {
    t!("Состояние безопасности и работоспособности устройства.", "See what's happening with the security and health of your device.", ja: "デバイスのセキュリティと正常性の状態を確認できます。", pt: "Veja a segurança e integridade do seu dispositivo.", zh: "查看设备的安全性和运行状况。", es: "Consulta la seguridad y el estado de tu dispositivo.", de: "Sicherheits- und Integritätsstatus Ihres Geräts.", fr: "Consultez la sécurité et l’état de votre appareil.", tr: "Cihazınızın güvenlik ve sağlık durumunu görün.", tw: "查看裝置的安全性與健康情況。", ko: "장치의 보안 및 상태를 확인하세요.", uk: "Стан безпеки та працездатності пристрою.")
}

/// The cards; the header above them is the window's own. `scroll` in device px.
pub(crate) unsafe fn paint_home(dc: HDC, a: &App, t: &Theme, cw: i32, ch: i32, scroll: i32) {
    let p = |v: i32| v * a.dpi / 96;
    let rd = |v: i32| if t.square { 0 } else { p(v) };
    let small = a.fonts[3];
    let card_title = card_title_font(a.dpi, a.mono);
    unsafe {
        let glyph = if t.light { rgb(0, 120, 212) } else { rgb(110, 205, 255) };
        let sub_fg = mix(t.dim, t.fg, 0.12);
        let hint = mix(t.dim, t.fg, 0.48);
        let list = shown_cards();
        for (i, c) in list.iter().enumerate() {
            let r = card_rect(i, cw, a.dpi, scroll);
            if r.bottom < p(HEAD) || r.top > ch {
                continue;
            }
            let hot = a.hover == Some(i);
            glass::with_canvas(dc, |g| {
                glass::card(g, r, t, rd(28));
                if hot {
                    glass::chosen(g, r, t, rd(28));
                }
            });
            draw_card_art(dc, r, i, c.badge, matches!(c.target, CardTarget::Uri(_)), a.dpi, t.card, glyph, if hot { t.accent } else { hint });

            // Title (13.5px Semibold, fixed 2-line slot so every subtitle aligns horizontally across the row)
            let mut tr = RECT { left: r.left + p(16), top: r.top + p(70), right: r.right - p(14), bottom: r.top + p(113) };
            SelectObject(dc, card_title as _);
            SetBkMode(dc, TRANSPARENT as _);
            SetTextColor(dc, t.fg);
            DrawTextW(dc, wide(&c.title).as_ptr(), -1, &mut tr, DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS);

            // Subtitle (aligned baseline across row, wrapped cleanly)
            let mut sr = RECT { left: r.left + p(16), top: r.top + p(115), right: r.right - p(28), bottom: r.bottom - p(16) };
            SelectObject(dc, small as _);
            SetTextColor(dc, sub_fg);
            DrawTextW(dc, wide(&c.sub).as_ptr(), -1, &mut sr, DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS);
        }
    }
}
