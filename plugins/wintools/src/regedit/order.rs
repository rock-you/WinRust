//! The order of the values: a click on a column's title sorts by it, a second one turns it round.
use super::{list_h, refresh, value::{kind, listed}};
use crate::gui::*;
use std::{cell::Cell, cmp::Reverse};

pub(super) type Value = (String, u32, Vec<u8>);

thread_local!(static SORT: Cell<(usize, bool)> = const { Cell::new((0, true)) }); // column, ascending

const fn next(now: (usize, bool), col: usize) -> (usize, bool) {
    if now.0 == col { (col, !now.1) } else { (col, true) }
}

pub(super) fn clicked(col: usize) {
    SORT.set(next(SORT.get(), col));
    mark();
    refresh::values();
}

/// The arrow in the title.
pub(super) fn mark() {
    let (col, up) = SORT.get();
    sort_mark(list_h(), col, up);
}

/// Sorts `v`, which comes in the order of the names with the default value first; equal ones stay so.
pub(super) fn sort(v: &mut [Value]) {
    let (col, up) = SORT.get();
    // numbers by their size and before the texts: 0x9 comes before 0x10
    let data = |v: &Value| match (v.1, v.2.as_slice()) {
        (4, &[a, b, c, d]) => (false, u32::from_le_bytes([a, b, c, d]).into(), String::new()),
        (11, d) if d.len() == 8 => (false, u64::from_le_bytes(d.try_into().unwrap()), String::new()),
        (ty, d) => (true, 0, listed(ty, d).to_lowercase()),
    };
    match (col, up) {
        (0, true) => {}
        (0, false) => v.reverse(),
        (1, true) => v.sort_by_key(|v| kind(v.1)),
        (1, false) => v.sort_by_key(|v| Reverse(kind(v.1))),
        (_, true) => v.sort_by_cached_key(data),
        (_, false) => v.sort_by_cached_key(|v| Reverse(data(v))),
    }
}

#[cfg(test)]
mod tests {
    use super::{SORT, Value, next, sort};
    use crate::{gui::*, regedit::{LIST, SHOWN, fill, list_h, select_value, value::UNSET}};

    /// As `show_values` reads them.
    fn values() -> Vec<Value> {
        let text = |s: &str| s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        [("", UNSET, vec![]), ("Alpha", 1, text("zeta")), ("beta", 4, vec![16, 0, 0, 0]), ("Gamma", 3, vec![1, 2]), ("delta", 11, vec![9, 0, 0, 0, 0, 0, 0, 0]), ("Путь", 1, text("Eta"))]
            .map(|(name, ty, data)| (name.into(), ty, data)).into()
    }
    const BY: [((usize, bool), [&str; 6]); 6] = [
        ((0, true), ["", "Alpha", "beta", "Gamma", "delta", "Путь"]),
        ((0, false), ["Путь", "delta", "Gamma", "beta", "Alpha", ""]),
        ((1, true), ["Gamma", "beta", "delta", "", "Alpha", "Путь"]),
        ((1, false), ["", "Alpha", "Путь", "delta", "beta", "Gamma"]),
        ((2, true), ["delta", "beta", "", "Gamma", "Путь", "Alpha"]),
        ((2, false), ["Alpha", "Путь", "Gamma", "", "beta", "delta"]),
    ];

    #[test]
    fn a_title_sorts_and_a_second_click_turns_it_round() {
        assert_eq!([next((0, true), 0), next((0, false), 0), next((0, false), 2), next((2, true), 2)], [(0, false), (0, true), (2, true), (2, false)]);
        for (by, names) in BY {
            SORT.set(by);
            let mut v = values();
            sort(&mut v);
            assert_eq!(v.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(), names, "{by:?}");
        }
    }

    #[test]
    fn a_row_is_the_value_that_modify_rename_and_delete_take() {
        let class = w("STATIC");
        // never shown
        let parent = unsafe { CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_OVERLAPPED, 0, 0, 100, 100, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) };
        LIST.set(list(parent, 3, &[("Name", 90), ("Type", 90), ("Data", 90)]) as isize);
        for (by, names) in BY {
            SORT.set(by);
            fill(values());
            assert_eq!(send(list_h(), LVM_GETITEMCOUNT, 0, 0), 6);
            for (i, name) in names.into_iter().enumerate() {
                let mut b = [0u16; 64];
                let mut it: LVITEMW = unsafe { std::mem::zeroed() };
                (it.pszText, it.cchTextMax) = (b.as_mut_ptr(), 64);
                send(list_h(), LVM_GETITEMTEXTW, i, &mut it as *mut _ as isize);
                assert_eq!(from_w(&b), if name.is_empty() { "(по умолчанию)" } else { name }, "{by:?} row {i}");
                select(list_h(), i);
                // what they all do
                let taken = selected(list_h()).and_then(|i| SHOWN.with_borrow(|v| v.get(i).cloned())).unwrap();
                assert_eq!(taken, values().into_iter().find(|v| v.0 == name).unwrap());
                assert!(select_value(name));
                assert_eq!(selected(list_h()), Some(i));
            }
        }
        unsafe { DestroyWindow(parent) };
    }
}
