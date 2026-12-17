//! Accessibility: self-painted windows get a UI Automation identity, and (round four) their clickable regions
//! become a real per-control tree with the Invoke pattern. The whole integration stays small: name-only windows
//! use `attach_name` plus one `WM_GETOBJECT` arm (or `subclass` when a framework owns the procedure); windows
//! that want controls use `attach_tree`, refresh `set_regions` when their layout changes, and arm one more
//! message — `invoke_msg()` — whose word is a region id and whose handler runs the same click code the mouse
//! would. The provider is a server-side `IRawElementProviderSimple` (+ Fragment + FragmentRoot on tree windows)
//! reporting Name, control type and the child regions; everything else delegates to the host provider, which
//! describes the real Win32 window underneath. The windows-sys crate has no UIA, so this module uses the
//! `windows` crate behind the `uia` feature.
use std::{collections::HashMap, sync::{Mutex, OnceLock}};

use windows::core::{implement, BSTR, IUnknown, Interface};
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, HWND, WPARAM, LPARAM};
use windows::Win32::System::{Com::SAFEARRAY, Ole::{SafeArrayCreateVector, SafeArrayPutElement}, Variant::{VARIANT, VT_I4, VT_UNKNOWN}};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderFragment, IRawElementProviderFragment_Impl, IRawElementProviderFragmentRoot,
    IRawElementProviderFragmentRoot_Impl, IRawElementProviderSimple, IRawElementProviderSimple_Impl,
    IInvokeProvider, IInvokeProvider_Impl, NavigateDirection, NavigateDirection_FirstChild,
    NavigateDirection_LastChild, NavigateDirection_NextSibling, NavigateDirection_Parent,
    NavigateDirection_PreviousSibling, ProviderOptions, ProviderOptions_ServerSideProvider, HUIANODE,
    UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UIA_InvokePatternId, UIA_IsKeyboardFocusablePropertyId,
    UIA_NamePropertyId, UIA_PATTERN_ID, UIA_PROPERTY_ID, UIA_WindowControlTypeId, UiaGetRuntimeId,
    UiaHostProviderFromHwnd, UiaRect, UiaReturnRawElementProvider,
};

// hwnd (as usize) → the provider. Only the window's own thread reads its entry (WM_GETOBJECT arrives there),
// but the client side of UIA holds the interface through its own reference, so the Holder needs to be Send.
static PROVIDERS: OnceLock<Mutex<HashMap<usize, Holder>>> = OnceLock::new();

struct Holder {
    simple: IRawElementProviderSimple,
    /// Tree windows only: the same object's Fragment and FragmentRoot faces (children navigate back through
    /// them; windows-rs offers no clean self-reference from inside an `*_Impl` method), and their live list.
    frag: Option<IRawElementProviderFragment>,
    frag_root: Option<IRawElementProviderFragmentRoot>,
    regions: Option<Mutex<Vec<Region>>>,
}

unsafe impl Send for Holder {}

/// A clickable region of a self-painted window, as the window knows it: its own id (posted back on Invoke),
/// its display name, and its rectangle in screen pixels (left, top, width, height).
#[derive(Clone)]
pub struct Region {
    pub id: i32,
    pub name: String,
    pub rect: (f64, f64, f64, f64),
}

/// The `WM_APP` message a tree window should arm to run a region's click: the word carries the region's id.
pub fn invoke_msg() -> u32 {
    windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 33
}

/// The live region list of a tree window (an empty vec for name-only windows).
fn regions_of(hwnd: HWND) -> Vec<Region> {
    let Some(m) = PROVIDERS.get() else { return Vec::new() };
    let g = m.lock().unwrap();
    let Some(h) = g.get(&(hwnd.0 as usize)) else { return Vec::new() };
    let Some(r) = &h.regions else { return Vec::new() };
    r.lock().unwrap().clone()
}

fn region_at(hwnd: HWND, index: usize) -> Option<Region> {
    regions_of(hwnd).get(index).cloned()
}

