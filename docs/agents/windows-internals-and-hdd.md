# Windows internals and HDD I/O

Reference for work on the shell plugins (`topbar`, `rust-explorer`, `rs-shell`, `rs-wallpaper`, `ReShell`) and on code that reads
disks (`common::mft`, `rust-search`, `wiztree`, `rs-du`, `rtaskmgr-win32`). Paths and line numbers are from `main` when this file
was written; check them before you rely on them. Items marked *undocumented* come from reverse engineering by other projects and
change with cumulative updates: gate them on the exact build (see "Build detection") and fail soft.

Targets: Windows 10 1809 LTSC (17763) / 21H2 LTSC (19044) / 22H2 (19045) and Windows 11 22H2 (22621), 23H2 (22631), 24H2 (26100), 25H2 (26200).

## Part 1: shell, DWM, COM, UIPI and UCPD

### The stack

| Layer | What WinRust touches | Notes |
|---|---|---|
| NT (`ntdll`) | `NtQuerySystemInformation(5)`, `(8)` in `rtaskmgr-win32/src/sys/usage.rs`, `diag.rs` | One syscall for all processes, no per-process handles. Class 252 (`SystemBasicProcessInformation`, 26100.4770+, *undocumented*) adds a sequence number against PID reuse. |
| Win32 (`user32`) | Windows, hooks, `SPI_SETWORKAREA`, `SetTaskmanWindow` | The shell is a set of top-level windows with known classes: `Shell_TrayWnd`, `Progman`, `WorkerW`, `SHELLDLL_DefView`. |
| DWM | `DwmSetWindowAttribute` (dark mode 20, corners 33, backdrop 38 on 22621+), `DWMWA_CLOAKED`, `DWMWA_EXTENDED_FRAME_BOUNDS` (9) | A visible window can be cloaked: test `IsWindowVisible` and `DWMWA_CLOAKED == 0` together. |
| COM shell | `CLSID_ImmersiveShell` services, `IApplicationView`, `IVirtualDesktopManagerInternal` (*undocumented*) | IIDs and vtables move between builds. Never cache the pointers across an Explorer restart. |
| Kernel filters | `UCPD.sys` | Blocks writes to some HKCU values even from an elevated process. |

### What 24H2 and later broke

| Change | Effect | What to do |
|---|---|---|
| Raised Desktop (26100+): `Progman` gets `WS_EX_NOREDIRECTIONBITMAP`; `SHELLDLL_DefView` is a layered child of `Progman`; `WorkerW` is a child of `Progman` below `SHELLDLL_DefView` instead of a top-level sibling. | A plain `WS_CHILD` window under `WorkerW` can be invisible or drawn under the DirectComposition surface. | Handled in `main` (`#3892`): `plugins/rs-wallpaper/src/host.rs` checks `GetWindowLongW(progman, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP != 0`, creates surfaces as `WS_EX_LAYERED` children of `Progman` (`LWA_ALPHA` `0xFF`) directly below `SHELLDLL_DefView`, and keeps Z-order via a coalesced `SetWinEventHook` scoped to `Progman`'s PID while keeping the `WorkerW` path for older builds. |
| Virtual desktops (26100.2605+, *undocumented*): `SwitchDesktopAndMoveForegroundView` was inserted at vtable slot 10 of `IVirtualDesktopManagerInternal`, which moves `CreateDesktop` to 11. | Calling by the old slot calls the wrong method. | Pick the IID and slot table from `(build, UBR)`, negotiate IIDs through `IServiceProvider::QueryService`, open a short COM session per action. Strip the `~Wh~w<HEX>` suffix from AUMIDs before matching pins. |
| System tray is XAML (24H2+). | `TrayNotifyWnd` children and `TB_BUTTONCOUNT` no longer describe the icons. | Read `HKCU\Control Panel\NotifyIconSettings\*\IsPromoted` (done once in `topbar/src/tray/order.rs:124`). For live updates add `RegNotifyChangeKeyValue` with a ~400 ms debounce. |
| Second modern context menu CLSID. | Emptying `InprocServer32` of `{86CA1AA0-34AA-4E8B-A509-50C905BAE2A2}` alone no longer restores the classic menu on new builds. | Treat `{51668040-5E31-4023-BBE3-149163BD80F1}` the same way. Both are listed in `rust-settings/src/menu/known.rs:46-47`. |
| `UCPD.sys` (v4.3 in the reports we audited). | Writes to `UserChoice`/`UserChoiceLatest`, `TaskbarDa`, `SearchboxTaskbarMode` fail with access denied, even elevated; the driver checks the writing image and its call stack. | Read only. In `src/install/` a blocked value is a warning, never a failed install (see Part 3). |
| Win+E override. | A feature flag on recent Windows 11 builds can ignore `CLSID\{52205FD8-5DFB-447D-801A-D0B52F2E83E1}\shell\opennewwindow\command`. | Treat it as best effort; the folder verb bindings stay the main path. |
| `ForegroundStaging` window class. | `EVENT_SYSTEM_FOREGROUND` reports a short-lived ghost window during switches. | Filter the class in foreground handlers (`topbar/src/events.rs`, `apps/winfilter.rs` do not yet). |

### What WinRust already does right (on `main`)

- Reversible install with per-SID backups: folder/drive `open` verbs with `DelegateExecute=""` (`src/install/explorer/mod.rs`,
  `folder_bindings.rs`), IFEO `Debugger` that keeps a third party's previous value (`src/install/taskmgr.rs`), journal for
  `WSearch`/search host (`src/install/search.rs`).
- UCPD (`#3898`): `ucpd_soft` in `src/install/journal/ops.rs` limits soft warnings to `(os error 5)` (`ERROR_ACCESS_DENIED`) on exact
  protected names (`SearchboxTaskbarMode`, `TaskbarDa`) and exact key path segments (`UserChoice`, `UserChoiceLatest`).
