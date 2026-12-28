//! Pure typed notification card model and action routing.

use std::path::PathBuf;

pub(crate) const MAX_VISIBLE: usize = 4;
pub(crate) const MAX_PENDING: usize = 20;
pub(crate) const DEFAULT_TIMEOUT_MS: u64 = 6000;
pub(crate) const SHOT_TIMEOUT_MS: u64 = 8000;

/// Typed notification origin. First-party providers carry exact IDs so stale cards never act on newer data.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ToastSource {
    App { notif_id: u32, aumid: String },
    ScreenshotAuto { capture_id: u64, copied: bool, w: i32, h: i32, has_bmp: bool },
    ScreenshotSaved { path: PathBuf, size: String, video: bool },
    LowBattery { pct: i32 },
    Reminder,
    TrayBalloon,
}

impl ToastSource {
    pub(crate) fn is_screenshot(&self) -> bool {
        matches!(self, Self::ScreenshotAuto { .. } | Self::ScreenshotSaved { .. })
    }

    pub(crate) fn capture_id(&self) -> Option<u64> {
        match self {
            Self::ScreenshotAuto { capture_id, .. } => Some(*capture_id),
            _ => None,
        }
    }
}

/// Action buttons and card click targets. Third-party replies/buttons are intentionally never fabricated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardAction {
    OpenCard,
    OpenApp,
    EditShot,
    RetryCopy,
    CopySaved,
    OpenFolder,
    ToggleExpand,
    Dismiss,
}

/// One live notification card in the stack.
#[derive(Clone, Debug)]
pub(crate) struct ToastCard {
    pub(crate) uid: u64,
    pub(crate) source: ToastSource,
    pub(crate) app: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) time: String,
    pub(crate) expanded: bool,
    pub(crate) timeout_ms: u64,
    pub(crate) remaining_ms: f32,
    pub(crate) leaving: bool,
    pub(crate) hovered: bool,
    pub(crate) feedback: Option<String>,
}

impl ToastCard {
    pub(crate) fn new(source: ToastSource, app: String, title: String, body: String, time: String, timeout_ms: u64) -> Self {
        let timeout_ms = timeout_ms.max(1000);
        Self { uid: 0, source, app, title, body, time, expanded: false, timeout_ms, remaining_ms: timeout_ms as f32, leaving: false, hovered: false, feedback: None }
    }

    pub(crate) fn can_expand(&self) -> bool {
        self.body.chars().count() > 80 || self.body.contains('\n')
    }
}

/// Returns the ordered pill actions shown on `card` (excluding the always-present close glyph).
pub(crate) fn actions_for(card: &ToastCard) -> Vec<CardAction> {
    let mut out = Vec::new();
    match &card.source {
        ToastSource::App { aumid, .. } => {
            if !aumid.is_empty() {
                out.push(CardAction::OpenApp);
            }
            if card.can_expand() {
                out.push(CardAction::ToggleExpand);
            }
        }
        ToastSource::ScreenshotAuto { copied, has_bmp, .. } => {
            if *has_bmp && !*copied {
                out.push(CardAction::RetryCopy);
            }
            if *has_bmp {
                out.push(CardAction::EditShot);
            }
        }
        ToastSource::ScreenshotSaved { video, .. } => {
            if !*video {
                out.push(CardAction::CopySaved);
            }
            out.push(CardAction::EditShot);
            out.push(CardAction::OpenFolder);
        }
        ToastSource::LowBattery { .. } | ToastSource::Reminder | ToastSource::TrayBalloon => {
            if card.can_expand() {
                out.push(CardAction::ToggleExpand);
            }
        }
    }
    out
}
