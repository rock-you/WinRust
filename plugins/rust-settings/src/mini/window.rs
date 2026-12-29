//! Switch styles on the existing window. No second message loop, no helper process.
use super::*;

pub(super) unsafe fn can_switch(hwnd: HWND) -> bool {
    !SWITCHING.get() && unsafe { IsWindowEnabled(hwnd) != 0 } && APP.with_borrow(|a|
        a.pending == 0 && a.drag.is_none() && a.arr.is_none() && a.thumb.is_none()
        && a.prompt.is_none() && a.connecting.is_none())
}

pub(super) unsafe fn layered(hwnd: HWND) -> bool {
    unsafe { GetWindowLongW(hwnd,GWL_EXSTYLE) as u32 & WS_EX_LAYERED != 0 }
}

pub(super) unsafe fn set_layered(hwnd: HWND, on:bool) {
    unsafe {
        let ex=GetWindowLongW(hwnd,GWL_EXSTYLE) as u32;
        let next=if on { ex|WS_EX_LAYERED } else { ex & !WS_EX_LAYERED };
        if ex!=next { SetWindowLongW(hwnd,GWL_EXSTYLE,next as i32); }
    }
}

/// Keep a usable opaque popup if the session cannot present a layered window.
pub(super) unsafe fn round_fallback(hwnd: HWND) {
    unsafe {
        if layered(hwnd) { return; }
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r);
        let d = APP.with_borrow(|a| window_diameter(a.dpi));
        let region = if theme().square { null_mut() } else {
            CreateRoundRectRgn(0,0,r.right-r.left+1,r.bottom-r.top+1,d,d)
        };
        if SetWindowRgn(hwnd,region,0) == 0 && !region.is_null() { DeleteObject(region); }
    }
}

unsafe fn center(hwnd: HWND) -> (i32,i32) {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd,&mut r); }
    ((r.left+r.right)/2,(r.top+r.bottom)/2)
}

/// Complete the old frame before changing window geometry. The system should
/// not animate a normal-size window on the way to or from a maximized view.
unsafe fn change(hwnd: HWND, action: impl FnOnce()) {
    use windows_sys::Win32::Graphics::Dwm::*;
    unsafe {
        let attr=DWMWA_TRANSITIONS_FORCEDISABLED as u32;
        let mut old=0i32;
        let on=1i32;
        let restore=DwmGetWindowAttribute(hwnd,attr,(&raw mut old).cast(),4)>=0 && old==0
            && DwmSetWindowAttribute(hwnd,attr,(&raw const on).cast(),4)>=0;
        action();
        SWITCHING.set(false);
        if IsWindowVisible(hwnd)!=0 {
            RedrawWindow(hwnd,null(),null_mut(),RDW_INVALIDATE|RDW_UPDATENOW|RDW_NOERASE|RDW_FRAME|RDW_ALLCHILDREN);
            GdiFlush();
        }
        if restore { DwmSetWindowAttribute(hwnd,attr,(&raw const old).cast(),4); }
    }
}

pub(super) unsafe fn resize(hwnd: HWND) {
    unsafe {
        let entering = !active();
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mon = MonitorFromWindow(hwnd,MONITOR_DEFAULTTONEAREST);
        let r = if GetMonitorInfoW(mon,&mut info)!=0 { info.rcWork } else {
            RECT { left:0,top:0,right:GetSystemMetrics(SM_CXSCREEN),bottom:GetSystemMetrics(SM_CYSCREEN) }
        };
        let (x,y) = POS.get().filter(|&(x,y)| entering && x>=r.left && x<r.right && y>=r.top && y<r.bottom)
            .unwrap_or_else(|| center(hwnd));
        let dpi = APP.with_borrow(|a|a.dpi);
        HAS_BAR.set(topbar_installed());
        let (w,h) = size(dpi);
        let h = h.min(r.bottom-r.top);
        let w = (w*columns(dpi,w,h) as i32).min(r.right-r.left);
        let x = (x-w/2).clamp(r.left,r.right-w);
        let y = (y-h/2).clamp(r.top,r.bottom-h);
        SWITCHING.set(true);
        paint::prepare(hwnd,w,h);
        change(hwnd,|| {
            if entering {
                ACTIVE.set(true);
                // Dropping WS_MAXIMIZE in the same style update avoids an intermediate SW_RESTORE.
                style(hwnd,true);
                set_layered(hwnd,true);
                frame(hwnd);
            }
            SetWindowPos(hwnd,null_mut(),x,y,w,h,SWP_NOZORDER|SWP_NOACTIVATE|SWP_FRAMECHANGED|SWP_NOCOPYBITS|SWP_NOREDRAW);
            round_fallback(hwnd);
        });
        if IsWindowVisible(hwnd)==0 && layered(hwnd) { paint::prime(hwnd); }
    }
}

