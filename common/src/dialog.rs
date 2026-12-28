//! Shared WinRust themed modal dialog specs and pure DPI-aware layout math.
mod glass;
mod paint;
mod ui;
pub use ui::{ask, ask_with_theme, paint_preview, paint_preview_with_theme};

/// Optional appearance override so `rust-settings` dialogs inherit its theme/glass surfaces without changing standalone callers.
#[derive(Clone, Copy, Debug)]
pub struct DialogTheme {
    pub bg: u32,
    pub card: u32,
    pub sep: u32,
    pub hover: u32,
    pub accent: u32,
    pub fg: u32,
    pub dim: u32,
    pub light: bool,
    pub square: bool,
    pub glass: bool,
    pub glows: Option<[u32; 3]>,
    pub accent_primary_buttons: bool,
    pub use_style_backdrop: bool,
}

pub const BTN_CANCEL: i32 = 2; // matches Win32 IDCANCEL
pub const BTN_PRIMARY: i32 = 101;
pub const BTN_SECONDARY: i32 = 102;
const WIN_IDOK: i32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Accent,
    Warn,
    Danger,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ButtonLayout {
    Row,
    Stacked,
}

#[derive(Clone, Debug)]
pub struct DialogButton {
    pub id: i32,
    pub label: String,
    pub subtitle: String,
    pub tone: Option<Tone>,
}

impl DialogButton {
    pub fn new(id: i32, label: impl Into<String>, tone: Option<Tone>) -> Self {
        Self { id, label: label.into(), subtitle: String::new(), tone }
    }
    pub fn with_subtitle(id: i32, label: impl Into<String>, subtitle: impl Into<String>, tone: Option<Tone>) -> Self {
        Self { id, label: label.into(), subtitle: subtitle.into(), tone }
    }
}

