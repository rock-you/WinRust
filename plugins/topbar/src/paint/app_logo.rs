//! App buttons on the side bar: the person's own picture, if there is one, instead of the app's icon.
//! `%LOCALAPPDATA%\caelestia-icons\<program>.svg` (drawn in the accent colour) or `.png`. None are bundled.

use super::*;
use std::collections::HashMap;
use windows_sys::Win32::Graphics::GdiPlus as gp;

/// "C:\..\Roblox Player.lnk" -> "robloxplayer"
fn stem(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or("").trim_end_matches('\0').to_lowercase();
    let file = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".lnk")).unwrap_or(&file);
    file.replace(' ', "")
}

/// The names a button may be known by: its window's program, then the pin's target and shortcut.
unsafe fn names(b: &Btn) -> Vec<String> {
    // opening a process every frame is too dear: asked once per window
    thread_local! { static SEEN: RefCell<HashMap<isize, (u32, String)>> = RefCell::new(HashMap::new()); }
    let mut all = Vec::new();
    if let Some(&w) = b.wins.first() {
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid); // a closed app's handle can come back as another's
        all.push(SEEN.with_borrow_mut(|seen| {
            let kept = seen.entry(w as isize).or_default();
            if kept.0 != pid {
                *kept = (pid, stem(&exe_of(w)));
            }
            kept.1.clone()
        }));
    }
    if let Some(p) = b.pin {
        PINS.with_borrow(|pins| {
            if let Some(p) = pins.get(p) {
                all.push(stem(&p.target));
                all.push(stem(&String::from_utf16_lossy(&p.lnk)));
            }
        });
    }
    all.retain(|n| !n.is_empty());
    all
}

unsafe fn own_picture(dc: HDC, name: &str, x: i32, y: i32, size: i32) -> bool {
    type Kept = (std::time::Instant, Option<std::time::SystemTime>, isize);
    thread_local! { static KEPT: RefCell<HashMap<String, Kept>> = RefCell::new(HashMap::new()); }
    let img = KEPT.with_borrow_mut(|kept| {
        if let Some(k) = kept.get(name).filter(|k| k.0.elapsed().as_secs() < 3) {
            return k.2;
        }
        let Ok(dir) = std::env::var("LOCALAPPDATA") else { return 0 };
        let file = format!("{dir}\\caelestia-icons\\{name}.png");
        let changed = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let (was, mut img) = kept.get(name).map_or((None, 0), |k| (k.1, k.2));
        if changed != was {
            if img != 0 {
                gp::GdipDisposeImage(img as *mut gp::GpImage);
            }
            // keep a copy in memory: GDI+ holds the file open as long as an image loaded from it lives
            let mut source: *mut gp::GpImage = null_mut();
            let mut copy: *mut gp::GpImage = null_mut();
            if gp::GdipLoadImageFromFile(wide(&file).as_ptr(), &mut source) == 0 {
                gp::GdipGetImageThumbnail(source, 128, 128, &mut copy, 0, null_mut());
                gp::GdipDisposeImage(source);
            }
            img = copy as isize;
        }
        kept.insert(name.to_string(), (std::time::Instant::now(), changed, img));
        img
    });
    if img == 0 {
        return false;
    }
    let mut g: *mut gp::GpGraphics = null_mut();
    if gp::GdipCreateFromHDC(dc, &mut g) != 0 {
        return false;
    }
    gp::GdipSetInterpolationMode(g, gp::InterpolationModeHighQualityBicubic);
    gp::GdipDrawImageRectI(g, img as *mut gp::GpImage, x, y, size, size);
    gp::GdipDeleteGraphics(g);
    true
}

type Shape = Vec<(f32, f32, u8)>;

