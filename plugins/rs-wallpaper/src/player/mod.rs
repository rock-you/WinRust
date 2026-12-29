//! A player per display and the D3D11 device they share.

use super::{WM_LOADED, host::{Host, surface_rect_in_host, surface_styles}, wide};
use std::{ptr::null, ptr::null_mut};
use windows::Win32::{Foundation::HMODULE, Graphics::{Direct3D::*, Direct3D11::*}, Media::MediaFoundation::*, System::Com::*};
use windows_core::{BSTR, Interface, implement};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::ClientToScreen,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::WindowsAndMessaging::*,
};
use winrust_common::live_wallpaper::{Display, Live, fill_crop};
mod fallback;
pub(crate) use fallback::Fallback;
use fallback::Seen;

/// A player is known by its display and video: a fallback to a device of its own holds for that pair.
pub(super) type Key = (Display, String);

#[implement(IMFMediaEngineNotify)]
struct Notify(u32);

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, p1: usize, p2: u32) -> windows_core::Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 {
            unsafe { PostThreadMessageW(self.0, WM_LOADED, 0, 0) };
        } else if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            eprintln!("playback error {p1} {p2:#x}");
        }
        Ok(())
    }
}

pub(super) struct Surface {
    pub hwnd: HWND,
    pub display: Display,
    pub video: String,
    pub engine: IMFMediaEngine,
    pub shared: bool, // made on the shared device (see Gpu)
    pub paused: std::cell::Cell<bool>, // what was asked for last
}

impl Surface {
    /// Falls back to an engine with a device of its own when it will not take the shared one (another card, perhaps).
    pub(super) fn new(host: Host, display: Display, video: String, dxgi: Option<&IMFDXGIDeviceManager>) -> windows_core::Result<Surface> {
        unsafe {
            let parent = host.parent();
            let mut origin = POINT { x: 0, y: 0 };
            ClientToScreen(parent, &mut origin);
            let (x, y, w, h) = surface_rect_in_host(display.rect, (origin.x, origin.y));
            let (ex_style, style) = surface_styles(host.is_raised());
            let class = wide("WinRustWallpaper");
            let hwnd = CreateWindowExW(ex_style, class.as_ptr(), null(), style, x, y, w, h, parent, null_mut(), GetModuleHandleW(null()), null());
            if hwnd.is_null() {
                return Err(windows_core::Error::from_thread());
            }
            if host.is_raised() {
                SetLayeredWindowAttributes(hwnd, 0, 0xFF, LWA_ALPHA);
                SetWindowPos(hwnd, host.defview().unwrap_or(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            let made = engine(hwnd, &video, dxgi).map(|e| (e, dxgi.is_some())).or_else(|e| match dxgi {
                Some(_) => {
                    eprintln!("player on the shared device: {e}");
                    engine(hwnd, &video, None).map(|e| (e, false))
                }
                None => Err(e),
            });
            match made {
                Ok((engine, shared)) => Ok(Surface { hwnd, display, video, engine, shared, paused: Default::default() }),
                Err(e) => {
                    DestroyWindow(hwnd);
                    Err(e)
                }
            }
        }
    }

    /// `sound`: the same video on two displays must be heard once.
    pub(super) fn apply(&self, live: &Live, sound: bool) {
        let e = &self.engine;
        let rate = live.speed as f64 / 100.0;
        unsafe {
            let _ = e.SetMuted(!sound || live.volume == 0);
            let _ = e.SetVolume(live.volume as f64 / 100.0);
            let _ = e.SetDefaultPlaybackRate(rate);
            let _ = e.SetPlaybackRate(rate);
            let (mut vw, mut vh) = (0u32, 0u32);
            if e.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)).is_err() || vw == 0 || vh == 0 {
                return; // not loaded yet: WM_LOADED brings us back
            }
            ShowWindow(self.hwnd, SW_SHOWNA); // only now: a video that cannot be played must not cover the wallpaper with black
            let (l, t, r, b) = self.display.rect;
            let (x, y, w, h) = if live.fit { (0, 0, vw as i32, vh as i32) } else { fill_crop(vw as i32, vh as i32, r - l, b - t) };
            let src = MFVideoNormalizedRect { left: x as f32 / vw as f32, top: y as f32 / vh as f32, right: (x + w) as f32 / vw as f32, bottom: (y + h) as f32 / vh as f32 };
            let dst = windows::Win32::Foundation::RECT { left: 0, top: 0, right: r - l, bottom: b - t };
            if let Ok(ex) = e.cast::<IMFMediaEngineEx>() {
                let _ = ex.UpdateVideoStream(Some(&src), Some(&dst), Some(&MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 }));
            }
        }
    }

