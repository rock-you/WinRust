---
name: ui-verify
description: Safe non-destructive UI verification loop using scripts/check.ps1 and scripts/shot-window.ps1 without touching the live Windows shell.
---

# Safe UI Verification

Use this loop after changing any safe-to-open window or renderer:

1. **Compile and run unit tests for the changed crate**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p <pkg> -Json
   ```
   (Supports workspace crates plus `rust-search`, `chrome-rs`, and `rust-glass`.)
2. **Capture a window snapshot into `target/`**:
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\shot-window.ps1 <pkg> target\verify-<pkg>.png -Json
   ```
   Supported targets: `rust-settings`, `rust-explorer`, `wintools`, `photoview`, `wiztree`, `rust-shortcuts`, `oxid-settings` (native `--shot`), and `rtaskmgr-win32`.
3. **Check the JSON verdict**:
   - Confirm `ok: true`, `width > 0`, `height > 0`, `is_blank: false`, `crash_detected: false`.
   - If `oxid-settings --shot` fails with a GPU/headless error, report the exact exit code without masking it.
4. **Clean up** temporary PNGs under `target/` before finishing (do not leave stray `out*.png` files in the repo root).
5. **Safety red lines**:
   - **Never** launch `topbar`, `rs-shell`, `rs`, `rust-explorer --desktop`, or `plugin-launcher` UI to "preview" a change — they alter the live desktop/taskbar/search or require UAC.
   - For headless binary verification, use `target\release\plugin-launcher.exe selftest --json` (or `cargo run --quiet -p photoview -- --selftest` / `-p rs-shell -- --selftest`).
