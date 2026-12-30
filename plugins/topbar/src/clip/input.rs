//! Snipping overlay mouse input handlers (down, move, up).

use super::*;
use super::actions::*;
use super::draw::*;
use windows_sys::Win32::System::SystemServices::MK_SHIFT;

pub(super) unsafe fn on_lbutton_down(hw: HWND, lp: LPARAM) -> LRESULT {
    if ST.with_borrow_mut(|slot| slot.as_mut().and_then(|s| s.scroll_hint.take())).is_some() {
        InvalidateRect(hw, null(), 0);
    }
    let pt = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
    if super::wnd::click_upload_menu(hw, pt) { return 0; }
    let (in_top, top_hit) = ST.with_borrow(|slot| {
        slot.as_ref().map_or((false, None), |s| {
            let tb = current_top_bar(s);
            (tb.bar.contains(pt), ui::hit_top_bar(&tb, pt))
        })
    });
    if in_top {
        if let Some(act) = top_hit {
            match act {
                TopAction::Video(true) if crate::rec::running() => {
                    crate::rec::stop();
                    DestroyWindow(hw);
                }
                TopAction::Video(video) => set_video(hw, video),
                TopAction::Mode(m) => {
                    if m == Mode::Full && ST.with_borrow(|slot| slot.as_ref().is_some_and(|s| auto_copy_on(s.video))) {
                        set_mode(hw, m);
                        complete(hw, CompleteKind::AutoCopy);
                        return 0;
                    }
                    ST.with_borrow_mut(|slot| {
                        if let Some(s) = slot.as_mut() {
                            let cur = press_width_scale(s.top_press_anim);
                            s.top_pressed = true;
                            s.top_press_anim = Some((cur, 0.55, Instant::now()));
                        }
                    });
                    SetCapture(hw);
                    SetTimer(hw, ANIM_TIMER, ANIM_TICK_MS, None);
                    set_mode(hw, m);
                }
                TopAction::Close => {
                    DestroyWindow(hw);
                }
            }
        }
        return 0;
    }
    if let Some(hit) = ST.with_borrow(|slot| slot.as_ref().and_then(menu::current).and_then(|m| m.rect.contains(pt).then(|| m.hit(pt)))) {
        if let Some(tool) = hit {
            ST.with_borrow_mut(|slot| if let Some(s) = slot.as_mut() { menu::remember(s, tool); });
            handle_sel_action(hw, SelAction::Tool(tool));
        }
        return 0;
    }
    let (in_sel_bar, sel_hit) = ST.with_borrow(|slot| {
        slot.as_ref().and_then(current_sel_bar).map_or((false, None), |sb| (sb.bar.contains(pt), ui::hit_sel_bar(&sb, pt)))
    });
    if in_sel_bar {
        if let Some(act) = sel_hit { handle_sel_action(hw, act); }
        return 0;
    }
    if ST.with_borrow_mut(|slot| slot.as_mut().is_some_and(menu::dismiss)) {
        InvalidateRect(hw, null(), 0);
        return 0;
    }
    let ink_hit = ST.with_borrow_mut(|slot| {
        let s = slot.as_mut()?;
        let palette = ink::palette(s)?;
        let index = palette.hit(pt)?;
        s.ink.choose(index);
        s.ink.save();
        if let Some(st) = s.active_stroke.as_mut()
            && matches!(st.stroke, Stroke::Text(..))
        {
            st.ink = s.ink;
        }
        Some(())
    });
    if ink_hit.is_some() {
        InvalidateRect(hw, null(), 0);
        return 0;
    }
    let mut need_capture = false;
    let mut start_anim = false;
    let mut auto_complete = false;
    ST.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut() else { return };
        if let (Some(tool), Some(sel)) = (s.tool, s.sel)
            && sel.contains(pt)
        {
            if tool == Tool::Text {
                text_tool::commit(s);
                s.active_stroke = Some(ink::Mark { stroke: Stroke::begin(tool, pt), ink: s.ink });
                return;
            }
            s.active_stroke = Some(ink::Mark { stroke: Stroke::begin(tool, pt), ink: s.ink });
            need_capture = true;
            return;
        }
        if text_tool::commit(s) {
            return;
        }
        if s.mode == Mode::Full && s.tool.is_none() && s.sel.is_some() && auto_copy_on(s.video) {
            auto_complete = true;
            return;
        }
        if let Some(sel) = s.sel {
            let radius = (8.0 * s.scale).round() as i32;
            if let Some(handle) = ui::hit_handle(sel, pt, radius) {
                s.drag = Some(DragKind::Resize { handle, orig: sel });
                s.sel_bar_at = None;
                need_capture = true;
                return;
            }
            if s.tool.is_none() && sel.contains(pt) {
                s.drag = Some(DragKind::Move { start: pt, orig: sel });
                s.sel_bar_at = None;
                need_capture = true;
                return;
            }
        }
        if s.mode == Mode::Window {
            if let Some(win_r) = ui::window_at(&s.windows, pt) {
                s.sel = Some(win_r);
                s.strokes.clear();
                s.undone.clear();
                s.tool = None;
                if auto_copy_on(s.video) {
                    auto_complete = true;
                } else {
                    s.sel_bar_at = Some(Instant::now());
                    start_anim = true;
                }
            }
            return;
        }
        if s.sel.is_some() && (!s.strokes.is_empty() || !s.undone.is_empty()) {
            s.drag = Some(DragKind::PendingNew(pt.0, pt.1));
            need_capture = true;
            return;
        }
        s.drag = Some(DragKind::New(pt.0, pt.1, None));
        s.sel = Some(Rect::from_corners(pt, pt));
        s.sel_bar_at = None;
        s.strokes.clear();
        s.undone.clear();
        s.tool = None;
        need_capture = true;
    });
    if auto_complete { complete(hw, CompleteKind::AutoCopy); return 0; }
    if need_capture { SetCapture(hw); }
    if start_anim { SetTimer(hw, ANIM_TIMER, ANIM_TICK_MS, None); }
    InvalidateRect(hw, null(), 0);
    0
}