    /// How it sees the retry: failed = the file is missing or Windows cannot play it; decode = for another reason than
    /// the file, so on the shared device it is worth a try without it.
    fn seen(&self) -> Seen<Key> {
        let code = unsafe { self.engine.GetError() }.ok().map(|e| unsafe { e.GetErrorCode() } as i32);
        let decode = code.is_some_and(|c| c != MF_MEDIA_ENGINE_ERR_NETWORK.0 && c != MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED.0);
        Seen { key: (self.display.clone(), self.video.clone()), failed: code.is_some(), shared: self.shared, decode }
    }

    /// Asks the engine, not a flag of ours: autoplay starts a video that was paused before it had loaded.
    pub(super) fn pause(&self, on: bool) {
        self.paused.set(on);
        unsafe {
            if self.engine.IsPaused().as_bool() != on {
                let _ = if on { self.engine.Pause() } else { self.engine.Play() };
            }
        }
    }
}

/// A player in `hwnd`; `dxgi`: the shared device, None = the engine makes its own.
fn engine(hwnd: HWND, video: &str, dxgi: Option<&IMFDXGIDeviceManager>) -> windows_core::Result<IMFMediaEngine> {
    unsafe {
        let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 3)?;
        let attrs: IMFAttributes = attrs.ok_or_else(windows_core::Error::empty)?;
        let notify: IMFMediaEngineNotify = Notify(GetCurrentThreadId()).into();
        attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
        attrs.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, hwnd as usize as u64)?;
        if let Some(dxgi) = dxgi {
            attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, dxgi)?;
        }
        let engine = factory.CreateInstance(0, &attrs)?;
        engine.SetLoop(true)?;
        engine.SetAutoPlay(true)?;
        engine.SetSource(&BSTR::from(video))?;
        Ok(engine)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
            DestroyWindow(self.hwnd); // fails harmlessly when the desktop took it along
        }
    }
}

/// One D3D11 device for every player. Left to itself, the media engine in window mode kept each loop's decoded frames
/// in video memory (4K: ~110 MB a loop per display, until the card ran out and the wallpaper flickered).
pub(super) struct Gpu {
    device: ID3D11Device,
    pub manager: IMFDXGIDeviceManager,
}

impl Gpu {
    pub(super) fn new() -> windows_core::Result<Gpu> {
        unsafe {
            let mut d = None;
            let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut d), None, None)?;
            let device = d.ok_or_else(windows_core::Error::empty)?;
            let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let (mut token, mut m) = (0u32, None);
            MFCreateDXGIDeviceManager(&mut token, &mut m)?;
            let manager = m.ok_or_else(windows_core::Error::empty)?;
            manager.ResetDevice(&device, token)?;
            Ok(Gpu { device, manager })
        }
    }

    /// A driver update or a GPU reset took the device, and every engine on it, down.
    fn lost(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }
}

/// Every 30 s: drops the failed players for sync to make again (a drive may be back), and makes the device again when it
/// is gone or was never made; players made without one are then made again on it.
pub(super) fn retry(surfaces: &mut Vec<Surface>, gpu: &mut Option<Gpu>, fallback: &mut Fallback<Key>) {
    let lost = gpu.as_ref().is_some_and(Gpu::lost);
    let keep = fallback.retry(&surfaces.iter().map(Surface::seen).collect::<Vec<_>>(), lost);
    keep_only(surfaces, &keep);
    if gpu.is_none() || lost {
        *gpu = Gpu::new().inspect_err(|e| eprintln!("d3d11: {e}")).ok();
        if gpu.is_some() {
            let keep = fallback.new_device(&surfaces.iter().map(Surface::seen).collect::<Vec<_>>());
            keep_only(surfaces, &keep);
        }
    }
}

fn keep_only(surfaces: &mut Vec<Surface>, keep: &[bool]) {
    let mut keep = keep.iter();
    surfaces.retain(|_| keep.next() == Some(&true)); // retain visits them once, in order
}
