<p align="center"><img src="assets/logo.svg" alt="WinRust" width="140"></p>

<h1 align="center">WinRust <span align="center"><sub>(rock-you fork)</sub></span></h1>

<p align="center"><b>Your Windows, minus the bloat — and the crashes.</b><br>The taskbar, File Explorer, file search and Task Manager rebuilt in Rust, plus screen recording, a searchable clipboard, crash-proof shells and search that also reads exFAT drives.</p>

<p align="center">
  <a href="https://github.com/rock-you/WinRust/releases/latest"><img src="https://img.shields.io/github/v/release/rock-you/WinRust?style=for-the-badge&logo=github&label=release&color=B7410E" alt="Latest release"></a>
  <a href="https://github.com/rock-you/WinRust/actions/workflows/build.yml"><img src="https://img.shields.io/github/actions/workflow/status/rock-you/WinRust/build.yml?branch=main&style=for-the-badge&logo=githubactions&logoColor=white&label=build" alt="Build"></a>
  <a href="https://github.com/Lemxy/WinRust"><img src="https://img.shields.io/badge/upstream-Lemxy%2FWinRust-5865F2?style=for-the-badge&logo=github" alt="Upstream"></a>
</p>
<p align="center">
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-0078D4?style=flat-square" alt="Windows 10 | 11 x64">
  <img src="https://img.shields.io/badge/made%20with-Rust-B7410E?style=flat-square&logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/no-.NET%20%C2%B7%20Electron-6E5494?style=flat-square" alt="No .NET, no Electron">
  <img src="https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-555?style=flat-square" alt="License">
</p>

<p align="center">
  <a href="https://github.com/rock-you/WinRust/releases/latest"><b>⬇ Download WinRust.exe</b></a> ·
  <a href="#install">Install</a> ·
  <a href="#what-gets-installed">What's inside</a> ·
  <a href="#recording-reliability-and-accessibility">Fork additions</a> ·
  <a href="#benchmark">Benchmark</a>
</p>

<p align="center">English | <a href="README.ru.md">Русский</a> | <a href="README.uk.md">Українська</a> | <a href="README.ja.md">日本語</a> | <a href="README.pt-BR.md">Português (Brasil)</a> | <a href="README.zh.md">简体中文</a> | <a href="README.zh-TW.md">繁體中文（台灣）</a> | <a href="README.ko.md">한국어</a> | <a href="README.es.md">Español</a> | <a href="README.fr.md">Français</a> | <a href="README.tr.md">Türkçe</a> | <a href="README.de.md">Deutsch</a></p>

> **This is rock-you's fork of [Lemxy/WinRust](https://github.com/Lemxy/WinRust)** — the upstream base is credited and linked everywhere below; this README describes what the fork ships now, merged with upstream through v0.9.0 (the upstream features this fork has not wired yet are listed in ROADMAP.md). See [ROADMAP.md](ROADMAP.md) for every change and how far it was verified.

![The WinRust bar with its settings menu, Ruby theme](docs/screenshots/taskbar.webp)

