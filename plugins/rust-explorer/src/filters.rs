//! The quick-filter / search syntax, Arke style (a subset of Everything's). Bare words are substrings of the
//! name (or `*` / `?` globs covering the whole name), `!term` excludes, `ext:pdf;docx` takes extensions,
//! `size:>10mb` / `size:1mb..10mb` / `size:large` named buckets, `dm:today` / `dm:7d` / `dm:2026-11` /
//! `dm:>2026-01-01` write times, `file:` / `folder:` restrict the kind. Terms combine with AND; the same
//! query filters the current folder in memory, the subfolder walk and the whole-computer hits.
#![allow(dead_code)]
use std::path::Path;

const DAY: i64 = 864_000_000_000; // FILETIME ticks per day
const TICKS_SEC: i64 = 10_000_000;
const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000; // 1601 -> 1970

// Everything's named size buckets: the border of each is the start of the next.
const BUCKETS: [(&str, u64); 7] = [("empty", 0), ("tiny", 10 << 10), ("small", 1 << 20), ("medium", 100 << 20), ("large", 1 << 30), ("huge", 4 << 30), ("gigantic", u64::MAX)];

enum Term {
    Name { neg: bool, glob: bool, word: String },
    Ext { neg: bool, exts: Vec<String> },
    Size { neg: bool, lo: u64, hi: u64 },
    Dm { neg: bool, lo: Option<Dbound>, hi: Option<Dbound> }, // [lo, hi), None = open end
    Kind { neg: bool, folder: bool },
}

/// One end of a date range: an absolute tick, or midnight N days from today (pinned per match by the caller).
enum Dbound { At(i64), Day(i64) }

/// A parsed query. Build once per search, ask per row.
pub struct Query { terms: Vec<Term>, words: usize }

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm) — the calendar math `dm:` needs.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// UTC ticks (FILETIME) of a local-date range start, given the ticks of local midnight today for relative terms.
fn date_ticks(y: i64, m: i64, d: i64) -> i64 {
    UNIX_EPOCH_TICKS + (days_from_civil(y, m, d) * 86400 + 86400 / 2) * TICKS_SEC // +noon: immune to time-zone edges
}

/// FILETIME ticks of "now", as the row times are.
pub fn now_ticks() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64 / 100) + UNIX_EPOCH_TICKS
}

fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase();
    let (num, mult) = if let Some(n) = s.strip_suffix("kib") { (n, 1u64 << 10) }
        else if let Some(n) = s.strip_suffix("mib") { (n, 1u64 << 20) }
        else if let Some(n) = s.strip_suffix("gib") { (n, 1u64 << 30) }
        else if let Some(n) = s.strip_suffix("kb").or_else(|| s.strip_suffix('k')) { (n, 1u64 << 10) }
        else if let Some(n) = s.strip_suffix("mb").or_else(|| s.strip_suffix('m')) { (n, 1u64 << 20) }
        else if let Some(n) = s.strip_suffix("gb").or_else(|| s.strip_suffix('g')) { (n, 1u64 << 30) }
        else if let Some(n) = s.strip_suffix('b') { (n, 1) }
        else { (s.as_str(), 1) };
    Some((num.trim().parse::<f64>().ok()? * mult as f64) as u64)
}

/// "2026-11-11", "2026-11", "2026" -> ticks range of that day / month / year.
fn parse_date_span(s: &str) -> Option<(i64, i64)> {
    let p: Vec<i64> = s.split('-').map(|x| x.parse()).collect::<Result<_, _>>().ok()?;
    match p.as_slice() {
        [y] => Some((date_ticks(*y, 1, 1), date_ticks(*y + 1, 1, 1))),
        [y, m] if (1..=12).contains(m) => {
            let (ny, nm) = if *m == 12 { (*y + 1, 1) } else { (*y, m + 1) };
            Some((date_ticks(*y, *m, 1), date_ticks(ny, nm, 1)))
        }
        [y, m, d] => Some((date_ticks(*y, *m, *d), date_ticks(*y, *m, *d) + DAY)),
        _ => None,
    }
}

