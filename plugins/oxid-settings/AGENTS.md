# oxid-settings

Settings dock for the Oxid Liquid Glass theme (`oxid-settings.exe`). Built with `vendor/rust-glass` and installed alongside `topbar`.

## Entry & Key Modules

- `src/main.rs` — `rust-glass` app loop, accent presets, settings pages, and CLI flags (`--welcome`, `--shot <file.png>`, `--page <0..2>`, `--tall <height>`).
- `src/welcome.rs` — First-run welcome page and dock preview.

## Pure / Testable Logic

Unit tests live in `src/welcome.rs`. Visual checks can render headless to PNG via `oxid-settings --shot <file.png>` without touching the taskbar.

## Safety Red Lines

- Interactive edits write live to `%ProgramData%\WinRust` (`glass.txt`, `icon-size.txt`, `colors.txt`) and are picked up by `topbar` every second. Do not mutate those files unless asked.
- `vendor/rust-glass` is a separate Cargo project (MSRV 1.90); if you edit it, verify with `scripts\check.ps1 -p rust-glass`.

## Check

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p oxid-settings
```
