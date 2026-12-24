//! The resources card: how busy the processor is, how full the memory is, and how fast the network goes up and
//! down — read again every time the cards are synced (every 2 s). In its `history` form the card also draws the last
//! three minutes of the two loads as lines. The arithmetic is pure and tested; the Windows reads are under it.
use super::*;
use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::{DT_LEFT, DT_RIGHT, DT_VCENTER, DeleteObject, HDC, SelectObject}, NetworkManagement::{IpHelper::{FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_TABLE2}, Ndis::IfOperStatusUp}};

const ROWS: i32 = 3; // processor, memory, network
const GRAPH: i32 = 64; // the history's height in the `history` form, design px
const KEPT: usize = 90; // the readings the history keeps: three minutes at one every 2 s

/// The card's last reading. The speeds are bytes per second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Res { pub cpu: u8, pub ram: u8, pub up: u64, pub down: u64 }

/// The last `KEPT` readings of the two loads: a ring the new reading goes into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct History { cpu: [u8; KEPT], ram: [u8; KEPT], len: usize, next: usize }

impl History {
    pub(super) const EMPTY: History = History { cpu: [0; KEPT], ram: [0; KEPT], len: 0, next: 0 };

    /// One reading more; the oldest is the one that goes once there is no room.
    pub(super) fn push(&mut self, cpu: u8, ram: u8) {
        self.cpu[self.next] = cpu;
        self.ram[self.next] = ram;
        self.next = (self.next + 1) % KEPT;
        self.len = (self.len + 1).min(KEPT);
    }

    /// The `i`-th reading kept, oldest first, as (processor, memory).
    fn at(&self, i: usize) -> (u8, u8) {
        let first = if self.len == KEPT { self.next } else { 0 }; // a full ring's oldest is the next slot to be written
        let k = (first + i) % KEPT;
        (self.cpu[k], self.ram[k])
    }
}

thread_local! {
    pub(super) static RES: Cell<Res> = const { Cell::new(Res { cpu: 0, ram: 0, up: 0, down: 0 }) };
    pub(super) static HISTORY: Cell<History> = const { Cell::new(History::EMPTY) };
    static TICKS: Cell<u64> = const { Cell::new(0) }; // the readings taken: the lines of the history move with every one
    static LAST: Cell<Option<((u64, u64), (u64, u64), std::time::Instant)>> = const { Cell::new(None) }; // the processor times and the network's byte counters at the last reading, and when that was
}

/// Percent of the processor's time that was busy between two (idle, total) readings.
fn busy(was: (u64, u64), now: (u64, u64)) -> u8 {
    let (idle, total) = (now.0.saturating_sub(was.0), now.1.saturating_sub(was.1));
    if total == 0 { return 0; }
    let busy = total - idle.min(total);
    ((busy * 100 + total / 2) / total) as u8 // rounded, as the bar is
}

/// A speed for people, in binary units: "340 KB/s", "1.2 MB/s".
fn speed(bytes_per_sec: u64) -> String {
    const K: u64 = 1024;
    let (unit, size) = match bytes_per_sec {
        n if n >= K * K * K => ("GB", K * K * K),
        n if n >= K * K => ("MB", K * K),
        n if n >= K => return format!("{} KB/s", n / K),
        n => return format!("{n} B/s"),
    };
    format!("{:.1} {unit}/s", bytes_per_sec as f64 / size as f64)
}

/// Whether the card draws its history under the rows (`form` is one of the card's forms).
fn history(form: &str) -> bool { form == "history" }

pub(super) fn size(form: &str) -> (i32, i32) {
    (column_width(), ui::sc(16) * 2 + ROWS * ui::sc(30) + if history(form) { ui::sc(GRAPH) + ui::sc(8) } else { 0 })
}

/// What the card shows that a repaint must follow: the four readings, as coarse as they are shown — and, with the
/// history, the readings themselves, which move its lines.
pub(super) fn key(form: &str) -> Vec<u64> {
    let r = RES.get();
    let mut key = vec![r.cpu as u64, r.ram as u64, r.up >> 10, r.down >> 10];
    if history(form) { key.push(TICKS.get()); }
    key
}

/// The colours of the two loads, the same in their bars and in their lines: the processor's is the style's accent,
/// the memory's a lighter tint of it.
fn colors() -> (u32, u32) {
    let pal = winrust_common::style::pal();
    (pal.accent, winrust_common::style::mix(pal.accent, pal.text, 0.6))
}

/// Where the `i`-th of `len` readings stands in a plot from `l` to `r`: the newest at the right edge, one fixed step
/// apart — a history that is still filling grows from the right.
fn x_at(l: i32, r: i32, len: usize, i: usize) -> i32 { r - (len - 1 - i) as i32 * (r - l) / (KEPT - 1) as i32 }

/// Where a load stands in a plot from `t` to `b`: 0 at the bottom, 100 at the top.
fn y_at(t: i32, b: i32, pct: u8) -> i32 { b - pct.min(100) as i32 * (b - t) / 100 }

