// name: Rusty lyrics
// author: Mindus1
// description: two lines of synced Spotify lyrics on the bar; needs the Rusty lyrics program

// The program half: https://github.com/Mindus1/rusty-lyrics (a script mod cannot draw two lines or see the song).
// Start it once: from then on WinRust starts it at sign-in. It makes this mod's settings file
// (%APPDATA%\WinRust\mods\settings\rusty-lyrics.ini), which the settings button in the store opens.
command "Rusty lyrics: get the program" {
    open("https://github.com/Mindus1/rusty-lyrics/releases/latest")
}
