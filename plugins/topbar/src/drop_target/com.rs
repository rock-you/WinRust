use super::*;

use super::dwell::{cancel_held, raise_drag_picture};
pub(super) unsafe fn rest_bring(bar: HWND, h: i32) {
    if DRAG_HIT.replace(h) != h {
        if h >= 1 {
            SetTimer(bar.0, 45, BRING_REST_MS, None); // SetTimer resets a pending rest: the count starts at the newest button
        } else if h == SHOWDESK {
            SetTimer(bar.0, 45, DESK_REST_MS, None);
        } else {
            KillTimer(bar.0, 45); // empty space, Start, the tray: no window of theirs to bring up
        }
    }
}

/// The paths a drag offers, when it offers files at all (a text drag, a shell item without a path: none).
/// The data object is asked here only once per drag (DragEnter): the drop sources render CF_HDROP lazily, and
/// DragOver comes many times a second.
unsafe fn hdrop_paths(o: Option<&IDataObject>) -> Vec<String> {
    let Some(o) = o else { return vec![] };
    let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    if o.QueryGetData(&fmt).is_err() { return vec![]; } // no files: the drop cursor says so already during the drag
    let mut med: STGMEDIUM = zeroed();
    if o.GetData(&fmt).is_err() { return vec![]; }
    let hd = HDROP(med.u.hGlobal.0);
    let mut out = Vec::new();
    for i in 0..DragQueryFileW(hd, u32::MAX, None) {
        let mut buf = vec![0u16; DragQueryFileW(hd, i, None) as usize + 1];
        let n = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
        out.push(String::from_utf16_lossy(&buf[..n]));
    }
    ReleaseStgMedium(&mut med); // the medium is OLE's: never DragFinish it
    out
}

/// The bar element under the pointer during a drag: the same hit test a click uses, in the bar's client pixels.
/// A second bar runs its own layout (its tray, no Start), so it answers through its own hit test at its own
/// monitor's scale — what OLE hands over is in screen pixels of whatever awareness the dragging side had.
unsafe fn hit_at(bar: HWND, pt: &POINTL) -> i32 {
    if second::is_bar(bar.0) {
        return second::button_at_cursor(bar.0);
    }
    let mut p = POINT { x: pt.x, y: pt.y };
    let _ = ScreenToClient(bar, &mut p); // BOOL: 0 when the window is gone; the next drag asks again
    hit(bar.0, p.x, p.y)
}

/// Lights the element under the pointer like a hover does. `h` = NONE leaves the bar dark.
unsafe fn light(bar: HWND, h: i32) {
    let was = HOT.replace(h);
    if was != h {
        InvalidateRect(bar.0, null(), 0);
    }
}

/// The effect at `h` while the drag carries files: a file opens with the app under the button, empty bar space pins
/// it, the Start button adds to Start, the Recycle Bin button bins it, and tray slots refuse drops.
fn effect_of(has: bool, h: i32) -> DROPEFFECT {
    if has && (h == NONE || h >= 0) {
        DROPEFFECT_COPY
    } else if has && h == TRASH {
        DROPEFFECT_MOVE // the Recycle Bin button takes them, as the bin on the desktop does
    } else {
        DROPEFFECT_NONE
    }
}

/// Moves `files` to the Recycle Bin off the bar's thread: a large folder takes a while. Windows asks first, or not, by the
/// bin's own "Display delete confirmation dialog" setting, and warns when something is too big to be kept there.
pub(crate) fn recycle(files: Vec<String>) {
    std::thread::spawn(move || {
        let mut from: Vec<u16> = files.iter().flat_map(|f| f.encode_utf16().chain(Some(0))).collect();
        from.push(0); // the list ends with a second NUL
        let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: windows::core::PCWSTR(from.as_ptr()), fFlags: (FOF_ALLOWUNDO.0 | FOF_WANTNUKEWARNING.0) as u16, ..Default::default() };
        unsafe { SHFileOperationW(&mut op) };
    });
}

#[implement(IDropTarget)]
pub(super) struct BarDropT { pub(super) bar: isize, pub(super) helper: Option<IDropTargetHelper> }

impl BarDropT {
    /// Both the light and the effect answer the same hit test, so what glows is what a drop would work on.
    unsafe fn offer(&self, has: bool, pt: &POINTL, e: *mut DROPEFFECT) {
        let bar = HWND(self.bar as *mut _);
        let h = hit_at(bar, pt);
        light(bar, h);
        rest_bring(bar, h);
        unsafe { *e = effect_of(has, h) };
    }

