# rusty-lyrics

Synced Spotify lyrics over the bar: a small always-on-top window docked next to
`topbar.exe` that follows the playing track. Upstream's crate, built by this fork's
workspace but **not installed by it**: the fork's `payload.txt` has no `rusty-lyrics.exe`
and `src/install/topbar.rs` does not ship it.

- One exe (`rusty-lyrics.exe`), first argument or its own settings pick the behaviour.
- Test with `scripts\check.ps1 -p rusty-lyrics`… the crate is a workspace member, so a
  plain `cargo check -p rusty-lyrics` covers it.
- Do not start it to try a change: it hooks the bar's area of the screen.