/// Whether an interface carries the machine's own traffic: a physical one that is up. A virtual switch repeats what
/// the card under it already counts; a loopback never leaves the machine.
fn counted(kind: u32, up: bool, hardware: bool) -> bool { kind != IF_TYPE_SOFTWARE_LOOPBACK && up && hardware }

/// The network's byte counters: in and out, summed over the interfaces that carry the machine's own traffic.
unsafe fn traffic() -> (u64, u64) {
    let mut table: *mut MIB_IF_TABLE2 = ptr::null_mut();
    if GetIfTable2(&mut table) != 0 || table.is_null() { return (0, 0); }
    let (mut down, mut up): (u64, u64) = (0, 0);
    for i in 0..(*table).NumEntries as usize {
        let row = &*(*table).Table.as_ptr().add(i);
        if counted(row.Type, row.OperStatus == IfOperStatusUp, (row.InterfaceAndOperStatusFlags._bitfield & 1) != 0) { // bit 0: a hardware interface
            down = down.saturating_add(row.InOctets);
            up = up.saturating_add(row.OutOctets);
        }
    }
    FreeMibTable(table as *const core::ffi::c_void);
    (down, up)
}

/// Reads the machine again: the processor's load since the last reading, the memory's fill, and the network's
/// speed over that time. The first reading has nothing to compare with: the load stays what it was, no speed, and
/// the history does not start with it.
pub(super) unsafe fn sample() {
    use windows_sys::Win32::System::{SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX}, Threading::GetSystemTimes};
    let mut t: [FILETIME; 3] = std::mem::zeroed();
    let [idle, kernel, user] = &mut t;
    GetSystemTimes(idle, kernel, user);
    let ticks = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    let times = (ticks(&t[0]), ticks(&t[1]) + ticks(&t[2])); // the kernel time includes the idle time
    let mut m: MEMORYSTATUSEX = std::mem::zeroed();
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    GlobalMemoryStatusEx(&mut m);
    let net = traffic();
    let at = std::time::Instant::now();
    let was = LAST.replace(Some((times, net, at)));
    let mut res = RES.get();
    res.ram = m.dwMemoryLoad as u8;
    if let Some((was_times, was_net, then)) = was {
        res.cpu = busy(was_times, times);
        let secs = at.duration_since(then).as_secs_f64().max(0.05);
        res.down = (net.0.saturating_sub(was_net.0) as f64 / secs) as u64;
        res.up = (net.1.saturating_sub(was_net.1) as f64 / secs) as u64;
        let mut history = HISTORY.get();
        history.push(res.cpu, res.ram);
        HISTORY.set(history);
        TICKS.set(TICKS.get() + 1);
    }
    RES.set(res);
}

