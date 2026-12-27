//! Picture dimensions straight from the file header: PNG, JPEG, GIF, BMP, WebP and TIFF carry them in the
//! first bytes, so the Dimensions column costs at most 64 KB of reads per picture — no decoder, no crate.
//! HEIC / AVIF / camera raw are left to None (the column shows them empty).
#![allow(dead_code)]
use std::{fs, io::Read, path::Path};

/// The (width, height) a picture's header declares, or None when the bytes do not say.
pub fn read(p: &Path) -> Option<(u32, u32)> {
    let mut f = fs::File::open(p).ok()?;
    let mut buf = Vec::with_capacity(4096);
    (&mut f).take(1 << 16).read_to_end(&mut buf).ok()?;
    parse(&buf)
}

/// Parses the dimensions out of the first bytes of a picture.
pub fn parse(b: &[u8]) -> Option<(u32, u32)> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        // PNG: the IHDR chunk holds width and height as big-endian u32 at 16 and 20
        if b.len() >= 24 && &b[12..16] == b"IHDR" {
            return Some((be32(b, 16)?, be32(b, 20)?));
        }
    } else if b.starts_with(b"GIF8") {
        // GIF87a / GIF89a: the logical screen size as two little-endian u16 at 6 and 8
        if b.len() >= 10 {
            return Some((le16(b, 6)? as u32, le16(b, 8)? as u32));
        }
    } else if b.starts_with(b"BM") && b.len() >= 26 {
        // BMP: BITMAPINFOHEADER's width and height as little-endian i32 at 18 and 22; a negative height
        // is a top-down bitmap (its size is the absolute value)
        let (w, h) = (i32::from_le_bytes(b[18..22].try_into().ok()?), i32::from_le_bytes(b[22..26].try_into().ok()?));
        if w > 0 && h != 0 {
            return Some((w as u32, h.unsigned_abs()));
        }
    } else if b.starts_with(b"RIFF") && b.len() >= 25 && &b[8..12] == b"WEBP" {
        return webp(b);
    } else if b.starts_with(&[0xFF, 0xD8]) {
        // JPEG: walk the marker segments until one of the start-of-frame markers says the size
        return jpeg(b);
    } else if b.len() >= 8 && (b.starts_with(b"II\x2A\x00") || b.starts_with(b"MM\x00\x2A")) {
        // TIFF: the first image file directory's tags 0x0100 (width) and 0x0101 (height)
        return tiff(b);
    }
    None
}

fn webp(b: &[u8]) -> Option<(u32, u32)> {
    match b.get(12..16)? {
        b"VP8X" => {
            // extended: the canvas size as three little-endian bytes (value - 1) at 24 and 27
            if b.len() < 30 {
                return None;
            }
            let at = |i: usize| 1 + b[i] as u32 + ((b[i + 1] as u32) << 8) + ((b[i + 2] as u32) << 16);
            Some((at(24), at(27)))
        }
        b"VP8L" => {
            // lossless: one 0x2F signature byte, then width-1 (14 bits) and height-1 (14 bits) packed
            if b.len() >= 25 && b[20] == 0x2F {
                let v = u32le(b, 21)?;
                return Some(((v & 0x3FFF) + 1, ((v >> 14) & 0x3FFF) + 1));
            }
            None
        }
        b"VP8 " => {
            // lossy: the 3-byte frame tag, then the 0x9D 0x01 0x2A sync, then two 14-bit sizes (minus one)
            if b.len() >= 30 && b[23..26] == [0x9D, 0x01, 0x2A] {
                return Some(((u16le(b, 26)? & 0x3FFF) as u32 + 1, (u16le(b, 28)? & 0x3FFF) as u32 + 1));
            }
            None
        }
        _ => None,
    }
}

