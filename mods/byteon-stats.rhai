// name: ByteOn Stats
// author: alimul-avro
// description: CPU, memory and battery at a glance on the WinRust taskbar and Dynamic Island
// permissions: system
//
// ByteOn Stats is the WinRust mod of the ByteOn project.
// Mod guide: https://github.com/HuhDept/WinRust/blob/main/mods/README.md
//
// Settings (the mod store's gear button opens the settings file):
//   warning_percent  high load mark "!" at or above this percent (default 85)
//   battery_low      low battery mark "LOW" at or below this percent (default 15)
//   cpu_graph        true: draw the CPU history graph in the CPU pill (default true)

let warn = setting("warning_percent", 85);
let low = setting("battery_low", 15);
let graph = setting("cpu_graph", true);

// CPU history for the graph: 12 samples, oldest first (the bar draws at most 12 bars).
let cpu_hist = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn clamp_pct(v) {
    if v < 0 { 0 } else if v > 100 { 100 } else { v }
}

fn mark(v, warn) {
    if v >= warn { "!" } else { "" }
}

// Taskbar pill 1: CPU percent with a live history graph.
widget "ByteOn CPU" 2.sec {
    let c = clamp_pct(cpu());
    cpu_hist.shift();
    cpu_hist.push(c);
    let parts = [];
    if graph { parts.push(#{ graph: cpu_hist }); }
    parts.push(`CPU ${c}%${mark(c, warn)}`);
    #{ draw: parts }
}

// Taskbar pill 2: memory percent with a ring gauge.
widget "ByteOn RAM" 5.sec {
    let m = clamp_pct(ram());
    #{ draw: [ #{ ring: m }, `RAM ${m}%${mark(m, warn)}` ] }
}

// Taskbar pill 3: battery. Hidden on a computer without a battery.
widget "ByteOn Battery" 30.sec {
    let b = battery();
    if b < 0 { return ""; }
    let b = clamp_pct(b);
    let text = if b <= low { `${b}% LOW` } else { `${b}%` };
    #{ draw: [ #{ battery: b }, text ] }
}

// Summary from the search card: type "ByteOn".
command "ByteOn: stats" {
    let c = clamp_pct(cpu());
    let m = clamp_pct(ram());
    let b = battery();
    let bat = if b < 0 { "no battery" } else { `${b}%` };
    say("ByteOn Stats", `CPU ${c}%\nMemory ${m}%\nBattery ${bat}`);
}

// Warn once when the battery drops to the low mark.
on battery(level) {
    if level >= 0 && level <= low {
        if !load("low_said", false) {
            save("low_said", true);
            say("ByteOn Stats", `Battery is low: ${level}%`);
        }
    } else if level > low {
        save("low_said", false);
    }
}
