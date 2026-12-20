# rust-explorer

The file manager, Recycle Bin and desktop. `main.rs` holds types, shared state, the window procedure and `main`. The feature modules share its items through `use super::*;`. Test with `scripts\check.ps1 -p rust-explorer`; look at it with `scripts\shot-window.ps1 rust-explorer out.png C:\Windows`.

| File under `src/` | What |
|---|---|
| `main.rs` | types, shared state, the window procedure and its big arms, the async listing/sorting/navigation (the read runs on a worker and returns over `WM_DIR`; folder sizes walk with four workers and a write-time cache; the Details view carries a Dimensions column fed by a background header reader), tabs (each remembers its selection and scroll), archives browsed like folders and written through rewrites (paste / delete / rename / drops), the parallel Shift+Delete executor, the command line. |
| `wall.rs` | wallpaper framing and monitor rectangle helpers for the desktop window (extracted from `main.rs`). |
| `sh.rs` | shell integration through COM (`windows` crate): file operations, context menu, drag and drop, `Outcome`/`delete_recycle`/`move_as`/`copy_as` (extracted from `main.rs`). |
| `desk.rs` | desktop icon grid, saved positions, drag-onto-folder moves, calendar card, and Wallpaper Engine `WorkerW` host (extracted from `main.rs`). |
| `desk_alpha.rs` | the desktop's 32-bit per-pixel-alpha compositor (replaces the old colour-key window). |
| `dims.rs` | picture dimensions from the file header (PNG / JPEG / GIF / BMP / WebP / TIFF, at most 64 KB read, no decoder): the Details view's Dimensions column, read for visible rows by a background worker over a write-time cache. |
| `desk_icons.rs` | High-DPI desktop icon extraction (SHIL_LARGE / EXTRALARGE / JUMBO with GDI+ scaling) and translucent labels. |
| `enum_dir.rs` | one-pass directory enumeration through FindFirstFileExW large fetch (name, size, write time, flags on the find handle — no stat per file), names cut at the first NUL. |
| `erase_plan.rs` | the parallel permanent-delete plan: disjoint units (an item inside another selection is covered by the outer one), children before parents, at most eight workers that never share an ancestor chain. |
| `extras.rs` | file extras: streaming SHA-256, multi-select batch rename, the "delete permanently?" confirm box of our own. |
| `filters.rs` | the quick-filter / search syntax: `ext:`, `size:` (units, ranges, Everything's buckets), `dm:` (today, Nd, months, ranges, bounds), `file:`/`folder:`, whole-name globs, `!term` negation; the same query filters the folder, the subfolder walk and the service hits. |
| `folderview.rs` | per-folder sort memory with nearest-ancestor inheritance (Arke's folder memory), capped, in `folder-views.txt`. |
| `jobs.rs` | background copy/move/pack/unpack jobs, faster than the shell's: parallel files on separate disks, unbuffered I/O for big files, own progress and Esc-cancel, one job at a time with a paste queue (#985); the archive rewrite job; the upstream move pipeline (cancel at item boundaries, folder links keep their source, partial-move undo records). |
| `menu.rs` | WinRust menu drawing on top of native, keyboard-accessible popup menus; the desktop item menus reuse it. |
| `pins.rs` | the ordered Quick access list, independent of the Windows shell's pins; path comparison helpers. |
| `power.rs` | the shut-down box behind Alt+F4 on the desktop (#189). |
| `preview.rs` | a bigger picture next to the pointer over pictures and videos (#139). |
| `recycle.rs` | `rust-explorer --bin`: the Recycle Bin window (restore, delete, empty, search, sortable columns); restores validate the `$I` original path, move without replacing, and carry items across drives. |
| `shellwin.rs` | makes the file manager findable as a shell window, so "Show in folder" in browsers lands here. |
| `thumbs_cache.rs` | list thumbnails on disk (raw BGRA tiles, no encoder), keyed by path + size + write time, capped. |
| `ui.rs` | the look: chrome (tabs, toolbar, address pill, command buttons), nav pane, status line, pane layout, the themed file list and its header, the column-line cleanup below details rows (#1031). |
| `zipx.rs` | our own ZIP: CRC-32, inflate, deflate (LZ77 + dynamic Huffman) and the container with ZIP64; no crates. |

Wired into the fork in this merge: `undo.rs` (Ctrl+Z / Ctrl+Y over the jobs engine's paste/move trail; the recycle arm needs `undo::delete_to_bin` in `delete_selection` to record), `progress.rs` (the file-job dialog, opened from `jobs::spawn`), `clipcue.rs` (cut / copy cues on the desktop and in windows). Their `sh` dependencies (`Outcome`, `delete_recycle`, `move_as`, `copy_as`) live in `sh.rs`.

Upstream module files not wired into this fork yet (they sit in `src/`, are not declared in `main.rs`, and do not compile in):
`openwith.rs` + `appchooser.rs` + `picker/` ("Open with…" #667), `classic.rs` (#342), `layouts.rs` + `desk_metrics.rs` (desktop icon layouts), `drop_effect.rs`.
They expect upstream's single-window state model (`State.list`/`glist`) and need porting to the fork's dual-pane per-Pane lists (the fork's `Pane.list`/`Pane.glist` mirror that split) before use. Also not ported: fitted columns and list margins (#997), the New button menu (#987), toolbar tooltips (#975), Ctrl+wheel / Ctrl+Shift+N view sizes (#780, #1028). Date groups (#790) are ported: heading rows in the details view, and the grouped icon view (per-Pane `glist`, Ctrl+Shift+G) whose date groups the system list view folds itself.