/// Whether the tree window still has a region at `index` (a cheap liveness check for pattern queries).
fn has_region(hwnd: HWND, index: usize) -> bool {
    regions_of(hwnd).len() > index
}

/// The S_OK + NULL an out-interface carries when there is no element in the asked direction (windows-rs cannot
/// express a null interface in `Result<I>`, and `mem::zeroed` panics on the interface's null-vtable niche, so
/// the null pointer is transmuted in).
fn no_element<T: windows::core::Interface>() -> windows::core::Result<T> {
    Ok(unsafe { core::mem::transmute_copy::<*mut core::ffi::c_void, T>(&std::ptr::null_mut()) })
}

/// A runtime id that is stable for one (window, region) pair and unlike any hwnd's id: `[3, hwnd, index]`.
fn runtime_id(hwnd: HWND, index: usize) -> windows::core::Result<*mut SAFEARRAY> {
    id_array(&[3, (hwnd.0 as usize & 0x7fff_ffff) as i32, index as i32])
}

/// A freshly built VT_I4 SAFEARRAY the caller (UIA) owns and frees.
fn id_array(vals: &[i32]) -> windows::core::Result<*mut SAFEARRAY> {
    unsafe {
        let sa = SafeArrayCreateVector(VT_I4, 0, vals.len() as u32);
        if sa.is_null() {
            return Err(E_FAIL.into());
        }
        for (i, v) in vals.iter().enumerate() {
            let idx = i as i32;
            SafeArrayPutElement(sa, &idx, v as *const i32 as *const core::ffi::c_void)?;
        }
        Ok(sa)
    }
}

/// An empty SAFEARRAY (of interfaces the caller would own) — "no embedded fragment roots".
fn empty_array() -> windows::core::Result<*mut SAFEARRAY> {
    let sa = unsafe { SafeArrayCreateVector(VT_UNKNOWN, 0, 0) };
    if sa.is_null() {
        Err(E_FAIL.into())
    } else {
        Ok(sa)
    }
}

// ---------- round one: the named window ----------

#[implement(IRawElementProviderSimple)]
struct WindowNameProvider {
    hwnd: HWND,
    name: BSTR,
}

impl IRawElementProviderSimple_Impl for WindowNameProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider) // we render the window ourselves; there is no HWND-content provider underneath
    }
    fn GetPatternProvider(&self, _patternid: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        Err(E_NOTIMPL.into()) // name-only windows expose identity; the patterns live on tree windows
    }
    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        // if/else, not match: the property ids are camelCase constants, and a match arm would trip the
        // non_upper_case_globals lint
        let v = if propertyid == UIA_NamePropertyId {
            VARIANT::from(self.name.clone())
        } else if propertyid == UIA_ControlTypePropertyId {
            VARIANT::from(UIA_WindowControlTypeId.0)
        } else if propertyid == UIA_IsKeyboardFocusablePropertyId {
            VARIANT::from(false)
        } else {
            VARIANT::default() // VT_EMPTY: "not specified", UIA falls back to the host provider
        };
        Ok(v)
    }
    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

// ---------- round four: the tree window (regions + Invoke) ----------

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct TreeProvider {
    hwnd: HWND,
    name: BSTR,
}

impl TreeProvider {
    /// A fresh Fragment face of "this" root: UIA never compares provider object identity, it compares runtime
    /// ids, and this window's id lives on the hwnd (delegated to the host) — so a rebuilt face behaves as the
    /// same element.
    fn own_fragment(&self) -> windows::core::Result<IRawElementProviderFragment> {
        let again: IRawElementProviderSimple = TreeProvider { hwnd: self.hwnd, name: self.name.clone() }.into();
        again.cast()
    }
    /// Ditto for the root face that children's `FragmentRoot()` must return.
    fn own_root(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        let again: IRawElementProviderSimple = TreeProvider { hwnd: self.hwnd, name: self.name.clone() }.into();
        again.cast()
    }
}

