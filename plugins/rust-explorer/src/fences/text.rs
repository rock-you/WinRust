use super::*;

pub(crate) const MAX_ICON_LABEL_LINES: usize = 2;

thread_local! {
    static FENCE_TEXT_FONT: std::cell::RefCell<(u32, i32, String, isize)> = const { std::cell::RefCell::new((u32::MAX, 0, String::new(), 0)) };
    static FENCE_LINE_H: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    static WRAPPED_ICON_LABELS: std::cell::RefCell<std::collections::HashMap<(String, i32, usize), Vec<String>>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Measures with the very DirectWrite font used to paint fence labels, not GDI metrics that could wrap at a slightly
/// different character. Used only when a wrapping result is not in the cache yet.
pub(crate) unsafe fn measure_fence_text(dc: HDC, s: &str) -> (i32, i32) {
    unsafe {
        let font = fence_text_font();
        let old = SelectObject(dc, font as HGDIOBJ);
        let size = winrust_common::dwrite::measure_text(dc, s, 0, DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, old);
        size
    }
}

pub(crate) unsafe fn fence_line_height(dc: HDC) -> i32 {
    let hit = FENCE_LINE_H.with(|h| h.get());
    if hit > 0 { return hit; }
    let h = unsafe { measure_fence_text(dc, "Ag国").1 }.max(1);
    FENCE_LINE_H.with(|slot| slot.set(h));
    h
}

/// Applies desktop `wrap_label` to a fence icon caption: CJK breaks between characters, Latin words stay together
/// until a word must be split, and a caption that still overflows ends its last allowed line with a single ellipsis.
/// `max_lines == usize::MAX` keeps every line without ellipsis for a selected icon's expanded label.
pub(crate) unsafe fn wrapped_icon_label(dc: HDC, label: &str, max_w: i32, max_lines: usize) -> Vec<String> {
    let key = (label.to_string(), max_w, max_lines);
    if let Some(hit) = WRAPPED_ICON_LABELS.with_borrow(|m| m.get(&key).cloned()) { return hit; }
    let lines = desk_alpha::wrap_label(label, max_w, max_lines, &|part| unsafe { measure_fence_text(dc, part).0 });
    WRAPPED_ICON_LABELS.with_borrow_mut(|m| {
        if m.len() >= 1024 { m.clear(); }
        m.insert(key, lines.clone());
    });
    lines
}

/// GDI HFONT only supplies family/size/weight to the shared DirectWrite renderer. Regular 400 matches the clock's
/// date line and the fence's previous GDI+ FontStyleRegular; weight is not synthesized by a dark halo.
pub(crate) unsafe fn fence_text_font() -> HFONT {
    // desktop label_font_px() is a physical height at the primary monitor's DPI; convert it back to
    // DIP before ui::font() scales it for this window, so fences match the desktop labels at 100/200/250%.
    let dpi = ui::dpi_default().max(96);
    let dip = (unsafe { desk_alpha::label_font_px() } * 96.0 / dpi as f32).round().max(9.0) as i32;
    let face = winrust_common::style::custom_ui_font().unwrap_or_else(|| ui_face().to_string());
    let key = (ui::dpi_gen(), dip, face);
    FENCE_TEXT_FONT.with_borrow_mut(|slot| {
        if slot.3 != 0 && slot.0 == key.0 && slot.1 == key.1 && slot.2 == key.2 {
            return slot.3 as HFONT;
        }
        FENCE_LINE_H.with(|h| h.set(0));
        WRAPPED_ICON_LABELS.with_borrow_mut(|m| m.clear());
        let font = ui::font(key.1, 400, &key.2) as HFONT;
        *slot = (key.0, key.1, key.2, font as isize);
        font
    })
}

/// Draws fence text with DirectWrite through the shared `winrust_common::dwrite` renderer, on a premultiplied-alpha
/// grayscale scratch target. Returns false when Direct2D/DirectWrite could not render (the caller then uses GDI+).
pub(crate) unsafe fn draw_text_native(dc: HDC, s: &str, r: RECT, colorref: u32, left: bool) -> bool {
    unsafe {
        let _pm = winrust_common::dwrite::premultiplied_scope(true);
        let font = fence_text_font();
        let old = SelectObject(dc, font as HGDIOBJ);
        let flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | if left { DT_LEFT } else { DT_CENTER };
        let ok = winrust_common::dwrite::draw_text(dc, s, r, colorref, flags);
        SelectObject(dc, old);
        ok
    }
}

/// GDI+ fallback for systems where DirectWrite/Direct2D is unavailable; centred or left-aligned in `r`.
pub(crate) unsafe fn draw_text_gp(dc: HDC, s: &str, r: RECT, colorref: u32, left: bool) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
    let Some(t) = gp_text() else { return };
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() { return; }
    GdipSetTextRenderingHint(g, TextRenderingHintClearTypeGridFit);
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(0xFF00_0000 | (colorref & 255) << 16 | (colorref & 0xFF00) | (colorref >> 16 & 255), &mut br);
    let rf = RectF { X: r.left as f32, Y: r.top as f32, Width: (r.right - r.left).max(1) as f32, Height: (r.bottom - r.top).max(1) as f32 };
    let wide: Vec<u16> = s.encode_utf16().chain([0]).collect();
    if left { GdipSetStringFormatAlign(t.fmt, StringAlignmentNear); }
    GdipDrawString(g, wide.as_ptr(), -1, t.font, &rf, t.fmt, br as *mut GpBrush);
    if left { GdipSetStringFormatAlign(t.fmt, StringAlignmentCenter); }
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
    }
}

