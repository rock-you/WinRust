use super::state::{EXTS, TICKS, VIDEO};
use std::path::{Path, PathBuf};

/// (start, end, text), times in MFPlay ticks.
pub type Cue = (i64, i64, String);

/// SubRip. Blocks without a readable time line are skipped; <i> and {\an8} tags are dropped.
pub fn srt(text: &str) -> Vec<Cue> {
    let time = |t: &str| {
        let (hms, ms) = t.trim().split_once([',', '.'])?;
        let s = hms.split(':').try_fold(0i64, |a, p| a.checked_mul(60)?.checked_add(p.parse().ok()?))?;
        s.checked_mul(TICKS)?.checked_add(ms.get(..3)?.parse::<i64>().ok()? * (TICKS / 1000))
    };
    let plain = |l: &str| {
        let mut tag = false;
        l.chars().filter(|&c| {
            tag |= c == '<' || c == '{';
            let keep = !tag;
            tag &= c != '>' && c != '}';
            keep
        }).collect::<String>()
    };
    text.replace('\r', "").split("\n\n").filter_map(|block| {
        let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
        let (a, b) = lines.next()?.split_once("-->")?;
        let body = lines.map(plain).collect::<Vec<_>>().join("\r\n");
        Some((time(a)?, time(b.split_whitespace().next()?)?, body))
    }).collect()
}

/// The entries of an .m3u list; relative ones start at the list's folder.
pub fn m3u(text: &str, dir: &Path) -> Vec<PathBuf> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && !l.contains("://")).map(|l| { let p = dir.join(l); if p.is_absolute() { std::path::absolute(&p).unwrap_or(p) } else { p } }).collect() // `..` resolved, as `open` does
}


pub(super) fn is_media(p: &Path) -> bool {
    p.extension().is_some_and(|e| EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub(super) fn is_video(p: &Path) -> bool {
    p.extension().is_some_and(|e| VIDEO.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// The media files of a folder, sorted.
pub(super) fn folder_of(file: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = file.parent().and_then(|d| std::fs::read_dir(d).ok()).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    files.retain(|f| is_media(f));
    files.sort_by_key(|f| f.to_string_lossy().to_lowercase());
    files
}

/// The neighbour of `cur` in the playlist, wrapping around.
pub fn neighbour(files: &[PathBuf], cur: usize, step: isize) -> Option<PathBuf> {
    files.get(cur)?;
    Some(files[(cur as isize + step).rem_euclid(files.len() as isize) as usize].clone())
}



pub fn clock(ticks: i64) -> String {
    let s = ticks / TICKS;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// What a timer tick can change on the painted window: the two clocks (in whole seconds, as `clock` shows them),
/// the seek knob and the play button.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shown {
    pos: i64,
    len: i64,
    prog: u32,
    playing: bool,
}

impl Shown {
    pub fn new(pos: i64, len: i64, prog: f32, playing: bool) -> Self {
        Shown { pos: pos / TICKS, len: len / TICKS, prog: prog.to_bits(), playing }
    }
}

/// Whether a timer tick repaints the main window. `last` is what the window showed at its last full repaint:
/// a paused track no longer repaints the whole window four times a second.
pub fn tick_repaints(last: Option<Shown>, now: Shown, len: i64, sub_changed: bool, waiting: bool) -> bool {
    sub_changed || waiting || (len > 0 && last != Some(now))
}