impl IRawElementProviderSimple_Impl for TreeProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }
    fn GetPatternProvider(&self, _patternid: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        Err(E_NOTIMPL.into()) // the root itself has no pattern; the Invoke pattern lives on the regions
    }
    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        let v = if propertyid == UIA_NamePropertyId {
            VARIANT::from(self.name.clone())
        } else if propertyid == UIA_ControlTypePropertyId {
            VARIANT::from(UIA_WindowControlTypeId.0)
        } else if propertyid == UIA_IsKeyboardFocusablePropertyId {
            VARIANT::from(false)
        } else {
            VARIANT::default()
        };
        Ok(v)
    }
    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for TreeProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> windows::core::Result<IRawElementProviderFragment> {
        let n = regions_of(self.hwnd).len();
        // if/else, not match: the direction constants are camelCase, and a match arm would trip the
        // non_upper_case_globals lint
        let index = if direction == NavigateDirection_FirstChild {
            0
        } else if direction == NavigateDirection_LastChild {
            n.saturating_sub(1)
        } else {
            return no_element(); // the root has no parent or siblings: the hwnd tree takes over above it
        };
        if n == 0 {
            return no_element();
        }
        child_fragment(self.hwnd, index)
    }
    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        // the core needs the window's own runtime id to represent this fragment as an element (e.g. as the
        // parent a region navigates to): the host provider cannot be asked through here, so query it directly
        let mut id = std::ptr::null_mut();
        unsafe { UiaGetRuntimeId(HUIANODE(self.hwnd.0), &mut id)? };
        Ok(id)
    }
    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        Err(E_NOTIMPL.into()) // ditto: the host provider reports the window rectangle
    }
    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        empty_array()
    }
    fn SetFocus(&self) -> windows::core::Result<()> {
        unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd.0) };
        Ok(())
    }
    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        self.own_root()
    }
}

impl IRawElementProviderFragmentRoot_Impl for TreeProvider_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> windows::core::Result<IRawElementProviderFragment> {
        for (i, r) in regions_of(self.hwnd).into_iter().enumerate() {
            let (rx, ry, rw, rh) = r.rect;
            if x >= rx && x < rx + rw && y >= ry && y < ry + rh {
                return child_fragment(self.hwnd, i);
            }
        }
        self.own_fragment()
    }
    fn GetFocus(&self) -> windows::core::Result<IRawElementProviderFragment> {
        self.own_fragment()
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment)]
struct RegionProvider {
    hwnd: HWND,
    index: usize,
    parent: IRawElementProviderFragment, // the root's fragment face, for Navigate(Parent)
    root: IRawElementProviderFragmentRoot, // and its fragment-root face, for FragmentRoot()
}

fn child_fragment(hwnd: HWND, index: usize) -> windows::core::Result<IRawElementProviderFragment> {
    if index >= regions_of(hwnd).len() {
        return no_element(); // past the last region: the sibling walk must stop here
    }
    let Some(m) = PROVIDERS.get() else { return Err(E_FAIL.into()) };
    let g = m.lock().unwrap();
    let Some(h) = g.get(&(hwnd.0 as usize)) else { return Err(E_FAIL.into()) };
    let Some(parent) = &h.frag else { return Err(E_FAIL.into()) };
    let Some(root) = &h.frag_root else { return Err(E_FAIL.into()) };
    let child: IRawElementProviderFragment = RegionProvider {
        hwnd,
        index,
        parent: parent.clone(),
        root: root.clone(),
    }
    .into();
    Ok(child)
}

