# photoview

Fast WIC image viewer and Spacebar QuickLook host (`photoview.exe`).

## Entry & Key Modules

- `src/main.rs` — Main image viewer window, navigation, zoom/pan, rotation, and Delete-to-Recycle-Bin.
- `src/decode.rs` — WIC decoding into top-down opaque BGRA with EXIF orientation and transparency compositing.
- `src/cache.rs` — Generation-keyed scaled pixel cache (`Scaled`) so same-size replacements never reuse stale pixels.
- `src/frame.rs` — Frame/window helper utilities.
- `src/quicklook.rs` — Single-instance named-pipe QuickLook mode (`photoview.exe --quicklook <path>`) supporting images/SVG/GIF/WebP, code/text, Markdown (`pulldown-cmark`), PDF (`Windows.Data.Pdf`), ZIP (`winrust_common::zipx`), fonts, and media.

## Pure / Testable Logic

Unit tests live in `src/cache.rs`, `src/decode.rs`, `src/main.rs`, and `src/quicklook.rs`. `photoview.exe --selftest` runs a headless WIC PNG decode + `cache::Scaled` check (also wired into `plugin-launcher selftest`).

## Safety Red Lines

- Safe to preview with `scripts\shot-window.ps1 photoview out.png`, but do not trigger Delete-to-Recycle-Bin paths on real user files.

## Check

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p photoview
```