- Default Apps registration and detection (`#4127`): `src/install/tools/assoc.rs` writes `DefaultIcon`, `FriendlyTypeName`,
  `Application`, `Applications\<exe>\SupportedTypes`, `Capabilities\ApplicationIcon`, `RegisteredApplications`, and `REG_NONE`
  (`hex(0):`) `OpenWithProgids`, then calls `SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, null, null)` without `SHCNF_FLUSH`.
  `plugins/rust-settings/src/default_apps.rs` reads `UserChoiceLatest\ProgId` -> `UserChoiceLatest` -> `UserChoice` and resolves
  the effective executable via `AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, ...)`.
- Build-aware shell blocking (`#4118`): `common/src/shell_block/` unifies the guard loop with `backoff.rs` and maps the search host
  by build (`SearchUI.exe` `< 19041`, `SearchApp.exe` `19041..22000`, `SearchHost.exe` `>= 22000`), `shell_exes_for_build` (empty on
  `< 18362` so Win10 1809 LTSC never blocks `ShellExperienceHost.exe`), and `feeds_policy_for_build`.
- DWM dark title bars on Win10 1809+ (`#4111`): `common/src/style/dwm.rs` picks attribute `19` for builds `17763..19041` and `20`
  for `>= 19041`, refreshing visible windows with `SWP_FRAMECHANGED`.
- Raised Desktop wallpapers (`#3892`): `plugins/rs-wallpaper/src/host.rs` detects `WS_EX_NOREDIRECTIONBITMAP` on `Progman` and
  maintains Z-order below `SHELLDLL_DefView` with a PID-scoped `SetWinEventHook`.
- Verified `Shell_TrayWnd` lookup (`#3900`): `common/src/settings/tray.rs` (`ShellTray`, `find_shell_tray_wnd`) validates candidate
  PIDs against `%SystemRoot%\explorer.exe` with no bare-basename fallback and returns `ShellTray::Unverified` when ownership cannot be
  queried. Used by `topbar` and `ReShell/src/watchdog.rs`.
- Non-blocking `WH_KEYBOARD_LL` in `rust-search` (`#3896`): `plugins/rust-search/src/mods_rt/kb.rs` and `dispatch.rs` capture a
  `Copy` snapshot onto a bounded `sync_channel::try_send`, bumping an atomic epoch on drop and gating mod reloads with a generation.
- Hardened system loading (`#4114`): `LOAD_LIBRARY_SEARCH_SYSTEM32` for optional system DLLs, `launch::detach_console`, and
  `launch::windows_dir()` system paths across `common`, `ReShell`, `rs-shell`, `rust-explorer`, and `topbar`.
- Unified storage topology (`#3961`): `common/src/storage/{mod,parse}.rs` detects `MediaKind` (`NVMe` / `SSD` / `HDD` / `Unknown`)
  per physical disk (`DiskNumber`) with access `0` and replaces the duplicate probes across `common`, `rtaskmgr-win32`,
  `rust-explorer`, `rust-search`, and `rust-settings`.
- Very-low background I/O priority (`#3951`): `plugins/rust-search/src/io_prio.rs` applies `IoPriorityHintVeryLow` using an
  8-byte-aligned `FILE_IO_PRIORITY_HINT_INFO` and uses `FILE_FLAG_SEQUENTIAL_SCAN` for snapshot reads/writes.
- Tray: `ChangeWindowMessageFilterEx` for `WM_COPYDATA`, `WM_DROPFILES`, `0x49` (`WM_COPYGLOBALDATA`), `0x4EF` and
  `TaskbarCreated` (`topbar/src/tray/mod.rs`); strict `cbData` checks and GUID ownership by PID (`tray/proc.rs`, `tray/msg.rs`);
  `SendMessageTimeoutW(SMTO_ABORTIFHUNG)` toward Explorer and for `WM_GETICON` (`paint/icons.rs:110`).
- Explorer restarts: `TaskbarCreated` handling, and topbar drops its own `Shell_TrayWnd` while Explorer is gone so the new Explorer
  sets up virtual desktops (`bar_proc.rs`, `tray/mod.rs`).
- Tiler: 7 px invisible border through `DWMWA_EXTENDED_FRAME_BOUNDS` (`tiler/windows.rs`, `snap/mod.rs`), saved `WINDOWPLACEMENT`
  restored on close (`tiler/mod.rs`), PMv2 measurement under `SetThreadDpiAwarenessContext` with RAII (`tiler/windows.rs:9-20`).
- Keyboard hook in topbar: drops `LLKHF_INJECTED` (with the touchpad-gesture exception) and sends input from a worker thread
  (`run/hook.rs`, `run/synth.rs`).
- Work area: `PostMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, SPI_SETWORKAREA, 0)` instead of a blocking `SPIF_SENDCHANGE`, a drift
  gate, and restore on exit and on `--restore` (`placement/mod.rs`).
- Locale-proof counters: `PdhAddEnglishCounterW` (`rtaskmgr-win32/src/perf/mod.rs:105`, `topbar/src/widgets.rs:42`).

### Proven patterns and verified pitfalls (reference; not all wired in `main` yet)

- **Default Apps & "Open with" (Win10 1809/21H2 LTSC + Win11 22H2–25H2, UCPD-safe).**
  Read the user's pick in order: `UserChoiceLatest\ProgId` -> `UserChoiceLatest` -> `UserChoice`, then resolve the effective
  executable via `AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, ...)` (in `main` via `#4127`). Register `OpenWithProgids`
  values strictly as `REG_NONE` (0 bytes, `hex(0):`), populate `Applications\<exe>\SupportedTypes` and
  `Capabilities\ApplicationIcon`, and broadcast `SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, null, null)` **without**
  `SHCNF_FLUSH` (so a hung Explorer never stalls the installer). Never write `.ext\@` or `UserChoice*`.
