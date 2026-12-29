# Windows internals and HDD I/O

Reference for work on the shell plugins (`topbar`, `rust-explorer`, `rs-shell`, `rs-wallpaper`, `ReShell`) and on code that reads
disks (`common::mft`, `rust-search`, `wiztree`, `rs-du`, `rtaskmgr-win32`). Paths and line numbers are from `main` when this file
was written; check them before you rely on them. Items marked *undocumented* come from reverse engineering by other projects and
change with cumulative updates: gate them on the exact build (see "Build detection") and fail soft.

Targets: Windows 10 22H2 (19045) and Windows 11 22H2 (22621), 23H2 (22631), 24H2 (26100), 25H2 (26200).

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
| Raised Desktop (26100+): `Progman` gets `WS_EX_NOREDIRECTIONBITMAP`; `SHELLDLL_DefView` is a layered child of `Progman`; `WorkerW` is a child of `Progman` below `SHELLDLL_DefView` instead of a top-level sibling. | A plain `WS_CHILD` window under `WorkerW` can be invisible or drawn under the DirectComposition surface. `rs-wallpaper/src/main.rs:37` says so in a comment and does not handle it yet. | If `GetWindowLongW(progman, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP != 0`, make the video window a `WS_EX_LAYERED` child of `Progman`, `SetLayeredWindowAttributes(hwnd, 0, 0xFF, LWA_ALPHA)`, place it below `SHELLDLL_DefView`, and keep that Z-order with a `SetWinEventHook` scoped to Explorer's PID. Keep the old `WorkerW` path for older builds. |
| Virtual desktops (26100.2605+, *undocumented*): `SwitchDesktopAndMoveForegroundView` was inserted at vtable slot 10 of `IVirtualDesktopManagerInternal`, which moves `CreateDesktop` to 11. | Calling by the old slot calls the wrong method. | Pick the IID and slot table from `(build, UBR)`, negotiate IIDs through `IServiceProvider::QueryService`, open a short COM session per action. Strip the `~Wh~w<HEX>` suffix from AUMIDs before matching pins. |
| System tray is XAML (24H2+). | `TrayNotifyWnd` children and `TB_BUTTONCOUNT` no longer describe the icons. | Read `HKCU\Control Panel\NotifyIconSettings\*\IsPromoted` (done once in `topbar/src/tray/order.rs:124`). For live updates add `RegNotifyChangeKeyValue` with a ~400 ms debounce. |
| Second modern context menu CLSID. | Emptying `InprocServer32` of `{86CA1AA0-34AA-4E8B-A509-50C905BAE2A2}` alone no longer restores the classic menu on new builds. | Treat `{51668040-5E31-4023-BBE3-149163BD80F1}` the same way. Both are listed in `rust-settings/src/menu/known.rs:46-47`. |
| `UCPD.sys` (v4.3 in the reports we audited). | Writes to `UserChoice`/`UserChoiceLatest`, `TaskbarDa`, `SearchboxTaskbarMode` fail with access denied, even elevated; the driver checks the writing image and its call stack. | Read only. In `src/install/` a blocked value is a warning, never a failed install (see Part 3). |
| Win+E override. | A feature flag on recent Windows 11 builds can ignore `CLSID\{52205FD8-5DFB-447D-801A-D0B52F2E83E1}\shell\opennewwindow\command`. | Treat it as best effort; the folder verb bindings stay the main path. |
| `ForegroundStaging` window class. | `EVENT_SYSTEM_FOREGROUND` reports a short-lived ghost window during switches. | Filter the class in foreground handlers (`topbar/src/events.rs`, `apps/winfilter.rs` do not yet). |

### What WinRust already does right

- Reversible install with per-SID backups: folder/drive `open` verbs with `DelegateExecute=""` (`src/install/explorer/mod.rs`,
  `folder_bindings.rs`), IFEO `Debugger` that keeps a third party's previous value (`src/install/taskmgr.rs`), journal for
  `WSearch`/`SearchHost.exe` (`src/install/search.rs`).
- UCPD: `ucpd_soft` in `src/install/journal/ops.rs:49` turns a blocked `SearchboxTaskbarMode` into a warning. Default apps are read
  from `UserChoiceLatest` with a `UserChoice` fallback (`src/ui/boxes.rs`, `rust-settings/src/default_apps.rs`).
- Tray: `ChangeWindowMessageFilterEx` for `WM_COPYDATA`, `WM_DROPFILES`, `0x49` (`WM_COPYGLOBALDATA`), `0x4EF` and
  `TaskbarCreated` (`topbar/src/tray/mod.rs`); strict `cbData` checks and GUID ownership by PID (`tray/proc.rs`, `tray/msg.rs`);
  `SendMessageTimeoutW(SMTO_ABORTIFHUNG)` toward Explorer and for `WM_GETICON` (`paint/icons.rs:110`).