pub(super) unsafe fn on_mouse_move(hw: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let pt = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
    let mut changed = lens::enabled();
    let mut cursor = IDC_CROSS;
    ST.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut() else { return };
        let bounds = Rect { left: 0, top: 0, right: s.w, bottom: s.h };
        let clamped = (pt.0.clamp(0, s.w), pt.1.clamp(0, s.h));
        if let Some(st) = s.active_stroke.as_mut()
            && !matches!(st.stroke, Stroke::Text(..))
        {
            if wp as u32 & MK_SHIFT != 0 { st.stroke.extend_even(clamped) } else { st.stroke.extend(clamped) }
            s.cursor = IDC_CROSS;
            changed = true;
            return;
        }
        if let Some(drag) = &s.drag {
            if wp & 1 != 0 {
                match *drag {
                    DragKind::PendingNew(ax, ay) => {
                        let r = Rect::from_corners((ax, ay), clamped);
                        if !drag::replaces(r, s.scale) { return; }
                        let previous = drag::Previous { sel: s.sel, tool: s.tool.take(),
                            strokes: std::mem::take(&mut s.strokes), undone: std::mem::take(&mut s.undone) };
                        s.drag = Some(DragKind::New(ax, ay, Some(previous)));
                        s.sel = Some(r);
                        s.sel_bar_at = None;
                    }
                    DragKind::New(ax, ay, _) => s.sel = Some(Rect::from_corners((ax, ay), clamped)),
                    DragKind::Resize { handle, orig } => {
                        s.sel = Some(ui::apply_resize(orig, handle, clamped, bounds));
                        cursor = handle_cursor(handle);
                    }
                    DragKind::Move { start, orig } => {
                        s.sel = Some(ui::apply_move(orig, start, clamped, bounds));
                        cursor = IDC_SIZEALL;
                    }
                }
                s.cursor = cursor;
                changed = true;
            }
            return;
        }
        let tb = current_top_bar(s);
        let in_top = tb.bar.contains(pt);
        let up_menu = current_upload_menu(s);
        let in_up_menu = up_menu.as_ref().is_some_and(|m| m.menu.contains(pt));
        let ht = if in_top && !in_up_menu { ui::hit_top_bar(&tb, pt) } else { None };
        let (in_sel, hs) = current_sel_bar(s).map_or((false, None), |sb| {
            let inside = sb.bar.contains(pt) && !in_up_menu;
            (inside, if inside { ui::hit_sel_bar(&sb, pt) } else { None })
        });
        let (in_menu, hm) = menu::current(s).filter(|_| !in_up_menu).map_or((false, None), |m| (m.rect.contains(pt), m.hit(pt)));
        let hi = if in_up_menu { None } else { ink::palette(s).and_then(|p| p.hit(pt)) };
        let he = if in_up_menu { up_menu.as_ref().and_then(|m| ui::hit_upload_menu(m, pt)) } else { None };
        let over_ui = in_top || in_sel || in_menu || in_up_menu || hi.is_some();
        if ht.is_some() || hs.is_some() || hm.is_some() || hi.is_some() || he.is_some() {
            cursor = IDC_HAND;
        } else if over_ui {
            cursor = IDC_ARROW;
        } else if let Some(sel) = s.sel {
            let radius = (8.0 * s.scale).round() as i32;
            if let Some(handle) = ui::hit_handle(sel, pt, radius) {
                cursor = handle_cursor(handle);
            } else if s.tool == Some(Tool::Text) && sel.contains(pt) {
                cursor = IDC_IBEAM;
            } else if s.tool.is_none() && sel.contains(pt) {
                cursor = IDC_SIZEALL;
            }
        }
        s.cursor = cursor;
        if ht != s.hover_top || hs != s.hover_sel || hm != s.hover_menu || hi != s.hover_ink || he != s.hover_expiry {
            s.hover_top = ht;
            s.hover_sel = hs;
            s.hover_menu = hm;
            s.hover_ink = hi;
            s.hover_expiry = he;
            changed = true;
        }
        if s.mode == Mode::Window && s.sel.is_none() {
            let hw_r = if over_ui { None } else { ui::window_at(&s.windows, pt) };
            if hw_r != s.hover_win {
                s.hover_win = hw_r;
                changed = true;
            }
        }
    });
    set_pointer(cursor);
    if changed { InvalidateRect(hw, null(), 0); }
    0
}

