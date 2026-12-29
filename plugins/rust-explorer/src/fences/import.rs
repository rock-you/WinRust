use super::*;

// ---------- one-time fence import (documented text format, see docs/fences-import.md) ----------

/// Same per-sheet cap as `load_text`.
const IMPORT_ITEMS_MAX: usize = 512;

#[derive(Debug)]
pub(crate) struct ImportFence {
    x: i32, y: i32, w: i32, h: i32,
    line: usize,
    sheets: Vec<ImportSheet>,
}

#[derive(Debug)]
struct ImportSheet {
    title: String,
    items: Vec<String>,
}

/// An imported item with no matching file on the user or public desktop; reported only, never created or moved.
#[derive(Debug, PartialEq)]
pub(crate) struct Unmatched {
    pub(crate) group: String,
    pub(crate) sheet: String,
    pub(crate) item: String,
}

/// What importing one file would do: fences to append and items left out because no desktop file matches them.
pub(crate) struct Preview {
    pub(crate) fences: Vec<Fence>,
    pub(crate) unmatched: Vec<Unmatched>,
    pub(crate) tabs: usize,
    pub(crate) items: usize,
    pub(crate) matched: usize,
}

/// Pure: parses the documented tab-separated import text (comments and blank lines are ignored).
pub(crate) fn parse_import(text: &str) -> Result<Vec<ImportFence>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out: Vec<ImportFence> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let ln = i + 1;
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') { continue; }
        let f: Vec<&str> = line.split('\t').collect();
        match f[0].trim() {
            "fence" => {
                if !(3..=5).contains(&f.len()) { return Err(format!("line {ln}: fence needs x y [w h]")); }
                let num = |k: usize, default: i32| f.get(k).map_or(Ok(default), |s| s.trim().parse::<i32>().map_err(|_| format!("line {ln}: not a whole number: {s}")));
                let (x, y, w, h) = (num(1, 0)?, num(2, 0)?, num(3, 320)?, num(4, 260)?);
                if w <= 0 || h <= 0 { return Err(format!("line {ln}: fence size must be positive")); }
                out.push(ImportFence { x, y, w, h, line: ln, sheets: Vec::new() });
            }
            "sheet" => {
                if f.len() != 2 || f[1].trim().is_empty() { return Err(format!("line {ln}: sheet needs a title")); }
                let Some(fence) = out.last_mut() else { return Err(format!("line {ln}: sheet before fence")); };
                if fence.sheets.len() >= MAX_SHEETS { return Err(format!("line {ln}: too many sheets (max {MAX_SHEETS})")); }
                fence.sheets.push(ImportSheet { title: f[1].to_string(), items: Vec::new() });
            }
            "item" => {
                if f.len() != 2 || f[1].trim().is_empty() { return Err(format!("line {ln}: item needs a name")); }
                let Some(sheet) = out.last_mut().and_then(|f| f.sheets.last_mut()) else { return Err(format!("line {ln}: item before sheet")); };
                if sheet.items.len() >= IMPORT_ITEMS_MAX { return Err(format!("line {ln}: too many items in a sheet (max {IMPORT_ITEMS_MAX})")); }
                sheet.items.push(f[1].to_string());
            }
            other => return Err(format!("line {ln}: unknown line kind `{other}`")),
        }
    }
    if out.is_empty() { return Err("the file has no fences".into()); }
    if let Some(f) = out.iter().find(|f| f.sheets.is_empty()) { return Err(format!("line {}: fence has no sheet", f.line)); }
    Ok(out)
}

/// The real desktop file a stored item name refers to: a path's file name, case-insensitive, and a bare name also
/// matches `<name>.lnk` / `<name>.url` shortcuts. None when neither desktop folder holds it.
fn desktop_match(item: &str, desktop: &[String]) -> Option<String> {
    let base = item.trim().rsplit(['\\', '/']).next().unwrap_or("").trim();
    if base.is_empty() { return None; }
    for suffix in ["", ".lnk", ".url"] {
        let want = format!("{base}{suffix}").to_lowercase();
        if let Some(hit) = desktop.iter().find(|d| d.to_lowercase() == want) { return Some(hit.clone()); }
    }
    None
}

