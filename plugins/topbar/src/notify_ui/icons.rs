//! Vector glyphs, localized action labels, and aspect-preserving thumbnails for notification cards.

use super::*;
use super::draw::CardTheme;
use super::model::{CardAction, ToastCard, ToastSource};

pub(super) fn action_label(act: CardAction, card: &ToastCard) -> String {
    match act {
        CardAction::OpenApp => t!("Открыть приложение", "Open app", ar: "فتح التطبيق", ja: "アプリを開く", pt: "Abrir app", zh: "打开应用", cs: "Otevřít aplikaci", es: "Abrir app", de: "App öffnen", fr: "Ouvrir l’app", tr: "Uygulamayı aç", tw: "開啟應用程式", ko: "앱 열기", uk: "Відкрити програму", pl: "Otwórz aplikację").to_string(),
        CardAction::EditShot if matches!(card.source, ToastSource::ScreenshotSaved { video: true, .. }) => {
            t!("Открыть", "Open", ar: "فتح", ja: "開く", pt: "Abrir", zh: "打开", cs: "Otevřít", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기", uk: "Відкрити", pl: "Otwórz").to_string()
        }
        CardAction::EditShot => t!("Изменить", "Edit", ar: "تحرير", ja: "編集", pt: "Editar", zh: "编辑", es: "Editar", de: "Bearbeiten", fr: "Modifier", tr: "Düzenle", tw: "編輯", ko: "편집", uk: "Змінити", pl: "Edytuj").to_string(),
        CardAction::RetryCopy => t!("Повторить", "Retry copy", ar: "إعادة النسخ", ja: "再コピー", pt: "Copiar de novo", zh: "重试复制", es: "Reintentar", de: "Erneut kop.", fr: "Réessayer", tr: "Tekrar kopyala", tw: "重試複製", ko: "다시 복사", uk: "Повторити", pl: "Skopiuj ponownie").to_string(),
        CardAction::CopySaved => t!("Копировать", "Copy", ar: "نسخ", ja: "コピー", pt: "Copiar", zh: "复制", es: "Copiar", de: "Kopieren", fr: "Copier", tr: "Kopyala", tw: "複製", ko: "복사", uk: "Копіювати", pl: "Kopiuj").to_string(),
        CardAction::ToggleExpand if card.expanded => t!("Свернуть", "Less", ar: "أقل", ja: "折りたたむ", pt: "Menos", zh: "收起", es: "Menos", de: "Weniger", fr: "Réduire", tr: "Daralt", tw: "收合", ko: "접기", uk: "Згорнути", pl: "Mniej").to_string(),
        CardAction::ToggleExpand => t!("Ещё", "More", ar: "المزيد", ja: "もっと見る", pt: "Mais", zh: "展开", es: "Más", de: "Mehr", fr: "Plus", tr: "Daha fazla", tw: "展開", ko: "더 보기", uk: "Більше", pl: "Więcej").to_string(),
        _ => String::new(),
    }
}

pub(super) fn more_label(count: usize) -> String {
    tf!("+{} ещё", "+{} more", ar: "+{} أخرى", ja: "ほか {} 件", pt: "+{} mais", zh: "另有 {} 条", es: "+{} más", de: "+{} weitere", fr: "+{} autres", tr: "+{} daha", tw: "另有 {} 則", ko: "+{}개 더", uk: "+{} ще", pl: "+{} więcej", count)
}

pub(super) fn clear_all_label() -> String {
    t!("Очистить", "Clear all", ar: "مسح الكل", ja: "すべて消去", pt: "Limpar", zh: "全部清除", es: "Borrar", de: "Leeren", fr: "Effacer", tr: "Temizle", tw: "全部清除", ko: "모두 지우기", uk: "Очистити", pl: "Wyczyść wszystko").to_string()
}

pub(super) fn argb(c: u32, a: u8) -> u32 {
    (a as u32) << 24 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

#[derive(Clone, Copy)]
pub(super) enum BadgeGlyph {
    Bell,
    Battery,
    Clock,
    Tray,
    Camera,
    Video,
    Close,
    Folder,
}

unsafe fn stroke_lines(path: *mut GpPath, o: (f32, f32), k: f32, pts: &[(f32, f32)], close: bool) {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipAddPathLine2, GdipClosePathFigure, GdipStartPathFigure, PointF};
    let v: Vec<PointF> = pts.iter().map(|&(x, y)| PointF { X: o.0 + x * k, Y: o.1 + y * k }).collect();
    GdipStartPathFigure(path);
    GdipAddPathLine2(path, v.as_ptr(), v.len() as i32);
    if close {
        GdipClosePathFigure(path);
    }
}

unsafe fn stroke_rrect(path: *mut GpPath, o: (f32, f32), k: f32, x: f32, y: f32, w: f32, h: f32, d: f32) {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipAddPathArc, GdipClosePathFigure, GdipStartPathFigure};
    let (x, y, w, h, d) = (o.0 + x * k, o.1 + y * k, w * k, h * k, d * k);
    GdipStartPathFigure(path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
}

pub(super) unsafe fn draw_glyph(dc: HDC, glyph: BadgeGlyph, r: RECT, color: u32) {
    use windows_sys::Win32::Graphics::GdiPlus::{
        FillModeAlternate, GdipAddPathEllipse, GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1, GdipDeleteGraphics,
        GdipDeletePath, GdipDeletePen, GdipDrawPath, GdipSetPenEndCap, GdipSetPenLineJoin, GdipSetPenStartCap,
        GdipSetPixelOffsetMode, GdipSetSmoothingMode, LineCapRound, LineJoinRound, PixelOffsetModeHalf,
        SmoothingModeAntiAlias, UnitPixel,
    };
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return draw_glyph_gdi(dc, glyph, r, color);
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let (rw, rh) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let side = rw.min(rh).max(1.0);
    let (o, k) = ((r.left as f32 + (rw - side) * 0.5, r.top as f32 + (rh - side) * 0.5), side / 24.0);
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    if !path.is_null() {
        match glyph {
            BadgeGlyph::Bell => {
                stroke_lines(path, o, k, &[(6.0, 16.0), (6.0, 10.0), (8.0, 5.5), (12.0, 4.0), (16.0, 5.5), (18.0, 10.0), (18.0, 16.0), (20.0, 17.5), (4.0, 17.5)], true);
                stroke_lines(path, o, k, &[(10.0, 19.5), (12.0, 21.0), (14.0, 19.5)], false);
            }
            BadgeGlyph::Battery => {
                stroke_rrect(path, o, k, 2.5, 7.0, 16.5, 10.0, 2.2);
                stroke_lines(path, o, k, &[(21.0, 10.0), (21.0, 14.0)], false);
                stroke_lines(path, o, k, &[(6.5, 10.0), (6.5, 14.0)], false);
            }
            BadgeGlyph::Clock => {
                GdipAddPathEllipse(path, o.0 + 3.5 * k, o.1 + 3.5 * k, 17.0 * k, 17.0 * k);
                stroke_lines(path, o, k, &[(12.0, 7.5), (12.0, 12.2), (15.5, 14.2)], false);
            }
            BadgeGlyph::Tray => {
                stroke_rrect(path, o, k, 3.0, 4.5, 18.0, 13.0, 3.0);
                stroke_lines(path, o, k, &[(8.5, 17.5), (6.5, 21.0), (12.0, 17.5)], false);
            }
            BadgeGlyph::Camera => {
                stroke_rrect(path, o, k, 2.5, 7.0, 19.0, 12.5, 2.5);
                stroke_lines(path, o, k, &[(8.0, 7.0), (9.5, 4.2), (14.5, 4.2), (16.0, 7.0)], false);
                GdipAddPathEllipse(path, o.0 + 8.5 * k, o.1 + 9.5 * k, 7.0 * k, 7.0 * k);
            }
            BadgeGlyph::Video => {
                stroke_rrect(path, o, k, 2.5, 6.5, 13.5, 11.0, 2.4);
                stroke_lines(path, o, k, &[(16.0, 10.0), (21.5, 7.5), (21.5, 16.5), (16.0, 14.0)], true);
            }
            BadgeGlyph::Folder => {
                stroke_lines(path, o, k, &[(21.5, 18.5), (19.5, 20.5), (4.5, 20.5), (2.5, 18.5), (2.5, 5.5), (4.5, 3.5), (9.0, 3.5), (11.0, 6.0), (19.5, 6.0), (21.5, 8.0)], true);
            }
            BadgeGlyph::Close => {
                stroke_lines(path, o, k, &[(6.5, 6.5), (17.5, 17.5)], false);
                stroke_lines(path, o, k, &[(17.5, 6.5), (6.5, 17.5)], false);
            }
        }
        let mut pen: *mut GpPen = null_mut();
        GdipCreatePen1(argb(color, 255), (2.0 * k).max(1.1), UnitPixel, &mut pen);
        if !pen.is_null() {
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            GdipSetPenLineJoin(pen, LineJoinRound);
            GdipDrawPath(g, pen, path);
            GdipDeletePen(pen);
        }
        GdipDeletePath(path);
    }
    GdipDeleteGraphics(g);
}

/// Minimal GDI fallback so dismiss, reminder, battery, and status glyphs never vanish if GDI+ is unavailable.
unsafe fn draw_glyph_gdi(dc: HDC, glyph: BadgeGlyph, r: RECT, color: u32) {
    let (rw, rh) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let side = rw.min(rh).max(1.0);
    let (ox, oy, k) = (r.left as f32 + (rw - side) * 0.5, r.top as f32 + (rh - side) * 0.5, side / 24.0);
    let pt = |x: f32, y: f32| ((ox + x * k).round() as i32, (oy + y * k).round() as i32);
    let pen = CreatePen(PS_SOLID, (2.0 * k).round().max(1.0) as i32, color);
    if pen.is_null() { return; }
    let (op, ob) = (SelectObject(dc, pen), SelectObject(dc, GetStockObject(NULL_BRUSH)));
    let line = |a: (f32, f32), b: (f32, f32)| {
        let (x0, y0) = pt(a.0, a.1);
        let (x1, y1) = pt(b.0, b.1);
        MoveToEx(dc, x0, y0, null_mut());
        LineTo(dc, x1, y1);
    };
    let box_r = |x: f32, y: f32, w: f32, h: f32| {
        let (x0, y0) = pt(x, y);
        let (x1, y1) = pt(x + w, y + h);
        Rectangle(dc, x0, y0, x1, y1);
    };
    match glyph {
        BadgeGlyph::Close => { line((6.5, 6.5), (17.5, 17.5)); line((17.5, 6.5), (6.5, 17.5)); }
        BadgeGlyph::Battery => { box_r(2.5, 7.0, 16.5, 10.0); line((21.0, 10.0), (21.0, 14.0)); line((6.5, 10.0), (6.5, 14.0)); }
        BadgeGlyph::Clock => {
            let (x0, y0) = pt(3.5, 3.5);
            let (x1, y1) = pt(20.5, 20.5);
            Ellipse(dc, x0, y0, x1, y1);
            line((12.0, 7.5), (12.0, 12.2));
            line((12.0, 12.2), (15.5, 14.2));
        }
        BadgeGlyph::Camera => {
            box_r(2.5, 7.0, 19.0, 12.5);
            let (x0, y0) = pt(8.5, 9.5);
            let (x1, y1) = pt(15.5, 16.5);
            Ellipse(dc, x0, y0, x1, y1);
        }
        BadgeGlyph::Video => { box_r(2.5, 6.5, 13.5, 11.0); line((16.0, 10.0), (21.5, 7.5)); line((21.5, 7.5), (21.5, 16.5)); line((21.5, 16.5), (16.0, 14.0)); }
        BadgeGlyph::Bell => { box_r(6.0, 5.0, 12.0, 12.5); line((4.0, 17.5), (20.0, 17.5)); line((10.0, 20.0), (14.0, 20.0)); }
        BadgeGlyph::Tray => { box_r(3.0, 4.5, 18.0, 13.0); line((8.5, 17.5), (6.5, 21.0)); line((6.5, 21.0), (12.0, 17.5)); }
        BadgeGlyph::Folder => { box_r(2.5, 5.5, 19.0, 14.5); line((2.5, 5.5), (9.5, 5.5)); }
    }
    SelectObject(dc, op);
    SelectObject(dc, ob);
    DeleteObject(pen);
}

pub(super) fn source_badge(src: &ToastSource, theme: &CardTheme) -> (BadgeGlyph, u32) {
    match src {
        ToastSource::App { .. } => (BadgeGlyph::Bell, theme.accent),
        ToastSource::ScreenshotAuto { copied: false, .. } => (BadgeGlyph::Camera, theme.bad),
        ToastSource::ScreenshotAuto { .. } => (BadgeGlyph::Camera, theme.good),
        ToastSource::ScreenshotSaved { video: true, .. } => (BadgeGlyph::Video, theme.accent),
        ToastSource::ScreenshotSaved { .. } => (BadgeGlyph::Camera, theme.good),
        ToastSource::LowBattery { .. } => (BadgeGlyph::Battery, theme.bad),
        ToastSource::Reminder => (BadgeGlyph::Clock, theme.warn),
        ToastSource::TrayBalloon => (BadgeGlyph::Tray, theme.accent),
    }
}

pub(super) fn fit_rect(sw: i32, sh: i32, dw: i32, dh: i32) -> (i32, i32, i32, i32) {
    if sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0 {
        return (0, 0, dw.max(0), dh.max(0));
    }
    let k = (dw as f64 / sw as f64).min(dh as f64 / sh as f64);
    let w = (sw as f64 * k).round().max(1.0) as i32;
    let h = (sh as f64 * k).round().max(1.0) as i32;
    ((dw - w) / 2, (dh - h) / 2, w.min(dw), h.min(dh))
}

pub(super) unsafe fn draw_thumb(dc: HDC, r: RECT, hb: Option<HBITMAP>, video: bool, theme: &CardTheme, scale: f32) {
    let d = if theme.square { 0.5 } else { 14.0 * scale };
    island_rrect(dc, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32, d, argb(theme.hover, 255));
    let mut drew = false;
    if let Some(hb) = hb {
        let mut bm: BITMAP = zeroed();
        if GetObjectW(hb as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut _) > 0 && bm.bmWidth > 0 && bm.bmHeight > 0 {
            let rad = if theme.square { 0 } else { (14.0 * scale).round() as i32 };
            let rgn = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, rad, rad);
            let saved = SaveDC(dc);
            SelectClipRgn(dc, rgn);
            let (dx, dy, dw, dh) = fit_rect(bm.bmWidth, bm.bmHeight, r.right - r.left, r.bottom - r.top);
            let mdc = CreateCompatibleDC(dc);
            if !mdc.is_null() {
                let old = SelectObject(mdc, hb as _);
                SetStretchBltMode(dc, HALFTONE);
                SetBrushOrgEx(dc, 0, 0, null_mut());
                drew = StretchBlt(dc, r.left + dx, r.top + dy, dw, dh, mdc, 0, 0, bm.bmWidth, bm.bmHeight, SRCCOPY) != 0;
                SelectObject(mdc, old);
                DeleteDC(mdc);
            }
            RestoreDC(dc, saved);
            DeleteObject(rgn);
        }
    }
    if !drew {
        let side = (26.0 * scale).round() as i32;
        let gr = RECT { left: (r.left + r.right - side) / 2, top: (r.top + r.bottom - side) / 2, right: (r.left + r.right + side) / 2, bottom: (r.top + r.bottom + side) / 2 };
        draw_glyph(dc, if video { BadgeGlyph::Video } else { BadgeGlyph::Camera }, gr, theme.dim);
    }
    island_rrect_stroke(dc, r.left as f32 + 0.5, r.top as f32 + 0.5, (r.right - r.left - 1) as f32, (r.bottom - r.top - 1) as f32, d, argb(theme.line, 255), 1.0);
}

pub(super) unsafe fn island_rrect(dc: HDC, x: f32, y: f32, w: f32, h: f32, d: f32, col_argb: u32) {
    crate::island::gp_rounded(dc, x, y, w, h, d, false, col_argb);
}

pub(super) unsafe fn island_rrect_stroke(dc: HDC, x: f32, y: f32, w: f32, h: f32, d: f32, col_argb: u32, stroke: f32) {
    use windows_sys::Win32::Graphics::GdiPlus::{
        FillModeAlternate, GdipAddPathArc, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1,
        GdipDeleteGraphics, GdipDeletePath, GdipDeletePen, GdipDrawPath, GdipSetPixelOffsetMode,
        GdipSetSmoothingMode, PixelOffsetModeHalf, SmoothingModeAntiAlias, UnitPixel,
    };
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let d = d.min(w).min(h).max(0.5);
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    if !path.is_null() {
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        let mut pen: *mut GpPen = null_mut();
        GdipCreatePen1(col_argb, stroke, UnitPixel, &mut pen);
        if !pen.is_null() {
            GdipDrawPath(g, pen, path);
            GdipDeletePen(pen);
        }
        GdipDeletePath(path);
    }
    GdipDeleteGraphics(g);
}
