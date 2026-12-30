# rust-settings

Settings app: Win+I and the bar menus open it instead of Windows Settings (so it works without Explorer). Test with
`scripts\check.ps1 -p rust-settings`; look at it with `scripts\shot-window.ps1 rust-settings out.png`.
It changes real system state (display mode, volume, Wi-Fi, services): run it only for a safe look, not to try risky pages.

The window is `main.rs` (types, state, entry) plus feature modules that use documented Win32 or WinRT calls only: no `reg.exe`, no
shell, no strings run as commands.

| File under `src/` | What |
|---|---|
| `rows.rs` | the rows of every page |
| `draw.rs` | drawing the window |
| `handlers.rs`, `input.rs` | window-procedure arms; clicks, navigation, running commands |
| `labels.rs`, `prompts.rs` | current values as text; text prompt and Wi-Fi dialogs |
| `sys.rs` | registry reads and writes |
| `display.rs` | resolution, refresh rate, orientation, scale, HDR, night light |
| `audio.rs` | volume, mute, device lists (uses `winrust-common` feature `audio`) |
| `net.rs`, `wifi.rs`, `hotspot.rs`, `bt.rs` | adapters, WLAN API, mobile hotspot, Bluetooth and airplane mode |
| `power.rs` | battery, power plan, drive space |
| `security.rs`, `wu.rs` | Security Center and Defender; Windows Update Agent |
| `live.rs` | video wallpapers from the Wallpaper Engine Workshop (played by `plugins/rs-wallpaper`) |
| `ext.rs`, `menu.rs` | proxy, VPN, disk cleanup; the right-click menu extensions |
| `look.rs` | Personalization: the WinRust look (styles, own colours, the bar) over the files in `%ProgramData%\WinRust` |
| `default_apps.rs`, `disk.rs` | the Default apps page; the physical disk behind a drive letter (model, SSD or HDD), read-only |
| `productivity_ui.rs`, `backup.rs` | the Productivity Center (`rust-settings --productivity`, `egui` / `eframe`); its encrypted backups (`.wrbak`) and the redacted diagnostic bundle |
| `glyphs.rs`, `home.rs` | the page icons and the home grid with its animations (shadowed by the fork's inline copies in `main.rs` for now) |

## Upstream's files, not wired into this fork

Upstream (v0.8.9) rebuilt Settings ("a new look": an overview of live cards, a sidebar with search, a glass backdrop) and split it into
`rows/`, `draw/`, `overview/`, `glass/`, `security/`, `ext/`, `input/`, `labels/`, `wifi/`, `bt/`, `display/` and more. The fork's Settings
is its own ten-page window, so those files are references only: nothing declares them, and they do not compile against the fork's state.
Where upstream's split has a file of the same name as a fork's flat file, the merge kept the fork's file and dropped the twin `mod.rs` / `main.rs`: Rust reports E0761 for two candidates, so resolve such a conflict with the fork's file and remove the twin again.

Not reached from the crate root (30 reached): the 20 files at the top of `src/` (`backdrop.rs`, `bright.rs`, `chrome.rs`, `deskicon_rows.rs`, `events.rs`, `fields.rs`, `find.rs`, `frame.rs`, `fx.rs`, `keys.rs`, `mini.rs`, `netdata.rs`, `pick_keys.rs`, `power_mode.rs`, `sidebar.rs`, `startmenu_rows.rs`, `state.rs`, `types.rs`, `whats_new.rs`, `wndproc.rs`); `audio/` (`app_out`); `bt/` (`device`, `list`, `scan`); `display/` (`arrange`, `config`, `dpi`, `plan`, `refresh`); `draw/` (`cache`, `ink`, `menu_ui`, `paint`, `popups`, `rows`, `values`, `video`); `ext/` (`app_sizes`, `apps`, `cleanup`, `night`, `proxy_vpn`, `sched`); `glass/` (`back`, `mod`); `input/` (`commands`, `nav`); `labels/` (`picker`); `live/` (`engine`, `grid`, `remove`); `look/` (`appearance`, `caelestia`, `colors`); `mini/` (`corners`, `input`, `layout`, `motion`, `paint`, `window`); `net/` (`dns`, `dns_apply`, `ip`, `ip_apply`, `status`); `overview/` (`layout`, `mod`, `paint`, `state`); `rows/` (`app_meta`, `devices`, `layout`, `pages`, `system`, `winrust_apply`, `winrust_channel`, `winrust_channel_io`, `winrust_dev_install`, `winrust_updates`); `security/` (`cards`, `defender`, `icons`, `ops`, `paint`, `rows`, `status`, `title_fit`, `wmi`); `sidebar/` (`groups`, `header`); `topbar_opts/` (`barmenu_ui`, `cards`, `editors`, `enhancements`, `mod`, `position_ui`, `preview`, `preview_buttons`, `sections`, `sections_more`, `start_icon`, `tiler`); `wall/` (`address`, `download`, `image`, `link`, `lock`, `mod`); `wifi/` (`profile`, `watch`).

Upstream changes of the sixth merge (109 commits past v0.9.0, 2026-12-27) not ported: the four opt-in color presets with grain/transparency (`look/{appearance,colors}.rs`, #3158 — `look.rs` kept the fork's version), optional compact list and hideable view switch (`mini/`, #3157), desktop icon settings rows (`deskicon_rows.rs`, #3197), window size/place persistence (#3470), Start menu list/grouping/letter rail (`startmenu_rows.rs`, #3198), and app icons in the volume-per-app list (#3340). Ported into the fork's files: Polish (`Lang::Pl`, #3404) and Spanish (#3409) strings, `default_apps.rs` `Row::Info`, and 0-arg `wifi::disconnect()` (#3282).

Upstream changes of the seventh merge (156 commits past c0e43e7e, 2026-12-28) ported into the fork's files: `wu.rs`'s "install all / select all optional" (#3970 — `Which::{Available,Picked,All}` and `pick_all` wired into the fork's updates page with the two new rows and `Cmd::{PickAllUpdates, InstallAll}`), the 8th color swatch (icon ink) in `look.rs`, and the German wording fixes ("speicherbar", "Unter Fenstern"). Not ported: the audio sessions moved into `common::audio::{render_sessions, filter_app_volumes}` with system sounds only on the default device (`audio.rs` kept the fork's version), the advanced sound settings page (`audio/app_out.rs`, `fly/mixer` on the bar, #3876), the per-monitor display rows (`display/{dpi,arrange,config,refresh}.rs`), Bluetooth device rows (`bt/device.rs`), the WinRust update channel rows (`rows/winrust_channel*.rs`, #3272's UI), and installing all Windows updates selecting optional ones on the upstream layout (`rows/system.rs` stays unwired; the fork's `wu_rows` carries the feature).
Upstream changes of the eighth merge (181 commits past b407cb12, 2026-12-29) ported into the fork's files: `com.rs` wired as `mod com` (the MTA holder upstream's `wu/` rework needs) and `open_native_detached` replaced by upstream's `open_native` (#3834); `wu.rs` tracks upstream's elevate/outcome rewrite, its unwired CLI surface (`run_cli`, `encode`, `open`, `Outcome::text`/`why`) marked `#[allow(dead_code)]` for later. Not ported: the Caelestia rows (`look/caelestia.rs`), the dev-build installer rows (`rows/winrust_dev_install.rs`), WLAN notifications off the UI thread (#4325), the saved display change kept on a non-main monitor (#4290), the static-IP pages (`net/{ip,ip_apply,status}.rs`), the Bluetooth scan/list modules (`bt/{list,scan}.rs`), and the overview card's disk-write repaint suppression (#4413 — the fork reads drives only when a page opens). Upstream's updates to the unwired reference files merged in place.

Upstream changes of the ninth merge (82 commits past 916b144b, 2026-12-30): common's Night Light preview strength (`common::night_light::preview`) came in, the Settings page that previews it live and the Quick Settings toggle did not (#4429), nor the settings of the taskbar power buttons (#4686), the Dynamic Island size option (#4534), the three-way never-combine choice (#4104) and the real folder chooser (#4443). The fork's `ext::set_night` keeps returning `()`; `night_light::shutdown()` runs at exit as upstream does.

Upstream changes of the tenth merge (27 commits past 42b5caf5, 2026-12-30) not ported: copying the Windows details from About (#4631: `rows/pages.rs`, `input/commands.rs`, unwired).

Upstream changes of the fifth merge not ported: stationary sidebar repaints and idle frame work limited (#3156),
expandable context menu entries with program, feature and file details (#3252 — its rewrite of the fork's own `menu.rs`
and its `menu/` submodules were reverted; the fork keeps its flat right-click menu), and the shared option to hide the
Hibernate button on the bar (#3276/#3295).

Upstream changes of the fourth merge not ported: the lock screen wallpaper through WinRT (#2963/#3018, `wall/lock.rs`), the
topbar options pages (`topbar_opts/`), and the new look's continued evolution (`netdata.rs`, `display/refresh.rs`,
`draw/video.rs`, `ext/app_sizes.rs`, `audio/app_out.rs`, `input/keys.rs`, `net/dns*.rs` sit in the tree unwired; the fork's
own `net.rs` covers DNS).

Upstream changes not ported: the new look itself and its overview cards, the settings search (#2155) and what the sidebar search finds
(`find.rs`), the power mode (#2106), the energy saver level (#2105), a solid colour as the desktop background and removing live wallpaper
videos (#2031, #2099), Edge SmartScreen defaults and mandatory policy values (#2007, #2060), the installed programs and icons read in a
thread (#2188), square or rounded corners per style (#2154), Wi-Fi location-denied and radio-refusal states (#2175), the DwmFlush pacing off
`WM_PAINT` (#1974), the network tile transition (#2010), the Grid / List sidebar switch (#1506), cached cube icons (#1503), elevated
uninstallers (#1492), native scrollbars on long pages (#1470), lid-close actions (#1453), one window for a second home launch (#1446),
and the updater's Settings page (#1380).

A page that has no own implementation opens Windows' Settings page (`common::settings`), which works only while Explorer is the shell.
