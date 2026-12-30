//! How long a boot took, from the System log's own marks, which need no administrator rights: the kernel's start
//! (Kernel-General 12), the boot type beside it (Kernel-Boot 27: a cold boot, fast startup, or a resume) and the first
//! logon (Winlogon 7001). Read at the butler's start; a boot slower than the usual of its kind is a finding. Pure.

use crate::evtlog::Event;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BootKind {
    Cold,
    Fast,
    Resume,
    Unknown,
}

impl BootKind {
    /// From the Kernel-Boot mark nearest the kernel's start, on either side: their order is not fixed.
    fn of(marks: &[Event], at: u64) -> Self {
        let nearest = marks.iter().filter(|e| e.id == 27 && e.t.abs_diff(at) < 300).min_by_key(|e| e.t.abs_diff(at));
        match nearest.and_then(|e| e.data.first()).map(|(_, v)| v.trim()) {
            Some("0") => BootKind::Cold,
            Some("1") => BootKind::Fast,
            Some("2") => BootKind::Resume,
            _ => BootKind::Unknown,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BootKind::Cold => "cold boot",
            BootKind::Fast => "fast startup",
            BootKind::Resume => "resume",
            BootKind::Unknown => "boot",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Boot {
    /// Unix seconds of the kernel's start.
    pub t: u64,
    pub kind: BootKind,
    /// Seconds from the kernel's start to the first logon; None when none came within an hour.
    pub secs: Option<u32>,
}

/// A logon later than this after the kernel's start is another boot's.
const LOGON_WINDOW: u64 = 3600;
/// The boots the state file keeps.
const REMEMBERED: usize = 30;

/// The marks, oldest first and of the three kinds mixed, as boots, oldest first.
pub fn assemble(marks: &[Event]) -> Vec<Boot> {
    marks
        .iter()
        .filter(|e| e.id == 12 && e.provider.ends_with("Kernel-General"))
        .map(|e| {
            let secs = marks.iter().filter(|l| l.id == 7001 && l.t >= e.t && l.t - e.t <= LOGON_WINDOW).map(|l| (l.t - e.t) as u32).min();
            Boot { t: e.t, kind: BootKind::of(marks, e.t), secs }
        })
        .collect()
}

/// The usual seconds to logon of a kind: the median of its last five boots with a time, once there are three.
/// `except` is the boot being judged, which must not count for itself.
pub fn usual(boots: &[Boot], kind: BootKind, except: u64) -> Option<u32> {
    let mut v: Vec<u32> = boots.iter().rev().filter(|b| b.kind == kind && b.t != except).filter_map(|b| b.secs).take(5).collect();
    if v.len() < 3 {
        return None;
    }
    v.sort_unstable();
    Some(v[(v.len() - 1) / 2])
}

/// Half again as long and fifteen seconds more than usual.
pub fn slower(latest: u32, usual: u32) -> bool {
    u64::from(latest) >= u64::from(usual) * 3 / 2 + 15
}

/// Adds what the state did not know, and fills in a logon time that came after the first look: the boot that changed, with
/// the usual of its kind before it. `known` stays oldest first and no longer than `REMEMBERED`.
pub fn update(known: &mut Vec<Boot>, fresh: &[Boot]) -> Option<(Boot, Option<u32>)> {
    let mut changed = None;
    for b in fresh {
        if let Some(i) = known.iter().position(|k| k.t == b.t) {
            if known[i].secs.is_none() && b.secs.is_some() {
                known[i].secs = b.secs;
                let u = usual(known, known[i].kind, b.t);
                changed = Some((known[i].clone(), u));
            }
            continue;
        }
        let u = usual(known, b.kind, b.t);
        known.push(b.clone());
        changed = Some((b.clone(), u));
    }
    known.sort_by_key(|b| b.t);
    while known.len() > REMEMBERED {
        known.remove(0);
    }
    changed
}

/// A slow boot's numbers: its seconds and the usual, when both are known and it was slow.
pub fn slow(changed: &(Boot, Option<u32>)) -> Option<(u32, u32)> {
    let (secs, usual) = (changed.0.secs?, changed.1?);
    slower(secs, usual).then_some((secs, usual))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(id: u32, t: u64, first: &str) -> Event {
        Event { log: "System", record: t, t, provider: if id == 12 { "Microsoft-Windows-Kernel-General".into() } else { "x".into() }, id, level: 4, message: String::new(), data: vec![("0".into(), first.into())] }
    }

    fn cold(t: u64, secs: u32) -> Boot {
        Boot { t, kind: BootKind::Cold, secs: Some(secs) }
    }

    #[test]
    fn marks_become_boots_with_their_kind_and_logon_time() {
        let marks = vec![
            mark(12, 1000, ""),
            mark(27, 998, "0"),
            mark(7001, 1043, ""), // a cold boot, 43 s
            mark(12, 5000, ""),
            mark(7001, 5051, ""),
            mark(27, 5001, "1"), // fast startup, 51 s: the type came after the logon
            mark(12, 9000, ""),
            mark(7001, 9000 + 3700, ""), // a logon an hour later is not this boot's
            mark(12, 20_000, ""),
            mark(27, 20_100, "2"),
        ];
        let b = assemble(&marks);
        assert_eq!(b.len(), 4);
        assert_eq!((b[0].kind, b[0].secs), (BootKind::Cold, Some(43)));
        assert_eq!((b[1].kind, b[1].secs), (BootKind::Fast, Some(51)));
        assert_eq!((b[2].kind, b[2].secs), (BootKind::Unknown, None));
        assert_eq!((b[3].kind, b[3].secs), (BootKind::Resume, None));
        assert!(assemble(&[]).is_empty());
    }

    #[test]
    fn a_boot_is_slow_against_the_usual_of_its_kind() {
        assert!(!slower(50, 40) && slower(75, 40) && !slower(74, 40));
        let known = vec![cold(1, 40), cold(2, 44), cold(3, 42), Boot { t: 4, kind: BootKind::Fast, secs: Some(20) }, cold(5, u32::MAX), Boot { t: 6, kind: BootKind::Cold, secs: None }];
        assert_eq!(usual(&known, BootKind::Cold, 0), Some(42));
        assert_eq!(usual(&known, BootKind::Cold, 3), Some(44), "the boot judged does not count for itself");
        assert_eq!(usual(&known, BootKind::Fast, 0), None, "one boot is no usual");
        let mut known = known.clone();
        let changed = update(&mut known, &[cold(7, 90)]).unwrap();
        assert_eq!(changed, (cold(7, 90), Some(42)));
        assert_eq!(slow(&changed), Some((90, 42)));
        assert!(update(&mut known, &[cold(7, 90)]).is_none(), "known already");
        assert!(slow(&(cold(7, 50), Some(42))).is_none(), "a normal boot");
        assert!(slow(&(cold(7, 90), None)).is_none(), "no usual yet: nothing to say");
    }

    #[test]
    fn a_logon_time_that_came_late_is_filled_in_and_old_boots_are_forgotten() {
        let mut late = vec![Boot { t: 9, kind: BootKind::Cold, secs: None }, cold(1, 40), cold(2, 40), cold(3, 40)];
        let changed = update(&mut late, &[cold(9, 100)]).unwrap();
        assert_eq!((changed.0.t, slow(&changed)), (9, Some((100, 40))));
        assert_eq!(late.first().map(|b| b.t), Some(1), "oldest first");
        let mut many = Vec::new();
        update(&mut many, &(0..50).map(|i| cold(i, 30)).collect::<Vec<_>>());
        assert_eq!((many.len(), many[0].t), (REMEMBERED, 20));
        assert_eq!(slow(&update(&mut many, &[cold(50, 30)]).unwrap()), None, "a boot like the others is not slow");
    }
}
