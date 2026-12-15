//! Scrolling capture stitcher: row-hash overlap alignment with sticky-header exclusion & lossless head/tail trim.
#![allow(unsafe_op_in_unsafe_fn)]
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::*,
    UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput},
};

/// Computes a fast 64-bit FNV-1a row hash for a top-down 32bpp BGRA image row.
fn row_hash(bgra: &[u8], w: usize, y: usize) -> u64 {
    let row = &bgra[y * w * 4..(y + 1) * w * 4];
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in row.iter().step_by(4) {
        h ^= *b as u64;
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h
}

/// Finds how many top rows of `next` overlap with the bottom of `acc` (skipping sticky header rows `skip_top`).
pub fn find_overlap(acc: &[u8], acc_h: usize, next: &[u8], next_h: usize, w: usize, skip_top: usize) -> usize {
    if w == 0 || acc_h < 24 || next_h < 24 {
        return 0;
    }
    let acc_hashes: Vec<u64> = (0..acc_h).map(|y| row_hash(acc, w, y)).collect();
    let next_hashes: Vec<u64> = (0..next_h).map(|y| row_hash(next, w, y)).collect();

    let min_band = 16usize.min(next_h.saturating_sub(skip_top));
    if min_band < 8 {
        return 0;
    }
    let search_start = acc_h.saturating_sub(next_h + 64);
    let mut best_overlap = 0usize;
    let mut best_score = 0usize;

    for ay in search_start..acc_h.saturating_sub(min_band) {
        if acc_hashes[ay] == next_hashes[skip_top] {
            let max_k = (acc_h - ay).min(next_h - skip_top);
            let mut matched = 0usize;
            for k in 0..max_k {
                if acc_hashes[ay + k] == next_hashes[skip_top + k] {
                    matched += 1;
                } else {
                    break;
                }
            }
            if matched >= min_band && matched > best_score {
                best_score = matched;
                best_overlap = skip_top + matched;
            }
        }
    }
    best_overlap
}

/// Stitches `frames` (all width `w`, top-down BGRA) into a single tall buffer, trimming `head_trim` / `tail_trim` rows.
pub fn stitch_frames(frames: &[(Vec<u8>, usize)], w: usize, head_trim: usize, tail_trim: usize) -> (Vec<u8>, usize) {
    if frames.is_empty() || w == 0 {
        return (Vec::new(), 0);
    }
    let mut acc = frames[0].0.clone();
    let mut acc_h = frames[0].1;
    let skip_top = (frames[0].1 / 12).min(48);

    for (frame, fh) in &frames[1..] {
        let ov = find_overlap(&acc, acc_h, frame, *fh, w, skip_top);
        let start_y = if ov > 0 { ov } else { skip_top.min(*fh) };
        if start_y < *fh {
            let add_rows = fh - start_y;
            acc.extend_from_slice(&frame[start_y * w * 4..]);
            acc_h += add_rows;
        }
    }

    let top_cut = head_trim.min(acc_h);
    let bot_cut = tail_trim.min(acc_h.saturating_sub(top_cut));
    let final_h = acc_h - top_cut - bot_cut;
    let trimmed = acc[top_cut * w * 4..(top_cut + final_h) * w * 4].to_vec();
    (trimmed, final_h)
}

/// Performs an automatic wheel-scroll capture sequence inside `rect`, stopping on Esc or EOF (identical frames).
pub unsafe fn run_scroll_capture(rect: RECT) -> Option<(Vec<u8>, i32, i32)> {
    run_scroll_capture_with_trim(rect, 0, 0)
}

/// Scrolling capture with configurable top/bottom trim in pixels.
pub unsafe fn run_scroll_capture_with_trim(rect: RECT, head_trim: usize, tail_trim: usize) -> Option<(Vec<u8>, i32, i32)> {
    let w = (rect.right - rect.left).max(1) as usize;
    let h = (rect.bottom - rect.top).max(1) as usize;
    let mut frames: Vec<(Vec<u8>, usize)> = Vec::new();
    let mut unchanged = 0usize;

    for _ in 0..24 {
        let frame = capture_rect_bgra(rect)?;
        if let Some(prev) = frames.last() {
            if prev.0 == frame {
                unchanged += 1;
                if unchanged >= 2 {
                    break;
                }
            } else {
                unchanged = 0;
                frames.push((frame, h));
            }
        } else {
            frames.push((frame, h));
        }

        // Send wheel down inside target rect
        let mut inp: INPUT = std::mem::zeroed();
        inp.r#type = INPUT_MOUSE;
        inp.Anonymous = INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: (-360i32) as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                time: 0,
                dwExtraInfo: 0,
            },
        };
        SendInput(1, &inp, size_of::<INPUT>() as i32);
        std::thread::sleep(std::time::Duration::from_millis(220));
        if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x1B) < 0 {
            let mut k: INPUT = std::mem::zeroed();
            k.r#type = INPUT_KEYBOARD;
            k.Anonymous = INPUT_0 { ki: KEYBDINPUT { wVk: 0x1B, wScan: 0, dwFlags: KEYEVENTF_KEYUP, time: 0, dwExtraInfo: 0 } };
            let _ = k;
            break;
        }
    }

    let (bgra, total_h) = stitch_frames(&frames, w, head_trim, tail_trim);
    Some((bgra, w as i32, total_h as i32))
}

unsafe fn capture_rect_bgra(rect: RECT) -> Option<Vec<u8>> {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let scr = GetDC(null_mut());
    let mem = CreateCompatibleDC(scr);
    let bmp = CreateCompatibleBitmap(scr, w, h);
    let old = SelectObject(mem, bmp);
    BitBlt(mem, 0, 0, w, h, scr, rect.left, rect.top, SRCCOPY | 0x4000_0000);
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h; // top-down
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    GetDIBits(mem, bmp, 0, h as u32, buf.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    ReleaseDC(null_mut(), scr);
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stitcher_aligns_overlapping_frames_and_trims() {
        let w = 8usize;
        let make_row = |seed: u8| -> Vec<u8> {
            (0..w * 4).map(|i| seed.wrapping_mul(17).wrapping_add(i as u8)).collect()
        };
        let mut f1 = Vec::new();
        for r in 0..40u8 {
            f1.extend(make_row(r));
        }
        // Frame 2 repeats a 3-row sticky header (0..3) and overlaps rows 20..40, then adds 40..55
        let mut f2 = Vec::new();
        for r in 0..3u8 {
            f2.extend(make_row(r));
        }
        for r in 20..55u8 {
            f2.extend(make_row(r));
        }
        let (stitched, total_h) = stitch_frames(&[(f1, 40), (f2, 38)], w, 2, 3);
        assert_eq!(total_h, 55 - 2 - 3);
        assert_eq!(stitched.len(), total_h * w * 4);
    }

    #[test]
    fn stitcher_clamps_excessive_trim_and_handles_zero_overlap() {
        let w = 4usize;
        let f1 = vec![1u8; 30 * w * 4];
        let f2 = vec![2u8; 30 * w * 4];
        let (stitched, h) = stitch_frames(&[(f1, 30), (f2, 30)], w, 50, 999);
        assert_eq!(h, 0);
        assert!(stitched.is_empty());
    }
}