- **DWM, layered windows, and Wallpaper Engine anchors.**
  - Calling `SetLayeredWindowAttributes` on a window and later calling `UpdateLayeredWindow` on the same `HWND` fails in Win32
    until `WS_EX_LAYERED` is toggled off and back on; on `WorkerW` anchors this can leave an opaque black sheet behind the icons.
    Prefer a pure alpha-0 `UpdateLayeredWindow` surface and treat `GetLayeredWindowAttributes` succeeding as a sign that another
    process replaced the mode (see `plugins/rust-explorer/src/desk/wallpaper_we.rs`).
  - For top-level invisible anchor windows, keep `WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE`, return `HTTRANSPARENT`
    from `WM_NCHITTEST`, and enforce `HWND_BOTTOM` inside `WM_STYLECHANGING` / `WM_WINDOWPOSCHANGING`.
  - `DWMWA_WINDOW_CORNER_PREFERENCE` (`DWMWCP_DONOTROUND` = `1`, attribute `33`) and backdrop attribute `38` do not exist on
    Windows 10 1809–21H2 LTSC: ignore failures softly. For dark title bars, always use attribute `19` on `17763..19041` and `20` on
    `>= 19041` (`common/src/style/dwm.rs`).
- **DWM attribute matrix, `SetWindowCompositionAttribute` (SWCA), flat corners, and HiDPI PMv2 (`17763–26200`).**
  - *DWM build matrix:*
    - `DWMWA_USE_IMMERSIVE_DARK_MODE`: `19` on `17763–18363` (Win10 1809/1909), `20` on `18985`/`19041+`. Always pass a 4-byte `BOOL`
      (1-byte `bool` fails with `E_INVALIDARG`). On Win10 (`< 22000`), force a non-client repaint (`SWP_FRAMECHANGED` or `WM_NCACTIVATE`
      pair). Pair with `uxtheme.dll` ordinals `135` (`AllowDarkModeForApp` on `17763`, `SetPreferredAppMode` on `18362+`) and `136`
      (`FlushMenuThemes`) for Win32 `HMENU` (`common/src/style/menus.rs`).
    - `22000+` (Win11 21H2): `DWMWA_WINDOW_CORNER_PREFERENCE` (`33`), `DWMWA_BORDER_COLOR` (`34`, supports `DWMWA_COLOR_NONE =
      0xFFFFFFFE`; update on `WM_ACTIVATE`), `DWMWA_CAPTION_COLOR` (`35`), `DWMWA_TEXT_COLOR` (`36`), and Get-only
      `DWMWA_VISIBLE_FRAME_BORDER_THICKNESS` (`37`).
    - `22621+` (Win11 22H2+): `DWMWA_SYSTEMBACKDROP_TYPE` (`38`, replaces deprecated `1029`; requires
      `DwmExtendFrameIntoClientArea(-1)`).
    - `26100+` (Win11 24H2–25H2): `DWMWA_REDIRECTIONBITMAP_ALPHA` (`39`, premultiplied alpha on redirection bitmap).
    - *`HRESULT` gating:* call only on top-level windows (`(style & WS_CHILD) == 0`, else `E_HANDLE`); treat `E_INVALIDARG` and
      `DWM_E_COMPOSITIONDISABLED` as non-fatal fallbacks.
  - *SWCA (`ACCENT_POLICY`, `0xAABBGGRR`) safe zones vs drag lag:*
    - `ACCENT_ENABLE_ACRYLICBLURBEHIND` (`4`): smooth on `17763`, **severe drag/resize lag** on `18362+` (Win10 1903–22H2 and Win11
      21H2). Allow only on static docked surfaces (`topbar`) on Win10, never on movable/resizable windows (`rust-explorer`,
      `rust-settings`); on Win11 `22621+` use `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW (3)`.
    - `ACCENT_ENABLE_BLURBEHIND` (`3`): no drag lag on Win10 `17763–19045`, **severe lag on Win11 `22621+`** -> restrict to
      `build < 22000`.
    - `ACCENT_ENABLE_HOSTBACKDROP` (`5`): requires `Windows.UI.Composition` (no-op / perf hit on plain Win32); do not use.
  - *Flat `0 px` corners without breaking DWM shadows or hit-testing:* never apply `SetWindowRgn` on main windows (DWM drops theming
    and shadow); only call `SetWindowRgn(hwnd, null, 1)` to clear stale regions when switching to a flat style. Keep `WS_THICKFRAME`
    for resize hit-testing; on Win11 combine `DWMWCP_DONOTROUND` with `DWMWA_BORDER_COLOR` (or `DWMWA_COLOR_NONE` for classic bevels
    such as `Win98`).
  - *Per-Monitor V2 HiDPI pitfalls (`common/src/dpi.rs`):* `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` returns
    `ERROR_ACCESS_DENIED` when already locked by manifest — treat that as benign and verify with `GetThreadDpiAwarenessContext`. Never
    call `EnableNonClientDpiScaling` under PMv2 (PMv1 fallback only, inside `WM_NCCREATE`). Compute `MINMAXINFO.ptMaxPosition` as
    monitor-relative (`rcWork.origin - rcMonitor.origin`) to avoid double negative offsets on left secondary monitors.
    `WS_EX_TOOLWINDOW` suppresses `WM_DPICHANGED` on Win11 `22000–26200` (use a hidden `WS_EX_TOOLWINDOW` owner window for visible
    flyouts). Win10 1809 (`17763`) shrinks snapped frameless windows by the invisible border width in `WM_WINDOWPOSCHANGING`.
    Cross-context `SetParent` can reset process DPI awareness.
- **Taskbar autohide (`ABM_SETSTATE`).**
  Explorer may reject `ABM_SETSTATE` (`ABS_AUTOHIDE`) shortly after startup or revert it across `TaskbarCreated`. Use a bounded
  retry with cooldown (never a tight loop, which flickers the taskbar) and reset the retry budget on `TaskbarCreated`.
