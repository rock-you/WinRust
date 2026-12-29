//! rust-explorer: the details columns right next to the names, as in Explorer, instead of at the right edge of the list (View menu,
//! off by default). Name is as wide as the longest name shown, what is left stays empty right of the last column.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::sync::OnceLock;

const FILE: &str = "fitted-columns";
/// Name is never fitted narrower or wider than this (logical px): short names do not make the columns jump from folder to folder,
/// and one very long name does not push them away from all the others.
const NAME: [i32; 2] = [320, 600];

static ON: AtomicBool = AtomicBool::new(false);
static INIT: OnceLock<()> = OnceLock::new();

thread_local! {
    static WIDTH: Cell<(i32, bool)> = const { Cell::new((0, false)) }; // of Name, and whether the user dragged it there
}

fn dir() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("rust-explorer") }

fn load_in(dir: &Path) -> bool { dir.join(FILE).exists() }

fn set_in(dir: &Path, on: bool) {
    let p = dir.join(FILE);
    if on {
        let _ = fs::create_dir_all(dir);
        let _ = fs::write(p, "1");
    } else {
        let _ = fs::remove_file(p);
    }
}

/// The option is on.
pub(crate) fn on() -> bool {
    INIT.get_or_init(|| ON.store(load_in(&dir()), Relaxed));
    ON.load(Relaxed)
}

/// `list` shows details with fitted columns: the other views take their own width from the Name column and keep it.
pub(crate) unsafe fn of(list: HWND) -> bool { on() && custom_rows(list) }

pub(crate) fn toggle() {
    let next = !on();
    ON.store(next, Relaxed);
    set_in(&dir(), next);
    let main = ST.with_borrow(|st| st.main_list);
    unsafe { if custom_rows(main) { measure_columns(main, true); } } // the other views measure when they give way to the details
}

pub(crate) fn label() -> &'static str {
    t!("Столбцы по ширине содержимого", "Size columns to fit", ja: "列のサイズを内容に合わせる", pt: "Dimensionar colunas para caber", zh: "将列调整为合适的大小", cs: "Přizpůsobit šířku sloupců obsahu", es: "Ajustar el tamaño de las columnas", de: "Spaltenbreite an Inhalt anpassen", fr: "Ajuster la taille des colonnes", tr: "Sütunları sığacak şekilde boyutlandır", tw: "將欄位調整為適當大小", ko: "열 크기를 내용에 맞추기", uk: "Стовпці за шириною вмісту", pl: "Dopasuj szerokość kolumn")
}

/// Name's width when `fits` px fit its names; `keep` leaves a width the user dragged alone.
fn wanted(old: (i32, bool), fits: i32, keep: bool) -> (i32, bool) { if keep && old.1 { old } else { (fits, false) } }

/// Width of the longest of `names`, from `least` to `most`. Measuring is slow, so it is done only for a name with letters enough to
/// be longer than the longest so far (none is wider than `em`), and no more once one reaches `most`.
fn longest(names: impl Iterator<Item = String>, [least, most]: [i32; 2], em: i32, mut width: impl FnMut(&str) -> i32) -> i32 {
    let mut found = least;
    for name in names {
        if found >= most { break; }
        if name.encode_utf16().count() as i32 * em > found { found = found.max(width(&name)); }
    }
    found.min(most)
}

/// Measures the names shown (the caller has the names' font selected in `dc`).
pub(crate) unsafe fn measure(list: HWND, dc: HDC, drives: bool, keep: bool) {
    let himl = SendMessageW(list, LVM_GETIMAGELIST, LVSIL_SMALL as usize, 0);
    let (mut iw, mut ih) = (0, 0);
    ImageList_GetIconSize(himl as _, &mut iw, &mut ih);
    let around = icon_x() + iw + sc(24);
    let names = ST.with_borrow(|st| {
        longest(st.rows.iter().filter(|r| !r.hdr).take(2000).map(|r| row_title(&r.name, drives)), NAME.map(|w| sc(w) - around), sc(16), |s| label_width(dc, s))
    });
    WIDTH.set(wanted(WIDTH.get(), around + names, keep));
}

