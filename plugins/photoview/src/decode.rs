// Decodes pictures into top-down opaque BGRA, rotated by EXIF orientation, composited over `bg` (BGR).
// Primary: Windows WIC; Extensions: pure-Rust `image` (WebP/GIF/TGA/QOI/ICO), animated frame sequences,
// Direct2D SVG vector rendering, and embedded JPEG preview extraction for camera RAW files.
use image::{AnimationDecoder, codecs::{gif::GifDecoder, webp::WebPDecoder}};
use std::{fs, io::Cursor, path::Path};
use windows::{
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::{
            Direct2D::{
                Common::{D2D_SIZE_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT},
                D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
                D2D1CreateFactory, ID2D1DeviceContext5, ID2D1Factory,
            },
            Imaging::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
        System::Com::*,
    },
    core::*,
};

#[derive(Clone)]
pub struct Img {
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u8>,
}

#[derive(Clone)]
pub struct AnimFrame {
    pub img: Img,
    pub delay_ms: u32,
}

/// Call once on every thread that decodes.
pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// EXIF orientation (1..8) -> the WIC transform that makes the picture upright.
fn transform(orientation: u16) -> i32 {
    match orientation {
        2 => 8,      // mirrored
        3 => 2,      // 180
        4 => 16,     // mirrored vertically
        5 => 1 | 8,  // transpose
        6 => 1,      // 90 clockwise
        7 => 3 | 8,  // transverse
        8 => 3,      // 90 counter-clockwise
        _ => 0,
    }
}

fn composite_bgra(bgra: &mut [u8], bg: [u8; 3]) {
    for p in bgra.chunks_exact_mut(4) {
        let inv = 255 - p[3] as u32;
        for c in 0..3 {
            p[c] = (p[c] as u32 + bg[c] as u32 * inv / 255).min(255) as u8;
        }
        p[3] = 255;
    }
}

fn rgba_to_bgra(rgba: &[u8], w: u32, h: u32, bg: [u8; 3]) -> Img {
    let mut bgra = Vec::with_capacity(rgba.len());
    for p in rgba.chunks_exact(4) {
        let a = p[3] as u32;
        let inv = 255 - a;
        let b = (p[2] as u32 * a / 255 + bg[0] as u32 * inv / 255).min(255) as u8;
        let g = (p[1] as u32 * a / 255 + bg[1] as u32 * inv / 255).min(255) as u8;
        let r = (p[0] as u32 * a / 255 + bg[2] as u32 * inv / 255).min(255) as u8;
        bgra.extend_from_slice(&[b, g, r, 255]);
    }
    Img { w: w as i32, h: h as i32, bgra }
}

pub fn decode(path: &str, bg: [u8; 3]) -> Result<Img> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext == "svg" {
        if let Ok(img) = decode_svg(path, 1600, 1200, bg) {
            return Ok(img);
        }
    }
    if matches!(ext.as_str(), "cr2" | "nef" | "arw" | "dng" | "raf" | "rw2" | "orf") {
        if let Ok(raw_bytes) = fs::read(path) {
            if let Some(jpeg) = extract_largest_jpeg(&raw_bytes) {
                if let Ok(dyn_img) = image::load_from_memory(jpeg) {
                    let rgba = dyn_img.to_rgba8();
                    return Ok(rgba_to_bgra(rgba.as_raw(), rgba.width(), rgba.height(), bg));
                }
            }
        }
    }
    if let Ok(img) = decode_wic(path, bg) {
        return Ok(img);
    }
    // Pure-Rust fallback (WebP, TGA, QOI, ICO, PNG, JPEG, TIFF, BMP)
    let bytes = fs::read(path).map_err(|_e| Error::from_hresult(HRESULT(-1isize as i32)))?;
    let _ = bytes.len();
    match image::load_from_memory(&bytes) {
        Ok(dyn_img) => {
            let rgba = dyn_img.to_rgba8();
            Ok(rgba_to_bgra(rgba.as_raw(), rgba.width(), rgba.height(), bg))
        }
        Err(_) => Err(Error::from_hresult(HRESULT(0x80004005u32 as i32))),
    }
}

fn decode_wic(path: &str, bg: [u8; 3]) -> Result<Img> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let dec = f.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let orientation = frame
            .GetMetadataQueryReader()
            .and_then(|q| {
                let mut v = windows::Win32::System::Com::StructuredStorage::PROPVARIANT::default();
                q.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut v)?;
                u16::try_from(&v)
            })
            .unwrap_or(1);
        let conv = f.CreateFormatConverter()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut src: IWICBitmapSource = conv.cast()?;
        let t = transform(orientation);
        if t != 0 {
            let r = f.CreateBitmapFlipRotator()?;
            r.Initialize(&src, WICBitmapTransformOptions(t))?;
            src = r.cast()?;
        }
        let (mut w, mut h) = (0u32, 0u32);
        src.GetSize(&mut w, &mut h)?;
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        src.CopyPixels(std::ptr::null(), w * 4, &mut bgra)?;
        composite_bgra(&mut bgra, bg);
        Ok(Img { w: w as i32, h: h as i32, bgra })
    }
}