/// The resources on its card's surface (`w`×`h`): a label, a bar and a percentage for the processor and the memory,
/// then the network's speed up and down — and, in the `history` form, the last minutes of the two loads as lines on
/// a track under the rows, the newest reading at the right.
pub(super) unsafe fn draw(dc: HDC, form: &str, w: i32, h: i32) {
    let pal = winrust_common::style::pal();
    let (cpu_color, ram_color) = colors();
    let r = RES.get();
    surface(dc, w, h);
    let face = ui::ui_face();
    let (f_label, f_value) = (ui::font(11, 600, face), ui::font(12, 600, face));
    let old_font = SelectObject(dc, f_label as _);
    let (pad, row_h) = (ui::sc(16), ui::sc(30));
    let (left, right) = (pad, w - pad);
    let (label_w, value_w) = (ui::sc(60), ui::sc(96));
    let bar_l = left + label_w;
    for (i, (label, pct, color)) in [(t!("ЦП", "CPU"), r.cpu, cpu_color), (t!("ОЗУ", "RAM", ja: "メモリ", zh: "内存", tw: "記憶體", ko: "메모리"), r.ram, ram_color)].into_iter().enumerate() {
        let top = pad + i as i32 * row_h;
        let mid = top + row_h / 2;
        line(dc, label, RECT { left, top, right: bar_l, bottom: top + row_h }, pal.dim, DT_LEFT | DT_VCENTER);
        bar(dc, Rect { l: bar_l, t: mid - ui::sc(4), r: right - value_w, b: mid + ui::sc(4) }, pct, color);
        line(dc, &format!("{pct}%"), RECT { left: right - value_w, top, right, bottom: top + row_h }, pal.text, DT_RIGHT | DT_VCENTER);
    }
    let top = pad + 2 * row_h; // the network: up at the left of its row, down at the right
    line(dc, t!("Сеть", "NET", ja: "ネット", pt: "Rede", zh: "网络", cs: "Síť", es: "Red", de: "Netz", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크"), RECT { left, top, right: bar_l, bottom: top + row_h }, pal.dim, DT_LEFT | DT_VCENTER);
    SelectObject(dc, f_value as _);
    line(dc, &format!("↑ {}", speed(r.up)), RECT { left: bar_l, top, right: right - value_w, bottom: top + row_h }, pal.text, DT_LEFT | DT_VCENTER);
    line(dc, &format!("↓ {}", speed(r.down)), RECT { left: right - value_w, top, right, bottom: top + row_h }, pal.text, DT_RIGHT | DT_VCENTER);
    if history(form) {
        let (inset, g) = (ui::sc(2), Rect { l: left, t: pad + ROWS * row_h + ui::sc(4), r: right, b: h - pad });
        ui::fill(dc, g.win(), pal.hover, ui::sc(8)); // a track like the bars'
        let (p, history) = (Rect { l: g.l + inset, t: g.t + inset, r: g.r - inset, b: g.b - inset }, HISTORY.get());
        let mut cpu: Vec<POINT> = Vec::with_capacity(history.len);
        let mut ram: Vec<POINT> = Vec::with_capacity(history.len);
        for i in 0..history.len {
            let (c, m) = history.at(i);
            let x = x_at(p.l, p.r, history.len, i);
            cpu.push(POINT { x, y: y_at(p.t, p.b, c) });
            ram.push(POINT { x, y: y_at(p.t, p.b, m) });
        }
        polyline(dc, &ram, ram_color);
        polyline(dc, &cpu, cpu_color);
    }
    SelectObject(dc, old_font);
    for f in [f_label, f_value] { DeleteObject(f as _); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_physical_adapters_that_are_up_are_counted() {
        assert!(counted(6, true, true)); // an ethernet card, connected
        assert!(!counted(71, false, true)); // a WLAN adapter that is down
        assert!(!counted(6, true, false)); // a virtual switch: it repeats the card under it
        assert!(!counted(IF_TYPE_SOFTWARE_LOOPBACK, true, true)); // and a loopback never leaves the machine
    }

    #[test]
    fn the_load_is_the_share_of_time_that_was_not_idle() {
        assert_eq!(busy((10, 100), (15, 200)), 95); // of 100 new ticks 5 were idle
        assert_eq!(busy((10, 100), (110, 200)), 0);
        assert_eq!(busy((10, 100), (10, 100)), 0); // no time passed
        assert_eq!(busy((90, 100), (10, 200)), 100);
    }

    #[test]
    fn speeds_read_like_people_write_them() {
        assert_eq!(speed(0), "0 B/s");
        assert_eq!(speed(999), "999 B/s");
        assert_eq!(speed(1024), "1 KB/s");
        assert_eq!(speed(1536), "1 KB/s");
        assert_eq!(speed(1_500_000), "1.4 MB/s");
        assert_eq!(speed(340 * 1024), "340 KB/s");
        assert_eq!(speed(5 * 1024 * 1024 * 1024), "5.0 GB/s");
    }

    #[test]
    fn the_history_keeps_the_last_readings_oldest_first() {
        let mut h = History::EMPTY;
        assert_eq!(h.len, 0);
        for i in 0..(KEPT + 7) as u8 { h.push(i, i / 2); }
        assert_eq!(h.len, KEPT); // full: the first seven readings are gone
        assert_eq!(h.at(0), (7, 3)); // the oldest kept
        assert_eq!(h.at(KEPT - 1), ((KEPT + 6) as u8, (KEPT + 6) as u8 / 2)); // the newest
        let mut short = History::EMPTY;
        short.push(10, 20);
        short.push(30, 40);
        assert_eq!((short.at(0), short.at(1)), ((10, 20), (30, 40))); // not full yet: the first reading is the oldest
    }

    #[test]
    fn the_plot_puts_zero_at_the_bottom_and_the_newest_at_the_right() {
        assert_eq!(y_at(10, 70, 0), 70);
        assert_eq!(y_at(10, 70, 100), 10);
        assert_eq!(y_at(10, 70, 50), 40);
        assert_eq!(y_at(10, 70, 150), 10); // past 100 is pinned to the top
        let (l, r) = (100, 534);
        assert_eq!(x_at(l, r, KEPT, KEPT - 1), r); // a full history: the newest at the right edge
        assert_eq!(x_at(l, r, KEPT, 0), l); // and the oldest at the left one
        assert_eq!(x_at(l, r, 3, 2), r); // a short one grows from the right, the same step apart
        assert!(x_at(l, r, 3, 0) > l && x_at(l, r, 3, 0) < x_at(l, r, 3, 1));
    }

    #[test]
    fn the_forms_differ_by_the_history() {
        let (w, plain) = size("plain");
        let (w2, with) = size("history");
        assert_eq!((w, w2), (column_width(), column_width()));
        assert_eq!(plain, 16 * 2 + 3 * 30); // at ui::sc 1:1 under test
        assert_eq!(with - plain, GRAPH + 8);
        assert_eq!(size("big"), size("plain")); // a form the card has not: its first
    }

    #[test]
    fn the_machine_can_be_read() { // the real Windows calls, twice: the second reading has a first to compare with
        unsafe { sample(); std::thread::sleep(std::time::Duration::from_millis(60)); sample(); }
        let r = RES.get();
        assert!(r.cpu <= 100 && r.ram <= 100, "{r:?}");
        assert_eq!(HISTORY.get().len, 1); // the first reading is not a load yet: the history starts with the second
    }
}
