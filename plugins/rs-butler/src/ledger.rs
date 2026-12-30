//! What happened and what the butler did about it: one JSON object a line, oldest first. At 2 MB it moves to `.1` (one
//! generation is kept). The toast and the model come and go; this stays, and `--status` reads it.
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

pub const MAX: u64 = 2 << 20;

pub struct Ledger {
    file: File,
    size: u64,
    path: PathBuf,
}

impl Ledger {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if size > MAX {
            rotate(path)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Self { file, size, path: path.to_path_buf() })
    }

    pub fn log(&mut self, value: &Value) {
        let mut line = value.to_string();
        line.push('\n');
        if self.file.write_all(line.as_bytes()).is_err() {
            return; // the disk is full or gone: nothing to do about it here
        }
        self.size += line.len() as u64;
        if self.size > MAX {
            if rotate(&self.path).is_ok() {
                match OpenOptions::new().create(true).append(true).open(&self.path) {
                    Ok(f) => {
                        self.file = f;
                        self.size = 0;
                    }
                    Err(_) => self.size = u64::MAX, // no new file: the next line is not written anywhere better either
                }
            }
        }
    }
}

pub fn older(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.1", path.display()))
}

/// `path` becomes `.1`; the `.1` there was goes.
pub fn rotate(path: &Path) -> std::io::Result<()> {
    let old = older(path);
    if old.exists() {
        fs::remove_file(&old)?;
    }
    if path.exists() {
        fs::rename(path, old)?;
    }
    Ok(())
}

/// The last `n` records, oldest first: from the file, and from its `.1` when it holds fewer.
pub fn tail(path: &Path, n: usize) -> Vec<Value> {
    let mut v = read_tail(path, n);
    if v.len() < n {
        let mut old = read_tail(&older(path), n - v.len());
        old.append(&mut v);
        v = old;
    }
    v
}

fn read_tail(path: &Path, n: usize) -> Vec<Value> {
    let Ok(f) = File::open(path) else { return Vec::new() };
    parse_tail(BufReader::new(f), n)
}

fn parse_tail(r: impl BufRead, n: usize) -> Vec<Value> {
    if n == 0 {
        return Vec::new();
    }
    let mut ring: VecDeque<String> = VecDeque::with_capacity(n);
    for line in r.lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        if ring.len() == n {
            ring.pop_front();
        }
        ring.push_back(line);
    }
    ring.into_iter().filter_map(|l| serde_json::from_str(&l).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("rs-butler-{name}-{}", std::process::id()));
        let _ = fs::remove_file(&p);
        let _ = fs::remove_file(older(&p));
        p
    }

    #[test]
    fn lines_are_appended_and_read_back_newest_last() {
        let p = temp("ledger");
        {
            let mut l = Ledger::open(&p).unwrap();
            for i in 0..5 {
                l.log(&json!({"t": i, "k": "finding"}));
            }
        }
        let t = tail(&p, 3);
        assert_eq!(t.iter().map(|v| v["t"].as_u64().unwrap()).collect::<Vec<_>>(), (2..5).collect::<Vec<_>>());
        assert_eq!(tail(&p, 100).len(), 5);
        assert!(tail(&temp("nothing"), 3).is_empty());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn a_full_ledger_rotates_and_the_tail_spans_both_files() {
        let p = temp("rotate");
        {
            let mut l = Ledger::open(&p).unwrap();
            l.size = MAX; // pretend it is full
            l.log(&json!({"t": 1}));
            assert_eq!(l.size, 0);
            l.log(&json!({"t": 2}));
        }
        assert!(older(&p).is_file() && fs::metadata(&p).unwrap().len() < 40);
        let t = tail(&p, 5);
        assert_eq!(t.iter().map(|v| v["t"].as_u64().unwrap()).collect::<Vec<_>>(), (1..=2).collect::<Vec<_>>());
        let _ = fs::remove_file(&p);
        let _ = fs::remove_file(older(&p));
    }

    #[test]
    fn a_torn_or_empty_line_is_skipped() {
        let p = temp("torn");
        fs::write(&p, "{\"t\":1}\n\nnot json\n{\"t\":3}\n").unwrap();
        let t = tail(&p, 10);
        assert_eq!(t.iter().map(|v| v["t"].as_u64().unwrap()).collect::<Vec<_>>(), (1..=3).step_by(2).collect::<Vec<_>>());
        let _ = fs::remove_file(&p);
    }
}