/// Renders an SVG via Windows Direct2D `ID2D1DeviceContext5::CreateSvgDocument` into BGRA.
pub fn decode_svg(path: &str, w: u32, h: u32, bg: [u8; 3]) -> Result<Img> {
    let bytes = fs::read(path).map_err(|_| Error::from_hresult(HRESULT(0x80070002u32 as i32)))?;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bmp = wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnDemand)?;
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let rt = factory.CreateWicBitmapRenderTarget(&bmp, &props)?;
        let dc5: ID2D1DeviceContext5 = rt.cast()?;
        let stream = windows::Win32::UI::Shell::SHCreateMemStream(Some(&bytes))
            .ok_or_else(|| Error::from_hresult(HRESULT(0x80004005u32 as i32)))?;
        let svg = dc5.CreateSvgDocument(&stream, D2D_SIZE_F { width: w as f32, height: h as f32 })?;
        rt.BeginDraw();
        rt.Clear(Some(&windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
            r: bg[2] as f32 / 255.0,
            g: bg[1] as f32 / 255.0,
            b: bg[0] as f32 / 255.0,
            a: 1.0,
        }));
        dc5.DrawSvgDocument(&svg);
        rt.EndDraw(None, None)?;
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        bmp.CopyPixels(std::ptr::null(), w * 4, &mut bgra)?;
        composite_bgra(&mut bgra, bg);
        Ok(Img { w: w as i32, h: h as i32, bgra })
    }
}

/// Decodes multi-frame animations (GIF / animated WebP) when present; returns `None` for single-frame images.
pub fn decode_animation(path: &str, bg: [u8; 3]) -> Option<Vec<AnimFrame>> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str())?.to_ascii_lowercase();
    let bytes = fs::read(path).ok()?;
    let frames = match ext.as_str() {
        "gif" => {
            let dec = GifDecoder::new(Cursor::new(&bytes)).ok()?;
            dec.into_frames().collect_frames().ok()?
        }
        "webp" => {
            let dec = WebPDecoder::new(Cursor::new(&bytes)).ok()?;
            if !dec.has_animation() {
                return None;
            }
            dec.into_frames().collect_frames().ok()?
        }
        _ => return None,
    };
    if frames.len() <= 1 {
        return None;
    }
    let out: Vec<AnimFrame> = frames
        .into_iter()
        .take(240)
        .map(|f| {
            let (num, den) = f.delay().numer_denom_ms();
            let ms = (num / den.max(1)).clamp(20, 2000);
            let buf = f.into_buffer();
            let img = rgba_to_bgra(buf.as_raw(), buf.width(), buf.height(), bg);
            AnimFrame { img, delay_ms: ms }
        })
        .collect();
    (out.len() > 1).then_some(out)
}

/// Extracts the largest embedded JPEG preview inside a camera RAW file (SOI `FF D8 FF` .. EOI `FF D9`).
pub fn extract_largest_jpeg(raw: &[u8]) -> Option<&[u8]> {
    let mut best: Option<&[u8]> = None;
    let mut i = 0;
    while i + 3 < raw.len() {
        if raw[i] == 0xFF && raw[i + 1] == 0xD8 && raw[i + 2] == 0xFF {
            let start = i;
            let mut j = i + 3;
            while j + 1 < raw.len() {
                if raw[j] == 0xFF && raw[j + 1] == 0xD9 {
                    let cand = &raw[start..=j + 1];
                    if cand.len() > 8192 && best.is_none_or(|b| cand.len() > b.len()) {
                        best = Some(cand);
                    }
                    i = j + 2;
                    break;
                }
                j += 1;
            }
            if j + 1 >= raw.len() {
                break;
            }
        } else {
            i += 1;
        }
    }
    best
}

/// `img` scaled to `w` x `h` with WIC's high-quality cubic filter.
pub fn scaled(img: &Img, w: i32, h: i32) -> Option<Vec<u8>> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let bmp = f.CreateBitmapFromMemory(img.w as u32, img.h as u32, &GUID_WICPixelFormat32bppBGRA, img.w as u32 * 4, &img.bgra).ok()?;
        let sc = f.CreateBitmapScaler().ok()?;
        if sc.Initialize(&bmp, w as u32, h as u32, WICBitmapInterpolationModeHighQualityCubic).is_err() {
            sc.Initialize(&bmp, w as u32, h as u32, WICBitmapInterpolationModeFant).ok()?;
        }
        let mut out = vec![0u8; w as usize * h as usize * 4];
        sc.CopyPixels(std::ptr::null(), w as u32 * 4, &mut out).ok()?;
        Some(out)
    }
}