- Explorer restarts: `TaskbarCreated` handling, and topbar drops its own `Shell_TrayWnd` while Explorer is gone so the new Explorer
  sets up virtual desktops (`bar_proc.rs`, `tray/mod.rs`).
- Shell PID check: `common/src/settings/explorer.rs:58` matches `pid_of(t)` to the shell PID before trusting a `Shell_TrayWnd`.
- Tiler: 7 px invisible border through `DWMWA_EXTENDED_FRAME_BOUNDS` (`tiler/windows.rs`, `snap/mod.rs`), saved `WINDOWPLACEMENT`
  restored on close (`tiler/mod.rs`), PMv2 measurement under `SetThreadDpiAwarenessContext` with RAII (`tiler/windows.rs:9-20`).
- Keyboard hook in topbar: drops `LLKHF_INJECTED` (with the touchpad-gesture exception) and sends input from a worker thread
  (`run/hook.rs`, `run/synth.rs`).
- Work area: `PostMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, SPI_SETWORKAREA, 0)` instead of a blocking `SPIF_SENDCHANGE`, a drift
  gate, and restore on exit and on `--restore` (`placement/mod.rs`).
- Locale-proof counters: `PdhAddEnglishCounterW` (`rtaskmgr-win32/src/perf/mod.rs:105`, `topbar/src/widgets.rs:42`).

### Proven patterns

- **Build detection.** `common::windows_build()` (`common/src/lib.rs:159`) reads `CurrentBuildNumber` only. Gates such as
  26100.2605 need `ntdll!RtlGetVersion` (not `GetVersionEx`, which lies without a manifest) plus `UBR` from
  `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`. Add `windows_version() -> (major, minor, build, ubr)` next to it; keep
  `windows_build()` as is.
- **Finding Explorer's tray.** Loop `FindWindowExW(null, prev, "Shell_TrayWnd", null)` and keep the window whose PID is the shell's
  (`GetShellWindow()` owner or `explorer.exe`). `topbar/src/tray/mod.rs:231` (`find_other`) only skips its own HWND, and
  `ReShell/src/watchdog.rs:114` uses a bare `FindWindowW`.
- **`TaskbarCreated`.** `RegisterWindowMessageW("TaskbarCreated")`, allow it through UIPI, and on receipt redo everything that lived in
  Explorer: COM proxies, hooks, the hidden taskbar, cloaks.
- **`WH_KEYBOARD_LL`.** The callback must return well under `LowLevelHooksTimeout` (about 1 s, after which Windows silently removes
  the hook). No locks that another thread can hold for long, no I/O, no COM: copy the event into a `try_send` channel and return.
  `rust-search/src/mods_rt/dispatch.rs:73` still locks `TYPED` (and `EXPAND`) and calls `ToUnicodeEx` inside the hook.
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

Today the probe exists in five places, keyed by drive letter: `common/src/mft_walk.rs:13` (`drive_seeks`), `rust-explorer/src/jobs/
volume.rs` (`SEEK_CACHE`, plus `DiskNumber` through `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS` for `separate_disks`),
`rust-search/src/refs/walk.rs:34`, `rtaskmgr-win32/src/hw/disk.rs:138`, `rust-settings/src/disk.rs` (bus type). The worker policy in
`mft_walk::walk_threads` (1 on HDD, 2 unknown, up to 8 otherwise) is the one to keep.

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

### I/O priority

`SetFileInformationByHandle(h, FileIoPriorityHintInfo, IoPriorityHintVeryLow)` on handles of background work: `rust-search`
indexing and rescans, an optional background mode of `rs-du`. Interactive scans (`wiztree`, a user waiting on `rs-du`) stay at
`IoPriorityHintNormal`. Very low priority I/O can starve for minutes behind a busy foreground: never use it for anything the user
waits on. Nothing in the repository sets it today; process-level EcoQoS (`common/src/calm.rs`, `eco.rs`) is CPU only.

### Search index snapshot

`rust-search/src/index/snapshot.rs` (`RSIDX002`) already stores the journal ID and USN it matches, so a start replays only what
changed. Missing: compression of the file and a full check before replay. Use `zstd` (about level 3) when the index lives on an HDD
(fewer bytes beat CPU) and `lz4` on SSD/NVMe (decoding speed). Trust the snapshot only if `(VolumeSerialNumber, UsnJournalID)`
match `FSCTL_QUERY_USN_JOURNAL` and the saved USN lies within `[FirstUsn, NextUsn]`; otherwise rescan. Neither crate is a
dependency yet; adding one is a decision for that PR.

### Folders and thumbnails in `rust-explorer`

Four phases, each cancelable through an `AtomicU64` view generation:

1. Names: `GetFileInformationByHandleEx(FileIdBothDirectoryInfo)` with a 64 KiB 8-byte-aligned buffer, as in
   `common/src/mft_walk.rs:97` (crate-private today); fallback `FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)`.
   `finding/local.rs` still uses `FindFirstFileW`/`FindNextFileW`.
2. Icons without touching the disk: `SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX` (done in `navigate/mod.rs:130`); properties with
   `GPS_FASTPROPERTIESONLY`.
3. Thumbnails only for the rows in view, queued per `DiskNumber` (one at a time on an HDD), ordered by file ID; first
   `SIIGBF_MEMORYONLY` on the UI thread, then `SIIGBF_INCACHEONLY`, then extraction on a worker.
4. Background extras (folder sizes) at very low I/O priority; `finding/sizes.rs:167` already skips them on seek-penalty disks.

### Disk telemetry in `rtaskmgr-win32`

`perf/mod.rs` already reads `PhysicalDisk` counters in English, including `Avg. Disk sec/Transfer` and per-disk `% Idle Time`.
`rust-explorer/src/finding/sizes/smart/journal.rs` (`Meter`) shows `IOCTL_DISK_PERFORMANCE` on a volume opened with access 0. To add:

- Per-disk `IOCTL_DISK_PERFORMANCE` deltas (counters are cumulative; use `wrapping_sub` on the 32-bit ones) for latency, queue length,
  idle time and `Split IO/sec`; PDH (`PDH_FMT_NOCAP100`) as fallback.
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

| # | Change | Where | Check |
|---|---|---|---|
| 1 | Raised Desktop support for video wallpapers | `plugins/rs-wallpaper/src/main.rs`, `player/mod.rs` | Wallpaper visible on 26100+ with Explorer and with `rust-explorer --desktop`; old path unchanged on 19045/22631. |
| 2 | Shared "Explorer's `Shell_TrayWnd`" helper with PID check | `common/`, `topbar/src/tray/mod.rs:231`, `ReShell/src/watchdog.rs:114` | Unit test of the PID filter; a fake `Shell_TrayWnd` from another process is ignored. |
| 3 | `windows_version()` with `RtlGetVersion` + `UBR` | `common/src/lib.rs` | Pure comparison helper `at_least((26100, 2605))` with tests. |
| 4 | `common::storage`: topology by `DiskNumber` and worker policy; replace the five probes | `common/`, then callers one by one | Pure classifier tests for every row of the cascade, including multi-disk and failed queries. |
| 5 | LCN-ordered, merged, double-buffered `$MFT` reader | `common/src/mft_read.rs`, `mft_runs.rs` | Same record set as the current reader on NTFS volumes; merge/sort tests in `mft_runs`. |
| 6 | `IoPriorityHintVeryLow` for background indexing and `rs-du` background mode | `plugins/rust-search`, `plugins/rs-du` | Foreground copy speed unchanged while indexing an HDD. |
| 7 | Tiler: restore from `topbar-tiler.txt` on `--restore`, skip `msrdc.exe`/WSLg, `BeginDeferWindowPos` for instant relayouts | `plugins/topbar/src/tiler/` | Windows come back after a killed topbar; RDP windows untouched. |
| 8 | Replace polling with waits | `plugins/rs-shell/src/shell.rs:242`, `overlay.rs:140`, `plugins/rs-wallpaper/src/main.rs` | 0% CPU at idle; restart of a killed child still immediate. |
| 9 | Non-blocking `kb_hook`; wider `ucpd_soft` list | `plugins/rust-search/src/mods_rt/dispatch.rs`, `src/install/journal/ops.rs:49` | No lock or `ToUnicodeEx` in the hook; tests for the protected-value list. |
| 10 | `ShellReadyEvent`, `SetShellWindow`/`SetProgmanWindow`; `ForegroundStaging` filter | `plugins/rs-shell/src/shell.rs`, `plugins/topbar/src/events.rs`, `apps/winfilter.rs` | Welcome screen does not wait in full shell mode; no active-button flicker on switches. |
| 11 | Compressed index snapshot with journal identity check | `plugins/rust-search/src/index/snapshot.rs` | Old `RSIDX002` files still load or trigger a clean rescan. |
| 12 | `rust-explorer` view pipeline and per-disk thumbnail queue | `plugins/rust-explorer/` | Scrolling a large folder on an HDD stays responsive; nothing changes on NVMe. |
| 13 | Per-disk `IOCTL_DISK_PERFORMANCE` and paging alert | `plugins/rtaskmgr-win32/src/perf/` | Delta math tests with counter wrap. |
| 14 | Safe HDD profile | `plugins/debloat`, `plugins/rust-settings` | Apply, then undo, leaves the registry as before. |
| 15 | `NotifyIconSettings` live watcher | `plugins/topbar/src/tray/order.rs` | Promoting an icon in Windows Settings shows in topbar without restart. |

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