impl IRawElementProviderSimple_Impl for RegionProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }
    fn GetPatternProvider(&self, patternid: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        if patternid == UIA_InvokePatternId && has_region(self.hwnd, self.index) {
            // the provider-side pattern (IInvokeProvider), not the client-side IUIAutomationInvokePattern the
            // core QIs for its own clients — the wrong face comes back as S_OK + NULL on the far end
            return Ok(RegionInvoke { hwnd: self.hwnd, index: self.index }.into());
        }
        Err(E_NOTIMPL.into())
    }
    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        let region = region_at(self.hwnd, self.index).ok_or(E_FAIL)?;
        let v = if propertyid == UIA_NamePropertyId {
            VARIANT::from(BSTR::from(region.name.as_str()))
        } else if propertyid == UIA_ControlTypePropertyId {
            VARIANT::from(UIA_ButtonControlTypeId.0)
        } else if propertyid == UIA_IsKeyboardFocusablePropertyId {
            VARIANT::from(true)
        } else {
            VARIANT::default()
        };
        Ok(v)
    }
    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        Err(E_NOTIMPL.into()) // a region is a fragment, not an hwnd: there is no host provider beneath it
    }
}

impl IRawElementProviderFragment_Impl for RegionProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> windows::core::Result<IRawElementProviderFragment> {
        if direction == NavigateDirection_Parent {
            return Ok(self.parent.clone());
        }
        if direction == NavigateDirection_NextSibling {
            return child_fragment(self.hwnd, self.index + 1);
        }
        if direction == NavigateDirection_PreviousSibling && self.index > 0 {
            return child_fragment(self.hwnd, self.index - 1);
        }
        no_element() // a region is a leaf
    }
    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        runtime_id(self.hwnd, self.index)
    }
    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        let r = region_at(self.hwnd, self.index).ok_or(E_FAIL)?;
        Ok(UiaRect { left: r.rect.0, top: r.rect.1, width: r.rect.2, height: r.rect.3 })
    }
    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        empty_array()
    }
    fn SetFocus(&self) -> windows::core::Result<()> {
        unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd.0) };
        Ok(())
    }
    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        Ok(self.root.clone())
    }
}

#[implement(IInvokeProvider)]
struct RegionInvoke {
    hwnd: HWND,
    index: usize,
}

impl IInvokeProvider_Impl for RegionInvoke_Impl {
    fn Invoke(&self) -> windows::core::Result<()> {
        let Some(r) = region_at(self.hwnd, self.index) else { return Ok(()) }; // the layout dropped it meanwhile
        // word = the region's id; lParam = the region's center in client pixels, so a handler without a
        // per-id click arm can synthesize a real mouse click at the exact spot (the bar's app buttons)
        let cx = (r.rect.0 + r.rect.2 / 2.0) as i32;
        let cy = (r.rect.1 + r.rect.3 / 2.0) as i32;
        let mut c = windows_sys::Win32::Foundation::POINT { x: cx, y: cy };
        unsafe { windows_sys::Win32::Graphics::Gdi::ScreenToClient(self.hwnd.0, &mut c) };
        let lp = ((c.x as i16 as isize) & 0xFFFF) | (((c.y as i16 as isize) & 0xFFFF) << 16);
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(self.hwnd.0, invoke_msg(), r.id as usize, lp) };
        Ok(())
    }
}

// ---------- the public integration ----------

/// Registers a named provider for `hwnd`; call when the window is created. Reattaching replaces the name.
pub fn attach_name(hwnd: windows_sys::Win32::Foundation::HWND, name: &str) {
    if hwnd.is_null() {
        return; // a failed CreateWindowExW must not register a null-key entry
    }
    let simple: IRawElementProviderSimple = WindowNameProvider { hwnd: HWND(hwnd), name: BSTR::from(name) }.into();
    PROVIDERS.get_or_init(Default::default)
        .lock().unwrap()
        .insert(hwnd as usize, Holder { simple, frag: None, frag_root: None, regions: None });
}