pub fn turned(img: &Img, cw: bool) -> Img {
    let (w, h) = (img.w as usize, img.h as usize);
    let mut out = vec![0u8; img.bgra.len()];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = if cw { (h - 1 - y, x) } else { (y, w - 1 - x) };
            let (s, d) = ((y * w + x) * 4, (ny * h + nx) * 4);
            out[d..d + 4].copy_from_slice(&img.bgra[s..s + 4]);
        }
    }
    Img { w: img.h, h: img.w, bgra: out }
}

pub fn flipped(img: &Img, horizontal: bool) -> Img {
    let (w, h) = (img.w as usize, img.h as usize);
    let mut out = vec![0u8; img.bgra.len()];
    if horizontal {
        for y in 0..h {
            for x in 0..w {
                let s = (y * w + x) * 4;
                let d = (y * w + (w - 1 - x)) * 4;
                out[d..d + 4].copy_from_slice(&img.bgra[s..s + 4]);
            }
        }
    } else {
        let row = w * 4;
        for y in 0..h {
            let s = y * row;
            let d = (h - 1 - y) * row;
            out[d..d + row].copy_from_slice(&img.bgra[s..s + row]);
        }
    }
    Img { w: img.w, h: img.h, bgra: out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_png_and_composites_alpha_over_background() {
        fn crc(d: &[u8]) -> u32 {
            let mut c = !0u32;
            for &b in d {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                }
            }
            !c
        }
        fn chunk(out: &mut Vec<u8>, ty: &[u8], data: &[u8]) {
            out.extend((data.len() as u32).to_be_bytes());
            let mut body = ty.to_vec();
            body.extend(data);
            out.extend(&body);
            out.extend(crc(&body).to_be_bytes());
        }
        let raw = [0u8, 255, 0, 0, 255, 0, 0, 0, 0];
        let (mut a, mut b) = (1u32, 0u32);
        for &x in &raw {
            a = (a + x as u32) % 65521;
            b = (b + a) % 65521;
        }
        let mut z = vec![0x78, 0x01, 0x01, raw.len() as u8, 0, !(raw.len() as u8), 0xFF];
        z.extend(raw);
        z.extend(((b << 16) | a).to_be_bytes());
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        chunk(&mut png, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        chunk(&mut png, b"IDAT", &z);
        chunk(&mut png, b"IEND", &[]);
        let p = std::env::temp_dir().join("photoview-test.png");
        fs::write(&p, png).unwrap();
        com_init();
        let img = decode(p.to_str().unwrap(), [10, 20, 30]).unwrap();
        let _ = fs::remove_file(p);
        assert_eq!((img.w, img.h), (2, 1));
        assert_eq!(img.bgra[..4], [0, 0, 255, 255]);
        assert_eq!(img.bgra[4..8], [10, 20, 30, 255]);
    }

    #[test]
    fn shrinking_keeps_the_colour_and_the_size() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let img = Img { w: 64, h: 48, bgra: [40u8, 120, 200, 255].repeat(64 * 48) };
        let out = scaled(&img, 16, 12).expect("WIC scaler");
        assert_eq!(out.len(), 16 * 12 * 4);
        assert!(out.chunks_exact(4).all(|p| p.iter().zip([40u8, 120, 200, 255]).all(|(&a, b)| a.abs_diff(b) <= 1)));
    }

    #[test]
    fn a_quarter_turn_moves_the_corners() {
        let px = |v: u8| [v, v, v, 255];
        let img = Img { w: 2, h: 1, bgra: [px(1), px(2)].concat() };
        let cw = turned(&img, true);
        assert_eq!((cw.w, cw.h), (1, 2));
        assert_eq!(cw.bgra, [px(1), px(2)].concat());
        let ccw = turned(&img, false);
        assert_eq!(ccw.bgra, [px(2), px(1)].concat());
        let back = turned(&cw, false);
        assert_eq!((back.w, back.h), (2, 1));
        assert_eq!(back.bgra, img.bgra);
    }

    #[test]
    fn flipping_mirrors_horizontally_and_vertically() {
        let px = |v: u8| [v, v, v, 255];
        let img = Img { w: 2, h: 2, bgra: [px(1), px(2), px(3), px(4)].concat() };
        let fh = flipped(&img, true);
        assert_eq!(fh.bgra, [px(2), px(1), px(4), px(3)].concat());
        let fv = flipped(&img, false);
        assert_eq!(fv.bgra, [px(3), px(4), px(1), px(2)].concat());
    }

    #[test]
    fn extracts_embedded_jpeg_from_raw_container() {
        let mut fake_raw = vec![0x49, 0x49, 0x2A, 0x00, 0x08, 0x00];
        fake_raw.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0]);
        fake_raw.extend(vec![0x11u8; 9000]);
        fake_raw.extend_from_slice(&[0xFF, 0xD9, 0x00, 0x00]);
        let got = extract_largest_jpeg(&fake_raw).unwrap();
        assert_eq!(&got[..3], &[0xFF, 0xD8, 0xFF]);
        assert_eq!(&got[got.len() - 2..], &[0xFF, 0xD9]);
    }
}