- **Native search/Start suppression across Windows versions.**
  Map the search host by build alongside `StartMenuExperienceHost.exe`: `SearchUI.exe` (`< 19041`), `SearchApp.exe` (`19041..22000`),
  and `SearchHost.exe` (`>= 22000`). On `< 18362`, do not block `ShellExperienceHost.exe` (in `main` via `#4118`).
- **Fullscreen games, `WH_KEYBOARD_LL`, UIPI, and `0xE8` mask invariants.**
  - *Fullscreen detection (`SHQueryUserNotificationState` + per-monitor geometry):* `SHQueryUserNotificationState` has no push
    notifications, so poll it on foreground changes or a bounded interval (see `plugins/topbar/src/fullscreen/{detect,exclusive}.rs`).
    `QUNS_RUNNING_D3D_FULL_SCREEN` (`3`) catches only classic exclusive D3D (FSE); modern FSO, DX12/Vulkan, and *Optimizations for
    Windowed Games* (`SwapEffectUpgradeEnable=1`, flip-model) report `QUNS_BUSY` (`2`). Because `QUNS_BUSY` also fires for PowerPoint,
    Teams screen sharing, browser F11, and fullscreen video, treat it as a conservative system brake (defer `SPI_SETWORKAREA`, suppress
    speculative `SendInput`), never as an anti-cheat or process signature. Pair global `QUNS_*` with DPI-aware
    (`PER_MONITOR_AWARE_V2`) per-monitor geometry (`rect >= monitor` + `WS_POPUP`) on multi-monitor setups; do not call `OpenProcess`
    with intrusive access to probe games (avoids unnecessary handle exposure against anti-cheats).
  - *`WH_KEYBOARD_LL`, `LowLevelHooksTimeout`, UIPI, and `0xE8`:* never call `GetAsyncKeyState`, I/O, blocking locks, or `SendInput`
    inside `LowLevelKeyboardProc`; keep the hook on a dedicated message-pumping thread and dispatch via `try_send` (`#3896`). Since
    Windows 10 1709, `LowLevelHooksTimeout` is hard-capped at `1000 ms` (older 5000–10000 ms registry tweaks are clamped), and
    Windows 7+ silently unhooks on timeout with no query API. `uiAccess="true"` requires Authenticode signing plus a secure install
    path (`Program Files`); an ed25519 `manifest.sig` does not satisfy it. `0xE8` is `Unassigned` (precedent: `vk07` was reassigned
    to Game Bar in Win10 1909): never emit `0xE8` speculatively on focus changes (that makes the emitter the last-input receiver
    and can leak into games or apps). Check `SendInput` return/error for UIPI blocks and degrade passively without retry loops.
    Distinguish `LLKHF_INJECTED` from `LLKHF_LOWER_IL_INJECTED` (the latter flags only lower-IL injection, not self-injection when
    `topbar` runs elevated).
  - *`SPI_SETWORKAREA` and stuck modifiers (`plugins/topbar/src/run/synth/stale.rs`, `placement/mod.rs`):* freeze `SPI_SETWORKAREA`
    while `QUNS_RUNNING_D3D_FULL_SCREEN` or `QUNS_BUSY` is active (hide or re-Z-order the bar instead of expanding the work area) and
    debounce launcher -> splash -> game transitions. Reset internal modifier state passively whenever `topbar` did not inject or
    swallow the `DOWN`, on secure desktop/lock (`QUNS_NOT_PRESENT`, UAC, `Win+L`), or while `QUNS_BUSY` /
    `QUNS_RUNNING_D3D_FULL_SCREEN` is active. Emit guarded `KEYUP` (with the `0xE8` mask for Win/Alt, see
    `plugins/topbar/src/activate/focus.rs`) only from the worker thread under `QUNS_ACCEPTS_NOTIFICATIONS` when `topbar` itself
    injected the `DOWN`.
- **Safe uninstall, `Winlogon\Shell`, and installer journal semantics.**
  - Before removing executables, clear `HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell` if it points to
    `rs-shell.exe` so the user is never left without a shell at next logon.
  - Never uninstall `topbar` if uninstalling `rust-explorer` failed (leaving the desktop broken without a replacement bar).
  - Do not call `MoveFileExW(..., MOVEFILE_DELAY_UNTIL_REBOOT)` and return `Ok(())`: that breaks journal retry and idempotency
    semantics because the old binary is still on disk and the journal records success prematurely.
  - Call `task::stop` before `task::delete` when tearing down scheduled tasks.
- **`winit` / `rust-glass` windows on Windows (reference pattern).**
  Call `SetCapture` on drag start and `ReleaseCapture` on completion; treat focus loss (`Focus(false)`) as a drag cancellation
  (never as a normal pointer `released` click); update cached modifier state immediately on `ModifiersChanged` so clicks and
  shortcuts never see stale Shift/Ctrl/Alt flags.
- **Build detection.** `common::windows_build()` (`common/src/lib.rs`) reads `CurrentBuildNumber` only. Gates such as
  26100.2605 need `ntdll!RtlGetVersion` (not `GetVersionEx`, which lies without a manifest) plus `UBR` from
  `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`. Add `windows_version() -> (major, minor, build, ubr)` next to it; keep
  `windows_build()` as is.
- **Finding Explorer's tray.** Loop `FindWindowExW(null, prev, "Shell_TrayWnd", null)` and keep the window whose PID matches
  `%SystemRoot%\explorer.exe` (in `main` via `#3900`: `common/src/settings/tray.rs`).
- **`TaskbarCreated`.** `RegisterWindowMessageW("TaskbarCreated")`, allow it through UIPI, and on receipt redo everything that lived in
  Explorer: COM proxies, hooks, the hidden taskbar, cloaks.
