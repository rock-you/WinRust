# topbar

The taskbar replacement. `main.rs` holds types, shared state, the window procedure and `main`; `fly.rs` is the flyouts (Start, Wi-Fi, volume, calendar). Do not start the bar to try a change unless asked: it hides the Windows taskbar. Test with `scripts\check.ps1 -p topbar`.

| File under `src/` | What |
|---|---|
| `activate.rs` | bringing a window to the front, opening and closing apps. |
| `alt_order.rs` | Alt+Tab order for the switcher |
| `anim.rs` | easing, hover and press animation, the bar sliding in and out. |
| `app_icon.rs` | The app-icon size rule, kept free of Windows calls so it can be tested on any host. |
| `appmenu.rs` | the right click menu of a button and moving the bar between monitors. |
| `apps.rs` | programs, shortcuts, package ids and their icons. |
| `buttons.rs` | the window list, the buttons, their order, layout and hit testing. |
| `clip.rs` | Win+Shift+S: interactive snip overlay (Region/Window/Full), inline annotations (Pen/Box/Arrow/Blur), Pin, Edit, Save, Copy. Win+Shift+R opens it on Video: the selection is recorded by `rec.rs`. `topbar --clip [video]` opens it without a bar. |
| `clip/ui.rs` | Pure layout, hit-testing, and geometry for the snip overlay (host-tested). |
| `clock.rs` | clock texts, their settings, and the Discord badge. |
| `discord.rs` | Discord's unread count, read from its window title ("(3) Discord \| Friends"). Under Explorer the app's own ove |
| `emoji.rs` | Win+. / Win+; without Explorer (#581): borderless Windows 11 Fluent emoji & symbol picker. Captures the foregr |
| `emoji_data.rs` | Generated from Unicode emoji-test.txt (fully-qualified, base emojis). |
| `events.rs` | window events and the keyboard hook helpers. |
| `file_manager.rs` | The old File Explorer shortcut and the default Rust shortcut are aliases only while Rust Explorer handles fold |
| `fit.rs` | how long the bar must be to fit its buttons (pure, tested) |
| `fly.rs` | Own flyouts instead of the stock Windows ones: Start (search + all apps + power), Wi-Fi, volume, battery (+ br |
| `fly/appicons.rs` | loading icons of the Start list in the background. |
| `fly/calendar.rs` | the month grid and reminders. |
| `fly/draw.rs` | drawing the flyouts. |
| `fly/fly_tests.rs` | flyout unit tests extracted from `fly.rs`. |
| `fly/geom.rs` | flyout geometry and hit-testing extracted from `fly.rs`. |
| `fly/menus.rs` | context menus and the output device list. |
| `fly/paint.rs` | flyout GDI painting helpers extracted from `fly.rs`. |
| `fly/radio.rs` | Wi-Fi networks, the radio and brightness. |
| `fly/start.rs` | Start: the app list, groups, search scoring and pins. |
| `fly/start_pins_ui.rs` | Start pinned-page layout, drag-and-drop, open group overlay, and inline group rename. |
| `fly/tiles.rs` | the quick settings tiles, sliders and the media card. |
| `fly/wndproc.rs` | flyout window procedure extracted from `fly.rs`. |
| `fullscreen.rs` | getting out of the way of full screen windows. |
| `gesture.rs` | three-finger touchpad swipes: which gesture a stream of contacts is, and whether Windows' setting leaves it to the bar (pure, tested). |
| `geometry.rs` | where the bar and its parts go: sides, floating mode, DPI scaling and widths. |
| `grouping.rs` | Which taskbar buttons windows share. One button per app, but a generic host process (Store apps in Application |
| `hist.rs` | Win+V without Explorer (#171): the bar listens to the clipboard and keeps the last texts copied; Win+V lists t |
| `icon_contrast.rs` | readable variants of tray and app icons |
| `island.rs` | the Dynamic Island, a pill (or a notch hanging from the top edge) in the middle of the top of the primary scre |
| `lang.rs` | the keyboard layout button |
| `launch.rs` | starting our other programs and media keys. |
| `link.rs` | Which network icon the bar shows: the connection in use, not just any adapter that happens to be connected. Pu |
| `notif.rs` | The notifications under the calendar (#126): Windows keeps them, UserNotificationListener reads and dismisses |
| `options.rs` | the settings files and use counters. |
| `paint.rs` | drawing the bar. |
| `pinmatch.rs` | Which pin a window belongs to: the rule that puts a window on a pinned button, kept apart from the Win32 code |
| `pins.rs` | pinned apps: load, pin, unpin, drop a file on the bar. |
| `placement.rs` | the work area and how windows fit around the bar. |
| `popups.rs` | the small flyout popup and the hover tooltips. |
| `power.rs` | the power button, its menus and the keys in front of the pins. |
| `preview_material.rs` | Per-pixel background for the two window preview popups. A normal DWM window, rather than a layered window, kee |
| `quick.rs` | the quick settings states and switches |
| `rec.rs` | screen recording: the session, its frame and the small window with the time and Stop. Recording tests need an unlocked desktop: `cargo test -p topbar --bin topbar recording_ -- --ignored --test-threads 1` |
| `rec/gpu.rs` | the pictures through Desktop Duplication, all on the graphics card (a 4K screen is too slow through GDI, the fallback in `rec.rs`) |
| `rec/mp4.rs` | the MP4 file through Media Foundation (its DLLs are loaded by hand: "N" editions have none) |
| `rec/plan.rs` | sizes, bit rate, clock, filling silence, where the small window goes (pure, tested) |
| `rec/sound.rs` | what the computer plays (WASAPI loopback) |
| `rem.rs` | Reminders of the calendar flyout: added for a day with "HH:MM text", kept in `%APPDATA%\topbar-reminders.txt` |
| `run.rs` | the keyboard hook and the Win-key shortcuts |
| `second.rs` | a bar on every other monitor (#124), like Windows 11's: Start, the same pins and windows, the clock, and the t |
| `settings.rs` | the bar's settings window (the gear, "Bar settings" in the bar's right-click menu): sections on the left, the |
| `shot.rs` | PrtSc screenshots without Explorer |
| `slider.rs` | The quick-panel sliders' arithmetic, on its own so the rules can be tested without Windows. / The brightness a |
| `snap.rs` | snapping, sticking and tiling windows. |
| `snip.rs` | which capture hotkey the bar takes for itself |
| `start_pins.rs` | Start menu Pinned Start Apps and Pinned Groups: pure data model, persistence, and drop-zone math (tested on the host). |
| `status.rs` | volume, battery, network and other status readings |
| `main_tests.rs` | unit tests extracted from `main.rs` (`pin_match_tests`, `tests`, `env_tests`, `restore_rect_tests`, `pill_tests`, `monitor_tests`, `smart_hide_tests`, `opacity_tests`, `fullscreen_hold_tests`). |
| `switcher.rs` | the Alt+Tab grid with live DWM previews and type-to-filter (extracted from `main.rs` and wired via `use switcher::*;`). |
| `taskbar.rs` | hiding the stock Windows taskbar and bringing it back. |
| `thumbs.rs` | window cards with live DWM previews: the Alt+Tab grid and the previews above an app button (#92). |
| `touchpad.rs` | the precision touchpad's contacts through Raw Input, put together into frames for `gesture.rs`; acts on a recognized swipe. |
| `tray.rs` | the tray host and its icons |
| `tray_icon.rs` | The rule for a tray icon update (NIF_ICON), kept free of Windows types so it can be tested on any host. |
| `widgets.rs` | widgets: the built-in processor and memory ones (#205) and the mods'. The `widget` blocks of the mods run in r |
| `wmi.rs` | WMI over COM: what used to be a PowerShell `Get-CimInstance` (~0.5 s and a new process per call). / Connects t |
| `workarea.rs` | The strip the bar reserves on a monitor: pure geometry, kept apart from the Win32 code so it also compiles and |

Upstream module files not wired into this fork yet (they sit in `src/`, are not declared in `main.rs` / `fly.rs`, and do not compile in):
`argus.rs`, `arrange.rs`, `barmenu.rs`, `barmon.rs`, `desk_icons.rs`, `devbat.rs`, `drop_target.rs` (the fork keeps its own `WM_DROPFILES` drop handling; `dnd.rs` was deleted in the merge), `emoji_tw.rs`, `events.rs`, `jump.rs` (jump lists), `launch.rs` (its `open_terminal` lives in `main.rs` now, and the fork's own `start_menu` covers the rest), `lunar.rs`, `power/dialog.rs`, `rec.rs` + `rec/*` (screen recording, #1325), `snap_group.rs`, `snapview.rs`, `shelf.rs`, `shared.rs`, `start_pins.rs`, `winkeys.rs`, `appmenu.rs`, `apps.rs`, `buttons.rs`, `alt_order.rs`, `link.rs`, `dropopen.rs`, `loose.rs`, `pinmatch.rs`, `workarea.rs`, `grouping.rs`, `discord.rs`, `geometry.rs`, `options.rs`, `popups.rs`, `taskbar.rs`, `placement.rs`, `desk_icons.rs`, `anim.rs`, `fullscreen.rs`, `activate.rs`, `paint.rs`, `clock.rs`, and the split-out upstream fly modules (`fly/start.rs`, `fly/appicons.rs`, `fly/calendar.rs`, `fly/tiles.rs`, `fly/menus.rs`, `fly/admin.rs`, `fly/ime.rs`, `fly/radio.rs`, `fly/start_pins_ui.rs`, `fly/draw/mac.rs`) — the fork keeps their code inside its monoliths `main.rs` and `fly.rs`. `fly/start_pins_ui.rs`, `start_pins.rs`, `lang/`, `launch.rs`, `snapview.rs`, `shelf.rs`, `jump.rs`, `winkeys.rs`, `dropopen.rs`, `loose.rs`, `shared.rs` were already unwired before the merge.
Also not ported: screen recording (#1325), per-monitor DPI v2 (#1313, #1300, #1270), the monitor that hosts the main bar (#1049, `barmon.rs`), Snap Groups (#1105), the OLE drop target (#1045), the floating dock (#1098), the taskbar readings strip (#1100, `argus.rs`), the bar menu editor and Windows 10 items (#1102, `barmenu.rs` + `arrange.rs` + `fly/menus.rs`), the settings search field and section reset (#1096, #1191), saved looks import/export (#1108, #1147), island options and stats (#1009), the secondary-bar options (#1329), hide chosen tray icons from a list (#1214), game fullscreen hide (#1330), the volume OSD (#1065), the desktop-icons helper (#1353), the battery of connected devices (`devbat.rs`, #1010), the compact CPU/RAM pill (#1099), fixed icon sizes (#1283), the stock-Start suppression under anti-cheat (#664), lunar dates in the calendar (#1377, `lunar.rs`). The fork keeps `snapzones.rs` and `workspaces.rs`, which upstream removed.
Ported from upstream in this merge: middle-click new instance (#1052), previews default on grouped click (#1051), Win+T terminal (#1034), Start pinyin/initials matching (#969), three-finger touchpad swipes (gesture.rs + touchpad.rs wired into the bar, #995), the Bluetooth quick settings panel (fly/bt.rs wired into the fork's `fly.rs`, #768 + #904), the macOS style's dock and Liquid Glass (mac.rs + liquid.rs + fade.rs wired into the fork's monolith `main.rs`, over `vendor/rust-glass`), and in this merge round: the coalesced flyout reads (fly/reads.rs wired into `fly.rs`), the sliders' arithmetic (slider.rs wired into `main.rs`), a real blinking attention flash also for tray-only apps (#632), a layout retry cancelled when the user moved to another window (#1337), distinct non-UTF-8 Wi-Fi SSIDs (#1338), the Disconnect button ending only the clicked network's adapter (#1352), a pinned app's hidden window restored instead of a second launch (#1193), a busy app no longer holds the bar (minimize without waiting, clipboard reads on their own thread; #1201), the synthetic keys sent from a worker thread off the keyboard hook (#1294), the volume/brightness sliders skipping redundant COM writes (#1128, #558), the cached bar bitmap deselected before delete (#1161), the dock's all-transparent icons no longer black squares (#1033), the flyouts' animations following Windows' animation-effects switch (#794), the preview card's close glyph from the icon font (#1314, #1360), the installed file manager known process-wide for the hook thread (#1084), End process sparing the shell's process tree (#1265), the tray overflow kept open for a menu shown by a helper process and closed after a left click like Windows 11 (#1001), and the tray message path as upstream wrote it (`tray_icon.rs` wired into `main.rs`; `tray_msg` answers `(accepted, changed)`, so a flashed icon reaches the bar at once and a modify-before-add library gets its icon: #545, #622, #552, #799, and a GUID icon belongs to the process that registered it).
