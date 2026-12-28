//! Per-thread reusable raster scratch buffers, DPI-keyed font handles, and collision-free card content cache.

use super::card::{CardFonts, Dib};
use super::draw::{CardTheme, RenderCard};
use super::model::{CardAction, MAX_VISIBLE, ToastSource};
use super::*;

#[derive(PartialEq, Eq)]
pub(super) struct CardCacheKey {
    uid: u64,
    tw: i32,
    th: i32,
    scale_k: i32,
    hot: Option<CardAction>,
    pressed: Option<CardAction>,
    expanded: bool,
    copied: bool,
    has_bmp: bool,
    video: bool,
    thumb: usize,
    icon: usize,
    bg: u32,
    line: u32,
    hover: u32,
    accent: u32,
    on_accent: u32,
    text: u32,
    dim: u32,
    square: bool,
    light: bool,
    opacity: u8,
    glows: Option<[u32; 3]>,
    title: String,
    body: String,
    app: String,
    time: String,
    feedback: Option<String>,
}

fn source_flags(src: &ToastSource) -> (bool, bool, bool) {
    match *src {
        ToastSource::ScreenshotAuto { copied, has_bmp, .. } => (copied, has_bmp, false),
        ToastSource::ScreenshotSaved { video, .. } => (false, false, video),
        _ => (false, false, false),
    }
}

impl CardCacheKey {
    fn from_item(item: &RenderCard<'_>, theme: &CardTheme, scale: f32, tw: i32, th: i32) -> Self {
        let c = item.card;
        let (copied, has_bmp, video) = source_flags(&c.source);
        Self {
            uid: c.uid, tw, th, scale_k: (scale.max(0.5) * 100.0).round() as i32,
            hot: item.hot, pressed: item.pressed, expanded: c.expanded, copied, has_bmp, video,
            thumb: item.thumb.map_or(0, |h| h as usize), icon: item.app_icon.map_or(0, |h| h as usize),
            bg: theme.bg, line: theme.line, hover: theme.hover, accent: theme.accent, on_accent: theme.on_accent,
            text: theme.text, dim: theme.dim, square: theme.square, light: theme.light, opacity: theme.opacity, glows: theme.glows,
            title: c.title.clone(), body: c.body.clone(), app: c.app.clone(), time: c.time.clone(),
            feedback: c.feedback.clone(),
        }
    }

    fn matches(&self, item: &RenderCard<'_>, theme: &CardTheme, scale: f32, tw: i32, th: i32) -> bool {
        let c = item.card;
        let (copied, has_bmp, video) = source_flags(&c.source);
        self.uid == c.uid && self.tw == tw && self.th == th && self.scale_k == (scale.max(0.5) * 100.0).round() as i32
            && self.hot == item.hot && self.pressed == item.pressed && self.expanded == c.expanded
            && self.copied == copied && self.has_bmp == has_bmp && self.video == video
            && self.thumb == item.thumb.map_or(0, |h| h as usize) && self.icon == item.app_icon.map_or(0, |h| h as usize)
            && self.bg == theme.bg && self.line == theme.line && self.hover == theme.hover && self.accent == theme.accent
            && self.on_accent == theme.on_accent && self.text == theme.text && self.dim == theme.dim
            && self.square == theme.square && self.light == theme.light && self.opacity == theme.opacity && self.glows == theme.glows
            && self.title == c.title && self.body == c.body && self.app == c.app && self.time == c.time
    }
}

#[derive(Default)]
pub(super) struct RenderScratch {
    pub(super) out: Vec<u32>,
    pub(super) fonts: Option<(i32, CardFonts)>,
    pub(super) cards: Vec<(CardCacheKey, Dib)>,
    pub(super) mask_dib: Option<Dib>,
    pub(super) inner_dib: Option<Dib>,
}

impl RenderScratch {
    pub(super) unsafe fn ensure_fonts(slot: &mut Option<(i32, CardFonts)>, scale: f32) -> &CardFonts {
        let key = (scale.max(0.5) * 100.0).round() as i32;
        if slot.as_ref().is_none_or(|(k, _)| *k != key) { *slot = Some((key, CardFonts::new(scale))); }
        &slot.as_ref().unwrap().1
    }

    pub(super) unsafe fn ensure_dib(slot: &mut Option<Dib>, screen: HDC, w: i32, h: i32) -> Option<&mut Dib> {
        if slot.as_ref().is_none_or(|d| d.w != w || d.h != h) { *slot = Dib::new(screen, w, h); }
        let d = slot.as_mut()?;
        d.slice_mut().fill(0);
        Some(d)
    }

    pub(super) unsafe fn cached_card<'a>(cards: &'a mut Vec<(CardCacheKey, Dib)>, screen: HDC, item: &RenderCard<'_>, theme: &CardTheme, fonts: &CardFonts, scale: f32, tw: i32, th: i32) -> Option<&'a [u32]> {
        if let Some(pos) = cards.iter().position(|(k, _)| k.matches(item, theme, scale, tw, th)) {
            return Some(cards[pos].1.slice());
        }
        let mut dib = if let Some(pos) = cards.iter().position(|(k, _)| k.uid == item.card.uid) {
            cards.remove(pos).1
        } else if cards.len() >= MAX_VISIBLE {
            cards.remove(0).1
        } else {
            Dib::new(screen, tw, th)?
        };
        if dib.w != tw || dib.h != th { dib = Dib::new(screen, tw, th)?; }
        if !super::card::draw_card_content(&mut dib, item, theme, fonts, scale) { return None; }
        cards.push((CardCacheKey::from_item(item, theme, scale, tw, th), dib));
        Some(cards.last().unwrap().1.slice())
    }

    pub(super) fn prep_out(out: &mut Vec<u32>, bw: i32, bh: i32) -> &mut [u32] {
        let len = (bw.max(1) as usize) * (bh.max(1) as usize);
        out.clear();
        out.resize(len, 0);
        out.as_mut_slice()
    }
}

thread_local! {
    pub(super) static SCRATCH: RefCell<RenderScratch> = RefCell::new(RenderScratch::default());
}

pub(super) fn clear_scratch() { SCRATCH.with_borrow_mut(|s| *s = RenderScratch::default()); }
