# rs-shell

User shell launcher and overlay supervisor (`rs-shell.exe`). Installed alongside `topbar.exe` and `rust-explorer.exe`.

## Entry & Key Modules

- `src/main.rs` — Single-file crate handling normal shell mode, `--overlay` (runs next to `explorer.exe`), `--enable` / `--disable` (writes/deletes `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell`), `--dry-run`, startup Run/Startup folder launching, `topbar` watchdog/fallback, and `Win+D`/`Win+E` hotkeys.

## Pure / Testable Logic

Unit tests live in `src/main.rs`. Use `--dry-run` (read-only) to inspect planned launches without starting processes, or `--selftest` for headless verification (also wired into `plugin-launcher selftest`).

## Safety Red Lines

- **Never** run `rs-shell --enable`, `rs-shell --disable`, `rs-shell --overlay`, or bare `rs-shell` unless a person explicitly asked: replacing the Windows shell or launching `topbar` + desktop changes the live session.
- Keep `StartupApproved` and `winrust_common::launch::new_instance` handling intact when editing startup execution.

## Check

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p rs-shell
```
