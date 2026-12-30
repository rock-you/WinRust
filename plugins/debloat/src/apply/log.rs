//! One writer per undo file, held across the changes it records.
use std::{
    fs::{File, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};

pub(super) struct Log(File);

impl Log {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        // FILE_SHARE_READ | FILE_SHARE_DELETE: allow status reads and our empty-file cleanup,
        // but no other writer until the last change and its undo entry agree.
        let mut f = OpenOptions::new().create(true).write(true).truncate(false).share_mode(5).open(path)?;
        f.seek(SeekFrom::End(0))?;
        Ok(Self(f))
    }

    pub(super) fn line(&mut self, s: &str) -> Result<(), String> {
        writeln!(self.0, "{s}").and_then(|_| self.0.flush()).map_err(|e| e.to_string())
    }

    pub(super) fn len(&self) -> Result<u64, String> {
        self.0.metadata().map(|m| m.len()).map_err(|e| e.to_string())
    }

    /// Roll back through the same handle and resume writing at the new end.
    pub(super) fn cut(&mut self, len: u64) -> Result<(), String> {
        self.0.set_len(len).map_err(|e| e.to_string())?;
        self.0.seek(SeekFrom::Start(len)).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Keep the writer open until cleanup finishes so a new Apply cannot append in between.
    pub(super) fn finish(self, path: &Path) -> Result<(), String> {
        if self.len()? == 0 {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Logs an undo entry before `op` runs, and rolls it back if `op` returns `false`.
    pub(super) fn record(&mut self, entry: &str, op: impl FnOnce() -> bool) -> Result<bool, String> {
        let before = self.len()?;
        self.line(entry)?;
        let ok = op();
        if !ok { self.cut(before)?; }
        Ok(ok)
    }
}
