//! F5: the tree is compared with the registry. Keys made elsewhere appear and deleted ones go; what is open stays open, and
//! the selected key and value stay selected.
use super::{SHOWN, list_h, path_of, select_value, show_values, tree_h, value::readable};
use crate::gui::*;
use std::collections::HashMap;
use winrust_common::reg;

pub(super) fn all() {
    send(tree_h(), WM_SETREDRAW, 0, 0);
    let mut root = tree_next(tree_h(), TVGN_ROOT, 0);
    while root != 0 {
        below(root, &path_of(root));
        root = tree_next(tree_h(), TVGN_NEXT, root);
    }
    send(tree_h(), WM_SETREDRAW, 1, 0);
    values();
}

/// The values once more; the selected one stays selected.
pub(super) fn values() {
    let value = selected(list_h()).and_then(|i| SHOWN.with_borrow(|v| v.get(i).map(|v| v.0.clone())));
    show_values();
    if let Some(name) = value {
        select_value(&name);
    }
}

/// The keys under `item`, if they were ever listed; `node` lists the others when they are opened.
fn below(item: HTREEITEM, path: &str) {
    let mut had = HashMap::new();
    let mut c = tree_next(tree_h(), TVGN_CHILD, item);
    while c != 0 {
        had.insert(path_of(c), c);
        c = tree_next(tree_h(), TVGN_NEXT, c);
    }
    if had.is_empty() {
        return;
    }
    let mut names = reg::subkeys(&readable(path));
    names.sort_by_key(|n| n.to_lowercase());
    let mut after = TVI_FIRST;
    for name in &names {
        let full = format!("{path}\\{name}");
        after = match had.remove(&full) {
            Some(c) => {
                below(c, &full);
                c
            }
            None => node_after(tree_h(), item, after, name, 0, I_CHILDRENCALLBACK),
        };
    }
    for gone in had.into_values() {
        remove_item(tree_h(), gone);
    }
}

pub(super) fn remove_item(tree: HWND, item: HTREEITEM) {
    let parent = tree_next(tree, TVGN_PARENT, item);
    send(tree, TVM_DELETEITEM, 0, item);
    // The tree keeps an empty parent expanded. Reset it so a new first child can be loaded on the next click.
    if parent != 0 && tree_next(tree, TVGN_CHILD, parent) == 0 {
        let it = TVITEMW {
            mask: TVIF_STATE, hItem: parent, stateMask: TVIS_EXPANDED | TVIS_EXPANDEDONCE, ..Default::default()
        };
        send(tree, TVM_SETITEMW, 0, &it as *const _ as isize);
    }
}

#[test]
fn removing_the_last_child_resets_expansion() {
    let icc = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_TREEVIEW_CLASSES };
    unsafe { InitCommonControlsEx(&icc) };
    let h = tree(HWND_MESSAGE, 2);
    assert!(!h.is_null());
    let parent = node(h, 0, "Parent", 0, true);
    let a = node(h, parent, "A", 0, I_CHILDRENCALLBACK);
    let b = node(h, parent, "B", 0, I_CHILDRENCALLBACK);
    let expanded = || send(h, TVM_GETITEMSTATE, parent as usize, TVIS_EXPANDED as isize) != 0;
    expand(h, parent);
    remove_item(h, a);
    assert!(expanded());
    remove_item(h, b);
    assert!(!expanded());
    unsafe { DestroyWindow(h) };
}