/// Parses one token into a term, or None if it is junk (junk never matches — it would hide the filter's mistake).
fn term(tok: &str) -> Option<Term> {
    let (neg, tok) = match tok.strip_prefix('!') {
        Some(r) if !r.is_empty() => (true, r),
        _ => (false, tok),
    };
    let mut it = tok.splitn(2, ':');
    let (head, rest) = (it.next()?, it.next().filter(|v| !v.is_empty())); // "folder:" has an empty value: a flag
    match (head.to_lowercase().as_str(), rest) {
        ("ext", Some(v)) => Some(Term::Ext { neg, exts: v.split([';', ',']).map(|e| e.trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect() }),
        ("size", Some(v)) => {
            let v = v.trim().to_lowercase();
            let sized = |s: &str| parse_size(s).map(|n| Term::Size { neg, lo: n, hi: u64::MAX });
            let cmp = |v: &str| match v.split_once("..") {
                Some((a, b)) => Some(Term::Size { neg, lo: parse_size(a)?, hi: parse_size(b)? }),
                None if v.starts_with(">=") => sized(&v[2..]),
                None if v.starts_with("<=") => Some(Term::Size { neg, lo: 0, hi: parse_size(&v[2..])? }),
                None if v.starts_with('>') => sized(&v[1..]),
                None if v.starts_with('<') => Some(Term::Size { neg, lo: 0, hi: parse_size(&v[1..])? }),
                None => sized(v),
            };
            cmp(&v).or_else(|| BUCKETS.iter().position(|(n, _)| *n == v).map(|i| match i {
                0 => Term::Size { neg, lo: 0, hi: 0 }, // empty: 0 bytes exactly
                6 => Term::Size { neg, lo: BUCKETS[5].1, hi: u64::MAX }, // gigantic: past huge's border
                i => Term::Size { neg, lo: BUCKETS[i - 1].1, hi: BUCKETS[i].1 },
            }))
        }
        ("dm", Some(v)) => {
            let v = v.trim().to_lowercase();
            let since_days = |n: i64| Some(Term::Dm { neg, lo: Some(Dbound::At(now_ticks() - n * DAY)), hi: None });
            match v.as_str() {
                "today" | "сегодня" | "今天" => Some(Term::Dm { neg, lo: Some(Dbound::Day(0)), hi: Some(Dbound::Day(1)) }),
                "yesterday" | "вчера" | "昨天" => Some(Term::Dm { neg, lo: Some(Dbound::Day(-1)), hi: Some(Dbound::Day(0)) }),
                _ if v.strip_prefix('>').is_some() => Some(Term::Dm { neg, lo: Some(Dbound::At(date_span_start(&v[1..])?)), hi: None }),
                _ if v.strip_prefix('<').is_some() => Some(Term::Dm { neg, lo: None, hi: Some(Dbound::At(date_span_start(&v[1..])?)) }),
                _ if v.contains("..") => {
                    let (a, b) = v.split_once("..")?;
                    Some(Term::Dm { neg, lo: Some(Dbound::At(date_span_start(a)?)), hi: Some(Dbound::At(date_span_start(b)?)) })
                }
                _ if (v.ends_with('d') || v.ends_with('w')) && v[..v.len() - 1].parse::<i64>().is_ok() => {
                    let n = v[..v.len() - 1].parse::<i64>().unwrap() * if v.ends_with('w') { 7 } else { 1 };
                    since_days(n)
                }
                _ => {
                    let (lo, hi) = parse_date_span(&v)?;
                    Some(Term::Dm { neg, lo: Some(Dbound::At(lo)), hi: Some(Dbound::At(hi)) })
                }
            }
        }
        ("file", None) => Some(Term::Kind { neg, folder: false }),
        ("folder", None) | ("dir", None) => Some(Term::Kind { neg, folder: true }),
        _ => {
            let word = tok.to_lowercase();
            let glob = word.contains('*') || word.contains('?');
            Some(Term::Name { neg, glob, word })
        }
    }
}

/// The start ticks of "2026", "2026-11" or "2026-11-11".
fn date_span_start(s: &str) -> Option<i64> {
    let p: Vec<i64> = s.trim().split('-').map(|x| x.parse()).collect::<Result<_, _>>().ok()?;
    match p.as_slice() {
        [y] => Some(date_ticks(*y, 1, 1)),
        [y, m] => Some(date_ticks(*y, *m, 1)),
        [y, m, d] => Some(date_ticks(*y, *m, *d)),
        _ => None,
    }
}

/// `*` = any run of characters, `?` = exactly one, over the whole name, case-insensitive (Explorer's rules).
pub fn glob_match(pat: &[char], name: &[char]) -> bool {
    let (mut pi, mut ni) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while ni < name.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi].eq_ignore_ascii_case(&name[ni])) {
            pi += 1; ni += 1;
        } else if pi < pat.len() && pat[pi] == '*' {
            star = pi; mark = ni; pi += 1;
        } else if star != usize::MAX {
            pi = star + 1; mark += 1; ni = mark;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == '*' { pi += 1; }
    pi == pat.len()
}

