#![allow(unsafe_op_in_unsafe_fn)]
//! Right-click context menus for tabs and the address bar pill / breadcrumbs.
use super::*;
use crate::{menu, wm::WM_UI};
use winrust_common::t;

/// Handles `WM_RBUTTONUP` on the chrome bar: tab context menu, address-bar/breadcrumb menu,
/// or the folder background menu on empty toolbar space.
pub(super) unsafe fn handle_rclick(h: HWND, l: &Layout, x: i32, y: i32) {
    let k = hit(l, x, y);
    let root = GetParent(h);
    if (TAB..CRUMB).contains(&k) {
        let idx = if k >= CLOSE { (k - CLOSE) as usize } else { (k - TAB) as usize };
        let count = l.tabs.len();
        let mut at = POINT { x, y };
        ClientToScreen(h, &mut at);
        let m = CreatePopupMenu();
        menu::item(m, 1, "\u{E8C8}", t!("Дублировать вкладку", "Duplicate tab", ar: "تكرار علامة التبويب", ja: "タブを複製", pt: "Duplicar aba", zh: "复制标签页", cs: "Duplikovat kartu", es: "Duplicar pestaña", de: "Tab duplizieren", fr: "Dupliquer l’onglet", tr: "Sekmeyi çoğalt", tw: "複製分頁", ko: "탭 복제", uk: "Дублювати вкладку", pl: "Duplikuj kartę"), false);
        if count > 1 {
            menu::item(m, 2, "\u{E8A7}", t!("Переместить в новое окно", "Move tab to new window", ar: "نقل علامة التبويب إلى نافذة جديدة", ja: "タブを新しいウィンドウに移動", pt: "Mover aba para nova janela", zh: "移至新窗口", cs: "Přesunout kartu do nového okna", es: "Mover pestaña a una ventana nueva", de: "Tab in neues Fenster verschieben", fr: "Déplacer l’onglet dans une nouvelle fenêtre", tr: "Sekmeyi yeni pencereye taşı", tw: "移至新視窗", ko: "새 창으로 탭 이동", uk: "Перемістити вкладку в нове вікно", pl: "Przenieś kartę do nowego okna"), false);
            menu::sep(m);
            menu::item(m, 3, "\u{E711}", t!("Закрыть вкладку\tCtrl+W", "Close tab\tCtrl+W", ar: "إغلاق علامة التبويب\tCtrl+W", ja: "タブを閉じる\tCtrl+W", pt: "Fechar aba\tCtrl+W", zh: "关闭标签页\tCtrl+W", cs: "Zavřít kartu\tCtrl+W", es: "Cerrar pestaña\tCtrl+W", de: "Tab schließen\tCtrl+W", fr: "Fermer l’onglet\tCtrl+W", tr: "Sekmeyi kapat\tCtrl+W", tw: "關閉分頁\tCtrl+W", ko: "탭 닫기\tCtrl+W", uk: "Закрити вкладку\tCtrl+W", pl: "Zamknij kartę\tCtrl+W"), false);
            menu::item(m, 4, "\u{E894}", t!("Закрыть другие вкладки", "Close other tabs", ar: "إغلاق علامات التبويب الأخرى", ja: "他のタブを閉じる", pt: "Fechar outras abas", zh: "关闭其他标签页", cs: "Zavřít ostatní karty", es: "Cerrar otras pestañas", de: "Andere Tabs schließen", fr: "Fermer les autres onglets", tr: "Diğer sekmeleri kapat", tw: "關閉其他分頁", ko: "다른 탭 닫기", uk: "Закрити інші вкладки", pl: "Zamknij inne karty"), false);
            if idx + 1 < count {
                menu::item(m, 5, "\u{E72A}", t!("Закрыть вкладки справа", "Close tabs to the right", ar: "إغلاق علامات التبويب على اليمين", ja: "右側のタブを閉じる", pt: "Fechar abas à direita", zh: "关闭右侧标签页", cs: "Zavřít karty napravo", es: "Cerrar pestañas a la derecha", de: "Tabs rechts schließen", fr: "Fermer les onglets à droite", tr: "Sağdaki sekmeleri kapat", tw: "關閉右側分頁", ko: "오른쪽 탭 닫기", uk: "Закрити вкладки праворуч", pl: "Zamknij karty po prawej"), false);
            }
        }
        if crate::has_closed_tabs() {
            menu::sep(m);
            menu::item(m, 6, "\u{E7A7}", t!("Открыть закрытую вкладку\tCtrl+Shift+T", "Reopen closed tab\tCtrl+Shift+T", ar: "إعادة فتح علامة التبويب المغلقة\tCtrl+Shift+T", ja: "閉じたタブを再度開く\tCtrl+Shift+T", pt: "Reabrir aba fechada\tCtrl+Shift+T", zh: "重新打开关闭的标签页\tCtrl+Shift+T", cs: "Znovu otevřít zavřenou kartu\tCtrl+Shift+T", es: "Volver a abrir pestaña cerrada\tCtrl+Shift+T", de: "Geschlossenen Tab wieder öffnen\tCtrl+Shift+T", fr: "Rouvrir l’onglet fermé\tCtrl+Shift+T", tr: "Kapatılan sekmeyi yeniden aç\tCtrl+Shift+T", tw: "重新開啟已關閉的分頁\tCtrl+Shift+T", ko: "닫은 탭 다시 열기\tCtrl+Shift+T", uk: "Відкрити закриту вкладку\tCtrl+Shift+T", pl: "Otwórz ponownie zamkniętą kartę\tCtrl+Shift+T"), false);
        }
        match menu::track_at(root, m, Some(at)) {
            1 => { PostMessageW(root, WM_UI, 31, idx as isize); }
            2 => { PostMessageW(root, WM_UI, 28, idx as isize); }
            3 => { PostMessageW(root, WM_UI, 2, idx as isize); }
            4 => { PostMessageW(root, WM_UI, 32, idx as isize); }
            5 => { PostMessageW(root, WM_UI, 33, idx as isize); }
            6 => { PostMessageW(root, WM_UI, 34, 0); }
            _ => {}
        }
        return;
    }
    if inside(&l.pill, x, y) && !searching() {
        let target = crumb_at(x, y).and_then(crumb_path).unwrap_or_else(crate::cur_dir);
        let mut at = POINT { x, y };
        ClientToScreen(h, &mut at);
        let m = CreatePopupMenu();
        let addr = crate::address_text(&target);
        if !addr.is_empty() {
            menu::item(m, 1, "\u{E8C8}", t!("Копировать адрес", "Copy address", ar: "نسخ العنوان", ja: "アドレスをコピー", pt: "Copiar endereço", zh: "复制地址", cs: "Kopírovat adresu", es: "Copiar dirección", de: "Adresse kopieren", fr: "Copier l’adresse", tr: "Adresi kopyala", tw: "複製位址", ko: "주소 복사", uk: "Копіювати адресу", pl: "Kopiuj adres"), false);
        }
        menu::item(m, 2, "\u{E70F}", t!("Изменить адрес", "Edit address", ar: "تعديل العنوان", ja: "アドレスの編集", pt: "Editar endereço", zh: "编辑地址", cs: "Upravit adresu", es: "Editar dirección", de: "Adresse bearbeiten", fr: "Modifier l’adresse", tr: "Adresi düzenle", tw: "編輯位址", ko: "주소 편집", uk: "Змінити адресу", pl: "Edytuj adres"), false);
        if !target.as_os_str().is_empty() {
            menu::sep(m);
            menu::item(m, 3, "\u{E8A9}", t!("Открыть в новой вкладке", "Open in new tab", ar: "فتح في علامة تبويب جديدة", ja: "新しいタブで開く", pt: "Abrir em nova aba", zh: "在新标签页中打开", cs: "Otevřít na nové kartě", es: "Abrir en una nueva pestaña", de: "In neuem Tab öffnen", fr: "Ouvrir dans un nouvel onglet", tr: "Yeni sekmede aç", tw: "在新分頁中開啟", ko: "새 탭에서 열기", uk: "Відкрити в новій вкладці", pl: "Otwórz w nowej karcie"), false);
        }
        match menu::track_at(root, m, Some(at)) {
            1 => { let _ = crate::sh::clip_text(root, &addr); }
            2 => { crate::edits::address_focus(); }
            3 => { crate::tab_open(target); }
            _ => {}
        }
        return;
    }
    if y >= sc(40) && k == NONE && !inside(&l.pill, x, y) {
        PostMessageW(root, WM_UI, 23, 0);
    }
}
