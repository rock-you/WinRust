# Importing desktop fence layouts (Coodesker migration)

WinRust's fences (收纳格) store their layout in `%APPDATA%\WinRust\fences.txt`. To move
an existing desktop organisation, such as Coodesker (酷呆桌面) groups, into WinRust
fences, export or convert it to the small text format below and import it once.

Coodesker's own layout files are not read directly by WinRust. Its stored format was not
available to verify here, so this importer uses a documented, tool-neutral format instead.
A community script or mod can convert a Coodesker layout to this format.

## Compatibility note (Replace Explorer)

When WinRust replaces Explorer, Coodesker keeps running but its groups are no longer drawn
over WinRust's desktop; desktop icons show up on their own. Choose one of:

- **Keep Coodesker:** enable [native desktop mode](native-desktop.md), which keeps Explorer's
  desktop window and therefore the groups. Save work and sign out and back in to switch.
- **Switch to WinRust fences:** convert the Coodesker layout to the format below and import it.
  Coodesker can then be closed.

## Text format

Tab-separated lines, UTF-8 (`\t` is a tab; comments starting with `#` and blank lines are
ignored). One `fence` line starts a group, followed by one or more `sheet` lines (tabs),
each followed by any number of `item` lines:

```text
# fence <x> <y> [<width> <height>]
fence	40	60	360	280
sheet	Work
item	Report.docx
item	Budget.xlsx
sheet	Tools
item	Editor
fence	-200	120
sheet	Notes
item	C:\Users\me\Desktop\Plan.txt
```

- `fence`: position in virtual-screen pixels (negative coordinates are allowed, as on a
  secondary monitor left of the primary). Width and height are optional; the defaults are
  320 × 260. Narrower fences are widened to fit their tabs.
- `sheet`: tab title. The first sheet is also the group's name in reports.
- `item`: a file name on the user's or public desktop, in display order. A full path is
  accepted and only its file name is matched. Matching is case-insensitive, and a bare name
  also matches `<name>.lnk` and `<name>.url` shortcuts (so `Editor` finds `Editor.lnk`).

Limits match the fence store: up to 32 tabs per fence and 512 items per tab.

## Preview and import

Run from a terminal:

```powershell
# Preview only: lists unmatched items; writes no files
rust-explorer.exe --import-fences C:\path\layout.txt --preview

# One-time import: appends the new fences to %APPDATA%\WinRust\fences.txt
rust-explorer.exe --import-fences C:\path\layout.txt
```

- Existing fences and the desktop icon layout are kept; imported fences are appended, and
  fences identical to ones already saved (position, size, tabs, items) are skipped. If
  there is nothing new to add, `fences.txt` is not rewritten. Preview counts describe the
  source file; the import summary counts only the fences, tabs and items actually added.
- Items with no matching file on the user or public desktop are listed as unmatched and
  left out of the fences. Import never creates, moves, renames or deletes any file.
- The running desktop keeps its fences in memory and does not reload `fences.txt`, so a
  real import is refused while the WinRust desktop is running. `--preview` still works.
  Import before starting the desktop, or close it (sign out and back in), import, and
  start it again.
- An existing `fences.txt` that cannot be read (for example, damaged or locked) aborts the
  import without writing anything. If the user or public desktop folders cannot be found,
  the import fails instead of reporting every item as unmatched.
