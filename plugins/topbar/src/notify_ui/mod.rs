//! Unified, adaptive, theme-aware notification cards for topbar.
//! Keeps provider state separate from layout, animation, rendering, and the Win32 host window.
//!
//! Deferred scope / known limitations for future contributors:
//! - Universal third-party inline replies (WinRT toast XML lacks a supported cross-app reply API).
//! - Unsupported app-specific deep links and third-party action buttons (requires cooperative provider APIs).
//! - Remaining client-specific Discord compatibility differences (e.g., Phoenix `LocalServer32` path mismatch).
//! - Advanced provider integrations (e.g., Discord RPC, KDE Connect cooperative reply pipes).

use super::*;

pub(crate) mod anim;
mod api;
pub(crate) mod native;
pub(crate) mod app_icon;
mod cache;
mod card;
pub(crate) mod draw;
mod gate;
pub(crate) mod icons;
pub(crate) mod liquid;
mod liquid_draw;
mod input;
pub(crate) mod measure;
pub(crate) mod model;
pub(crate) mod place;
pub(crate) mod queue;
pub(crate) mod spring;
#[cfg(test)]
mod tests;
#[cfg(feature = "notify-preview")]
pub(crate) mod preview;
#[cfg(feature = "notify-preview")]
mod preview_export;
#[cfg(feature = "notify-preview")]
mod preview_v5;
#[cfg(feature = "notify-preview")]
mod preview_bench;
#[cfg(feature = "notify-preview")]
mod preview_v5_4;
mod wnd;
mod wnd_sync;

pub(crate) use api::{
    apply_activate_result, drain_and_show, enqueue, filetime_hms, flush_pending, on_destroy, on_fullscreen,
    on_quiet_changed, on_theme_changed, prune_toast_meta, push_shot_auto, push_shot_saved,
    record_toast_meta, remove_shot_auto, split_toast_parts, update_shot_auto_copied,
};
pub(crate) use model::{ToastCard, ToastSource};