- **Waiting instead of polling.** `WaitForMultipleObjects` on process handles to supervise children; `MsgWaitForMultipleObjectsEx`
  (at most `MAXIMUM_WAIT_OBJECTS - 1` = 63 handles, no `MWMO_WAITALL`) on UI threads; `FindFirstChangeNotificationW` for files;
  `SetWinEventHook` for windows. `common/src/shell_block/guard.rs:189` is a working example. Still polling: `rs-shell/src/shell.rs:242`
  and `overlay.rs:140` (`thread::sleep`), the 500 ms timer in `rs-wallpaper`, the 250 ms fullscreen timer in `topbar/src/startup.rs`.
- **Scoped WinEvent hooks.** `SetWinEventHook(..., idProcess = explorer_pid, 0, WINEVENT_OUTOFCONTEXT)` where only Explorer's windows
  matter. Hooks with `idProcess = 0` on `EVENT_OBJECT_CREATE`/`SHOW` (`topbar/src/startup.rs:256`, `rs-shell/src/shell.rs:80`,
  `rust-explorer/src/classic.rs:33`, `common/src/shell_block/guard.rs:189`, `rs-launcher/main.rs:121`) receive every control created in
  every process.
- **COM apartments.** `COINIT_APARTMENTTHREADED` on threads that own windows; `COINIT_MULTITHREADED` on UI Automation and worker
  threads; `#[implement]` objects used from an STA are not agile. Do not make outgoing COM calls while handling a sent message
  (`InSendMessage()`): post to yourself first, or the call fails with `RPC_E_CANTCALLOUT_ININPUTSYNCCALL` (`0x8001010D`).
- **Elevated topbar and Medium Explorer.** topbar runs elevated (`src/install/topbar.rs:118`). COM servers in Explorer run at
  Medium; calls from High can fail. Put such calls in a process that runs at Medium (the `rs-overlay` task of `rs-shell` is
  registered with `highest: false`, `src/install/explorer/mod.rs:173`), never inside the synchronous `tray_proc`.
- **Full shell start (`rs-shell`).** Signal `msgina: ShellReadyEvent` (`OpenEventW(EVENT_MODIFY_STATE, FALSE, ...)` + `SetEvent`) so
  Winlogon does not wait on the welcome screen; register with `SetShellWindow`/`SetProgmanWindow` (only `SetTaskmanWindow` is called
  today, in `topbar/src/startup.rs:225`).

## Part 2: HDD I/O without slowing SSD/NVMe

### Rule: decide per physical disk

Seeks cost 5-15 ms on a spinning disk and almost nothing on flash. Parallel reads that help NVMe make an HDD thrash. The unit of
scheduling is the physical disk (`DiskNumber`), not the drive letter: two letters on one HDD share one head, and one letter can span
several disks (spanned, RAID, Storage Spaces).

On `main` (`#3961`), `common/src/storage/` centralizes physical disk topology and media classification (`MediaKind`,
`PhysicalDiskProfile`, `volume_physical_disks`, `probe_physical_disk`, `cached_volume_profile`, `clear_cache`) and replaces the
earlier duplicate probes in `common/src/mft.rs`, `common/src/mft_walk.rs`, `plugins/rust-explorer/src/jobs/volume.rs`,
`plugins/rust-search/src/refs/walk.rs`, `plugins/rtaskmgr-win32/src/hw/disk.rs`, and `plugins/rust-settings/src/disk.rs`.
`rust-explorer/src/jobs/volume.rs` keeps a lock-free atomic fast-path in front of `common::storage` cleared together on
`WM_DEVICECHANGE`.

### USB bridges (BOT vs UASP), SMR HDDs, virtual disks, and exFAT/NTFS/ReFS

