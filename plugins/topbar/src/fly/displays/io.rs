//! Monitor enumeration and the coalescing background writer for the display brightness flyout.

use super::super::*;
use super::Display;
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, HMONITOR, HDC};

#[derive(Clone, Copy)]
pub(super) struct PendingWrite {
    pub(super) id: isize,
    pub(super) kind: Option<bool>,
    pub(super) level: i32,
}

struct WriteQueue {
    running: bool,
    pending: Vec<PendingWrite>,
}

static WRITES: Mutex<WriteQueue> = Mutex::new(WriteQueue { running: false, pending: Vec::new() });

#[derive(Clone, Copy)]
struct RawMonitor {
    id: isize,
    x: i32,
    y: i32,
}

unsafe extern "system" fn mon_cb(h: HMONITOR, _: HDC, rc: *mut RECT, lp: isize) -> i32 {
    let b = &*rc;
    (*(lp as *mut Vec<RawMonitor>)).push(RawMonitor { id: h as isize, x: b.left, y: b.top });
    1
}

/// Every monitor that reports a brightness level: internal panel through the driver/WMI, externals through DDC/CI.
pub(super) fn read_displays() -> Vec<Display> {
    let mut raw: Vec<RawMonitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(null_mut(), null_mut(), Some(mon_cb), &mut raw as *mut _ as isize);
    }
    let mut out: Vec<Display> = raw.into_iter().enumerate().filter_map(|(i, m)| {
        let kind = winrust_common::brightness::is_internal_monitor(m.id);
        let level = if kind == Some(true) {
            read_internal()?
        } else {
            winrust_common::brightness::monitor(m.id).map(i32::from)?
        };
        let name = winrust_common::brightness::monitor_name(m.id).unwrap_or_else(|| if kind == Some(true) {
            t!("Встроенный дисплей", "Built-in display", ar: "شاشة مدمجة", ja: "内蔵ディスプレイ", pt: "Tela integrada", zh: "内置显示器", cs: "Vestavěný displej", es: "Pantalla integrada", de: "Integriertes Display", fr: "Écran intégré", tr: "Dahili ekran", tw: "內建顯示器", ko: "내장 디스플레이", uk: "Вбудований дисплей", pl: "Wbudowany ekran").to_string()
        } else {
            format!("Display {}", i + 1)
        });
        Some(Display { id: m.id, name, kind, level, sort_x: m.x, sort_y: m.y })
    }).collect();
    out.sort_by(|a, b| (a.kind != Some(true), a.sort_x, a.sort_y, &a.name).cmp(&(b.kind != Some(true), b.sort_x, b.sort_y, &b.name)));
    out
}

fn write_level(id: isize, kind: Option<bool>, level: i32) {
    if kind == Some(true) {
        set_internal(level);
    } else {
        let _ = winrust_common::brightness::set_monitor(id, level.clamp(0, 100) as u8);
    }
}

pub(super) fn queue_writes(items: Vec<PendingWrite>) {
    if items.is_empty() {
        return;
    }
    let spawn = {
        let mut q = WRITES.lock().unwrap_or_else(|e| e.into_inner());
        for item in items {
            if let Some(old) = q.pending.iter_mut().find(|p| p.id == item.id) {
                old.kind = item.kind;
                old.level = item.level;
            } else {
                q.pending.push(item);
            }
        }
        if q.running {
            false
        } else {
            q.running = true;
            true
        }
    };
    if spawn {
        crate::shared::spawn(|| loop {
            let batch = {
                let mut q = WRITES.lock().unwrap_or_else(|e| e.into_inner());
                if q.pending.is_empty() {
                    q.running = false;
                    return;
                }
                std::mem::take(&mut q.pending)
            };
            for item in batch {
                write_level(item.id, item.kind, item.level);
            }
            wake_reads(BRIGHTNESS_CHANGED);
        });
    }
}
