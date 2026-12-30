use std::{ffi::c_void, path::Path, ptr};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::{Com::{IServiceProvider, IServiceProvider_Impl}, Ole::IObjectWithSite},
        UI::Shell::*,
    },
};
use super::{fileop::item, menu::{MenuTarget, show_target}, menu_util::MenuChoice};

/// Minimal `IServiceProvider` + `IFolderView` site for folder-background `IContextMenu` instances.
/// Cascading `ExtendedSubCommandsKey` / `SubCommands` handlers (e.g. PowerShell 7, Give access to)
/// query `SID_SFolderView` -> `IFolderView::Items(SVGIO_SELECTION | SVGIO_FLAG_VIEWORDER, IID_IShellItemArray)`
/// during `WM_INITMENUPOPUP`; without a site they collapse to an empty submenu.
#[implement(IServiceProvider, IFolderView)]
struct BgFolderSite {
    folder: IShellFolder,
    item: IShellItem,
    items: IShellItemArray,
}

impl IServiceProvider_Impl for BgFolderSite_Impl {
    fn QueryService(&self, guidservice: *const GUID, riid: *const GUID, ppv: *mut *mut c_void) -> Result<()> {
        unsafe {
            if ppv.is_null() { return Err(E_POINTER.into()); }
            *ppv = ptr::null_mut();
            let wants_fv = (!riid.is_null() && *riid == IFolderView::IID)
                || (!guidservice.is_null() && *guidservice == IFolderView::IID);
            if wants_fv {
                let fv: IFolderView = self.to_interface();
                *ppv = fv.into_raw();
                return Ok(());
            }
            Err(E_NOINTERFACE.into())
        }
    }
}

impl IFolderView_Impl for BgFolderSite_Impl {
    fn GetCurrentViewMode(&self) -> Result<u32> { Ok(FVM_DETAILS.0 as u32) }
    fn SetCurrentViewMode(&self, _: u32) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn GetFolder(&self, riid: *const GUID, ppv: *mut *mut c_void) -> Result<()> {
        unsafe {
            if riid.is_null() || ppv.is_null() { return Err(E_POINTER.into()); }
            *ppv = ptr::null_mut();
            if self.folder.query(riid, ppv).is_ok() { return Ok(()); }
            if self.item.query(riid, ppv).is_ok() { return Ok(()); }
            Err(E_NOINTERFACE.into())
        }
    }
    fn Item(&self, _: i32) -> Result<*mut Common::ITEMIDLIST> { Err(E_FAIL.into()) }
    fn ItemCount(&self, _: &_SVGIO) -> Result<i32> { Ok(0) }
    fn Items(&self, _: &_SVGIO, riid: *const GUID, ppv: *mut *mut c_void) -> Result<()> {
        unsafe {
            if riid.is_null() || ppv.is_null() { return Err(E_POINTER.into()); }
            *ppv = ptr::null_mut();
            self.items.query(riid, ppv).ok()
        }
    }
    fn GetSelectionMarkedItem(&self) -> Result<i32> { Err(E_FAIL.into()) }
    fn GetFocusedItem(&self) -> Result<i32> { Err(E_FAIL.into()) }
    fn GetItemPosition(&self, _: *const Common::ITEMIDLIST) -> Result<POINT> { Err(E_NOTIMPL.into()) }
    fn GetSpacing(&self, _: *mut POINT) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn GetDefaultSpacing(&self) -> Result<POINT> { Err(E_NOTIMPL.into()) }
    fn GetAutoArrange(&self) -> Result<()> { Err(S_FALSE.into()) }
    fn SelectItem(&self, _: i32, _: u32) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn SelectAndPositionItems(&self, _: u32, _: *const *const Common::ITEMIDLIST, _: *const POINT, _: u32) -> Result<()> { Err(E_NOTIMPL.into()) }
}

/// Clears `IObjectWithSite::SetSite(None)` when the context menu finishes to avoid COM reference cycles.
pub(super) struct BgSiteGuard(Option<IObjectWithSite>);
impl BgSiteGuard {
    pub(super) fn none() -> Self { Self(None) }
}
impl Drop for BgSiteGuard {
    fn drop(&mut self) {
        if let Some(ows) = self.0.take() {
            unsafe { let _ = ows.SetSite(None); }
        }
    }
}