#[derive(Clone, Debug)]
pub struct DialogSpec {
    pub title: String,
    pub brand: String,
    pub heading: String,
    pub body: String,
    pub bullets: Vec<String>,
    pub icon: &'static str,
    pub icon_tone: Tone,
    pub layout: ButtonLayout,
    pub default_id: i32,
    pub buttons: Vec<DialogButton>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RectPx {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl RectPx {
    pub fn w(self) -> i32 { (self.r - self.l).max(0) }
    pub fn h(self) -> i32 { (self.b - self.t).max(0) }
}

#[derive(Clone, Debug)]
pub struct DialogLayout {
    pub width: i32,
    pub height: i32,
    pub badge: RectPx,
    pub brand: RectPx,
    pub heading: RectPx,
    pub body: RectPx,
    pub card: Option<RectPx>,
    pub bullets: Vec<RectPx>,
    pub footer_top: i32,
    pub stacked: bool,
    pub buttons: Vec<(i32, RectPx)>,
}

/// Logical pixel -> device pixel helper (matches `plugins/topbar/src/power/dialog.rs`).
pub fn scale_px(n: i32, dpi: i32) -> i32 {
    (n * dpi.max(96) + 48) / 96
}

/// Resolves WM_COMMAND ID: Enter sends IDOK (1) even with no OK button, meaning the focused button.
/// Never falls through to a destructive action when focus is unknown (0).
pub fn answer(cmd_id: i32, focused_id: i32, default_id: i32) -> i32 {
    if cmd_id != WIN_IDOK {
        cmd_id
    } else if focused_id != 0 {
        focused_id
    } else {
        default_id
    }
}

/// Measures text via `measure(text, max_w, size_logical, weight, multiline) -> (w, h)`.
pub fn compute_layout(
    spec: &DialogSpec,
    dpi: i32,
    max_w: i32,
    measure: impl Fn(&str, i32, i32, i32, bool) -> (i32, i32),
) -> DialogLayout {
    let p = |n: i32| scale_px(n, dpi);
    let stacked_pref = spec.layout == ButtonLayout::Stacked;
    let base_w = p(if stacked_pref { 500 } else { 468 });
    let max_dialog_w = max_w.max(p(320));
    let mut width = base_w.min(max_dialog_w);

    let pad_x = p(24);
    let gap = p(10);
    // In Row layout, widen slightly if button labels need more space, or fall back to Stacked.
    let mut btn_widths: Vec<i32> = spec.buttons.iter().map(|b| {
        let (lw, _) = measure(&b.label, max_dialog_w, 13, 600, false);
        (lw + p(32)).max(p(96))
    }).collect();
    let row_need: i32 = btn_widths.iter().sum::<i32>() + gap * (spec.buttons.len().saturating_sub(1) as i32);
    let mut stacked = stacked_pref;
    if !stacked {
        let fit_w = (row_need + pad_x * 2).min(p(560)).min(max_dialog_w);
        if fit_w > width { width = fit_w; }
        if row_need > width - pad_x * 2 {
            stacked = true;
        }
    }

    let inner_w = (width - pad_x * 2).max(p(200));
    let badge_sz = p(44);
    let badge = RectPx { l: pad_x, t: p(22), r: pad_x + badge_sz, b: p(22) + badge_sz };
    let text_x = badge.r + p(16);
    let text_w = (width - pad_x - text_x).max(p(120));

    let brand = RectPx { l: text_x, t: p(20), r: width - pad_x, b: p(20) + p(18) };
    let (_, hh) = measure(&spec.heading, text_w, 18, 600, true);
    let heading = RectPx { l: text_x, t: brand.b + p(2), r: width - pad_x, b: brand.b + p(2) + hh.max(p(24)) };

    let mut y = badge.b.max(heading.b) + p(14);
    let (_, bh) = measure(&spec.body, inner_w, 13, 400, true);
    let body = RectPx { l: pad_x, t: y, r: width - pad_x, b: y + bh.max(p(18)) };
    y = body.b;

    let mut bullet_rects = Vec::new();
    let card = if !spec.bullets.is_empty() {
        y += p(14);
        let card_top = y;
        let cp = p(14);
        let dot_w = p(14);
        let bw = (inner_w - cp * 2 - dot_w).max(p(100));
        let mut by = card_top + cp;
        for (i, line) in spec.bullets.iter().enumerate() {
            if i > 0 { by += p(8); }
            let (_, lh) = measure(line, bw, 12, 400, true);
            bullet_rects.push(RectPx { l: pad_x + cp + dot_w, t: by, r: width - pad_x - cp, b: by + lh.max(p(17)) });
            by += lh.max(p(17));
        }
        let card_bot = by + cp;
        y = card_bot;
        Some(RectPx { l: pad_x, t: card_top, r: width - pad_x, b: card_bot })
    } else {
        None
    };

    let footer_top = y + p(20);
    let mut fy = footer_top + p(16);
    let mut buttons = Vec::new();
    if stacked {
        for (i, b) in spec.buttons.iter().enumerate() {
            if i > 0 { fy += p(8); }
            let (_, lh) = measure(&b.label, inner_w - p(28), 13, 600, true);
            let sub_h = if b.subtitle.is_empty() {
                0
            } else {
                p(2) + measure(&b.subtitle, inner_w - p(28), 12, 400, true).1.max(p(16))
            };
            let bh_btn = (lh.max(p(18)) + sub_h + p(18)).max(p(40));
            buttons.push((b.id, RectPx { l: pad_x, t: fy, r: width - pad_x, b: fy + bh_btn }));
            fy += bh_btn;
        }
    } else {
        let mut bx = width - pad_x;
        let bh_btn = p(38);
        // Clamp widths safely so even if a single label exceeded inner_w it stays inside bounds.
        for bw in &mut btn_widths { *bw = (*bw).min(inner_w); }
        for (b, bw) in spec.buttons.iter().zip(btn_widths.iter()).rev() {
            let left = (bx - bw).max(pad_x);
            buttons.push((b.id, RectPx { l: left, t: fy, r: bx, b: fy + bh_btn }));
            bx = left - gap;
        }
        buttons.reverse();
        fy += bh_btn;
    }

    let height = fy + p(16);
    DialogLayout { width, height, badge, brand, heading, body, card, bullets: bullet_rects, footer_top, stacked, buttons }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_measure(s: &str, max_w: i32, size: i32, _wt: i32, multi: bool) -> (i32, i32) {
        let cw = (size * 7) / 10;
        let full = s.chars().count() as i32 * cw;
        if !multi || max_w <= 0 {
            return (full, size + 5);
        }
        let lines = ((full + max_w - 1) / max_w).max(1);
        (full.min(max_w), lines * (size + 5))
    }

    #[test]
    fn enter_maps_to_focused_button_and_defaults_safely() {
        assert_eq!(answer(WIN_IDOK, 0, BTN_CANCEL), BTN_CANCEL);
        assert_eq!(answer(WIN_IDOK, BTN_CANCEL, BTN_CANCEL), BTN_CANCEL);
        assert_eq!(answer(WIN_IDOK, BTN_PRIMARY, BTN_CANCEL), BTN_PRIMARY);
        assert_eq!(answer(BTN_PRIMARY, BTN_CANCEL, BTN_CANCEL), BTN_PRIMARY);
        assert_eq!(answer(BTN_CANCEL, BTN_PRIMARY, BTN_CANCEL), BTN_CANCEL);
    }

    #[test]
    fn long_button_labels_fall_back_from_row_to_stacked() {
        let spec = DialogSpec {
            title: "WinRust".into(),
            brand: "WinRust".into(),
            heading: "Heading".into(),
            body: "Body text".into(),
            bullets: vec!["Item one".into()],
            icon: "\u{E7BA}",
            icon_tone: Tone::Warn,
            layout: ButtonLayout::Row,
            default_id: BTN_CANCEL,
            buttons: vec![
                DialogButton::new(BTN_PRIMARY, "Entwickler-Builds jetzt wirklich aktivieren und fortfahren", Some(Tone::Warn)),
                DialogButton::new(BTN_CANCEL, "Abbrechen und Einstellungen behalten", None),
            ],
        };
        let lo = compute_layout(&spec, 96, 520, fake_measure);
        assert!(lo.stacked, "row buttons wider than max width must stack cleanly");
        assert!(lo.buttons[0].1.b < lo.buttons[1].1.t);
    }

    #[test]
    fn layout_scales_cleanly_at_100_125_and_150_dpi() {
        let spec = DialogSpec {
            title: "WinRust".into(),
            brand: "WinRust".into(),
            heading: "Enable developer builds?".into(),
            body: "Developer builds track main.".into(),
            bullets: vec!["May be unstable.".into(), "No Stable Ed25519 signature.".into()],
            icon: "\u{E7BA}",
            icon_tone: Tone::Warn,
            layout: ButtonLayout::Row,
            default_id: BTN_CANCEL,
            buttons: vec![
                DialogButton::new(BTN_PRIMARY, "Enable developer builds", Some(Tone::Warn)),
                DialogButton::new(BTN_CANCEL, "Cancel", None),
            ],
        };
        let l1 = compute_layout(&spec, 96, 1200, fake_measure);
        let l2 = compute_layout(&spec, 120, 1200, fake_measure);
        let l3 = compute_layout(&spec, 144, 1200, fake_measure);
        assert!(!l1.stacked);
        assert!(l1.height < l2.height && l2.height < l3.height);
        assert!(l1.width <= l2.width && l2.width <= l3.width);
        assert!(l1.card.unwrap().b < l1.footer_top);
        assert!(l3.buttons[0].1.r < l3.buttons[1].1.l);
    }
}
