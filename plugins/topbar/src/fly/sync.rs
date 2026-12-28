//! topbar flyouts: background read wakeups and snapshot delivery.

use super::*;

pub(super) fn wake_reads(msg: u32) {
    let hw = READ_TARGET.load(Relaxed) as HWND;
    if !hw.is_null() {
        unsafe { PostMessageW(hw, msg, 0, 0); }
    }
}

pub(super) fn quick_changed() {
    QUICK_READ.with_borrow_mut(ReadSlot::refresh);
    wake_reads(READS_READY);
}

pub(super) fn networks_changed() {
    NET_READ.with_borrow_mut(ReadSlot::refresh);
    wake_reads(READS_READY);
}

pub(super) fn bt_devices_changed() {
    BT_READ.with_borrow_mut(ReadSlot::refresh);
    wake_reads(READS_READY);
}

/// A radio operation has finished. Ask the current panel for a fresh list, never publish old data.
pub(crate) fn wifi_changed() { wake_reads(WIFI_CHANGED); }

/// A Bluetooth connect/disconnect finished. Ask the current panel for a fresh list.
pub(crate) fn bt_changed() { wake_reads(BT_CHANGED); }

/// Brightness changed outside Quick Settings: refresh its slider if open.
pub(crate) fn brightness_changed() { wake_reads(BRIGHTNESS_CHANGED); }

/// Radio presence or state finished refreshing in `quick`: resize and repaint Quick Settings if open.
pub(crate) fn radios_changed() { wake_reads(RADIOS_CHANGED); }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BtBusyState {
    Pending,
    Settled,
    TimedOut,
}

pub(super) fn bt_busy_outcome(settled: bool, elapsed_ms: u64) -> BtBusyState {
    if settled {
        BtBusyState::Settled
    } else if elapsed_ms > 15_000 {
        BtBusyState::TimedOut
    } else {
        BtBusyState::Pending
    }
}

/// Requests an immediate per-app session refresh while the Volume Mixer flyout is open (e.g. default device changed).
pub(crate) fn refresh_mixer() {
    if FLY.get() == Some(Kind::Mixer) {
        mixer::refresh_read();
        wake_reads(READS_READY);
    }
}