- **Query target:** open `\\.\X:` (no trailing backslash — `\\.\X:\` hits the filesystem driver and returns `ERROR_INVALID_PARAMETER`)
  to resolve `DiskNumber`s via `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS` (with `ERROR_MORE_DATA` retry), then query `\\.\PhysicalDriveN`
  for `StorageDeviceSeekPenaltyProperty` rather than relying on the volume handle.
- **SMR HDD trap:** SMR spinning disks support SCSI UNMAP (VPD `0xB2`) and report `TrimEnabled = TRUE`. Never use `TrimEnabled == TRUE`
  to override `IncursSeekPenalty = TRUE` or promote an opaque/USB disk to SSD.
- **Alignment query trap:** never pre-check `PropertyExistsQuery` (default handlers can return `STATUS_SUCCESS` even when
  `PropertyStandardQuery` fails with `ERROR_INVALID_FUNCTION` on `USBSTOR`). Use `GetFileInformationByHandleEx(FileStorageInfo)`
  instead, which also merges multi-extent volumes automatically.
- **BOT vs UASP detection (no admin):** on `BusTypeUsb`, inspect `STORAGE_DEVICE_DESCRIPTOR.CommandQueueing`,
  `STORAGE_ADAPTER_DESCRIPTOR.CommandQueueing`, `StorageDeviceIoCapabilityProperty` (`LunMaxIoCount > 1`, Win10+), and PnP
  `DEVPKEY_Device_Service` (`"UASPStor"` vs `"USBSTOR"`). BOT is strictly QD=1 (`1` worker); UASP with `IncursSeekPenalty == false`
  scales to 4–8 workers; UASP with a failed seek-penalty query stays conservative (`2` workers).
- **Virtual disks & Storage Spaces:** `BusTypeVirtual` / `BusTypeFileBackedVirtual` (VHD/VHDX) can report `IncursSeekPenalty = FALSE`
  even when backed by a spinning HDD; evaluate `BusType` before trusting `IncursSeekPenalty = FALSE`.
- **Automatic vs manual HDD actions:** keep automatic background scans disabled on HDDs (and keep unknown USB conservative), while
  allowing explicit user-initiated actions (e.g., manual folder sizes on external USB exFAT/NTFS drives) with a single cancelable
  sequential worker at low priority.

### Topology detection

Open `\\.\X:` with access `0` (no admin needed, as in `jobs/volume.rs`), then:

1. `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS` -> the list of `DiskNumber`s.
2. Per disk, `\\.\PhysicalDriveN` with access `0`, `IOCTL_STORAGE_QUERY_PROPERTY`:
   `StorageDeviceProperty` (`BusType`), `StorageDeviceSeekPenaltyProperty`, `StorageDeviceTrimProperty`,
   `StorageAccessAlignmentProperty` (`BytesPerPhysicalSector`), `StorageAdapterProperty` (`MaximumTransferLength`).
3. Classify, first match wins:

| Condition | Class | Workers / queue depth |
|---|---|---|
| `BusTypeNvme` | NVMe | 8 |
| `IncursSeekPenalty == false` | SSD | 4 |
| `IncursSeekPenalty == true` | HDD | 1 (QD 2 for sequential reads) |
| USB, `BusTypeFileBackedVirtual` (VHD/VHDX), RAID, Spaces, any failed query, several disks | Unknown | 2 |

A volume on several disks takes the slowest class among them. USB bridges and virtual disks often report wrong or no seek
penalty: never promote them to SSD. `ERROR_INVALID_FUNCTION`/`ERROR_NOT_SUPPORTED` mean Unknown without a warning (as
`mft_walk::device_query_warning` already does). Cache by `DiskNumber` and clear on `WM_DEVICECHANGE`.

### Reading `$MFT`

`common/src/mft_read.rs` (`Table::each`) reads the runs of `$MFT` in VCN order with a synchronous 4 MiB `ReadFile`. On a fragmented
MFT on an HDD that seeks back and forth. Better, and neutral on flash:

- Sort the runs by LCN; keep each run's VCN so records still get the right numbers.
- Merge runs whose gap is at most 128 KiB: reading the gap is cheaper than a seek.
- Open the volume with `FILE_FLAG_NO_BUFFERING | FILE_FLAG_OVERLAPPED` (no cache pollution, no extra copy). Offsets, lengths and
  buffer addresses must be multiples of the sector size (use 4096, or `BytesPerPhysicalSector` if larger); `VirtualAlloc` gives
  page-aligned buffers.
- Keep 2-4 MiB reads in flight: QD 2 on HDD (one parsed while the next one reads), QD 4-8 on NVMe.
- `mft_runs::decode` stays the pure, testable part; put the ordering and merging there with tests.

`rust-search` enumerates with `FSCTL_ENUM_USN_DATA` (`rust-search/src/ntfs.rs:52`) and only uses `common::mft::Table` for hard
links (`links.rs`); it gains from the same reader.

### I/O priority and `THREAD_MODE_BACKGROUND_BEGIN` pitfalls

- **Silent background work:** `SetFileInformationByHandle(h, FileIoPriorityHintInfo, IoPriorityHintVeryLow)` on handles of
  background indexing and rescans (in `main` via `#3951`: `plugins/rust-search/src/io_prio.rs`, using a `#[repr(C, align(8))]`
  `FILE_IO_PRIORITY_HINT_INFO` wrapper as required by Win32), and an optional background mode of `rs-du` (still open). Very low I/O
  priority can starve for minutes behind Defender or Windows Update: never use it for anything the user waits on.
- **User-initiated heavy work** (manual folder sizes, file copy, direct search): use `THREAD_PRIORITY_BELOW_NORMAL` plus best-effort
  `IoPriorityHintLow` (`#[repr(C, align(8))]`), not `THREAD_MODE_BACKGROUND_BEGIN` / `IoPriorityHintVeryLow`. Interactive scans
  (`wiztree`, a user waiting on `rs-du`) stay at `IoPriorityHintNormal`.
- **`THREAD_MODE_BACKGROUND_BEGIN` guard:** dedicated background threads that enter background mode must wrap it in an RAII guard
  that calls `THREAD_MODE_BACKGROUND_END` before taking UI-shared locks and before thread exit (prevents `LdrLock` priority inversion;
  see Chromium `crbug/1096203`). Inside already-backgrounded processes, check `GetThreadPriority` fallback to `THREAD_PRIORITY_LOWEST`
  (`crbug/901483`). Process-level EcoQoS (`common/src/calm.rs`, `eco.rs`) affects CPU only.

### Search index snapshot

`rust-search/src/index/snapshot.rs` (`RSIDX002`) already stores the journal ID and USN it matches, so a start replays only what
changed. Missing: compression of the file and a full check before replay. Use `zstd` (about level 3) when the index lives on an HDD
(fewer bytes beat CPU) and `lz4` on SSD/NVMe (decoding speed). Trust the snapshot only if `(VolumeSerialNumber, UsnJournalID)`
match `FSCTL_QUERY_USN_JOURNAL` and the saved USN lies within `[FirstUsn, NextUsn]`; otherwise rescan. Neither crate is a
dependency yet; adding one is a decision for that PR.

### Folders and thumbnails in `rust-explorer`

Four phases, each cancelable through an `AtomicU64` view generation:

1. Names: `GetFileInformationByHandleEx` with a reusable 64 KiB 8-byte-aligned buffer avoids the extra kernel transition of
   `FindFirstFileExW(FIND_FIRST_EX_LARGE_FETCH)` (which still passes `ReturnSingleEntry = TRUE` on the first call) and yields a
   `HANDLE` for `FileIoPriorityHintInfo`. Prefer `FileFullDirectoryInfo` (`0x0E`) for size walks and `exFAT` (skips MFT/8.3 names),
   and `FileIdExtdDirectoryInfo` (`0x13`, 128-bit `FILE_ID_128` + explicit `ReparsePointTag`) for ReFS or hard-link dedup (64-bit
   IDs in `FileIdBothDirectoryInfo` are not unique on ReFS). `FILE_FLAG_SEQUENTIAL_SCAN` shows no proven gain on directory handles
   (`FILE_FLAG_BACKUP_SEMANTICS`); avoid `FILE_FLAG_RANDOM_ACCESS` in mass scans (disables unmap-behind and bloats system cache).
   `common/src/mft_walk.rs:97` uses `FileIdBothDirectoryInfo` today; `finding/local.rs` still uses `FindFirstFileW`/`FindNextFileW`.
