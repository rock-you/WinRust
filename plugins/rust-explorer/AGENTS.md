# rust-explorer

The file manager, Recycle Bin and desktop. `main.rs` holds types, shared state, the window procedure and `main` (the desktop mode and its helpers are inline modules in it). The feature modules share its items through `use super::*;`. Test with `scripts\check.ps1 -p rust-explorer`; look at it with `scripts\shot-window.ps1 rust-explorer out.png C:\Windows`.

| File under `src/` | What |
|---|---|
| `main.rs` | types, shared state, the window procedure and its big arms, listing/sorting/tabs/navigation, the desktop mode (`wall`, `sh`, `desk` inline), the command line. |
| `desk_alpha.rs` | the desktop's 32-bit per-pixel-alpha compositor (replaces the old colour-key window). |
| `desk_icons.rs` | High-DPI desktop icon extraction (SHIL_LARGE / EXTRALARGE / JUMBO with GDI+ scaling) and translucent labels. |
| `extras.rs` | file extras: streaming SHA-256, multi-select batch rename. |
| `jobs.rs` | background copy/move jobs, faster than the shell's: parallel files on separate disks, unbuffered I/O for big files, own progress. |
| `menu.rs` | WinRust menu drawing on top of native, keyboard-accessible popup menus; the desktop item menus reuse it. |
| `pins.rs` | the ordered Quick access list, independent of the Windows shell's pins; path comparison helpers. |
| `power.rs` | the shut-down box behind Alt+F4 on the desktop (#189). |
| `preview.rs` | a bigger picture next to the pointer over pictures and videos (#139). |
| `recycle.rs` | `rust-explorer --bin`: the Recycle Bin window (restore, delete, empty, search, sortable columns). |
| `shellwin.rs` | makes the file manager findable as a shell window, so "Show in folder" in browsers lands here. |
| `ui.rs` | the look: chrome (tabs, toolbar, address pill, command buttons), nav pane, status line, pane layout, the themed file list and its header. |
| `zipx.rs` | our own ZIP: CRC-32, inflate, deflate (LZ77 + dynamic Huffman) and the container with ZIP64; no crates. |