pub(super) unsafe fn deliver_reads(hw: HWND, k: Kind) {
    let generation = READ_GENERATION.get();
    let quick = QUICK_READ.with_borrow_mut(|slot| slot.take(generation));
    let network = NET_READ.with_borrow_mut(|slot| slot.take(generation));
    let bright = BRIGHT_READ.with_borrow_mut(|slot| slot.take(generation));
    let bt_snap = BT_READ.with_borrow_mut(|slot| slot.take(generation));
    let mut redraw = false;
    if k == Kind::Quick {
        if let Some(s) = quick {
            QUICK_CACHE.set(s);
            redraw = true;
        }
        if let Some(v) = bright.filter(|_| DRAG.get() != 2) {
            BRIGHT.set(v);
            redraw = true;
        }
    }
    if matches!(k, Kind::Quick | Kind::Wifi) {
        crate::show_wifi();
    }
    if matches!(k, Kind::Quick | Kind::Wifi) && PASS.with_borrow(|p| p.is_none()) {
        if let Some(n) = network {
            apply_networks(n);
            redraw = true;
        }
    }
    if k == Kind::Wifi && winrust_common::portal::update(matches!(net(), Link::NoInternet(_))) {
        redraw = true;
    }
    if k == Kind::Bt {
        if let Ok(mut n) = BT_NOTE.lock() && let Some(msg) = n.take() {
            NOTE.set(msg);
            BT_BUSY.set(None);
            redraw = true;
        }
        if let Some(snap) = bt_snap {
            let now = unsafe { now_ms() };
            if snap.on != Some(true) {
                BT_BUSY.set(None);
            } else {
                let mut timed_out: Option<(String, bool)> = None;
                BT_BUSY.with_borrow_mut(|busy| {
                    if let Some((id, want, started)) = busy.as_ref() {
                        let dev = snap.devs.iter().find(|d| d.id == *id);
                        let settled = dev.is_some_and(|d| d.connected == *want);
                        match bt_busy_outcome(settled, now.saturating_sub(*started)) {
                            BtBusyState::Settled => *busy = None,
                            BtBusyState::TimedOut => {
                                let name = dev.map(|d| d.name.clone()).unwrap_or_else(|| id.clone());
                                timed_out = Some((name, *want));
                                *busy = None;
                            }
                            BtBusyState::Pending => {}
                        }
                    }
                });
                if let Some((name, want)) = timed_out {
                    let msg = if want {
                        tf!(
                            "Не удалось подключить «{}»",
                            "Could not connect \"{}\"", ar: "تعذر الاتصال بـ\"{}\"",
                            ja: "「{}」に接続できませんでした",
                            pt: "Não foi possível conectar \"{}\"",
                            zh: "无法连接“{}”",
                            es: "No se pudo conectar «{}»",
                            de: "„{}“ konnte nicht verbunden werden",
                            fr: "Impossible de connecter « {} »",
                            tr: "\"{}\" bağlanamadı",
                            tw: "無法連線至「{}」", uk: "Не вдалося підключити «{}»", pl: "Nie udało się połączyć z „{}”",
                            name
                        )
                    } else {
                        tf!(
                            "Не удалось отключить «{}»",
                            "Could not disconnect \"{}\"", ar: "تعذر قطع اتصال \"{}\"",
                            ja: "「{}」を切断できませんでした",
                            pt: "Não foi possível desconectar \"{}\"",
                            zh: "无法断开“{}”",
                            es: "No se pudo desconectar «{}»",
                            de: "„{}“ konnte nicht getrennt werden",
                            fr: "Impossible de déconnecter « {} »",
                            tr: "\"{}\" bağlantısı kesilemedi",
                            tw: "無法中斷「{}」的連線", uk: "Не вдалося від'єднати «{}»", pl: "Nie udało się rozłączyć „{}”",
                            name
                        )
                    };
                    NOTE.set(msg);
                }
            }
            BT_ON.set(snap.on);
            BT_DEVS.set(snap.devs);
            BT_READY.set(true);
            redraw = true;
        }
    } else if k == Kind::Quick && let Some(snap) = bt_snap {
        // The Quick Settings Bluetooth tile shows the connected device name(s) without opening the Bluetooth panel.
        BT_ON.set(snap.on);
        BT_DEVS.set(snap.devs);
        redraw = true;
    }
    if k == Kind::Mixer && mixer::deliver(generation) {
        redraw = true;
    }
    if redraw {
        resize_state_panel(hw, k);
        InvalidateRect(hw, null(), 0);
    }

    let wake = || wake_reads(READS_READY);
    if k == Kind::Quick {
        QUICK_READ.with_borrow_mut(|slot| slot.start(generation, QuickState::read, wake));
        if DRAG.get() != 2 {
            BRIGHT_READ.with_borrow_mut(|slot| slot.start(generation, read_brightness, wake));
        }
    }
    if matches!(k, Kind::Quick | Kind::Wifi) && PASS.with_borrow(|p| p.is_none()) {
        let scan = SCAN_NETWORKS.get();
        if NET_READ.with_borrow_mut(|slot| slot.start(generation, move || unsafe { read_nets(scan) }, wake)) {
            SCAN_NETWORKS.set(false);
        }
    }
    if matches!(k, Kind::Bt | Kind::Quick) {
        BT_READ.with_borrow_mut(|slot| slot.start(generation, read_bt, wake));
    }
    if k == Kind::Mixer {
        mixer::start_read(generation, wake);
    }
}

// ---------- data ----------

#[cfg(test)]
mod tests {
    use super::{BtBusyState, bt_busy_outcome};

    #[test]
    fn bt_busy_times_out_after_15_seconds_unless_settled() {
        assert_eq!(bt_busy_outcome(false, 0), BtBusyState::Pending);
        assert_eq!(bt_busy_outcome(false, 15_000), BtBusyState::Pending);
        assert_eq!(bt_busy_outcome(false, 15_001), BtBusyState::TimedOut);
        assert_eq!(bt_busy_outcome(true, 16_000), BtBusyState::Settled);
        assert_eq!(bt_busy_outcome(true, 100), BtBusyState::Settled);
    }
}

