//! Unit tests for the marshaled thumbnail-toolbar block and the button strip of a preview card.

use super::*;
use super::super::{CARD_H, CARD_W, MEDIA_H, preview_area_with, tb_hit, tb_rects};
use super::super::preview_state::{PreviewCard, strip_flags};

fn marshaled(buttons: &[(u32, u32, u32, &str)]) -> Vec<u8> {
    let mut b = vec![0u8; 4 + buttons.len() * BTN];
    b[0..4].copy_from_slice(&(buttons.len() as u32).to_le_bytes());
    for (i, &(mask, id, icon, tip)) in buttons.iter().enumerate() {
        let o = 4 + i * BTN;
        for (k, v) in [(0, mask), (4, id), (12, icon)] {
            b[o + k..o + k + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (j, u) in tip.encode_utf16().enumerate() {
            b[o + 16 + j * 2..o + 16 + j * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
    }
    b
}

#[test]
fn an_icon_button_keeps_its_id_and_handle() {
    let b = marshaled(&[(0xE, 1, 0x168069F, "Chat list"), (0xA, 2, 0x73A086B, "Second")]);
    let got = parse_buttons(&b);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].id, 1);
    assert_eq!(got[0].icon, 0x168069F);
    assert_eq!(got[1].id, 2);
    assert_eq!(got[1].icon, 0x73A086B);
}

#[test]
fn a_button_without_its_own_icon_is_skipped() {
    // THB_BITMAP only (image list) and THB_ICON with a null handle: neither has anything we could draw
    let b = marshaled(&[(0x1, 1, 0x168069F, "bmp"), (0xA, 2, 0, "no icon"), (0xA, 3, 0x1234, "ok")]);
    let got = parse_buttons(&b);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, 3);
}

#[test]
fn a_block_claiming_more_buttons_than_it_holds_reads_only_what_is_there() {
    let mut b = marshaled(&[(0xA, 1, 0x168069F, "one")]);
    b[0..4].copy_from_slice(&40u32.to_le_bytes());
    assert_eq!(parse_buttons(&b).len(), 1);
    assert_eq!(parse_buttons(&b[..3]).len(), 0);
    assert_eq!(parse_buttons(&[]).len(), 0);
}

#[test]
fn button_strip_sits_in_the_strip_area_below_the_preview() {
    let card = RECT { left: 10, top: 10, right: 10 + CARD_W, bottom: 10 + CARD_H + MEDIA_H };
    let pv = preview_area_with(&card, true);
    for n in 1..=5usize {
        let btns = tb_rects(&card, n);
        assert_eq!(btns.len(), n);
        for (i, b) in btns.iter().enumerate() {
            assert!(b.top >= pv.bottom, "button {i} overlaps the preview area");
            assert!(b.bottom <= card.bottom && b.left >= card.left && b.right <= card.right);
            if i > 0 {
                assert!(btns[i - 1].right <= b.left, "buttons {i} overlap");
            }
            assert_eq!(tb_hit(&card, n, (b.left + b.right) / 2, (b.top + b.bottom) / 2), Some(i as u8));
        }
    }
    assert_eq!(tb_hit(&card, 3, card.left + 2, card.top + 2), None);
}

#[test]
fn a_card_with_buttons_gets_the_bottom_strip_and_a_group_never_does() {
    let cards = vec![
        PreviewCard::Window(1usize as HWND),
        PreviewCard::Group { members: Vec::new(), work: RECT::default(), focus: null_mut() },
    ];
    let tb = vec![vec![TbButton { id: 1, icon: 0x1234 }], vec![]];
    assert_eq!(strip_flags(&cards, &tb), vec![true, false]);
    let plain = vec![vec![], vec![]];
    assert_eq!(strip_flags(&cards, &plain), vec![false, false]);
}