fn jpeg(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2; // past the 0xFF 0xD8 signature
    while i + 4 <= b.len() && b[i] == 0xFF {
        let m = b[i + 1];
        if matches!(m, 0x01 | 0xD8) || (0xD0..=0xD7).contains(&m) {
            i += 2; // markers that carry no length
            continue;
        }
        let len = u16be(b, i + 2)? as usize;
        // a start-of-frame marker (0xC0..=0xCF minus the ones that are not frames) holds the size
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            if i + 2 + len > b.len() || len < 7 {
                return None;
            }
            return Some((u16be(b, i + 7)? as u32, u16be(b, i + 5)? as u32));
        }
        i += 2 + len;
    }
    None
}

fn tiff(b: &[u8]) -> Option<(u32, u32)> {
    let le = b.starts_with(b"II");
    let u32at = |i: usize| -> Option<u32> { if le { u32le(b, i) } else { u32be(b, i) } };
    let u16at = |i: usize| -> Option<u16> { if le { u16le(b, i) } else { u16be(b, i) } };
    let ifd = u32at(4)? as usize;
    if b.len() < ifd + 2 {
        return None;
    }
    let n = u16at(ifd)? as usize;
    let (mut w, mut h) = (None, None);
    for k in 0..n {
        let e = ifd + 2 + k * 12;
        if e + 12 > b.len() {
            break;
        }
        let (tag, typ) = (u16at(e)?, u16at(e + 2)?);
        // a SHORT rides in the first two bytes of the value field, a LONG fills it
        let v = if typ == 3 { u16at(e + 8)? as u32 } else if typ == 4 { u32at(e + 8)? } else { continue };
        match tag {
            0x0100 => w = Some(v),
            0x0101 => h = Some(v),
            _ => {}
        }
    }
    Some((w?, h?))
}