/// `widths` as they fill the list, with Name no wider than it needs to be while the option is on.
pub(crate) unsafe fn fit(list: HWND, mut widths: [i32; 5]) -> [i32; 5] {
    if of(list) && WIDTH.get().0 > 0 { widths[0] = widths[0].min(WIDTH.get().0); }
    widths
}

/// The user dragged Name to `width` px.
pub(crate) fn dragged(width: i32) { WIDTH.set((width, true)); }

/// Right end of the rows: that of the last column.
pub(crate) unsafe fn rows_right(list: HWND, client_width: i32) -> i32 {
    let full = columns_right(client_width);
    if of(list) { full.min(widths_now(list).iter().sum()) } else { full }
}

/// Column widths after a drag of the divider right of column `k` to `target` px, in a list with room for `avail`: the other columns
/// keep their widths. Before that a minimum that grew is met, Name gives the room when there is none left.
pub(crate) fn resized(mut cur: [i32; 5], mins: [i32; 5], k: usize, target: i32, avail: i32) -> [i32; 5] {
    for j in 1..5 { cur[j] = cur[j].max(mins[j]); }
    cur[0] = cur[0].min(avail - cur[1..].iter().sum::<i32>());
    let others = cur.iter().sum::<i32>() - cur[k];
    cur[k] = target.min(avail - others).max(mins[k]);
    cur
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINS: [i32; 5] = [200, 100, 60, 50, 40];

    #[test]
    fn a_drag_moves_one_column_only() {
        let cur = [400, 120, 80, 60, 80];
        assert_eq!(resized(cur, MINS, 0, 450, 1000), [450, 120, 80, 60, 80]);
        assert_eq!(resized(cur, MINS, 0, 90, 1000), [200, 120, 80, 60, 80], "not below the minimum");
        assert_eq!(resized(cur, MINS, 4, 90, 1000), [400, 120, 80, 60, 90], "the last column has a divider too");
        assert_eq!(resized(cur, MINS, 1, 900, 780), [400, 160, 80, 60, 80], "the columns never leave the list");
        assert_eq!(resized(cur, MINS, 2, 80, 740), cur, "a full list");
    }

    #[test]
    fn a_minimum_that_grew_is_met() {
        assert_eq!(resized([400, 120, 80, 40, 80], MINS, 0, 400, 1000), [400, 120, 80, 50, 80]);
        assert_eq!(resized([400, 120, 80, 40, 80], MINS, 2, 80, 720), [390, 120, 80, 50, 80], "no room left: Name gives it");
    }

    #[test]
    fn name_fits_the_longest_name_until_it_is_dragged() {
        assert_eq!(wanted((320, false), 450, true), (450, false), "a longer name came in");
        assert_eq!(wanted((250, true), 450, true), (250, true), "sorted or read again: the user's width stays");
        assert_eq!(wanted((250, true), 450, false), (450, false), "another folder");
    }

    #[test]
    fn only_names_that_can_be_the_longest_are_measured() {
        let run = |lens: &[usize]| {
            let mut measured = vec![];
            let w = longest(lens.iter().map(|&n| "a".repeat(n)), [100, 300], 16, |s| { measured.push(s.len()); s.len() as i32 * 8 });
            (w, measured)
        };
        assert_eq!(run(&[]), (100, vec![]));
        assert_eq!(run(&[3, 6]), (100, vec![]), "too short to be wider than the least width");
        assert_eq!(run(&[20, 10, 30, 12]), (240, vec![20, 30]));
        assert_eq!(run(&[90, 100]), (300, vec![90]), "at the most width there is nothing left to find");
    }

    #[test]
    fn the_choice_is_kept() {
        let tmp = std::env::temp_dir().join(format!("winrust-fitted-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        assert!(!load_in(&tmp), "off when missing");
        set_in(&tmp, true);
        assert!(load_in(&tmp));
        set_in(&tmp, false);
        assert!(!load_in(&tmp));
        let _ = fs::remove_dir_all(&tmp);
    }
}
