# ReShell

Companion watchdog and shell helper binary (`reshell.exe`) installed alongside `topbar.exe`.

## Entry & Key Modules

- `src/main.rs` — CLI dispatch (`reshell saver on|off | hotkeys`), single-instance mutex (`Local\reshell-hotkeys`), console detach, and `watchdog::run()`.
- `src/watchdog.rs` — Restores the Windows taskbar if `topbar` dies.
- `src/saver.rs` — Power/saver mode toggle (`saver on|off`).
- `src/hotkeys.rs` — Desktop/shell hotkey helper (currently marked `#![allow(dead_code)]` while global `Win+` hooks live in `topbar`).
- `src/dialog.rs`, `src/gestures.rs`, `src/presentation.rs`, `src/quicklook_hook.rs`, `src/remapper.rs`, `src/remote.rs` — Shell helper modules and pure logic.

## Pure / Testable Logic

Unit tests live in `src/dialog.rs`, `src/gestures.rs`, `src/presentation.rs`, `src/quicklook_hook.rs`, `src/remapper.rs`, `src/remote.rs`, `src/saver.rs`, and `src/watchdog.rs`.

## Safety Red Lines

- Do not run `reshell` directly against a live session unless asked: `watchdog` interacts with the Windows taskbar state.

## Check

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p reshell
```
