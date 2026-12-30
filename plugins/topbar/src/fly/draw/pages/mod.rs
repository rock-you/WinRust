//! topbar flyouts: what each kind of flyout draws
//! (one submodule per flyout page; shares the parent's items through `super::*`).

use super::*;

mod bt;
mod cal;
mod displays;
mod menu;
mod mixer;
mod night;
mod quick;
mod start;
mod start_group;
mod start_rail;
mod start_tiles;
mod volume;
mod wifi;

pub(in crate::fly::draw) use bt::paint_bt;
pub(in crate::fly::draw) use cal::paint_cal;
pub(in crate::fly::draw) use displays::paint_displays;
pub(in crate::fly::draw) use menu::{menu_two_lines, paint_menu};
pub(in crate::fly::draw) use mixer::paint_mixer;
pub(in crate::fly::draw) use night::{night_title, night_label, paint_night};
pub(in crate::fly::draw) use quick::paint_quick;
pub(in crate::fly::draw) use start::paint_start;
pub(in crate::fly::draw) use start_group::paint_open_group;
pub(in crate::fly::draw) use start_tiles::cached_icon;
pub(in crate::fly::draw) use volume::paint_volume;
pub(in crate::fly) use volume::{volume_key_delta, volume_rects, volume_size};
pub(in crate::fly::draw) use wifi::paint_wifi;

unsafe fn detail_switch(dc: HDC, sw: RECT, card: u32, on: bool, id: i32) {
    let ts = ease(hv(id, on));
    let swh = sw.bottom - sw.top;
    fill(dc, sw, mix(mix(card, pal().text, 0.18), pal().accent, ts), swh);
    let kr = swh / 2 - sc(2);
    let kx = sw.left + swh / 2 + ((sw.right - sw.left - swh) as f32 * ts) as i32;
    let ky = (sw.top + sw.bottom) / 2;
    fill(dc, RECT { left: kx - kr, top: ky - kr, right: kx + kr, bottom: ky + kr }, rgb(255, 255, 255), 2 * kr);
}
