//! Cached DirectWrite measurement synchronization, cumulative height rebalancing, and spring retargeting.

use super::*;
use super::anim::CardAnim;
use super::card::CardFonts;
use super::measure::{CardMeasure, estimate_card_height, fallback_measure, measure_card, measure_key};
use super::model::{MAX_VISIBLE, ToastCard};
use super::place::{AnchorInput, PresentMode, card_width, fit_active_with_leaving, stack_rects};
use super::wnd::Host;
use std::time::Instant;

unsafe fn measure_card_cached(h: &mut Host, c: &ToastCard, w: i32, scale: f32) -> CardMeasure {
    let key = measure_key(c, w, scale);
    if let Some((k, m)) = h.measures.get(&c.uid) && *k == key {
        return m.clone();
    }
    let screen = GetDC(null_mut());
    let m = if !screen.is_null() {
        let fonts = CardFonts::new(scale);
        let out = measure_card(screen, &fonts, c, w, scale);
        ReleaseDC(null_mut(), screen);
        out
    } else {
        fallback_measure(c, w, scale)
    };
    h.measures.insert(c.uid, (key, m.clone()));
    m
}

pub(super) unsafe fn ensure_measures(h: &mut Host, work_w: i32, scale: f32) {
    let w = card_width(work_w, scale);
    let need_uids: Vec<u64> = h.queue.visible.iter()
        .filter(|c| h.measures.get(&c.uid).is_none_or(|(k, _)| *k != measure_key(c, w, scale)))
        .map(|c| c.uid)
        .collect();
    if need_uids.is_empty() {
        return;
    }
    let screen = GetDC(null_mut());
    if !screen.is_null() {
        let fonts = CardFonts::new(scale);
        for uid in need_uids {
            if let Some(c) = h.queue.visible.iter().find(|x| x.uid == uid) {
                let key = measure_key(c, w, scale);
                let m = measure_card(screen, &fonts, c, w, scale);
                h.measures.insert(uid, (key, m));
            }
        }
        ReleaseDC(null_mut(), screen);
    } else {
        for uid in need_uids {
            if let Some(c) = h.queue.visible.iter().find(|x| x.uid == uid) {
                let key = measure_key(c, w, scale);
                h.measures.insert(uid, (key, fallback_measure(c, w, scale)));
            }
        }
    }
}

/// Demotes excess active cards to `pending` while reserving height for every `leaving` card still on screen.
pub(super) unsafe fn rebalance_to_work(h: &mut Host, anchor: &AnchorInput) -> Vec<ToastCard> {
    let w = card_width(anchor.work[2] - anchor.work[0], anchor.scale);
    let items: Vec<(i32, bool)> = h.queue.visible.iter()
        .map(|c| (h.measures.get(&c.uid).map_or_else(|| estimate_card_height(c, w, anchor.scale), |(_, m)| m.height), c.leaving))
        .collect();
    let cap = fit_active_with_leaving(anchor.work, &items, anchor.scale, h.queue.overflow_count() > 0);
    h.queue.rebalance_visible(cap)
}

/// Promotes queued cards only when their measured height fits alongside ALL visible cards (including leaving ones).
pub(super) unsafe fn promote_fitting(h: &mut Host, anchor: &AnchorInput) {
    let w = card_width(anchor.work[2] - anchor.work[0], anchor.scale);
    while h.queue.visible.len() < MAX_VISIBLE {
        let Some(next) = h.queue.pending.front().cloned() else { break };
        let next_m = measure_card_cached(h, &next, w, anchor.scale);
        let mut trial: Vec<(i32, bool)> = h.queue.visible.iter()
            .map(|c| (h.measures.get(&c.uid).map_or_else(|| estimate_card_height(c, w, anchor.scale), |(_, m)| m.height), c.leaving))
            .collect();
        let active_after = trial.iter().filter(|(_, l)| !*l).count() + 1;
        trial.push((next_m.height, false));
        let still_overflow = h.queue.pending.len() > 1 || h.queue.dropped_overflow > 0;
        if fit_active_with_leaving(anchor.work, &trial, anchor.scale, still_overflow) >= active_after {
            h.queue.promote(active_after);
        } else {
            break;
        }
    }
}

pub(super) fn sync_anims(h: &mut Host, anchor: &AnchorInput, now: Instant, reduced: bool) {
    let w = card_width(anchor.work[2] - anchor.work[0], anchor.scale);
    let heights: Vec<i32> = h.queue.visible.iter().map(|c| {
        h.measures.get(&c.uid).map_or_else(|| estimate_card_height(c, w, anchor.scale), |(_, m)| m.height)
    }).collect();
    let layout = stack_rects(anchor, &heights, h.queue.overflow_count());
    let floating = anchor.mode == PresentMode::Floating;
    for (c, slot) in h.queue.visible.iter().zip(layout.cards.iter()) {
        match h.anims.get_mut(&c.uid) {
            Some(a) if c.leaving => { a.set_anchor(now, slot.anchor); a.retarget_exit(now, slot.seed, reduced); }
            Some(a) => { a.set_anchor(now, slot.anchor); a.retarget_open(now, slot.target_shape, reduced); }
            None => {
                let mut a = CardAnim::spawn(now, slot.seed, slot.target_shape, slot.anchor, floating, reduced);
                if c.leaving { a.retarget_exit(now, slot.seed, reduced); }
                h.anims.insert(c.uid, a);
            }
        }
    }
    let cap_sample = h.queue.visible.first().zip(layout.cards.first()).and_then(|(c, slot)| {
        let br = slot.bridge?;
        let fr = h.anims.get(&c.uid)?.sample(now);
        Some(super::liquid::AnchorSample { uid: c.uid, shape: fr.shape, target_w: slot.target_shape.w, target_gap: (10.0 * anchor.scale).round(), bridge: br, exiting: c.leaving })
    });
    h.dock_cap.update(now, cap_sample, anchor.scale, anchor.square, reduced);
    h.last_layout = Some(layout);
}