> [!WARNING]
> **Read this first.** WinRust turns off Windows Search, hides the taskbar and can turn off Explorer as the shell. The exe is not code-signed, so SmartScreen will warn you. The installer tries to create a restore point first (Windows makes one only with System Protection on, at most once in 24 hours), so try it on a spare machine or a VM first.
>
> **Download only from [GitHub Releases](https://github.com/rock-you/WinRust/releases).** WinRust has no website: `winrust.com` is not ours.

## Why WinRust

<table>
<tr>
<td width="33%" valign="top">⚡ <b>Fast</b><br>A folder window opens in 60 ms instead of 420 ms, a search over the whole C: drive takes 45 ms — and the search also reads <b>exFAT/FAT32 drives</b> and file contents (<code>content:</code>) (<a href="#benchmark">measurements</a>).</td>
<td width="33%" valign="top">🪶 <b>Light</b><br>The whole shell takes 46 MB of memory, explorer.exe took 366 MB.</td>
<td width="33%" valign="top">🦀 <b>Native</b><br>Small Win32 programs: no .NET, no Electron.</td>
</tr>
<tr>
<td width="33%" valign="top">↩️ <b>Reversible</b><br>Every value is saved before it is changed and put back on uninstall. One button removes everything.</td>
<td width="33%" valign="top">🛡️ <b>Survivable</b><br>Every window procedure of the shell runs under a panic net: a bug repaints instead of killing the session, and the crash lands in <code>crash.log</code> with a symbolized stack and a minidump.</td>
<td width="33%" valign="top">🎨 <b>Yours</b><br>Eight styles (Ruby, Terminal, Floating dock, Windows 98 and more), any colour, the bar on any edge, 15 languages.</td>
</tr>
</table>

## See it

| Run (Win+R) | File manager |
|---|---|
| ![Run box with recent commands](docs/screenshots/run.webp) | ![rust-explorer, Ruby theme](docs/screenshots/explorer.webp) |

**Task Manager** (Russian UI)

![Task Manager](docs/screenshots/task-manager.webp)

## Install

1. Download `WinRust.exe` from the [latest release](https://github.com/rock-you/WinRust/releases/latest) (Windows 10/11, x64).
2. Run it as administrator.
3. The window is a small desktop: every window on it, and the taskbar, is a component. Click the ones you want and press **Install**. On a system without WinRust, disk analysis, the photo viewer and Settings are already picked: they replace and remove nothing in Windows. Click an installed component to remove it. Before anything in Windows is replaced or removed, the installer says what will change and asks. Components are installed in the right order; one that fails or is skipped does not stop the others, and each window shows its own result at the end.

**Try first:** with nothing installed, the window has **Try for 15 minutes without installing**: the bar, Start and quick settings run from a temporary folder, then close and the Windows taskbar comes back. Nothing is installed.


**Safe Mode** installs WinRust Settings, WinRust Disk and Photo Viewer while leaving Windows Search, Task Manager and Explorer alone. When all three tools are installed, it updates only those tools. It leaves existing WinRust components installed, including any replacements you chose earlier. Use **Custom** if you want to remove an existing replacement.

Windows Search is optional: on a stripped Windows (for example a debloated LTSC image without the Windows Search service) that step is skipped with a warning instead of failing the install.

If UAC asks for **another administrator's** password, the per-user settings (startup entries, scheduled tasks, PowerShell profile, search permissions) still go to the user who is signed in, not to the administrator you typed. If the installer cannot tell who that is, it stops before changing anything.

**Updates in this fork are manual.** Download the new `WinRust.exe` from the [releases page](https://github.com/rock-you/WinRust/releases), run it as administrator and press **Update…** on the first page (it is shown when at least one installed component differs from the installer): the components that differ are ticked, untick what should stay as it is and press **Update**. Your settings and the saved original Windows values stay. The fork ships **without the auto-updater task** on purpose — no download runs on its own.

The installer is in English. Its corner holds a language drop-down — English, Русский, 日本語, Português (Brasil), 简体中文, Čeština, Español, Deutsch, Français, Türkçe, 繁體中文（台灣）, 한국어, Українська, العربية, Polski (a text without a translation shows in English); the same list sits behind the gear on the bar (**Bar settings → Language**), and rust-settings has it on its Personalization page (**Interface language**). The choice is stored in `%ProgramData%\WinRust\lang.txt` (`en`, `ru`, `ja`, `pt`, `zh`, `cs`, `es`, `de`, `fr`, `tr`, `zh-TW`, `ko`, `uk`, `ar`, `pl`); every running WinRust program switches within a second, no restart needed (a window that builds some texts when it opens, such as menus or column headers, shows those in the new language the next time it opens).

## Antivirus warnings

Some antivirus programs (Kaspersky, ESET, a few engines on VirusTotal) flag `WinRust.exe` or delete one of the programs it unpacks. These are heuristic guesses, not a known malware signature. WinRust looks suspicious to them because:

- the exe is not code-signed yet;
- it carries its programs inside one file and unpacks them while installing;
- it does what a shell replacement has to do: starts its programs at sign-in through scheduled tasks, listens for Win-key shortcuts, stops Explorer and Windows Search.

To check what you downloaded:

- `Get-FileHash WinRust.exe` must match the hash in the same release's `manifest.txt` (signed with the project's key);
- all the source is in this repository, and CI builds and tests every push.

If the installer says a file was removed, your antivirus took it: restore it from quarantine, and please report it to the vendor as a false positive (most have a web form for that).

## Remove

- **Remove WinRust** on the installer's first page undoes everything: Windows Search, the taskbar, Explorer and the services come back.
- Without the installer (for example, antivirus deleted it): **Settings → Apps → Installed apps → WinRust → Uninstall** does the same as Remove WinRust.
- One plugin at a time: `plugin-launcher uninstall <plugin>` (see [Command line](#command-line)).
- When everything is removed, caches and logs go too, and WinRust asks whether to delete your settings (`--settings` on the command line). Mods, unsaved Notepad text and registry backups always stay.
- **If the screen is left without a taskbar or desktop:** press Ctrl+Alt+Del → Task Manager → Run new task → `explorer.exe`, then run the installer and press Remove WinRust.

On uninstall, `rust-explorer` restores the service startup values and the svchost grouping threshold saved before installation. Services whose startup settings were changed also return to the running or stopped state recorded before the change. Older installs can only restore the values they saved.

## What gets installed

| Plugin | What you get | What it changes in Windows |
|---|---|---|
| **rust-search** Pages past the first 100 matches of a drive; Win+R runs commands by installed app name, with the Store app's icon on the Run row. | File search over all NTFS drives, Alt+Space. With topbar, Win+R opens its Run mode: history, folder completion (Tab), Ctrl+Shift+Enter runs as administrator. Win+S opens the search too. Instant rows above the files: a calculator (`2+2*2`, Enter copies), Windows tools and settings by name, `kill <name>` ends a program, the commands of your mods. The **mod store** is pinned at the top of Start (or type `mods`): community mods in the WinRust mod language (hotkeys, search commands, timers, reactions to windows / battery / clipboard, widgets on the bar, text expansions; sandboxed, with permissions shown before installing), marked **✓ Checked by a moderator** when reviewed and signed ([make your own](mods/README.md)). **Fork additions:** exFAT/FAT32 drives are searched too (a bounded directory walk; fixed ones get a background service), `content:` searches inside text, OOXML and PDF files, Pinyin initials match CJK names, and paths in `%APPDATA%\WinRust\search-exclude.txt` (`D:\Builds`, `W:` or `node_modules`, one per line) stay out of the results | Disables the Windows Search service, blocks SearchHost.exe, hides the taskbar search box |
| **rtaskmgr-win32** | Task Manager (Ctrl+Shift+Esc opens it). **Fork additions:** a **Handles** page (kernel object types per process), a **Modules** page with per-module signature marks (local WinVerifyTrust, filled in the background), a GPU line on the Overview row (per-process engine time, the Task Manager way), a **Connections & ports** page right after Details (protocol, local/remote address, owning process, disconnect), a process **tree view**, PerMonitorV2 rendering (crisp on mixed-scale desks), and `--diag-selftest` that checks its own data paths headless. | `taskmgr.exe` is redirected to it (the system file is untouched). Also installs the **rs-du** disk cleaner. The **Speed** page has opt-in, reversible switches: Game / Work profiles (stop background services, close launchers or sync apps, start them again; while Game is on, background programs that keep a CPU core busy get efficiency mode), clear the memory standby cache (now, or automatically while topbar runs), block the Windows Start menu, widgets and Phone Link processes, one weekly `winget upgrade` instead of third-party updaters, Defender exclusions for build caches and game libraries, faster NTFS (no last-access times, no 8.3 names), an ad-blocking hosts file, less background work (Store apps kept out of the background, no peer-to-peer update sharing, no startup delay), and turning off virtualization-based security / memory integrity (faster games, weaker kernel protection; asks first). **Startup** also lists logon/boot tasks and third-party auto-start services, with how much each slowed the last boots (Windows' own boot log). **What's slow** shows driver time (DPC/interrupts), hung windows, slow disk and boot times. Uninstall turns all of it back |
| **topbar** | A Windows 11-style bar: windows, clock, volume, menus Pop-up notifications without Explorer; Search, Task View and the gear can be hidden; a wide search field, text size and a touch keyboard button. New options: the app row centered; each bar showing only its monitor's windows; previews on click for several windows; PrtSc capturing a region; no Alt+Tab hover or store banner. A click on a notification shows its full text, and the network list has a VPN button. **Fork additions:** **screen recording** from the bar (Ctrl+Alt+R toggles start/stop, a red dot by the clock; MP4/GIF, whole screen / one monitor / one window — see [Recording](#recording-reliability-and-diagnostics)); a **persistent searchable clipboard** (Alt+V: text, images, files, colors; OCR, pinyin, merge paste); a **Win+. emoji picker**; **virtual-desktop-aware window lists** (a window on another desktop drops off the bar); **wake handling** (after a Modern-Standby sleep the bar re-places itself and the clock is right); the notification block under the calendar shows 6 rows. | Hides the stock taskbar. Also installs **reshell** (hotkeys: Win+Ctrl+1/2/3 and Win+\` switch desktops (Win+1..9 open the bar's app buttons), Win+D shows the desktop, Win+I opens Settings, Win+E the file manager; brings the taskbar back if the bar dies), **rs-du**, and a block in your PowerShell profile (`zoxide`, `grep`=rg, `ll`=eza, `cat`=bat; does nothing if they are missing). The gear (or **Bar settings** in the bar's right-click menu) opens a settings window with sections on the left: Theme and colors (the style, any colour of the bar and the WinRust windows, the bar's opacity), Saved looks (save your own looks and switch between them), Position and size (bottom / top / left / right edge, auto-hide, bar, icon and text size), Buttons on the bar (centered or at the left end like Windows 10, Start in the far left corner, which buttons show), Windows and notifications (snapping, tiling, a bar on every monitor, Alt+Tab), Language and Reset; changes apply at once, the keyboard works too (arrows, Enter, Tab, Esc). App buttons are reordered by dragging Also: Start groups apps by their Start menu folder (pinned apps stay on top, the rest stay listed); with the wide search field on, you type right in it and the results open over it; built-in CPU and memory widgets; each extra monitor's bar can show its own tray icons; a middle click while dragging a window sends it to the next monitor. |
| **rust-explorer** Thumbnails for the files on the desktop; Explorer's pinned Quick access is imported on first run. | A file manager with tabs, and the desktop Recycle Bin, WSL and OneDrive in the left pane; Open in Terminal / VS Code; optionally all folders in one window; files copy to and from phones. | Folders and drives open in it; **Explorer stops being the shell** (comes back by itself if topbar fails). On fresh installs, adjusts the startup settings of InventorySvc and DoSvc, and the svchost grouping threshold, when their values can be backed up. Its own copier (several files at once on SSDs, unbuffered for big files, progress in the status line) and right-click **Compress to ZIP** (all cores) / **Extract here** (ZIP and 7z), our own ZIP engine; a `.zip` opens like a folder (browse, copy out, open files from it). "Show in folder" from other programs selects the file (for the common folders: Downloads, Documents, Desktop, Pictures, Music, Videos and pinned ones, also when no window is open); the mouse back / forward buttons work; right click the desktop to hide or scale its icons and text, or for Display settings and Personalize; the desktop and folder menus also open cmd or PowerShell as administrator in that folder; phones and cameras show up under Portable devices (browse, open files). Requires topbar |
| **rust-explorer-app** | Only the rust-explorer file manager, next to the regular Windows taskbar ("WinRust Explorer" in Start); topbar is not needed. In Custom under Extras | Nothing, apart from the file and a shortcut |
| **wiztree** | A disk-usage map ("WinRust Disk" in Start) | Nothing, apart from the file and a shortcut |
| **photoview** | A fast photo viewer | Adds it to "Open with" (it does not become the default) |
| **wintools** | Own Notepad, Calculator, Registry Editor, Event Viewer, Device Manager, Disk Management, media player and notification popups. Disk Management formats, resizes, creates and deletes only non-system volumes; notifications show only its own | Follow the chosen WinRust style. Replaces Notepad, Calculator, regedit, Event Viewer, Device Manager, Disk Management and Windows Media Player through IFEO; uninstall brings them back |
| **rust-settings** A Default apps page for the WinRust handlers; the disk model and SSD or HDD in Storage. | Settings in Rust: display (resolution, refresh rate), sound (volume), power plan and drive space, per-app volume and device choice, night light, display arrangement by dragging, network adapters, Wi-Fi on every adapter (password or 802.1X), VPN and proxy, mobile hotspot (name, password), Bluetooth, apps, Windows Update, disk cleanup, theme, about The **Right-click menu** page turns off what programs add to that menu (reversible, takes effect after the file manager restarts). Bluetooth file transfer, data received and sent per adapter, and programs with size and install date. | Nothing, apart from the file and a shortcut. Win+I and the bar menus open this window instead of Windows Settings (only a few rare pages still open the system ones) |
| **rs-butler** | The AI butler: a resident watcher that tells you early (a toast) when a drive is filling up, memory or the CPU is high, traffic is above this hour's usual, a disk or a driver reports errors, a WinRust program crashes, a process leaks or runs away, a boot takes much longer than usual; keeps a ledger and a daily review; cleans the user's %TEMP% when a drive runs low; asks a local model (llama-server, OpenAI-compatible; the `"butler"` section of `config.json`) what it thinks. Your own tasks in `%LOCALAPPDATA%\WinRust\butler\rules.txt` (`every 6h clean`, `at "09:00" review`, `on disk_low clean safe C:`). | The file, and a logon task (`rs-butler`, not elevated). Never elevated: rs-du only when it is. The model's proposals are written down, never run. |
| **debloat** | Off: telemetry, diagnostics, Copilot, Recall, Start ads, Edge in the background | Services and registry policies; old values are saved and restored on uninstall. **Command line only:** `install debloat --yes` |
| **purge** | Removes the bundled junk like Tiny11 does: Clipchamp, News, Weather, Xbox overlays, Teams, Cortana, Widgets, Skype and more, plus telemetry tasks | **IRREVERSIBLE, no undo.** Apps are removed for all users and from the image; the Store, Settings, Start and runtimes stay. Run `purge.exe` first: it only lists. **Command line only:** `install purge --yes` (OneDrive and Edge: `purge.exe --apply --onedrive --edge`) |

On the WinRust desktop, right-click empty space and enable **Use WinRust theme for icon menus** to match the top level of icon context menus to the active look. This is off by default and takes effect the next time you open a menu. Shell commands and extension submenus keep their native behavior; extensions that draw their own items still draw them.

Every change is reversible: uninstall puts back the values that were there before.

## Productivity Suite (v0.9.0)

Built directly into the native WinRust shell processes (with zero extra background residents and an on-demand **Productivity Center** at `rust-settings --productivity`):

- **Persistent Clipboard & Quick Pin**: SQLite-free binary store (`WRST` + CRC32, optional DPAPI encryption), rich formats (text, PNG, RTF, HTML, files, `#HEX` color swatches), privacy filters for password managers, `Alt+V` search popup, `Alt+1..9` instant paste, merge paste, and `F3` floating pin card.
- **Screenshot, Markup, Pin & OCR (`rust-capture`)**: On-demand region/window capture (`F1` / `Shift+F1`), annotations (rect, ellipse, arrow, pen, highlighter, mosaic, text, step numbers), floating zoomable `F3` pin windows, offline WinRT OCR, scroll stitching, and opt-in LLM translation.
- **Search & Preview Upgrades**: `rust-search` 3-tier memory (`fast`/`balanced`/`sleep`), Pinyin initials matching, browser bookmarks (`bm:`) & workspace search (`ws:`), SIMD text search (`content:`), read-only JSON-RPC MCP server (`--mcp`), Rhai Text Expander (`;sig`), and `photoview --quicklook` (`Space` in `rs-launcher`, `rust-explorer`, or Windows Explorer/Desktop).
- **Window & File Utilities**: Searchable `Alt+Tab` (type-to-filter, Pinyin, `1-9` jump, `W` close, `Ctrl+Tab` virtual desktop scope), `Alt+` ` same-app switcher, custom `SnapZones` (`Shift+Drag`, `Ctrl` multi-zone merge, `Win+Alt+0..9`), **Workspaces** capture/restore & `.lnk` shortcuts, Always-on-Top (`Ctrl+Win+T`), Focus Border (`Win11`), `Ctrl+Win+Wheel` opacity, File Locksmith (`rtaskmgr --unlock` + HKCU context menu), and `#32770` Dialog Jump Assistant (`Ctrl+G`).
- **Global Input & Backup**: Remote-desktop passthrough guard & double-Right-Ctrl / `Ctrl+Alt+Backspace` unstick, opt-in Mouse Gestures & Keyboard Remapper (`0 hooks` when disabled), PBKDF2 + AES-256-GCM `.wrbak` cloud sync backup, and secret-redacted `.zip` diagnostics.

## Recording, reliability and accessibility (the fork's additions)

- **Screen recording** (`rust-capture --record [seconds]`): the whole virtual screen, one monitor (`--monitor primary` or a 1-based index) or one window (`--window <title part>`, following it across moves and resizes), 30 fps H.264 into MP4 — or a 10 fps GIF with `--out file.gif`. Ctrl+Alt+R on the bar toggles start/stop with a red dot by the clock; a stop still finalizes a playable file; a Modern-Standby sleep resyncs the frame schedule instead of encoding the gap; frames that pass the encoder's 4K ceiling are scaled to fit. `--record-selftest [gif|stop|monitor|window]` proves every path headless.
- **Crash-proof shells**: every window procedure of topbar, rust-explorer, rs-shell, reshell and rs-launcher runs under a panic net — a bug repaints the window instead of killing the session. Every binary writes `crash.log` (with the still-open borrows that name re-entrancy conflicts), a symbolized `backtrace.log` and a minidump to `%LOCALAPPDATA%\WinRust\crash`; the installer registers the same folder as Windows' WER LocalDumps. All named pipes serve their answers with a SYSTEM+admins+you DACL ([SECURITY.md](SECURITY.md)).
- **UI Automation**: the bar's buttons and flyout panels, the search card, the emoji picker, the clipboard panel and the task manager's sidebar are named, hit-testable, invokable UIA trees — Narrator walks them, and an Invoke runs the same click a mouse would.
- **Selftests**: `plugin-launcher selftest [capture|taskmgr]` runs every exe selftest in one table (exit 0 when none failed); `scripts\bench-bg.ps1` samples the resident processes' idle CPU, working set and handles before and after a change.

## Styles

The gear at the left end of the bar opens **Bar settings**; a style picked on its **Theme** page applies at once to the bar, the file manager (rust-explorer) and the search window (Alt+Space):

| Style | Look |
|---|---|
| **Normal** | Windows 11 blue, the bar at the bottom |
| **Terminal** | Green on black, Consolas, square corners |
| **Floating dock** | A pill-shaped bar in the middle; maximized windows get the whole screen, the dock slides away over them and comes back at the bottom edge |
| **Tiling** | A thin bar at the top, amber accent, rounded like Normal; "Tile the windows" puts the open windows side by side |
| **White road** | Light ivory with gold: faint low-poly triangles, some traced in gold, behind the bar, its panels and rust-settings |
| **Ruby** | Deep garnet with a bright ruby accent: a smooth top-to-bottom gradient with a soft gloss, behind the bar and its panels |
| **Windows 98** (BETA) | Classic grey with a navy accent, square corners, Tahoma. 3D bevels on the bar and Explorer |
| **Windows 7** (BETA) | Aero-like glass blue with white text |

The settings window also sets the bar position (bottom, top, left or right: a side bar shows icons only and the panels open next to it), icon size, and auto-hide. Ctrl+Alt+T tiles the open windows.

To change looks with Windows, open **Saved looks → Follow Windows** and choose a saved look for both **Light** and **Dark**. WinRust uses the Windows **app** mode, including when Windows uses different app and system modes. **Use the fixed look** restores your previous manual settings. Picking a theme or applying a look directly also exits automatic switching.

The optional `%ProgramData%\WinRust\windows-looks.txt` contains `light=<saved look name>` and `dark=<saved look name>`, one per line. An incomplete pair or a deleted look leaves the fixed appearance in use. Switching Windows modes does not write the saved looks or the manual appearance files.


The choice is stored in `%ProgramData%\WinRust\style.txt`.

For a teal floating dock, append the two lines from [Mist Teal](assets/themes/mist-teal.txt) to `%ProgramData%\WinRust\themes.txt` (a UTF-8 text file). Open **Bar settings → Saved looks** and pick **Mist Teal Light** or **Mist Teal Dark**.

[Resource colors](assets/themes/resource-colors.txt) adds ten more the same way: **Resource Blue**, **Purple**, **Green**, **Amber** and **Red**, each in Light and Dark. There is one color for each resource of a PC: CPU, memory, disk, network and GPU. They color the bar, the file manager, search and tools such as Notepad and Calculator; the Task Manager keeps its own colors. For a look of your own, copy a line and change its name and the `RRGGBB` values.

Turn on **Transparent preview background** in the bar settings (transparency section) to make the edges of Alt+Tab and taskbar window previews translucent. Window cards, titles and live thumbnails stay solid. This option is off by default and independent of **Bar opacity**.

## Benchmark

One-off measurements on one machine (Windows 11 IoT Enterprise 10.0.26300, RTX 4060 Laptop, NTFS). Treat them as orders of magnitude, not lab numbers.

| What | Windows | WinRust | Difference |
|---|---|---|---|
| File search (rust-search over all of C: vs `dir /s` over one folder) | 8,340 ms | 45 ms | **185×** · 99.5% faster |
| Same vs `Get-ChildItem -Recurse` | 16,200 – 28,600 ms | 45 ms | **360–636×** · 99.7–99.8% faster |
| Open a folder window (rust-explorer, median of 5 runs) | 420 ms | 60 ms | **7×** · 86% faster |
| Shell memory (topbar + rust-explorer + rs-shell + reshell vs explorer.exe) | 366 MB | 46 MB | **8×** · 87% less |
| Same, plus the search index (53 MB) | 366 MB | 99 MB | **3.7×** · 73% less |
| File manager binary size (now with ZIP and 7z inside) | 3,280 KB | 1,284 KB | **2.6×** · 61% smaller |
| Task manager binary size | 5,791 KB | 1,186 KB | **4.9×** · 80% smaller |
| Idle CPU of the bar (topbar after optimization, % of one core) | 0.00–0.10% (explorer) | 0.05–0.10% | on par with Explorer |
| Copy 5,000 small files, ~160 MB (rust-explorer: IFileOperation, Explorer's engine, vs its own copier) | 16.3 s | 2.3 s | **7×** · 86% faster |
| Copy one 1 GB file (same) | 0.58 s | 0.60 s | equal |
| Pack the same 5,000 files into ZIP (`Compress-Archive` vs rust-explorer's Compress to ZIP) | 48.4 s | 0.75 s | **64×** · 98% faster |

In short: **61–99% faster or smaller in the size/speed tests, equal on idle CPU and on copying one big file.** Caveats: rs searches a ready-made MFT index (it pays 53 MB of memory for that), while `dir` and PowerShell walk the disk from scratch; explorer.exe was still running with its windows during the test, so the memory gain is slightly overstated; Windows Search and the stock Task Manager were not compared. The copy and ZIP runs (`cargo test -p rust-explorer --release bench -- --ignored`) were single runs on data that was just written, so both sides read from the memory cache; our ZIP was slightly bigger (0.9 MB vs 0.7 MB) because each file is compressed on its own core.

### Background load

The programs that stay running, before and after the event-driven rework of v0.5.7, on the same machine: CPU time used over 60 s of an idle desktop (the process's `TotalProcessorTime`), private memory and open handles. "Before" is the build that was installed just before the rework.

| Program | Idle CPU before | Idle CPU after | Private memory before | after | Handles before | after |
|---|---|---|---|---|---|---|
| topbar | 6.3 ms/s (0.63% of a core) | 0.5 ms/s (0.05%) | 9.2 MB | 7.7 MB | 459 | 426 |
| rs-launcher (Alt+Space, hidden) | 6.3 ms/s (0.63%) | 0 | 12.7 MB | 1.4 MB | 800 | 110 |
| rs-shell | 2.1 ms/s (0.21%) | 0 | 1.2 MB | 1.3 MB | 95 | 102 |
| rs (search index service) | 0 | 0.26 ms/s | 59.6 MB | 56.7 MB | 70 | 70 |

What changed: the bar follows window events instead of listing every window twice a second, and draws its background once instead of on every frame; rs-launcher no longer refreshes the whole process list every 2 s; rs-shell stopped starting reg.exe and taking process snapshots. The idle-CPU row of the table above was measured another way, before this work.

## Community

- **This fork**: personal-use, built and deployed on one machine; every change is recorded in [ROADMAP.md](ROADMAP.md) with its verification level (tests / built / ran / live), and [SECURITY.md](SECURITY.md) documents the IPC trust model. Issues on [rock-you/WinRust](https://github.com/rock-you/WinRust/issues) are read, but fixes land on the fork's schedule, not upstream's.
- **The base project**: WinRust is [Lemxy/WinRust](https://github.com/Lemxy/WinRust) — its [Discord](https://discord.gg/5H4r7kBsxP), its [issue tracker](https://github.com/Lemxy/WinRust/issues/new) and its [CONTRIBUTING.md](CONTRIBUTING.md) are the place for anything that belongs in upstream (this fork deliberately keeps its own additions out of upstream PRs).
- **Translations** live in the code: the `t!` / `tf!` macros in `common/`. A new language means adding it there and to every text.

---

## For developers

### Layout
```
src/            the installer (plugin-launcher.exe)
  main.rs         the plugin table PLUGINS: name, texts, install/uninstall pair, icon
  install/        what each plugin changes and how it is undone (one file per plugin)
  cli.rs, ui.rs   the command line and the window; both call the same install functions
common/         winrust-common: language switch (t!/tf!: 15 languages), UI styles and palettes, reg.exe output parser, NTFS MFT reader
plugins/        sources of every plugin, each its own crate
ReShell/        reshell (desktop hotkeys, topbar safety net), ships with topbar
payload.txt     the exes embedded into the installer, and where the build puts them
payload/        those exes once built (not in git)
scripts/        build, update, release
```
Everything is one cargo workspace (one `Cargo.lock`, every exe in `target\release`). `plugins/rust-search` and `plugins/chrome-rs` build separately because they need `panic = "unwind"` (see `Cargo.toml`).

### Adding a language
`t!("русский", "english", ja: "日本語", pt: "português", zh: "中文", ko: "한국어", uk: "українська")` and `tf!(…)` return each text in the current language. Russian and English are required; the others are optional (`ja:`, `pt:`, `zh:`, `cs:`, `es:`, `de:`, `fr:`, `tr:`, `tw:`, `ko:`, `uk:`, `ar:`, `pl:`) and show the English text when missing. The languages are the `Lang` enum in `common/src/lib.rs`.

### Build
Needs Windows x64, Rust stable (1.88+) with the MSVC toolchain.
```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-all.ps1
```
Result: `target\release\plugin-launcher.exe`, with every plugin inside. Close a running installer first. Tests: `cargo test --workspace` (and `cargo test` in `plugins\rust-search`). CI runs the same on every push (`.github/workflows/build.yml`).

| Script | What it does |
|---|---|
| `build-all.ps1` | everything: plugins → `payload\` → installer |
| `build-plugins.ps1` | plugins only → `payload\` (no installer rebuild) |
| `update-plugin.ps1 <plugin>` | rebuild and reinstall one installed plugin without rebuilding the installer (asks for admin via UAC) |
| `user-mode.ps1`, `dev-update.ps1` | developer mode: run topbar, rust-explorer, rs-shell and reshell from `%LOCALAPPDATA%` on top of Explorer, swap them without admin |
| `check.ps1` | clippy and tests of all three projects; notes for coding agents are in [AGENTS.md](AGENTS.md) |
| `bench.ps1` | the search and Task Manager benchmark |
| `publish.ps1`, `release.ps1` | commit and push; GitHub release with `WinRust.exe` |

### Command line
From a terminal **with administrator rights**:
```
plugin-launcher list
plugin-launcher install <plugin>... --yes (one or more names, or `all` for the default components; without --yes it only prints warnings)
plugin-launcher install <plugin>...|all --dry-run --json
plugin-launcher update <plugin>|all        (reinstall from payload\ next to the exe)
plugin-launcher uninstall <plugin>
plugin-launcher rollback --yes [--settings] (remove everything)
plugin-launcher try [minutes]            (the bar for 15 min from a temporary folder, then everything as it was)
plugin-launcher selftest [capture|taskmgr|...]  (runs every exe selftest — one table, exit 0 when none failed)
```

Before installing, run `plugin-launcher install rust-explorer topbar --dry-run --json`. It prints one JSON object to stdout with a `components` array. Each entry has a one-based `order`, a `name` and a `warning`. For example, `topbar` is listed before `rust-explorer` even if you name it second. This is the order in which `install` considers the selected components. An actual install skips components that are already installed. The preview leaves settings and files alone, including the installer language. Use both flags without `--yes` or `--lang`.

To include `rust-explorer` in a fresh bulk install, run `plugin-launcher install all rust-explorer --yes`. If `topbar` is already installed, you can install `rust-explorer` on its own.
Several plugins in one command are installed in the table's order (topbar before rust-explorer); one that fails does not stop the rest. Exit codes: 0 success, 1 error (at least one plugin failed), 2 bad arguments or no `--yes`. With no arguments the window opens. Install log: `%ProgramData%\plugin-launcher\install.log`.

### Native desktop compatibility

For wallpaper engines and desktop organisers that need Windows Explorer's desktop,
the overlay supports an opt-in [native desktop mode](docs/native-desktop.md).
It keeps the WinRust taskbar and tools while Windows owns desktop icons and menus.

### Adding a plugin
1. A crate in `plugins/<name>`, added to `members` in the root `Cargo.toml`.
2. A line in `payload.txt`.
3. `src/install/<name>.rs` with an install/uninstall pair (and a `mod` line in `src/install/mod.rs`). Save the original values before changing anything, so uninstall can put them back.
4. An entry in `PLUGINS` (`src/main.rs`). The window, its height and the command line pick it up on their own.

## WinRust Store

WinRust keeps no project data: each project ships its own `winrust.toml`, media and downloads, and WinRust keeps only an index of approved projects and file hashes. Approvals are pinned to a commit plus a SHA-256 hash (including images). Install happens per user, never as admin. See `docs/store.md` for the full spec and `docs/examples/winrust.toml` for a sample manifest.

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.

---

<p align="center">
  <img src="assets/logo.svg" alt="" width="42"><br>
  <sub>Made with Rust · <a href="https://discord.gg/5H4r7kBsxP">Discord</a> · <a href="https://github.com/Lemxy/WinRust/issues/new">Report a bug</a> · Star the repo if WinRust helps you</sub>
</p>
