//! Caelestia-style dashboard: what the island opens into beside a side bar.
//! User, clock, calendar, music and volume, with a free band on top where Caelestia has its tabs.

use super::*;
use std::cell::RefCell;
use crate::paint::{caelestia_text as words, secondary, symbol, symbols};
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use windows_sys::Win32::Graphics::GdiPlus as gp;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

const SIZE: (f32, f32) = (720.0, 320.0);

/// `dashboard=` in caelestia.ini, in percent.
static PERCENT: AtomicI32 = AtomicI32::new(125);

fn percent() -> i32 {
    PERCENT.load(Relaxed)
}

pub(super) fn size() -> (f32, f32) {
    // read here, once per layout, not on every scaled number
    PERCENT.store(crate::paint::setting("dashboard").and_then(|v| v.parse().ok()).unwrap_or(125).clamp(80, 180), Relaxed);
    let k = percent() as f32 / 100.0;
    (SIZE.0 * k, SIZE.1 * k)
}
/// The radius of the curves joining it to the frame, and of its bottom corners.
const EAR: i32 = 22;

fn z(v: i32) -> i32 {
    sc(v * percent() / 100)
}

/// The UI face at `px`, each made once.
unsafe fn face(px: i32, weight: i32) -> HFONT {
    thread_local! { static MADE: RefCell<Vec<(i32, i32, isize)>> = const { RefCell::new(Vec::new()) }; }
    MADE.with_borrow_mut(|made| {
        if let Some(&(_, _, f)) = made.iter().find(|m| m.0 == px && m.1 == weight) {
            return f as HFONT;
        }
        let f = CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr());
        made.push((px, weight, f as isize));
        f
    })
}

/// A rectangle given in logical px on the finished dashboard, centred while the window is still growing.
fn at(w: i32, l: i32, t: i32, r: i32, b: i32) -> RECT {
    let ox = (w - z(SIZE.0 as i32)) / 2;
    RECT { left: ox + z(l), top: z(t), right: ox + z(r), bottom: z(b) }
}

/// The window's coverage: a body hanging from the top edge, flared into it by two concave curves.
pub(super) fn shape(mask: &mut [u8], w: i32, h: i32) {
    let frame = sc(crate::paint::setting("frame").and_then(|v| v.parse().ok()).unwrap_or(10)).clamp(0, h);
    let e = (z(EAR) as f32).min(w as f32 / 4.0).min((h - frame) as f32 / 2.0).max(1.0);
    let h_below = (h - frame) as f32;
    for y in 0..h {
        let fy = (y - frame) as f32 + 0.5;
        for x in 0..w {
            if y < frame {
                mask[(y * w + x) as usize] = 255;
                continue;
            }
            // mirrored, so only the left half is worked out
            let fx = (x as f32 + 0.5).min(w as f32 - x as f32 - 0.5);
            let cover = if fx < e {
                if fy < e { (fx.hypot(e - fy) - e + 0.5).clamp(0.0, 1.0) } else { 0.0 }
            } else {
                let (dx, dy) = ((e + e - fx).max(0.0), (fy - (h_below - e)).max(0.0));
                (e - dx.hypot(dy) + 0.5).clamp(0.0, 1.0)
            };
            mask[(y * w + x) as usize] = (cover * 255.0) as u8;
        }
    }
}

pub(super) fn buttons(w: i32) -> Vec<(RECT, Btn)> {
    vec![
        (at(w, 496, 248, 526, 278), Btn::Prev),
        (at(w, 532, 242, 574, 284), Btn::Play),
        (at(w, 580, 248, 610, 278), Btn::Next),
        (at(w, 643, 48, 675, 250), Btn::Level),
        (at(w, 643, 260, 675, 292), Btn::Mute),
    ]
}

/// The volume a click at `y` on the slider asks for.
pub(super) fn level_at(r: &RECT, y: i32) -> i32 {
    ((r.bottom - y) * 100 / (r.bottom - r.top).max(1)).clamp(0, 100)
}