/// Registers a tree provider for `hwnd`: the same name as `attach_name`, plus per-region children and Invoke.
/// Refresh the children with `set_regions` (paint time, when the layout is at hand); arm `invoke_msg()` in the
/// window procedure and run the region's click there.
pub fn attach_tree(hwnd: windows_sys::Win32::Foundation::HWND, name: &str) {
    let simple: IRawElementProviderSimple = TreeProvider { hwnd: HWND(hwnd), name: BSTR::from(name) }.into();
    let frag: IRawElementProviderFragment = simple.cast().expect("the tree provider carries its fragment");
    let frag_root: IRawElementProviderFragmentRoot = simple.cast().expect("the tree provider carries its fragment root");
    PROVIDERS.get_or_init(Default::default)
        .lock().unwrap()
        .insert(hwnd as usize, Holder { simple, frag: Some(frag), frag_root: Some(frag_root), regions: Some(Mutex::new(Vec::new())) });
}

/// Replaces the live region list of a tree window (call whenever the layout moved; UIA queries read it afresh).
pub fn set_regions(hwnd: windows_sys::Win32::Foundation::HWND, regions: Vec<Region>) {
    let Some(m) = PROVIDERS.get() else { return };
    let g = m.lock().unwrap();
    let Some(h) = g.get(&(hwnd as usize)) else { return };
    let Some(r) = &h.regions else { return };
    r.lock().unwrap().clone_from(&regions);
}

/// Drops the provider (call when the window is destroyed; a dead entry is harmless but leaks the name).
pub fn detach(hwnd: windows_sys::Win32::Foundation::HWND) {
    if let Some(m) = PROVIDERS.get() {
        m.lock().unwrap().remove(&(hwnd as usize));
    }
}

/// The `WM_GETOBJECT` arm: the provider's LRESULT, or 0 when the window has none (call `DefWindowProcW` then).
pub fn handle_getobject(hwnd: windows_sys::Win32::Foundation::HWND, wp: usize, lp: isize) -> isize {
    let Some(p) = PROVIDERS.get().and_then(|m| m.lock().unwrap().get(&(hwnd as usize)).map(|h| h.simple.clone())) else {
        return 0;
    };
    unsafe { UiaReturnRawElementProvider(HWND(hwnd), WPARAM(wp), LPARAM(lp), &p).0 }
}

/// For windows whose procedure belongs to a framework (native-windows-gui and friends): a comctl32 subclass
/// that answers `WM_GETOBJECT` before the framework sees the message. Call once after the window exists;
/// `attach_name` gives it the name. The subclass stays installed for the life of the window — one per process
/// is nothing, and a framework-owned procedure cannot gain an arm any other way.
///
/// # Safety
/// `hwnd` must be a live top-level window of this process; call once after the window exists.
pub unsafe fn subclass(hwnd: windows_sys::Win32::Foundation::HWND) {
    unsafe extern "system" fn sub_proc(
        hwnd: windows_sys::Win32::Foundation::HWND,
        msg: u32,
        wp: usize,
        lp: isize,
        _id: usize,
        _ref: usize,
    ) -> isize {
        if msg == windows_sys::Win32::UI::WindowsAndMessaging::WM_GETOBJECT {
            let r = handle_getobject(hwnd, wp, lp);
            if r != 0 {
                return r;
            }
        }
        unsafe { windows_sys::Win32::UI::Shell::DefSubclassProc(hwnd, msg, wp, lp) }
    }
    unsafe { windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(sub_proc), 0x5749_5349, 0) }; // 'WISI'
}