    /// Files dropped on an app's button open with that app (the shortcut's own arguments stay in front); a
    /// program or a shortcut dropped on the bar pins; Start takes what its own search takes.
    unsafe fn land(&self, o: Option<&IDataObject>, pt: &POINTL, e: *mut DROPEFFECT) {
        let bar = HWND(self.bar as *mut _);
        let h = hit_at(bar, pt);
        let files = hdrop_paths(o);
        unsafe { *e = effect_of(!files.is_empty(), h) };
        if files.is_empty() {
            return;
        }
        match h {
            NONE => {
                files.iter().for_each(|f| pin_exe(f, ""));
                refresh_buttons();
            }
            0 => {
                for f in &files {
                    fly::start_pin(f);
                }
                if !fly::is_open(fly::Kind::Start) {
                    fly::toggle(fly::Kind::Start);
                }
            }
            1.. => {
                let (wins, pin) = BTNS.with_borrow(|b| b.get(h as usize).map(|b| (b.wins.clone(), b.pin))).unwrap_or_default();
                // the pin's shortcut is the app to open with (its target and its own arguments), else the running
                // app's exe
                let (target, args) = pin
                    .and_then(|i| PINS.with_borrow(|p| p.get(i).map(|p| (p.target.clone(), p.args.clone()))))
                    .filter(|(t, _)| !t.is_empty() && std::path::Path::new(t).is_file())
                    .unwrap_or_else(|| wins.first().map(|&w| (exe_of(w), String::new())).unwrap_or_default());
                if target.is_empty() {
                    return;
                }
                winrust_common::launch::open_files_with(&target, &args, &files); // never with the bar's rights
            }
            TRASH => recycle(files),
            _ => {}
        }
        press(if h == NONE { 0 } else { h });
        InvalidateRect(bar.0, null(), 0);
    }
}

impl IDropTarget_Impl for BarDropT_Impl {
    fn DragEnter(&self, o: Ref<'_, IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
        let bar = HWND(self.bar as *mut _);
        unsafe { KillTimer(bar.0, 45) }; // a new drag: whatever rest the last one left pending says nothing about it
        DRAG_HIT.set(NONE);
        CANCEL_FRESH.set(!unsafe { cancel_held() }); // held already: the drag itself is made with the cancel button (#4228)
        let has = unsafe { !hdrop_paths(o.ok().ok()).is_empty() };
        DRAG_HAS_FILES.set(has);
        unsafe {
            SetTimer(bar.0, 46, DRAG_TICK_MS, None); // the tick: the drag picture stays above the bar, the cancel is polled
            raise_drag_picture(); // the picture may already be under the bar from the slide that welcomed it
            self.offer(has, pt, e);
            if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) {
                let p = POINT { x: pt.x, y: pt.y };
                let _ = h.DragEnter(bar, obj, &p, *e);
            }
        }
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe {
            self.offer(DRAG_HAS_FILES.get(), pt, e);
            if let Some(h) = &self.helper {
                let p = POINT { x: pt.x, y: pt.y };
                let _ = h.DragOver(&p, *e);
            }
        }
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        DRAG_HAS_FILES.set(false);
        let bar = HWND(self.bar as *mut _);
        DRAG_HIT.set(NONE);
        unsafe {
            KillTimer(bar.0, 45); // the drag left the bar: no window comes up on its behalf
            KillTimer(bar.0, 46); // and the tick's picture and cancel work are done with it
        }
        unsafe { light(bar, NONE) };
        if let Some(h) = &self.helper {
            unsafe { let _ = h.DragLeave(); }
        }
        Ok(())
    }
    fn Drop(&self, o: Ref<'_, IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> windows::core::Result<()> {
        DRAG_HAS_FILES.set(false);
        DRAG_HIT.set(NONE);
        let bar = HWND(self.bar as *mut _);
        unsafe {
            KillTimer(bar.0, 45); // the drop itself decides what happens; the release ends the rest
            KillTimer(bar.0, 46);
        }
        if let (Some(h), Ok(obj)) = (&self.helper, o.ok()) {
            let p = POINT { x: pt.x, y: pt.y };
            unsafe { let _ = h.Drop(obj, &p, *e); }
        }
        unsafe { self.land(o.ok().ok(), pt, e) };
        unsafe { light(bar, NONE) }; // the pointer's own hover comes back with its next move
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_move_to_the_recycle_bin_button_and_nothing_else_does() {
        assert_eq!(effect_of(true, TRASH), DROPEFFECT_MOVE);
        assert_eq!(effect_of(false, TRASH), DROPEFFECT_NONE); // a text drag has nothing to bin
        assert_eq!(effect_of(true, NONE), DROPEFFECT_COPY);
        assert_eq!(effect_of(true, 3), DROPEFFECT_COPY);
        assert_eq!(effect_of(true, GEAR), DROPEFFECT_NONE);
    }
}
