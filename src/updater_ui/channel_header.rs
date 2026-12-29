use super::*;

thread_local! {
    static VER_LINK_BOX: Cell<Box4> = const { Cell::new([0.0; 4]) };
}
pub(crate) fn header_ver_box() -> Box4 { VER_LINK_BOX.get() }
pub(crate) unsafe fn set_header_ver_box(dc: HDC, ver_line: &str, label: &str, b: Box4, size: f32) {
    let Some(pos) = ver_line.find(label).filter(|_| installed_dev_build().is_some()) else {
        VER_LINK_BOX.set([0.0; 4]);
        return;
    };
    let prefix = &ver_line[..pos + label.len()];
    let f = CreateFontW(-px(size), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(winrust_common::style::sans_face()).as_ptr());
    let of = SelectObject(dc, f);
    let mut r = RECT::default();
    DrawTextW(dc, wide(prefix).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(dc, of);
    DeleteObject(f);
    let right = (b[0] + r.right as f32 / SCALE.get().max(0.01)).min(b[2]);
    VER_LINK_BOX.set([b[0], b[1], right, b[3]]);
}
