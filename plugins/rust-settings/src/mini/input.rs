use super::*;

pub(super) fn labels() -> [&'static str; 3] {
    [
        t!("Выход","Exit",ar:"خروج",ja:"終了",pt:"Sair",zh:"退出",es:"Salir",de:"Beenden",fr:"Quitter",tr:"Çıkış",tw:"離開",ko:"종료",uk:"Вийти", pl: "Zakończ"),
        t!("Все настройки","All settings",ar:"كل الإعدادات",ja:"すべての設定",pt:"Configurações",zh:"所有设置",es:"Configuración",de:"Alle Einstellungen",fr:"Paramètres",tr:"Ayarlar",tw:"所有設定",ko:"모든 설정",uk:"Усі параметри", pl: "Wszystkie ustawienia"),
        t!("Показывать кнопку «Все настройки»","Show “All settings” button",ar:"إظهار زر «كل الإعدادات»",ja:"「すべての設定」ボタンを表示",pt:"Mostrar botão Configurações",zh:"显示所有设置按钮",es:"Mostrar botón Configuración",de:"Schaltfläche „Alle Einstellungen“ anzeigen",fr:"Afficher le bouton Paramètres",tr:"Ayarlar düğmesini göster",tw:"顯示所有設定按鈕",ko:"모든 설정 버튼 표시",uk:"Показувати кнопку «Усі параметри»", pl: "Pokazuj przycisk „Wszystkie ustawienia”"),
    ]
}

unsafe fn menu(hwnd: HWND, lp: LPARAM) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() { return; }
        let p = PREF.get();
        let labels = labels();
        for (i,key,checked) in [(SHOW_ALL,"\tF2",!p.hide_all),(FULL,"\tCtrl+M",false),(EXIT,"\tEsc",false)] {
            if i==FULL { AppendMenuW(menu,MF_SEPARATOR,0,null()); }
            let label = format!("{}{}",labels[i-EXIT],key);
            AppendMenuW(menu,if checked { MF_CHECKED } else { MF_STRING },i,wide(&label).as_ptr());
        }
        let (x,y) = if lp == -1 {
            let mut r = RECT::default();
            GetWindowRect(hwnd,&mut r);
            ((r.left+r.right)/2,(r.top+r.bottom)/2)
        } else { xy(lp) };
        let cmd = TrackPopupMenu(menu,TPM_RETURNCMD|TPM_NONOTIFY|TPM_RIGHTBUTTON,x,y,0,hwnd,null());
        DestroyMenu(menu);
        if cmd > 0 && active() { run(hwnd,cmd as usize); }
    }
}

unsafe fn run(hwnd: HWND, id: usize) {
    unsafe {
        match id {
            EXIT => { PostMessageW(hwnd,WM_CLOSE,0,0); }
            FULL => window::expand(hwnd,None),
            SHOW_ALL => {
                let p = PREF.get();
                save(Prefs { hide_all: !p.hide_all, ..p });
                motion::reset();
                paint::invalidate();
                InvalidateRect(hwnd,null(),0);
            }
            i if i<EXIT => window::expand(hwnd,Some(i)),
            _ => {}
        }
    }
}

fn xy(lp: LPARAM) -> (i32,i32) { (lp as i16 as i32,(lp>>16) as i16 as i32) }

unsafe fn bounds(hwnd: HWND) -> Cells {
    let mut r = RECT::default();
    unsafe { GetClientRect(hwnd,&mut r); }
    cells(PREF.get(),APP.with_borrow(|a|a.dpi),r.right,r.bottom)
}

pub(super) unsafe fn hit_test(hwnd: HWND, lp: LPARAM) -> LRESULT {
    unsafe {
        let (x,y) = xy(lp);
        let mut pt = POINT { x,y };
        ScreenToClient(hwnd,&mut pt);
        let c = bounds(hwnd);
        // Keep tracking continuous between rows. Drag from the outer margin, header or footer gaps.
        let inside = pt.x>=c[0].left && pt.x<c[1].right
            && pt.y>=c[0].top && pt.y<c[EXIT-1].bottom;
        if inside || target(&c,pt.x,pt.y).is_some() { HTCLIENT as _ } else { HTCAPTION as _ }
    }
}

pub(super) unsafe fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    unsafe {
        match msg {
            WM_MOUSEMOVE => {
                let (x,y) = xy(lp);
                if LAST.get()==Some((x,y)) { return Some(0); }
                if LAST.get().is_none() {
                    let mut te = TRACKMOUSEEVENT { cbSize:size_of::<TRACKMOUSEEVENT>() as u32, dwFlags:TME_LEAVE, hwndTrack:hwnd, dwHoverTime:0 };
                    TrackMouseEvent(&mut te);
                }
                KEY.set(None);
                let c = bounds(hwnd);
                motion::track(hwnd,target(&c,x,y),&c,x,y);
            }
            WM_MOUSELEAVE => {
                LAST.set(None);
                motion::hover(hwnd,KEY.get());
            }
            WM_LBUTTONDOWN => {
                let (x,y) = xy(lp);
                KEY.set(None);
                let id = target(&bounds(hwnd),x,y);
                PRESS.set(id);
                if id.is_some() { SetCapture(hwnd); }
                motion::hover(hwnd,id);
                InvalidateRect(hwnd,null(),0);
            }
            WM_LBUTTONUP => {
                let (x,y) = xy(lp);
                let id = PRESS.take();
                if GetCapture()==hwnd { ReleaseCapture(); }
                if let Some(i) = id.filter(|&i|target(&bounds(hwnd),x,y)==Some(i)) { run(hwnd,i); }
                if active() { InvalidateRect(hwnd,null(),0); }
            }
            WM_CAPTURECHANGED => { PRESS.set(None); InvalidateRect(hwnd,null(),0); }
            // The main handler reserves right-click for Wi-Fi. Let Windows generate
            // WM_CONTEXTMENU instead, including on the draggable margin.
            WM_RBUTTONUP | WM_NCRBUTTONUP => return Some(DefWindowProcW(hwnd,msg,wp,lp)),
            WM_CONTEXTMENU if PRESS.get().is_none() => menu(hwnd,lp),
            WM_MOUSEWHEEL | winrust_common::touch::WM_GESTURENOTIFY => {}
            winrust_common::touch::WM_GESTURE => return Some(DefWindowProcW(hwnd,msg,wp,lp)),
            WM_KEYDOWN => match wp as u16 {
                k @ (VK_TAB|VK_UP|VK_DOWN|VK_LEFT|VK_RIGHT|VK_HOME|VK_END) => {
                    let rev = GetKeyState(VK_SHIFT as i32)<0;
                    let c = bounds(hwnd);
                    let end = k==VK_END || (rev && k==VK_TAB);
                    let first = if end { neighbor(&c,0,VK_END,false) } else { 0 };
                    let i = KEY.get().map_or(first, |id|neighbor(&c,id,k,rev));
                    KEY.set(Some(i));
                    motion::hover(hwnd,Some(i));
                }
                _ if lp & (1<<30) != 0 => {}
                VK_RETURN | VK_SPACE => if let Some(i)=KEY.get() { run(hwnd,i); },
                VK_ESCAPE => run(hwnd,EXIT),
                VK_F2 => run(hwnd,SHOW_ALL),
                VK_APPS => menu(hwnd,-1),
                VK_F10 if GetKeyState(VK_SHIFT as i32)<0 => menu(hwnd,-1),
                _ => {}
            }
            _ => return None,
        }
        Some(0)
    }
}