/// Copies an already-sized premultiplied RGBA icon bitmap from the shared high-DPI cache onto a scratch DC. Drawing
/// the cached GpBitmap directly avoids the lossy GpBitmap -> HICON -> GpBitmap conversion for shell-provided icons.
pub(crate) unsafe fn draw_cached_icon_gp(dc: HDC, bitmap: *mut windows_sys::Win32::Graphics::GdiPlus::GpBitmap, px: i32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
    if bitmap.is_null() { return; }
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() { return; }
    GdipSetInterpolationMode(g, InterpolationModeNearestNeighbor); // cache entry is already rendered at exactly px
    GdipDrawImageRectI(g, bitmap as *mut GpImage, 0, 0, px, px);
    GdipDeleteGraphics(g);
    }
}

/// The GDI+ text tools of the fence, opened once per process: the font family from the UI face and a string
/// format (centred, one line, no wrap, ellipsis on overflow). Text is drawn opaque through GDI+ so it never
/// fades with the body's alpha; GDI text on a 32-bit DIB leaves the alpha byte at 0 and would vanish.
pub(crate) struct GpText { fam: *mut windows_sys::Win32::Graphics::GdiPlus::GpFontFamily, font: *mut windows_sys::Win32::Graphics::GdiPlus::GpFont, fmt: *mut windows_sys::Win32::Graphics::GdiPlus::GpStringFormat }
thread_local! { static GP_TEXT: std::cell::RefCell<Option<GpText>> = const { std::cell::RefCell::new(None) }; } // GDI+ handles are not Send

pub(crate) unsafe fn gp_text() -> Option<GpText> {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
    if let Some(t) = GP_TEXT.with_borrow(|s| s.as_ref().map(|t| GpText { fam: t.fam, font: t.font, fmt: t.fmt })) { return Some(t); }
    let px = desk_alpha::label_font_px().max(9.0);
    let face = ui_face();
    let mut fam: *mut GpFontFamily = ptr::null_mut();
    let mut font: *mut GpFont = ptr::null_mut();
    for cand in [face, "Segoe UI"] {
        if GdipCreateFontFamilyFromName(w(cand).as_ptr(), ptr::null_mut(), &mut fam) == 0 && !fam.is_null() {
            if GdipCreateFont(fam, px, FontStyleRegular, UnitPixel, &mut font) == 0 && !font.is_null() { break; }
            GdipDeleteFontFamily(fam);
            fam = ptr::null_mut();
        }
    }
    if font.is_null() { return None; }
    let mut fmt: *mut GpStringFormat = ptr::null_mut();
    GdipCreateStringFormat(0, 0, &mut fmt);
    if !fmt.is_null() {
        GdipSetStringFormatAlign(fmt, StringAlignmentCenter);
        GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
        GdipSetStringFormatTrimming(fmt, StringTrimmingEllipsisCharacter);
        GdipSetStringFormatFlags(fmt, StringFormatFlagsNoWrap);
    }
    let t = GpText { fam, font, fmt };
    GP_TEXT.with_borrow_mut(|s| *s = Some(GpText { fam: t.fam, font: t.font, fmt: t.fmt }));
    Some(t)
    }
}