2. Icons without touching the disk: `SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX` (done in `navigate/mod.rs:130`); properties with
   `GPS_FASTPROPERTIESONLY`.
3. Thumbnails only for the rows in view, queued per `DiskNumber` (one at a time on an HDD), ordered by file ID; first
   `SIIGBF_MEMORYONLY` on the UI thread, then `SIIGBF_INCACHEONLY`, then extraction on a worker.
4. Background extras (folder sizes) at very low I/O priority; `finding/sizes.rs:167` already skips them on seek-penalty disks.

### Disk telemetry in `rtaskmgr-win32`

`perf/mod.rs` already reads `PhysicalDisk` counters in English, including `Avg. Disk sec/Transfer` and per-disk `% Idle Time`.
`rust-explorer/src/finding/sizes/smart/journal.rs` (`Meter`) shows `IOCTL_DISK_PERFORMANCE` on a volume opened with access 0. To add:

- Per-disk `IOCTL_DISK_PERFORMANCE` deltas (counters are cumulative; use `wrapping_sub` on the 32-bit ones) for latency, queue length,
  idle time and `Split IO/sec`. Compute `Active% = clamp(100 * (1 - ΔIdleTime / ΔQueryTime), 0, 100)` over at least a `500 ms`
  interval (summing `ReadTime + WriteTime` can exceed 100% under concurrent QD). Fall back to PDH (`PDH_FMT_NOCAP100`) on Windows
  Server, where `PartMgr` returns error `2` / `31` until `diskperf -Y` is enabled.
- **USB D3 spin-down:** `GetDevicePowerState` often returns `TRUE` even for spun-down USB HDDs. Check `DEVPKEY_Device_PowerData`
  (`CM_Get_DevNode_Property`) for `PowerDeviceD2` / `D3` before opening removable/USB handles, use transient handles per sample on
  USB, and gate SMART/temperature queries on confirmed activity (`ΔReadCount + ΔWriteCount > 0`).
- A paging alert when `Avg. Disk sec/Transfer * Memory\Pages/sec > 0.1` (the disk spends more than 10% of its time on paging).
- Optional, elevated, on demand only: ETW `DiskIo` events to blame a process or file. Not continuous: the 64-session limit and
  provider errors (5, 1450) make it unreliable as a background feature.

### A safe HDD profile for `debloat` / `rust-settings`

Every step goes through the existing journal (`debloat/src/apply.rs`) and is undone by it:

- `WSearch` off only while `rust-search` is installed.
- Delivery Optimization through policy, not the service: `DODownloadMode=0`, `DOAbsoluteMaxCacheSize`, `DOModifyCacheDrive`.
- `DiagTrack` (already in `debloat/src/catalog.rs`).
- `NtfsDisableLastAccessUpdate=1`, `NtfsDisable8dot3NameCreation=1` (new names only; existing short names stay).
- `NtfsMemoryUsage=2` only with at least 16 GiB of RAM.
- `Disable-MMAgent -ApplicationPreLaunch`, keeping `SysMain` and memory compression on: on an HDD they are what makes starts fast.

## Part 3: do not do this

- **DLL injection into `explorer.exe`, `dwm.exe` or `ShellHost.exe`** (the Windhawk/ExplorerPatcher approach). It breaks with every
  cumulative update, triggers antivirus, crashes the user's shell, and contradicts the "reversible, no patched system files" rule.
- **Working around `UCPD.sys`**: disabling the driver, patching it, or faking the writer's image name. HVCI/Secure Boot fight it and it
  is what malware does. A blocked value is a warning (`ucpd_soft`); extend that list (`TaskbarDa`, `UserChoice*`) rather than fight.