unsafe fn style(hwnd: HWND, mini: bool) {
    unsafe {
        let base = GetWindowLongW(hwnd,GWL_STYLE) as u32 & !(WS_OVERLAPPEDWINDOW|WS_POPUP|WS_MAXIMIZE);
        let flags = if mini { WS_POPUP|WS_SYSMENU } else { WS_OVERLAPPEDWINDOW };
        SetWindowLongW(hwnd,GWL_STYLE,(base|flags) as i32);
    }
}

pub(super) unsafe fn collapse(hwnd: HWND, remember: bool) {
    unsafe {
        if active() || !can_switch(hwnd) { return; }
        SWITCHING.set(true);
        let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let mut client=RECT::default();
        if GetWindowPlacement(hwnd,&mut wp)==0 || GetClientRect(hwnd,&mut client)==0 {
            SWITCHING.set(false);
            return;
        }
        if wp.showCmd != SW_SHOWMAXIMIZED as u32 { wp.showCmd = SW_SHOWNORMAL as u32; }
        // The popup has no sizing frame, so window_memory ignores it at WM_DESTROY.
        if IsWindowVisible(hwnd) != 0 { winrust_common::window_memory::save(hwnd, "settings"); }
        SAVED.set(Some((wp,client)));
        sidebar::close_search(hwnd);
        let search = GetDlgItem(hwnd,APP_SEARCH);
        if !search.is_null() { SetFocus(hwnd); DestroyWindow(search); }
        APP.with_borrow_mut(|a| {
            if !a.home { DISPLAY_DIRTY.set(true); }
            (a.page,a.home,a.scroll) = (0,true,0);
            (a.hover,a.pick,a.armed,a.found) = (None,None,None,None);
            a.app_query.clear();
            a.app_query_auto = false;
        });
        bt::fold();
        if remember { save(Prefs {mini:true,..PREF.get()}); }
        fx::FX.with_borrow_mut(|f| f.back_hover=false);
        BACK.set(false);
        KillTimer(hwnd,2);
        KillTimer(hwnd,FILL_TIMER);
        frame::set_animating(hwnd,60,false);
        motion::reset();
        resize(hwnd);
    }
}

pub(super) unsafe fn expand(hwnd: HWND, page: Option<usize>) {
    unsafe {
        if !active() || !can_switch(hwnd) { return; }
        let Some((wp,client))=SAVED.take() else { return; };
        SWITCHING.set(true);
        if IsIconic(hwnd)!=0 { ShowWindow(hwnd,SW_RESTORE); }
        if page.is_none() { save(Prefs {mini:false,..PREF.get()}); }
        POS.set(Some(center(hwnd)));
        BACK.set(page.is_some());
        motion::reset();
        frame::set_animating(hwnd,60,false);
        // Keep the compact frame on screen while the requested page reads devices.
        // App search is created only after the parent has reached its final bounds.
        if let Some(i)=page { goto(hwnd,i); } else { go_home(hwnd); }
        stale();
        fx::FX.with_borrow_mut(|fx|fx.ready());
        draw::prepare_large(hwnd,client,wp.showCmd==SW_SHOWMAXIMIZED as u32);
        change(hwnd,|| {
            ACTIVE.set(false);
            set_layered(hwnd,false);
            style(hwnd,false);
            SetWindowPlacement(hwnd,&wp);
            SetWindowRgn(hwnd,null_mut(),0);
            frame(hwnd);
        });
        paint::release();
        if page==Some(APPS_PAGE) { open_app_search(hwnd); }
        SetTimer(hwnd,2,4000,None);
        SetTimer(hwnd,FILL_TIMER,10,None);
    }
}