/// Pure: maps parsed fences onto real desktop names, keeping group names, tabs, item order and positions. Items
/// without a matching desktop file are omitted from the fences and returned in `unmatched`. Nothing is created,
/// moved or deleted.
pub(crate) fn preview_import(text: &str, desktop: &[String]) -> Result<Preview, String> {
    let (mut fences, mut unmatched) = (Vec::new(), Vec::new());
    let (mut tabs, mut items, mut matched) = (0usize, 0usize, 0usize);
    for imp in parse_import(text)? {
        let group = imp.sheets.first().map(|s| s.title.clone()).unwrap_or_default();
        let mut sheets = Vec::with_capacity(imp.sheets.len());
        for sh in imp.sheets {
            let mut found: Vec<String> = Vec::new();
            for item in sh.items {
                items += 1;
                match desktop_match(&item, desktop) {
                    Some(name) => {
                        if !found.contains(&name) { found.push(name); matched += 1; }
                    }
                    None => unmatched.push(Unmatched { group: group.clone(), sheet: sh.title.clone(), item }),
                }
            }
            sheets.push(Sheet { title: sh.title.clone(), items: found, folder: None, watch: None, view: View::Icons, scale: 100 });
        }
        tabs += sheets.len();
        let w = imp.w.max(min_fence_width(sheets.len()));
        fences.push(Fence {
            sheets, active: 0, x: imp.x, y: imp.y, w, h: imp.h.max(sc(80)),
            hwnd: std::cell::Cell::new(0), sel: std::cell::RefCell::new(Selection::default()),
        });
    }
    Ok(Preview { fences, unmatched, tabs, items, matched })
}

fn same_fence(a: &Fence, b: &Fence) -> bool {
    a.x == b.x && a.y == b.y && a.w == b.w && a.h == b.h && a.sheets.len() == b.sheets.len()
        && a.sheets.iter().zip(&b.sheets).all(|(x, y)| x.title == y.title && x.folder == y.folder && x.items == y.items)
}

/// Counts of the fences an import actually appended (not of the whole source file or saved store).
#[derive(Debug, PartialEq)]
pub(crate) struct Added {
    pub(crate) fences: usize,
    pub(crate) tabs: usize,
    pub(crate) items: usize,
}