fn u16le(b: &[u8], i: usize) -> Option<u16> { b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]])) }
fn u16be(b: &[u8], i: usize) -> Option<u16> { b.get(i..i + 2).map(|s| u16::from_be_bytes([s[0], s[1]])) }
fn u32le(b: &[u8], i: usize) -> Option<u32> { b.get(i..i + 4).and_then(|s| <[u8; 4]>::try_from(s).ok()).map(u32::from_le_bytes) }
fn u32be(b: &[u8], i: usize) -> Option<u32> { b.get(i..i + 4).and_then(|s| <[u8; 4]>::try_from(s).ok()).map(u32::from_be_bytes) }
fn le16(b: &[u8], i: usize) -> Option<u16> { u16le(b, i) }
fn be32(b: &[u8], i: usize) -> Option<u32> { u32be(b, i) }

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        v.extend_from_slice(&13u32.to_be_bytes());
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v
    }

    fn jpeg(w: u16, h: u16, app0: bool) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8];
        if app0 {
            v.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
        }
        v.extend_from_slice(&[0xFF, 0xC0]);
        v.extend_from_slice(&(11u16).to_be_bytes()); // segment length
        v.push(8); // precision
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&[3, 0, 0x11, 0, 0x22, 0]); // channel spec filler
        v.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02]); // a scan marker after
        v
    }

    #[test]
    fn png_jpeg_gif_bmp_headers_give_their_sizes() {
        assert_eq!(parse(&png(3840, 2160)), Some((3840, 2160)));
        assert_eq!(parse(&png(1, 1)), Some((1, 1)));
        assert_eq!(parse(&jpeg(1920, 1080, false)), Some((1920, 1080)));
        assert_eq!(parse(&jpeg(640, 480, true)), Some((640, 480))); // the walk steps over the JFIF APP0
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&320u16.to_le_bytes());
        gif.extend_from_slice(&200u16.to_le_bytes());
        assert_eq!(parse(&gif), Some((320, 200)));
        let mut bmp = b"BM".to_vec();
        bmp.extend_from_slice(&[0u8; 16]);
        bmp.extend_from_slice(&700i32.to_le_bytes()); // width at 18
        bmp.extend_from_slice(&(-500i32).to_le_bytes()); // a top-down bitmap's negative height at 22
        assert_eq!(parse(&bmp), Some((700, 500)));
    }

    #[test]
    fn webp_comes_in_three_shapes() {
        // VP8X (extended): 4 flag bytes, then the canvas size as three-byte little-endian values minus one
        let mut v = b"RIFF\x00\x00\x00\x00WEBPVP8X\x0A\x00\x00\x00".to_vec();
        v.extend_from_slice(&[0x10, 0, 0, 0]); // flags
        v.extend_from_slice(&[191, 5, 0]); // width - 1 = 1471
        v.extend_from_slice(&[191, 8, 0]); // height - 1 = 2239
        assert_eq!(parse(&v), Some((1472, 2240)));
        // VP8L (lossless): 0x2F then two packed 14-bit values
        let mut v = b"RIFF\x00\x00\x00\x00WEBPVP8L\x04\x00\x00\x00".to_vec();
        v.push(0x2F);
        let packed = (99u32 - 1) | ((201u32 - 1) << 14);
        v.extend_from_slice(&packed.to_le_bytes()[..4]);
        assert_eq!(parse(&v), Some((99, 201)));
        // VP8 (lossy): frame tag, the 9D 01 2A sync, then two 14-bit sizes
        let mut v = b"RIFF\x00\x00\x00\x00WEBPVP8 \x0A\x00\x00\x00".to_vec();
        v.extend_from_slice(&[0x30, 0x01, 0x00]); // frame tag
        v.extend_from_slice(&[0x9D, 0x01, 0x2A]); // sync
        v.extend_from_slice(&(639u16).to_le_bytes()); // width - 1, 14 bits
        v.extend_from_slice(&(479u16).to_le_bytes()); // height - 1
        assert_eq!(parse(&v), Some((640, 480)));
    }

    #[test]
    fn tiff_reads_both_byte_orders() {
        let ifd = |le: bool, w: u32, h: u32| {
            let mut v = vec![];
            let put16 = |v: &mut Vec<u8>, x: u16| if le { v.extend_from_slice(&x.to_le_bytes()) } else { v.extend_from_slice(&x.to_be_bytes()) };
            let put32 = |v: &mut Vec<u8>, x: u32| if le { v.extend_from_slice(&x.to_le_bytes()) } else { v.extend_from_slice(&x.to_be_bytes()) };
            if le { v.extend_from_slice(b"II\x2A\x00"); } else { v.extend_from_slice(b"MM\x00\x2A"); }
            put32(&mut v, 8); // the IFD sits right after the 8-byte header
            put16(&mut v, 2); // two entries
            for (tag, val) in [(0x0100u16, w), (0x0101, h)] {
                put16(&mut v, tag);
                put16(&mut v, 4); // LONG
                put32(&mut v, 1); // one value (the count field is four bytes wide)
                put32(&mut v, val);
            }
            put32(&mut v, 0);
            v
        };
        assert_eq!(parse(&ifd(true, 3000, 4000)), Some((3000, 4000)));
        assert_eq!(parse(&ifd(false, 1600, 1200)), Some((1600, 1200)));
    }

    #[test]
    fn junk_and_truncations_are_none_not_panics() {
        assert_eq!(parse(b""), None);
        assert_eq!(parse(b"not a picture at all"), None);
        assert_eq!(parse(&png(1, 1)[..10]), None); // a truncated header
        assert_eq!(parse(&[0xFF, 0xD8, 0xFF, 0x00]), None); // a broken JPEG walk
        assert_eq!(parse(b"RIFF\x00\x00\x00\x00WEBPJUNK\x00\x00\x00\x00"), None); // an unknown WebP chunk
        assert_eq!(parse(b"RIFF\x00\x00\x00\x00WEBPVP8L\x04\x00\x00\x00\x00\x00\x00\x00\x00"), None); // VP8L without the signature
        assert_eq!(parse(b"RIFF\x12\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x00\x00\x00\x00\x00"), None); // truncated VP8X (29 bytes < 30)
    }
}