fn mid(r: RECT) -> (i32, i32) {
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn argb(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// The cover of the playing track as a disc. false = there is none.
unsafe fn cover(dc: HDC, r: RECT) -> bool {
    thread_local! { static KEPT: Cell<(u32, isize)> = const { Cell::new((0, 0)) }; }
    let now = crate::quick::ART.load(Relaxed);
    let (mut seen, mut img) = KEPT.get();
    if seen != now {
        if img != 0 {
            gp::GdipDisposeImage(img as *mut gp::GpImage);
        }
        let mut loaded: *mut gp::GpImage = null_mut();
        if now != 0 {
            let data = crate::quick::ART_DATA.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(stream) = windows::Win32::UI::Shell::SHCreateMemStream(Some(&data)) {
                let mut source: *mut gp::GpImage = null_mut();
                if gp::GdipLoadImageFromStream(windows::core::Interface::as_raw(&stream), &mut source) == 0 {
                    gp::GdipGetImageThumbnail(source, 256, 256, &mut loaded, 0, null_mut());
                    gp::GdipDisposeImage(source); // before the stream it reads from is released
                }
            }
        }
        (seen, img) = (now, loaded as isize);
        KEPT.set((seen, img));
    }
    if img == 0 {
        return false;
    }
    let (mut g, mut brush): (*mut gp::GpGraphics, *mut gp::GpTexture) = (null_mut(), null_mut());
    if gp::GdipCreateFromHDC(dc, &mut g) != 0 {
        return false;
    }
    gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
    let s = (r.right - r.left) as f32;
    let ok = gp::GdipCreateTexture(img as *mut gp::GpImage, gp::WrapModeClamp, &mut brush) == 0;
    if ok {
        gp::GdipScaleTextureTransform(brush, s / 256.0, s / 256.0, gp::MatrixOrderAppend);
        gp::GdipTranslateTextureTransform(brush, r.left as f32, r.top as f32, gp::MatrixOrderAppend);
        gp::GdipFillEllipse(g, brush as *mut gp::GpBrush, r.left as f32, r.top as f32, s, s);
        gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
    }
    gp::GdipDeleteGraphics(g);
    ok
}

/// The ring round the cover: how far the track has got.
unsafe fn ring(dc: HDC, r: RECT, part: f32, track: u32, done: u32) {
    let mut g: *mut gp::GpGraphics = null_mut();
    if gp::GdipCreateFromHDC(dc, &mut g) != 0 {
        return;
    }
    gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
    let (x, y, s) = (r.left as f32, r.top as f32, (r.right - r.left) as f32);
    for (colour, sweep) in [(track, 270.0), (done, 270.0 * part.clamp(0.0, 1.0))] {
        let mut pen: *mut gp::GpPen = null_mut();
        gp::GdipCreatePen1(argb(colour), z(5) as f32, gp::UnitPixel, &mut pen);
        gp::GdipSetPenStartCap(pen, gp::LineCapRound);
        gp::GdipSetPenEndCap(pen, gp::LineCapRound);
        if sweep > 0.5 {
            gp::GdipDrawArc(g, pen, x, y, s, s, 135.0, sweep);
        }
        gp::GdipDeletePen(pen);
    }
    gp::GdipDeleteGraphics(g);
}

pub(super) unsafe fn draw(dc: HDC, w: i32, m: Option<&crate::quick::Media>, hot: Option<Btn>, _fonts: &Fonts) {
    let p = pal();
    let card = mix(p.bg, p.accent, 0.09);
    let second = secondary();
    // a third hue, from the accent's channels turned round
    let third = mix(p.accent >> 8 | (p.accent & 255) << 16, p.text, 0.4);
    let fill = |r: RECT, c: u32, d: i32| round_fill(dc, r, c, z(d) as f32);
    let write = |f: HFONT, s: &str, r: RECT, c: u32, flags: u32| {
        SelectObject(dc, f);
        text(dc, s, r, c, flags);
    };
    let icon = |r: RECT, size: i32, shape: &[(f32, f32, u8)], c: u32| {
        let (x, y) = mid(r);
        symbol(dc, x, y, z(size), shape, c);
    };

    // user: picture, then what Caelestia lists beside it
    fill(at(w, 38, 34, 470, 128), card, 34);
    let avatar = at(w, 54, 45, 126, 117);
    let name = crate::mac::user_name();
    if !crate::mac::draw_avatar(dc, avatar.left as f32, avatar.top as f32, (avatar.right - avatar.left) as f32) {
        fill(avatar, p.accent, 72);
        write(face(z(28), 700), &name.chars().take(1).collect::<String>().to_uppercase(), avatar, on_accent(), DT_CENTER);
    }
    let up = GetTickCount64() / 60_000;
    let rows: [(&[(f32, f32, u8)], u32, String); 3] = [
        (symbols::PERSON, p.accent, name),
        (symbols::DESKTOP_WINDOWS, second, "Windows  \u{b7}  WinRust".into()),
        (symbols::TIMER, third, format!("{} {} {}, {} {}", words::up(), up / 60, words::hours(), up % 60, words::minutes())),
    ];
    for (i, (shape, colour, line)) in rows.iter().enumerate() {
        let t = 46 + i as i32 * 24;
        icon(at(w, 146, t, 166, t + 22), 17, shape, *colour);
        write(face(z(12), 400), &format!(":  {line}"), at(w, 174, t, 458, t + 22), p.text, DT_LEFT);
    }

    // clock
    let (y, mo, d, h, min) = crate::rem::now();
    let days = words::days();
    let (first, month) = crate::fly::cal_grid(y, mo); // the column of the 1st (0 = Monday) and the month's length
    fill(at(w, 38, 138, 128, 304), card, 34);
    let big = face(z(36), 700);
    write(big, &format!("{h:02}"), at(w, 38, 150, 128, 192), second, DT_CENTER);
    for i in 0..3 {
        fill(at(w, 70 + i * 10, 200, 76 + i * 10, 206), p.accent, 6);
    }
    write(big, &format!("{min:02}"), at(w, 38, 214, 128, 256), second, DT_CENTER);
    write(face(z(13), 600), &format!("{}, {d}", days[((first + d - 1) % 7) as usize]), at(w, 38, 270, 128, 292), third, DT_CENTER);

    // calendar: this month, Monday first, the neighbouring months dimmed
    fill(at(w, 138, 138, 470, 304), card, 34);
    let before = if mo == 1 { crate::fly::cal_grid(y - 1, 12).1 } else { crate::fly::cal_grid(y, mo - 1).1 };
    let x = |col: i32| 143 + col * 46;
    for i in 0..7 {
        write(face(z(13), 600), days[i as usize], at(w, x(i), 143, x(i) + 46, 165), if i > 4 { third } else { second }, DT_CENTER);
    }
    for i in 0..42 {
        let n = i - first + 1;
        let (label, inside) = if n < 1 { (before + n, false) } else if n > month { (n - month, false) } else { (n, true) };
        let (col, row) = (i % 7, i / 7);
        let top = 166 + row * 22;
        let today = inside && n == d;
        if today {
            fill(at(w, x(col) + 12, top, x(col) + 34, top + 22), p.accent, 22);
        }
        let c = if today { on_accent() } else if !inside { mix(card, p.dim, 0.5) } else if col > 4 { third } else { p.text };
        write(face(z(12), 400), &label.to_string(), at(w, x(col), top, x(col) + 46, top + 22), c, DT_CENTER);
    }

    // music: the cover in its progress ring, the track, the controls
    fill(at(w, 480, 34, 626, 304), card, 34);
    let art = at(w, 505, 52, 601, 148);
    if !(m.is_some() && cover(dc, art)) {
        fill(art, mix(card, p.accent, 0.25), 96);
        icon(art, 44, symbols::MUSIC_NOTE, p.accent);
    }
    let part = m.filter(|m| m.len > 0).map_or(0.0, |m| pos_now(m) as f32 / m.len as f32);
    ring(dc, at(w, 497, 44, 609, 156), part, mix(card, p.text, 0.14), p.accent);
    let title = m.map_or(words::nothing_playing(), |m| m.title.as_str());
    write(face(z(15), 600), title, at(w, 490, 170, 616, 194), p.accent, DT_CENTER);
    write(face(z(12), 400), m.map_or("", |m| m.artist.as_str()), at(w, 490, 198, 616, 218), second, DT_CENTER);

    // volume
    fill(at(w, 636, 34, 682, 304), card, 34);
    let (vol, muted) = VOL.get();
    for (r, b) in buttons(w) {
        let over = hot == Some(b);
        match b {
            Btn::Level => {
                let track = RECT { left: r.left + z(10), right: r.right - z(10), ..r };
                fill(track, mix(card, p.text, 0.14), 12);
                let top = track.bottom - (track.bottom - track.top) * vol.clamp(0, 100) / 100;
                fill(RECT { top: top.min(track.bottom - z(12)), ..track }, if muted { p.dim } else { p.accent }, 12);
            }
            Btn::Play => {
                fill(r, if over { mix(p.accent, p.text, 0.15) } else { p.accent }, 42);
                let playing = m.is_some_and(|m| m.playing);
                icon(r, 26, if playing { symbols::PAUSE } else { symbols::PLAY_ARROW }, on_accent());
            }
            _ => {
                if over {
                    fill(r, mix(card, p.text, 0.14), 32);
                }
                let shape = match b {
                    Btn::Prev => symbols::SKIP_PREVIOUS,
                    Btn::Next => symbols::SKIP_NEXT,
                    _ if muted => symbols::VOLUME_OFF,
                    _ => symbols::VOLUME_UP,
                };
                icon(r, 24, shape, second);
            }
        }
    }
}