- **Turning off `pagefile.sys`, `DefragSvc`, `DoSvc` or `SysMain`, or disabling the disk write-cache flush.** The first crashes
  programs at commit limit and loses crash dumps; `DefragSvc` also runs TRIM on SSDs; `DoSvc` is PPL-protected and rejects changes
  (`src/install/explorer/service_state.rs:8`, #2832); `SysMain` is the HDD's best friend; no flush means a corrupt volume after a
  power cut. `debloat/src/main.rs:14` already lists `SysMain` as untouched.
- **`IApplicationView::SetCloak` on other programs' windows without a watchdog.** The workspace builds with `panic = "abort"`
  (`Cargo.toml:132`): a crash leaves windows cloaked and unreachable. Only with an external process that uncloaks (`SetCloak(1, 0)`)
  and removes appbars (`ABM_REMOVE`) when topbar dies, and with the cloaked set saved to disk.
- **Hard-coded vtable slots or IIDs for undocumented COM** without a build/UBR gate and a soft failure.
- **Continuous kernel ETW sessions** in the task manager (see telemetry above).

## Part 4: roadmap

One PR per row, each self-contained. Order is by risk on current Windows 11, then by what later rows need.

| # | Status | Change | Where | Check |
|---|---|---|---|---|
| 1 | Done (`#3892`) | Raised Desktop support for video wallpapers | `plugins/rs-wallpaper/src/host.rs`, `main.rs`, `player/mod.rs` | Manual live check on 24H2/25H2 (Explorer and `rust-explorer --desktop`) and older builds. |
| 2 | Done (`#3900`) | Shared "Explorer's `Shell_TrayWnd`" helper with PID check | `common/src/settings/tray.rs`, `topbar/src/tray/mod.rs`, `ReShell/src/watchdog.rs` | Unit tests for PID/path filter and `ShellTray::Unverified`. |
| 3 | Open | `windows_version()` with `RtlGetVersion` + `UBR` | `common/src/lib.rs` | Pure comparison helper `at_least((26100, 2605))` with tests. |
| 4 | Done (`#3961`) | `common::storage`: topology by `DiskNumber` and worker policy; replace the duplicate probes | `common/src/storage/{mod,parse}.rs` and callers | Pure classifier tests for every row of the cascade, including multi-disk and failed queries. |
| 5 | Open | LCN-ordered, merged, double-buffered `$MFT` reader | `common/src/mft_read.rs`, `mft_runs.rs` | Same record set as the current reader on NTFS volumes; merge/sort tests in `mft_runs`. |
| 6 | Partial (`#3951`) | `IoPriorityHintVeryLow` for background indexing (`rust-search` done) and `rs-du` background mode (open) | `plugins/rust-search/src/io_prio.rs`, `plugins/rs-du` | Foreground copy speed unchanged while indexing an HDD. |
| 7 | Open | Tiler: restore from `topbar-tiler.txt` on `--restore`, skip `msrdc.exe`/WSLg, `BeginDeferWindowPos` for instant relayouts | `plugins/topbar/src/tiler/` | Windows come back after a killed topbar; RDP windows untouched. |
| 8 | Open | Replace polling with waits | `plugins/rs-shell/src/shell.rs:242`, `overlay.rs:140`, `plugins/rs-wallpaper/src/main.rs` | 0% CPU at idle; restart of a killed child still immediate. |
| 9 | Done (`#3896`, `#3898`) | Non-blocking `kb_hook`; wider `ucpd_soft` list | `plugins/rust-search/src/mods_rt/{kb,dispatch}.rs`, `src/install/journal/ops.rs` | No lock or `ToUnicodeEx` in the hook; tests for the protected-value list and `(os error 5)`. |
| 10 | Open | `ShellReadyEvent`, `SetShellWindow`/`SetProgmanWindow`; `ForegroundStaging` filter | `plugins/rs-shell/src/shell.rs`, `plugins/topbar/src/events.rs`, `apps/winfilter.rs` | Welcome screen does not wait in full shell mode; no active-button flicker on switches. |
| 11 | Open | Compressed index snapshot with journal identity check | `plugins/rust-search/src/index/snapshot.rs` | Old `RSIDX002` files still load or trigger a clean rescan. |
| 12 | Open | `rust-explorer` view pipeline and per-disk thumbnail queue | `plugins/rust-explorer/` | Scrolling a large folder on an HDD stays responsive; nothing changes on NVMe. |
| 13 | Open | Per-disk `IOCTL_DISK_PERFORMANCE` and paging alert | `plugins/rtaskmgr-win32/src/perf/` | Delta math tests with counter wrap. |
| 14 | Open | Safe HDD profile | `plugins/debloat`, `plugins/rust-settings` | Apply, then undo, leaves the registry as before. |
| 15 | Open | `NotifyIconSettings` live watcher | `plugins/topbar/src/tray/order.rs` | Promoting an icon in Windows Settings shows in topbar without restart. |

Also landed on `main` outside the original 1–15 table: `#4111` (Win10 1809 LTSC DWM dark title bar attribute 19),
`#4114` (hardened DLL loading, console detach, and system paths), `#4118` (unified `shell_block` guard with backoff and build-aware
Search/Feeds policy), and `#4127` (complete Default Apps registration, non-blocking `SHChangeNotify`, and effective default
detection).

## References

Microsoft documentation:

- [IOCTL_STORAGE_QUERY_PROPERTY](https://learn.microsoft.com/windows/win32/api/winioctl/ni-winioctl-ioctl_storage_query_property),
  [IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS](https://learn.microsoft.com/windows/win32/api/winioctl/ni-winioctl-ioctl_volume_get_volume_disk_extents),
  [IOCTL_DISK_PERFORMANCE](https://learn.microsoft.com/windows/win32/api/winioctl/ni-winioctl-ioctl_disk_performance)
- [FSCTL_GET_RETRIEVAL_POINTERS](https://learn.microsoft.com/windows/win32/api/winioctl/ni-winioctl-fsctl_get_retrieval_pointers),
  [FSCTL_READ_USN_JOURNAL](https://learn.microsoft.com/windows/win32/api/winioctl/ni-winioctl-fsctl_read_usn_journal)
- [File buffering](https://learn.microsoft.com/windows/win32/fileio/file-buffering) (alignment rules for `FILE_FLAG_NO_BUFFERING`)
- [FILE_INFO_BY_HANDLE_CLASS](https://learn.microsoft.com/windows/win32/api/minwinbase/ne-minwinbase-file_info_by_handle_class)
  (`FileIoPriorityHintInfo`, `FileIdBothDirectoryInfo`)
- [PdhAddEnglishCounterW](https://learn.microsoft.com/windows/win32/api/pdh/nf-pdh-pdhaddenglishcounterw)
- [RtlGetVersion](https://learn.microsoft.com/windows-hardware/drivers/ddi/wdm/nf-wdm-rtlgetversion)
- [LowLevelKeyboardProc](https://learn.microsoft.com/windows/win32/winmsg/lowlevelkeyboardproc) (timeout and silent removal)
- [MsgWaitForMultipleObjectsEx](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-msgwaitformultipleobjectsex),
  [SetWinEventHook](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setwineventhook)
- [ChangeWindowMessageFilterEx](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-changewindowmessagefilterex)
- [DwmSetWindowAttribute](https://learn.microsoft.com/windows/win32/api/dwmapi/nf-dwmapi-dwmsetwindowattribute)

Undocumented behaviour (re-check on each build):

- Virtual desktop interfaces per build: [MScholtes/VirtualDesktop](https://github.com/MScholtes/VirtualDesktop) (`VirtualDesktop11-24H2.cs`).
- `UCPD.sys`: [kolbi.cz, "UserChoice Protection Driver - UCPD.sys"](https://kolbi.cz/blog/2024/04/03/userchoice-protection-driver-ucpd-sys/).
- Raised Desktop window tree: the comment at `plugins/rs-wallpaper/src/main.rs:37` and the 24H2 fixes in Lively Wallpaper and
  Wallpaper Engine; inspect the tree on the target build with Spy++ before changing code.