/// Pure: the fences.txt text with the imported fences appended, skipping identical existing fences; returns the text
/// and the counts of what was added. Existing fences keep their order and fields.
pub(crate) fn apply_import(existing_text: &str, imported: &[Fence]) -> (String, Added) {
    let mut all = load_text(existing_text);
    let mut added = Added { fences: 0, tabs: 0, items: 0 };
    for f in load_text(&save_text(imported)) {
        if all.iter().any(|e| same_fence(e, &f)) { continue; }
        added.fences += 1;
        added.tabs += f.sheets.len();
        added.items += f.sheets.iter().map(|s| s.items.len()).sum::<usize>();
        all.push(f);
    }
    (save_text(&all), added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> { list.iter().map(|s| s.to_string()).collect() }

    #[test]
    fn parser_reads_groups_tabs_items_and_positions() {
        let text = "\u{feff}# Coodesker-like layout\r\n\
            fence\t40\t60\t360\t280\r\n\
            sheet\tWork\r\n\
            item\tReport.docx\r\n\
            item\tBudget.xlsx\r\n\
            sheet\tTools\r\n\
            item\tEditor.lnk\r\n\
            fence\t-200\t120\t200\t50\r\n\
            sheet\tEmpty\r\n";
        let parsed = parse_import(text).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!((parsed[0].x, parsed[0].y, parsed[0].w, parsed[0].h), (40, 60, 360, 280));
        let titles: Vec<&str> = parsed[0].sheets.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Work", "Tools"]);
        assert_eq!(parsed[0].sheets[0].items, ["Report.docx", "Budget.xlsx"]);
        assert_eq!(parsed[0].sheets[1].items, ["Editor.lnk"]);
        assert_eq!((parsed[1].x, parsed[1].y), (-200, 120));
    }

    #[test]
    fn parser_rejects_malformed_lines_with_the_line_number() {
        assert!(parse_import("item\tA\n").unwrap_err().contains("line 1"));
        assert!(parse_import("fence\t1\t2\nsheet\tX\nfence\t1\n").unwrap_err().contains("line 3"));
        assert!(parse_import("fence\ta\t2\nsheet\tX\n").unwrap_err().contains("line 1"));
        assert!(parse_import("fence\t1\t2\nsheet\tX\nfence\t3\t4\n").unwrap_err().contains("line 3"));
        assert!(parse_import("fence\t1\t2\nsheet\t\n").unwrap_err().contains("line 2"));
        assert!(parse_import("# only comments\n\n").unwrap_err().contains("no fences"));
        assert!(parse_import("fence\t1\t2\nsheet\tX\n# ok\n\n").is_ok());
    }

    #[test]
    fn preview_matches_desktop_items_and_reports_unmatched_without_changing_them() {
        let desktop = names(&["Report.docx", "Tool.lnk", "Paint.url", "Docs", "Budget.xlsx"]);
        let text = "fence\t10\t20\t340\t280\n\
            sheet\tWork\n\
            item\treport.DOCX\n\
            item\tC:\\Users\\me\\Desktop\\Tool\n\
            item\tGone.lnk\n\
            sheet\tMore\n\
            item\tDocs\n\
            item\tPaint\n\
            item\tMissing.txt\n";
        let p = preview_import(text, &desktop).unwrap();
        assert_eq!(p.fences.len(), 1);
        assert_eq!((p.fences[0].x, p.fences[0].y), (10, 20));
        assert_eq!(p.fences[0].active, 0);
        let titles: Vec<&str> = p.fences[0].sheets.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Work", "More"]);
        assert_eq!(p.fences[0].sheets[0].items, ["Report.docx", "Tool.lnk"]);
        assert_eq!(p.fences[0].sheets[1].items, ["Docs", "Paint.url"]);
        assert!(p.fences[0].sheets.iter().all(|s| s.folder.is_none() && s.view == View::Icons && s.scale == 100));
        assert_eq!((p.tabs, p.items, p.matched), (2, 6, 4));
        assert_eq!(p.unmatched, [
            Unmatched { group: "Work".into(), sheet: "Work".into(), item: "Gone.lnk".into() },
            Unmatched { group: "Work".into(), sheet: "More".into(), item: "Missing.txt".into() },
        ]);
        // Desktop list untouched: matching is pure.
        assert_eq!(desktop, names(&["Report.docx", "Tool.lnk", "Paint.url", "Docs", "Budget.xlsx"]));
    }

    #[test]
    fn preview_keeps_tabs_with_no_matched_items_and_widens_too_narrow_fences() {
        let p = preview_import("fence\t0\t0\t100\t10\nsheet\tA\nsheet\tB\nitem\tNone\n", &[]).unwrap();
        assert_eq!(p.fences.len(), 1);
        assert_eq!(p.fences[0].sheets.len(), 2);
        assert!(p.fences[0].sheets.iter().all(|s| s.items.is_empty()));
        assert_eq!(p.fences[0].w, min_fence_width(2));
        assert_eq!(p.fences[0].h, 80);
    }

    #[test]
    fn imported_size_follows_the_current_dpi_scale() {
        ui::set_dpi(144);
        let p = preview_import("fence\t0\t0\t50\t50\nsheet\tA\n", &[]).unwrap();
        assert_eq!(p.fences[0].w, min_fence_width(1));
        assert!(p.fences[0].w > 124, "width {} was not scaled for 144 DPI", p.fences[0].w);
        assert_eq!(p.fences[0].h, sc(80));
        assert_eq!(p.fences[0].h, 120);
        ui::set_dpi(96);
    }

    #[test]
    fn matched_counts_unique_stored_items() {
        let p = preview_import("fence\t0\t0\nsheet\tA\nitem\tDocs\nitem\tdocs\nitem\tMissing\n", &names(&["Docs"])).unwrap();
        assert_eq!(p.fences[0].sheets[0].items, ["Docs"]);
        assert_eq!((p.items, p.matched, p.unmatched.len()), (3, 1, 1));
    }

    #[test]
    fn apply_import_appends_after_existing_fences_and_keeps_their_layout() {
        let existing = "fence\t500\t300\t400\t350\nactive\t1\nsheet\tOld\titems\ticons\t100\nitem\tKeep.lnk\nsheet\tSecond\titems\tlist\t100\nitem\tAlso.lnk\n";
        let p = preview_import("fence\t10\t20\t340\t280\nsheet\tNew\nitem\tFresh.lnk\n", &names(&["Fresh.lnk"])).unwrap();
        let (merged, added) = apply_import(existing, &p.fences);
        assert_eq!(added, Added { fences: 1, tabs: 1, items: 1 });
        let back = load_text(&merged);
        assert_eq!(back.len(), 2);
        assert_eq!((back[0].x, back[0].y, back[0].w, back[0].h, back[0].active), (500, 300, 400, 350, 1));
        assert_eq!(back[0].sheets[0].items, ["Keep.lnk"]);
        assert_eq!(back[1].sheets[0].title, "New");
        assert_eq!(back[1].sheets[0].items, ["Fresh.lnk"]);
        assert_eq!((back[1].x, back[1].y), (10, 20));
        // Running the same import again adds nothing and keeps the text unchanged.
        let (again, added) = apply_import(&merged, &p.fences);
        assert_eq!(added, Added { fences: 0, tabs: 0, items: 0 });
        assert_eq!(again, merged);
    }
}