/// The `<path>` outlines of an SVG file, scaled from its viewBox to 0..1. Other SVG shapes are not read.
fn parse_svg(text: &str) -> Option<Shape> {
    use svgtypes::{SimplePathSegment as S, SimplifyingPathParser};
    let quoted = |from: &str| from.split('"').next().unwrap_or("").to_string();
    let view: Vec<f64> = text.split_once("viewBox=\"").map_or_else(Vec::new, |(_, rest)| quoted(rest).split([' ', ',']).filter_map(|n| n.parse().ok()).collect());
    let (left, top, width, height) = match view[..] {
        [l, t, w, h] if w > 0.0 && h > 0.0 => (l, t, w, h),
        _ => (0.0, 0.0, 24.0, 24.0),
    };
    let side = width.max(height);
    let at = |x: f64, y: f64, kind: u8| (((x - left + (side - width) / 2.0) / side) as f32, ((y - top + (side - height) / 2.0) / side) as f32, kind);
    let mut out: Shape = Vec::new();
    // the space before `d` keeps `id="..."` out
    for piece in text.split("<path").skip(1) {
        let piece = piece.split('>').next().unwrap_or("").replace(['\n', '\r', '\t'], " ");
        let Some((_, rest)) = piece.split_once(" d=\"") else { continue };
        let data = quoted(rest);
        let (mut cx, mut cy) = (0.0, 0.0);
        for segment in SimplifyingPathParser::from(data.as_str()) {
            let Ok(segment) = segment else { break };
            match segment {
                S::MoveTo { x, y } => {
                    out.push(at(x, y, 0));
                    (cx, cy) = (x, y);
                }
                S::LineTo { x, y } => {
                    out.push(at(x, y, 1));
                    (cx, cy) = (x, y);
                }
                S::CurveTo { x1, y1, x2, y2, x, y } => {
                    out.extend([at(x1, y1, 3), at(x2, y2, 3), at(x, y, 3)]);
                    (cx, cy) = (x, y);
                }
                S::Quadratic { x1, y1, x, y } => {
                    let k = 2.0 / 3.0;
                    out.extend([at(cx + k * (x1 - cx), cy + k * (y1 - cy), 3), at(x + k * (x1 - x), y + k * (y1 - y), 3), at(x, y, 3)]);
                    (cx, cy) = (x, y);
                }
                S::ClosePath => {
                    if let Some(last) = out.last_mut() {
                        last.2 |= 0x80;
                    }
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// `%LOCALAPPDATA%\caelestia-icons\<name>.svg`, drawn in the accent colour.
unsafe fn own_svg(dc: HDC, name: &str, x: i32, y: i32, size: i32) -> bool {
    thread_local! { static KEPT: RefCell<HashMap<String, (std::time::Instant, Option<Shape>)>> = RefCell::new(HashMap::new()); }
    KEPT.with_borrow_mut(|kept| {
        if kept.get(name).is_none_or(|(at, _)| at.elapsed().as_secs() >= 3) {
            let shape = std::env::var("LOCALAPPDATA").ok().and_then(|dir| std::fs::read_to_string(format!("{dir}\\caelestia-icons\\{name}.svg")).ok()).and_then(|t| parse_svg(&t));
            kept.insert(name.to_string(), (std::time::Instant::now(), shape));
        }
        let Some((_, Some(shape))) = kept.get(name) else { return false };
        super::caelestia::symbol(dc, x + size / 2, y + size / 2, size * 9 / 10, shape, pal().accent);
        true
    })
}

/// The unread badge is left off Discord and Rustcord on the Caelestia bar.
pub(super) unsafe fn is_discord(b: &Btn) -> bool {
    names(b).iter().any(|n| matches!(n.as_str(), "discord" | "discordptb" | "discordcanary" | "rustcord"))
}

/// false = no file for this app: the caller draws its own icon.
pub(super) unsafe fn draw(dc: HDC, b: &Btn, x: i32, y: i32, size: i32) -> bool {
    if super::setting("logos").as_deref() == Some("off") {
        return false;
    }
    names(b).iter().any(|n| own_svg(dc, n, x, y, size) || own_picture(dc, n, x, y, size))
}