/// Binds a real filesystem directory to Windows' native folder background `IContextMenu`
/// (`HKCR\Directory\Background\shell` and `shellex\ContextMenuHandlers`, #2882),
/// attaching an `IFolderView` site so cascading `ExtendedSubCommandsKey` / `Sharing` submenus populate.
pub(super) unsafe fn folder_bg_context_menu(hwnd: HWND, dir: &Path) -> Result<(IContextMenu, BgSiteGuard)> {
    let dir_buf = dir.to_path_buf();
    unsafe {
        let shell_item = item(&dir_buf)?;
        let folder: IShellFolder = shell_item.BindToHandler(None, &BHID_SFObject)?;
        let cm: IContextMenu = folder.CreateViewObject(hwnd)?;
        let guard = match (cm.cast::<IObjectWithSite>(), SHCreateShellItemArrayFromShellItem(&shell_item)) {
            (Ok(ows), Ok(items)) => {
                let site: IUnknown = BgFolderSite { folder, item: shell_item, items }.into();
                if ows.SetSite(&site).is_ok() { BgSiteGuard(Some(ows)) } else { BgSiteGuard::none() }
            }
            _ => BgSiteGuard::none(),
        };
        Ok((cm, guard))
    }
}

/// Shows Windows' native folder background Shell context menu for `dir` with `extra` appended at the bottom.
pub fn show_folder_bg(
    h: *mut c_void,
    dir: &Path,
    extra: &[(u32, &str)],
    at: Option<windows_sys::Win32::Foundation::POINT>,
) -> Result<MenuChoice> {
    show_target(h, MenuTarget::FolderBg(dir.to_path_buf()), extra, at, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID, GetMenuItemInfoW,
        MENUITEMINFOW, MIIM_SUBMENU, WM_INITMENUPOPUP,
    };
    use super::super::menu_util::insert_extra_items;

    #[test]
    fn folder_bg_context_menu_binds_and_populates_real_temp_directory() {
        super::super::init();
        let dir = std::env::temp_dir().join(format!("rx-folder-bg-menu-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let (count, after_extra, last_id) = unsafe {
            let (cm, _site) = folder_bg_context_menu(HWND::default(), &dir).unwrap();
            let menu = CreatePopupMenu().unwrap();
            let loaded = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE);
            let count = GetMenuItemCount(Some(menu));
            let extra = [(crate::MENU_BG_FULL, "Show full menu".to_string())];
            insert_extra_items(menu, &extra, true);
            let after_extra = GetMenuItemCount(Some(menu));
            let last_id = GetMenuItemID(menu, after_extra - 1);
            DestroyMenu(menu).unwrap();
            drop(cm);
            loaded.ok().unwrap();
            (count, after_extra, last_id)
        };

        let _ = fs::remove_dir_all(&dir);
        assert!(count > 0, "expected Windows folder background menu items, got {count}");
        assert_eq!(after_extra, count + 2, "expected separator + extra item appended at bottom");
        assert_eq!(last_id, crate::MENU_BG_FULL);
    }

    #[test]
    fn folder_bg_submenus_populate_via_folder_view_site() {
        super::super::init();
        let dir = std::env::temp_dir().join(format!("rx-folder-bg-submenus-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let (submenus_checked, empty_after_init) = unsafe {
            let (cm, _site) = folder_bg_context_menu(HWND::default(), &dir).unwrap();
            let cm2: IContextMenu2 = cm.cast().unwrap();
            let menu = CreatePopupMenu().unwrap();
            cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE).ok().unwrap();
            let count = GetMenuItemCount(Some(menu)).max(0) as u32;
            let (mut checked, mut empty) = (0usize, 0usize);
            for pos in 0..count {
                let mut mi = MENUITEMINFOW {
                    cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_SUBMENU,
                    ..Default::default()
                };
                if GetMenuItemInfoW(menu, pos, true, &mut mi).is_ok() && !mi.hSubMenu.is_invalid() {
                    checked += 1;
                    let _ = cm2.HandleMenuMsg(WM_INITMENUPOPUP, WPARAM(mi.hSubMenu.0 as usize), LPARAM(pos as isize));
                    if GetMenuItemCount(Some(mi.hSubMenu)) <= 0 { empty += 1; }
                }
            }
            DestroyMenu(menu).unwrap();
            (checked, empty)
        };

        let _ = fs::remove_dir_all(&dir);
        assert!(submenus_checked > 0, "expected at least one submenu (e.g. New)");
        assert_eq!(empty_after_init, 0, "cascading folder-background submenus must not collapse to 0 items");
    }

    #[test]
    fn folder_bg_context_menu_rejects_missing_directory() {
        super::super::init();
        let missing = std::env::temp_dir().join(format!("rx-folder-bg-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&missing);
        let res = unsafe { folder_bg_context_menu(HWND::default(), &missing) };
        assert!(res.is_err());
    }
}