#[cfg(all(test, feature = "uia"))]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern};
    use windows_sys::Win32::Foundation::HWND as SysHwnd;
    use windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext;
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, PeekMessageW,
        PM_REMOVE, RegisterClassW, TranslateMessage, WNDCLASSW, WS_OVERLAPPED, WS_POPUP,
    };

    // The ids the regions carry back on Invoke (the same constants the bar's click dispatcher knows).
    const R0: i32 = 1;
    const R1: i32 = -10;
    const R2: i32 = -4;

    static INVOKED: Mutex<Vec<i32>> = Mutex::new(Vec::new());

    // A real UIA client (the same COM API Narrator uses) must read back what the providers report: this is the
    // end-to-end proof, not just a unit test of the structs. ONE test drives everything in sequence — a titled
    // window, an untitled one, a plain DefWindowProc window carried only by the subclass, and a tree window with
    // three clickable regions — because two parallel tests each run their own STA client thread and the
    // process-wide UIA core makes them race on its OLE marshal window. The tree assertions walk the fragment
    // tree (Navigate), read a region's rectangle and control type, hit-test a point, and press the Invoke
    // pattern of the middle region; the window thread pumps the posted Invoke back into `INVOKED`.
    #[test]
    fn uia_client_drives_windows_and_the_region_tree() {
        const TITLED: &str = "WinRust UIA Test Window";
        const UNTITLED: &str = "WinRust Untitled Test";
        const TREE: &str = "WinRust Tree Test";
        let _ = unsafe { SetProcessDpiAwarenessContext(-4isize as _) }; // coordinates in physical pixels, like UIA's
        let class_name: Vec<u16> = "WinRustUiaTest\0".encode_utf16().collect();
        let title: Vec<u16> = format!("{TITLED}\0").encode_utf16().collect();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<(usize, usize, usize, usize, i32, i32, i32, i32)>();
        let (quit_tx, quit_rx) = std::sync::mpsc::channel::<()>();
        let th = std::thread::spawn(move || unsafe {
            let hmod = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(wndproc);
            wc.hInstance = hmod;
            wc.lpszClassName = class_name.as_ptr();
            RegisterClassW(&wc);
            let hwnd: SysHwnd = CreateWindowExW(0, class_name.as_ptr(), title.as_ptr(), WS_OVERLAPPED, 0, 0, 120, 80, std::ptr::null_mut(), std::ptr::null_mut(), hmod, std::ptr::null());
            // no title on purpose: the window text is empty, like every self-painted WinRust surface
            let bare: SysHwnd = CreateWindowExW(0, class_name.as_ptr(), std::ptr::null(), WS_OVERLAPPED, 140, 0, 120, 80, std::ptr::null_mut(), std::ptr::null_mut(), hmod, std::ptr::null());
            // ...and a third whose procedure is a plain DefWindowProc (the framework-owned case): a comctl32 subclass
            // must carry WM_GETOBJECT to us before the default procedure swallows it.
            let sub_class: Vec<u16> = "WinRustUiaSub\0".encode_utf16().collect();
            let sub_wc = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: hmod,
                lpszClassName: sub_class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&sub_wc);
            let subbed: SysHwnd = CreateWindowExW(0, sub_class.as_ptr(), std::ptr::null(), WS_OVERLAPPED, 280, 0, 120, 80, std::ptr::null_mut(), std::ptr::null_mut(), hmod, std::ptr::null());
            // WS_POPUP, not WS_OVERLAPPED: a plain overlapped window gets a full frame (caption included), and
            // the client area the regions must fit comes back far smaller than the created size. Down at y=300
            // (the running WinRust bar owns the top strip) and topmost, so the hit test stays on this window
            // instead of whatever application sits underneath.
            let tree: SysHwnd = CreateWindowExW(8 /* WS_EX_TOPMOST */, class_name.as_ptr(), std::ptr::null(), WS_POPUP, 420, 300, 300, 80, std::ptr::null_mut(), std::ptr::null_mut(), hmod, std::ptr::null());
            assert!(!hwnd.is_null() && !bare.is_null() && !subbed.is_null() && !tree.is_null(), "the test windows must exist");
            attach_name(hwnd, TITLED);
            attach_name(bare, UNTITLED);
            attach_name(subbed, "WinRust Subclassed");
            subclass(subbed);
            attach_tree(tree, TREE);
            let (mut o, mut cr) = (windows_sys::Win32::Foundation::POINT { x: 0, y: 0 }, windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 0, bottom: 0 });
            ClientToScreen(tree, &mut o);
            GetClientRect(tree, &mut cr);
            ready_tx.send((hwnd as usize, bare as usize, subbed as usize, tree as usize, o.x, o.y, cr.right, cr.bottom)).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while std::time::Instant::now() < deadline && quit_rx.try_recv().is_err() {
                let mut m: windows_sys::Win32::UI::WindowsAndMessaging::MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            detach(hwnd);
            detach(bare);
            detach(subbed);
            detach(tree);
            DestroyWindow(hwnd);
            DestroyWindow(bare);
            DestroyWindow(subbed);
            DestroyWindow(tree);
        });
        let (titled_raw, bare_raw, sub_raw, tree_raw, cx, cy, cw, ch) = ready_rx.recv().unwrap();
        assert!(cw > 100 && ch > 30, "the tree window's client area must hold the three regions: cw={cw} ch={ch} at ({cx},{cy})");
        // 60-wide regions would not fit a DPI-virtualized client area (SetProcessDpiAwarenessContext is a
        // maybe): three 50-wide regions fit any of the possible sizes the window could come back with
        assert!(cw > 180, "three 50-wide regions need at least 190 px of client width");

        // three regions inside the tree window's client area (screen coordinates, as the bar reports them)
        let rects = [(cx + 10, cy + 10), (cx + 70, cy + 10), (cx + 130, cy + 10)];
        let names = ["WinRust Test Start", "WinRust Test Search", "WinRust Test Clock"];
        let regions: Vec<Region> = rects.iter().zip(names.iter()).zip([R0, R1, R2]).map(|((&(x, y), &n), id)| Region {
            id,
            name: n.into(),
            rect: (x as f64, y as f64, 50.0, 20.0),
        }).collect();
        set_regions(tree_raw as windows_sys::Win32::Foundation::HWND, regions);
        std::thread::sleep(std::time::Duration::from_millis(400)); // let UIA core see the registrations

        let (res_tx, res_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        std::thread::spawn(move || {
            let r = (|| -> Result<(), String> {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    let au: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
                    let read = |hwnd_raw: usize| -> Result<(String, i32), String> {
                        let el: IUIAutomationElement = au.ElementFromHandle(HWND(hwnd_raw as *mut core::ffi::c_void)).map_err(|e| e.to_string())?;
                        Ok((el.CurrentName().map_err(|e| e.to_string())?.to_string(), el.CurrentControlType().map_err(|e| e.to_string())?.0))
                    };
                    for (raw, want) in [(titled_raw, TITLED), (bare_raw, UNTITLED), (sub_raw, "WinRust Subclassed")] {
                        let (n, c) = read(raw)?;
                        assert_eq!(n, want, "ElementFromHandle reports the attached name");
                        assert_eq!(c, UIA_WindowControlTypeId.0, "the window reports the Window control type");
                    }

                    // the tree: root identity, then the three regions by walking (Fragment::Navigate)
                    let (n, c) = read(tree_raw)?;
                    assert_eq!(n, TREE);
                    assert_eq!(c, UIA_WindowControlTypeId.0);
                    let walker = au.ControlViewWalker().map_err(|e| e.to_string())?;
                    let root = au.ElementFromHandle(HWND(tree_raw as *mut core::ffi::c_void)).map_err(|e| e.to_string())?;
                    let mut el = walker.GetFirstChildElement(&root).map_err(|e| e.to_string())?;
                    let mut seen: Vec<String> = Vec::new();
                    loop {
                        seen.push(el.CurrentName().map_err(|e| e.to_string())?.to_string());
                        el = match walker.GetNextSiblingElement(&el) {
                            Ok(next) => next,
                            Err(_) => break,
                        };
                    }
                    assert_eq!(seen, names, "the walker sees exactly the three regions in order");

                    // the first region: a Button with the rectangle the window reported
                    let first = walker.GetFirstChildElement(&root).map_err(|e| format!("GetFirstChild: {e}"))?;
                    assert_eq!(first.CurrentControlType().map_err(|e| format!("ControlType: {e}"))?.0, UIA_ButtonControlTypeId.0, "a region reads as a button");
                    let rc = first.CurrentBoundingRectangle().map_err(|e| format!("BoundingRect: {e}"))?;
                    let near = |a: i32, b: i32| (a - b).abs() <= 1;
                    assert!(near(rc.left, cx + 10) && near(rc.top, cy + 10) && near(rc.right, cx + 60) && near(rc.bottom, cy + 30), "the region rectangle rounds to the reported one: {rc:?}");

                    // walking back up and sideways (Parent / Previous_Sibling)
                    let parent = walker.GetParentElement(&first).map_err(|e| format!("GetParent: {e}"))?;
                    assert_eq!(parent.CurrentName().map_err(|e| format!("ParentName: {e}"))?, TREE, "a region's parent is the window");
                    let search = walker.GetNextSiblingElement(&first).map_err(|e| format!("GetNext: {e}"))?;
                    let back = walker.GetPreviousSiblingElement(&search).map_err(|e| format!("GetPrev: {e}"))?;
                    assert_eq!(back.CurrentName().map_err(|e| e.to_string())?, names[0], "previous sibling lands back on the first region");

                    // (the global ElementFromPoint hit test is covered by the provider-level unit test below: a
                    // live desktop's own topmost windows would race this point)

                    // Invoke: the middle region posts its id to the window, exactly as a click would
                    let pat: IUIAutomationInvokePattern = search.GetCurrentPatternAs(UIA_InvokePatternId).map_err(|e| format!("GetPattern: {e}"))?;
                    pat.Invoke().map_err(|e| format!("Invoke: {e}"))?;
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                    while !INVOKED.lock().unwrap().contains(&R1) {
                        assert!(std::time::Instant::now() < deadline, "the Invoke never reached the window");
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    Ok(())
                }
            })();
            let _ = res_tx.send(r);
        });
        let got = res_rx.recv_timeout(std::time::Duration::from_secs(15));
        let _ = quit_tx.send(());
        let _ = th.join();

        got.unwrap().expect("the UIA client queries must succeed");
        assert_eq!(INVOKED.lock().unwrap().last(), Some(&R1), "the Invoke carried the middle region's id");
    }

    unsafe extern "system" fn wndproc(hwnd: SysHwnd, msg: u32, wp: usize, lp: isize) -> isize {
        if msg == invoke_msg() {
            INVOKED.lock().unwrap().push(wp as i32);
            return 0;
        }
        if msg == windows_sys::Win32::UI::WindowsAndMessaging::WM_GETOBJECT {
            let r = handle_getobject(hwnd, wp, lp);
            if r != 0 {
                return r;
            }
        }
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    /// The provider's own hit test: a point inside a region finds that region, a point outside all of them
    /// falls back to the window (whose rectangle is the host provider's business). Direct vtable calls on the
    /// in-proc object — no COM initialization, no live desktop to race.
    #[test]
    fn hit_test_picks_the_region_under_the_point() {
        let hwnd = 0x1234_5678 as windows_sys::Win32::Foundation::HWND; // a map key, not a real window
        attach_tree(hwnd, "Hit Test Window");
        set_regions(hwnd, vec![
            Region { id: 1, name: "a".into(), rect: (0.0, 0.0, 50.0, 20.0) },
            Region { id: 2, name: "b".into(), rect: (50.0, 0.0, 50.0, 20.0) },
        ]);
        let obj: IRawElementProviderSimple = TreeProvider { hwnd: HWND(hwnd), name: BSTR::from("Hit Test Window") }.into();
        let root: IRawElementProviderFragmentRoot = obj.cast().unwrap();
        let hit = unsafe { root.ElementProviderFromPoint(75.0, 10.0) }.unwrap();
        let r = unsafe { hit.BoundingRectangle() }.unwrap();
        assert_eq!((r.left, r.top, r.width, r.height), (50.0, 0.0, 50.0, 20.0), "the point lands in region b");
        let outside = unsafe { root.ElementProviderFromPoint(300.0, 10.0) }.unwrap();
        assert!(unsafe { outside.BoundingRectangle() }.is_err(), "outside the regions the window itself answers (host rectangle)");
        detach(hwnd);
    }
}
