# rust-capture

On-demand screen capture, vector markup, `F3` desktop pins, offline WinRT OCR, screen recording (MP4/GIF), scrolling capture, and opt-in 1:1 translation (`rust-capture.exe`). Installed alongside `topbar` in `bar_dir()` and exits to 0 RAM when idle.

## Entry & Key Modules

- `src/main.rs` — CLI dispatch, single-instance named pipe server (`pipe_name()`), and `--record-selftest` entry point.
- `src/capture.rs` — Interactive capture overlay and pixel grab.
- `src/markup.rs` — Vector markup primitives and rendering.
- `src/pin.rs` — Always-on-top `F3` desktop pins.
- `src/ocr.rs` — Offline OCR through WinRT (`Windows.Media.Ocr`).
- `src/record.rs` — Virtual-screen, monitor, and window recording (Media Foundation H.264 MP4 + `gif` encoder), controlled via `winrust_common::recstate`. Also implements `--record-selftest` (`mp4`, `gif`, `stop`, `monitor`, `window`).
- `src/scroll.rs` — Scrolling long screenshot capture.
- `src/translate.rs` — Opt-in 1:1 translation helper.

## Pure / Testable Logic

Unit tests live in `src/markup.rs`, `src/ocr.rs`, `src/pin.rs`, `src/record.rs`, `src/scroll.rs`, and `src/translate.rs`. Headless binary selftests are wired into `plugin-launcher selftest` (`src/cli/selftest.rs`: `capture`, `capture-gif`, `capture-stop`, `capture-monitor`, `capture-window`).

## Safety Red Lines

- Do not start interactive capture overlays or recording loops on a live desktop unless asked. Use unit tests or `plugin-launcher selftest` when verifying changes.
- Keep `src/update/mod.rs` `targets()` mapped to `bar_dir()` whenever `rust-capture.exe` ships with `topbar`.

## Check

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p rust-capture
```