impl Query {
    /// Parses the whole query; empty means match everything (the no-filter case).
    pub fn parse(q: &str) -> Query {
        let terms: Vec<Term> = q.split_whitespace().filter_map(term).collect();
        let words = terms.iter().filter(|t| matches!(t, Term::Name { neg: false, glob: false, .. })).count();
        Query { terms, words }
    }

    pub fn is_empty(&self) -> bool { self.terms.is_empty() }

    /// The plain substring words the subfolder walk can cheaply look for in a name (globs and filters wait for the row).
    pub fn walk_words(&self) -> Vec<&str> {
        self.terms.iter().filter_map(|t| match t { Term::Name { neg: false, glob: false, word } => Some(word.as_str()), _ => None }).collect()
    }

    /// Does a row match? `today` = UTC ticks of this morning's local midnight (pins the dm day terms);
    /// `skip_name_words` = the service already matched the bare words (the whole-computer hits).
    pub fn matches(&self, today: i64, name: &str, size: u64, time: u64, is_dir: bool, skip_name_words: bool) -> bool {
        if self.terms.is_empty() { return true; }
        let lower = name.to_lowercase();
        let name_chars: Vec<char> = lower.chars().collect();
        let ext = ext_of(name).to_lowercase();
        let at = |b: &Dbound, today: i64| match b { Dbound::At(v) => *v, Dbound::Day(d) => today + d * DAY };
        'terms: for t in &self.terms {
            let hit = match t {
                Term::Name { neg, glob, word } => {
                    let m = if *glob { glob_match(&word.chars().collect::<Vec<_>>(), &name_chars) } else { lower.contains(word.as_str()) };
                    if *neg { if m { return false; } continue 'terms; } // an excluded name can never be rescued
                    if skip_name_words && !*glob && !*neg { continue 'terms; } // the service looked for this already
                    m
                }
                Term::Ext { neg, exts } => (!exts.is_empty() && exts.contains(&ext)) != *neg,
                Term::Size { neg, lo, hi } => (size >= *lo && size <= *hi) != *neg,
                Term::Dm { neg, lo, hi } => {
                    let t = time as i64;
                    let lo = lo.as_ref().map_or(i64::MIN, |b| at(b, today));
                    let hi = hi.as_ref().map_or(i64::MAX, |b| at(b, today));
                    (t >= lo && t < hi) != *neg
                }
                Term::Kind { neg, folder } => (is_dir == *folder) != *neg,
            };
            if !hit { return false; }
        }
        true
    }
}

/// `d:\a\report.pdf` -> `pdf`; names without a dot match `ext:` only when the query lists the empty extension.
pub fn ext_of(name: &str) -> &str {
    let file = name.rsplit(['\\', '/']).next().unwrap_or(name);
    match file.rsplit_once('.') { Some((stem, e)) if !stem.is_empty() && !e.is_empty() => e, _ => "" }
}

/// Convenience for a whole-path row (the search hits): matches on the file name itself.
pub fn matches_path(q: &Query, today: i64, path: &Path, size: u64, time: u64, is_dir: bool) -> bool {
    let name = path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
    q.matches(today, &name, size, time, is_dir, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str) -> Query { Query::parse(s) }
    // UTC midnight of the real today: relative terms (`dm:7d`) are pinned to real now at parse time, so the
    // tests anchor there too. The fraction of the current day never flips a whole-day boundary below.
    fn today() -> i64 { let n = now_ticks(); n - n.rem_euclid(DAY) }
    fn at(days_ago: i64) -> u64 { (today() - days_ago * DAY) as u64 }

    #[test]
    fn bare_words_are_anded_substrings_and_negation_excludes() {
        let a = q("report 2026");
        assert!(a.matches(today(), "Report_2026_Final.pdf", 5, 0, false, false));
        assert!(!a.matches(today(), "Report_2025_Final.pdf", 5, 0, false, false));
        let n = q("notes !bak");
        assert!(n.matches(today(), "notes.txt", 5, 0, false, false));
        assert!(!n.matches(today(), "notes.bak.txt", 5, 0, false, false));
        assert!(q("").matches(today(), "anything", 0, 0, false, false));
    }

    #[test]
    fn globs_cover_the_whole_name() {
        let a = q("*.png");
        assert!(a.matches(today(), "img.png", 5, 0, false, false));
        assert!(!a.matches(today(), "img.png.jpg", 5, 0, false, false));
        let b = q("img??.png");
        assert!(b.matches(today(), "img01.png", 5, 0, false, false));
        assert!(!b.matches(today(), "img100.png", 5, 0, false, false));
    }

    #[test]
    fn ext_takes_lists_and_matches_the_last_dot() {
        let a = q("ext:pdf;docx");
        assert!(a.matches(today(), "a.PDF", 5, 0, false, false));
        assert!(a.matches(today(), "b.docx", 5, 0, false, false));
        assert!(!a.matches(today(), "a.pdf.txt", 5, 0, false, false));
        assert!(!a.matches(today(), "noext", 5, 0, false, false));
        let n = q("!ext:tmp");
        assert!(n.matches(today(), "keep.txt", 5, 0, false, false));
        assert!(!n.matches(today(), "x.tmp", 5, 0, false, false));
    }

    #[test]
    fn sizes_understand_units_ranges_and_buckets() {
        let mb = 1u64 << 20;
        assert!(q("size:>10mb").matches(today(), "a", 11 * mb, 0, false, false));
        assert!(!q("size:>10mb").matches(today(), "a", 9 * mb, 0, false, false));
        assert!(q("size:1mb..10mb").matches(today(), "a", 5 * mb, 0, false, false));
        assert!(!q("size:1mb..10mb").matches(today(), "a", 11 * mb, 0, false, false));
        assert!(q("size:small").matches(today(), "a", 100_000, 0, false, false)); // 10KB..1MB
        assert!(!q("size:small").matches(today(), "a", 5 * mb, 0, false, false));
        assert!(q("size:empty").matches(today(), "a", 0, 0, false, false));
        assert!(q("size:gigantic").matches(today(), "a", 5 << 30, 0, false, false));
        assert!(q("size:<1kb").matches(today(), "a", 500, 0, false, false));
    }

    #[test]
    fn dates_understand_today_yesterday_spans_and_bounds() {
        assert!(q("dm:today").matches(today(), "a", 0, at(0), false, false));
        assert!(!q("dm:today").matches(today(), "a", 0, at(1), false, false));
        assert!(q("dm:yesterday").matches(today(), "a", 0, at(1), false, false));
        assert!(q("dm:7d").matches(today(), "a", 0, at(6), false, false));
        assert!(!q("dm:7d").matches(today(), "a", 0, at(8), false, false));
        // 2026-11 spans the whole month (the +noon trick keeps it whole across time zones)
        let nov = date_ticks(2026, 11, 1);
        assert!(q("dm:2026-11").matches(today(), "a", 0, (nov + DAY / 2) as u64, false, false));
        assert!(!q("dm:2026-11").matches(today(), "a", 0, (nov + 31 * DAY) as u64, false, false));
        assert!(q("dm:>2026-01-01").matches(today(), "a", 0, (date_ticks(2026, 6, 1)) as u64, false, false));
        assert!(!q("dm:>2026-01-01").matches(today(), "a", 0, (date_ticks(2025, 6, 1)) as u64, false, false));
        let r = q("dm:2026-01-01..2026-12-31");
        assert!(r.matches(today(), "a", 0, (date_ticks(2026, 6, 15)) as u64, false, false));
        assert!(!r.matches(today(), "a", 0, (date_ticks(2027, 6, 15)) as u64, false, false));
    }

    #[test]
    fn file_and_folder_restrict_the_kind() {
        let f = q("report folder:"); // a bare word and a kind in one query
        assert!(f.matches(today(), "Report 2026", 0, 0, true, false));
        assert!(!f.matches(today(), "Report 2026.txt", 5, 0, false, false));
        let fi = q("file: !ext:log");
        assert!(fi.matches(today(), "a.txt", 5, 0, false, false));
        assert!(!fi.matches(today(), "a.txt", 5, 0, true, false));
    }

    #[test]
    fn skip_name_words_leaves_the_searching_to_the_service_but_keeps_the_filters() {
        let a = q("report ext:pdf");
        assert!(a.matches(today(), "whatever_thing.pdf", 5, 0, false, true)); // the service found the name already
        assert!(!a.matches(today(), "whatever_thing.pdf", 5, 0, false, false)); // walking ourselves: must contain "report"
    }

    #[test]
    fn days_from_civil_matches_known_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 1, 1), 20454); // 56 years, two leap day groups
        assert_eq!(days_from_civil(2000, 3, 1), 11017); // right after the 2000 leap day
    }
}
