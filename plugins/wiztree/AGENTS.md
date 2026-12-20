# wiztree

Disk usage treemap built on the shared NTFS MFT reader (`winrust_common::mft`).

## Entry & Key Modules

- `src/main.rs` — Single-file Win32 GDI treemap window, drive selector, recursive navigation, Recycle Bin / permanent delete actions, and admin re-elevation.

## Pure / Testable Logic

Unit tests live in `src/main.rs`. MFT parsing and data-run decoding live in `common/src/mft.rs` and `common/src/mft_runs.rs` — change those in `winrust-common`, not here.

## Safety Red Lines

- Raw volume access requests administrator elevation (UAC) on startup. Do not delete files or bypass UAC when testing.

## Check

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1 -p wiztree
```
