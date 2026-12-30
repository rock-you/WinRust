//! Where the butler keeps its files: `%LOCALAPPDATA%\WinRust\butler`.
use std::path::PathBuf;

pub fn dir() -> PathBuf {
    winrust_common::config::data_dir().join("butler")
}

/// What happened, and what was done about it: one JSON object a line.
pub fn ledger() -> PathBuf {
    dir().join("ledger.jsonl")
}

/// The machine as the butler sees it now, for `--status`: rewritten every minute.
pub fn state() -> PathBuf {
    dir().join("state.json")
}

/// A minute's vitals, a week back.
pub fn history() -> PathBuf {
    dir().join("history.bin")
}

/// Every drive's free space, a fortnight back.
pub fn volumes() -> PathBuf {
    dir().join("volumes.bin")
}

/// The owner's rules (`rules::TEMPLATE` is written there when the file does not exist yet).
pub fn rules() -> PathBuf {
    dir().join("rules.txt")
}
