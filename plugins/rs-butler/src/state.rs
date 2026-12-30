//! The state file: the machine as the butler sees it now, rewritten every minute, read by `--status` and by anything else
//! that wants to know without asking a process (atomic, so a reader never sees half of it).
use serde_json::Value;
use std::path::Path;

pub fn write(path: &Path, state: &Value) -> Result<(), String> {
    winrust_common::binstore::write_atomic(path, state.to_string().as_bytes())
}

pub fn read(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_state_round_trips_and_a_missing_one_is_none() {
        let p = std::env::temp_dir().join(format!("rs-butler-state-{}.json", std::process::id()));
        let _ = std::fs::remove_file(winrust_common::binstore::bak_path(&p));
        assert!(read(&p).is_none());
        write(&p, &json!({"t": 7, "cpu": 12})).unwrap();
        assert_eq!(read(&p), Some(json!({"t": 7, "cpu": 12})));
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(winrust_common::binstore::bak_path(&p));
    }
}
