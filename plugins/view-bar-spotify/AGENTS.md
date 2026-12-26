# view-bar-spotify

A Spotify now-playing widget for the bar: its own process, docked beside `topbar.exe`,
reading the player state over Spotify's Connect/remote controls. Upstream's crate,
built by this fork's workspace but **not installed by it**: the fork's `payload.txt` has
no `view-bar-spotify.exe` and `src/install/topbar.rs` does not ship it (upstream installs
it into `%LOCALAPPDATA%\WinRust\spotify-widget\`; the fork's `release_targets.rs` has no
entry either).

- One exe (`view-bar-spotify.exe`); `view-bar-spotify.txt` in `mods\` is the mod that
  shows it on the bar.
- Test with `cargo check -p view-bar-spotify` (workspace member).
- Do not start it to try a change: it takes over a strip of screen next to the bar.