pub(super) unsafe fn on_lbutton_up(hw: HWND) -> LRESULT {
    if !wnd::rbtn_cancel_armed() { ReleaseCapture(); }
    let (mut changed, mut start_anim, mut auto_complete) = (false, false, false);
    ST.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut() else { return };
        if s.top_pressed {
            s.top_pressed = false;
            s.top_press_anim = Some((press_width_scale(s.top_press_anim), 1.0, Instant::now()));
            start_anim = true;
            changed = true;
        }
        if s.sel_pressed {
            s.sel_pressed = false;
            s.sel_press_anim = Some((press_width_scale(s.sel_press_anim), 1.0, Instant::now()));
            start_anim = true;
            changed = true;
        }
        if s.active_stroke.as_ref().is_some_and(|st| !matches!(st.stroke, Stroke::Text(..))) {
            let st = s.active_stroke.take().unwrap();
            s.undone.clear();
            s.strokes.push(st);
            changed = true;
            return;
        }
        if let Some(drag) = s.drag.take() {
            if matches!(drag, DragKind::PendingNew(..)) { return; }
            if s.sel.is_some_and(|r| !drag::valid(r)) {
                if let DragKind::New(_, _, Some(prev)) = drag {
                    (s.sel, s.tool, s.strokes, s.undone) = (prev.sel, prev.tool, prev.strokes, prev.undone);
                } else { s.sel = None; }
                s.sel_bar_at = None;
            } else if s.sel.is_some() {
                if matches!(drag, DragKind::New(..)) && auto_copy_on(s.video) {
                    auto_complete = true;
                } else {
                    s.sel_bar_at = Some(Instant::now());
                    start_anim = true;
                }
            }
            changed = true;
        }
    });
    if auto_complete { complete(hw, CompleteKind::AutoCopy); return 0; }
    if start_anim { SetTimer(hw, ANIM_TIMER, ANIM_TICK_MS, None); }
    if changed { InvalidateRect(hw, null(), 0); }
    0
}

