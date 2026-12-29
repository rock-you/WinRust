use std::path::PathBuf;
use winrust_common::install::{dev_progress_file, new_dev_progress_op_id, write_dev_progress_in};

/// Ownership-checked RAII progress guard: every update, finalization, and drop respects `op_id`
/// so a superseded or older installer can never overwrite a newer concurrent operation's progress.
pub(crate) struct DevProgressGuard {
    path: PathBuf,
    op_id: String,
    finished: bool,
    disowned: bool,
}

impl DevProgressGuard {
    #[allow(dead_code)]
    pub(crate) fn start(pct: u8, stage: &str) -> Self {
        Self::start_in(dev_progress_file(), pct, stage)
    }
    pub(crate) fn start_in(path: PathBuf, pct: u8, stage: &str) -> Self {
        let op_id = new_dev_progress_op_id();
        let _ = write_dev_progress_in(&path, &op_id, false, true, pct, stage, None);
        Self { path, op_id, finished: false, disowned: false }
    }
    #[allow(dead_code)]
    pub(crate) fn op_id(&self) -> &str { &self.op_id }
    #[allow(dead_code)]
    pub(crate) fn is_finished(&self) -> bool { self.finished }
    pub(crate) fn step(&self, pct: u8, stage: &str) {
        if !self.disowned {
            let _ = write_dev_progress_in(&self.path, &self.op_id, true, true, pct, stage, None);
        }
    }
    pub(crate) fn disown(&mut self) {
        self.disowned = true;
        self.finished = true;
    }
    pub(crate) fn finish_ok(&mut self, stage: &str) {
        self.finished = true;
        if !self.disowned {
            let _ = write_dev_progress_in(&self.path, &self.op_id, true, false, 100, stage, None);
        }
    }
    pub(crate) fn finish_err(&mut self, stage: &str, err: &str) {
        self.finished = true;
        if !self.disowned {
            let _ = write_dev_progress_in(&self.path, &self.op_id, true, false, 0, stage, Some(err));
        }
    }
}

impl Drop for DevProgressGuard {
    fn drop(&mut self) {
        if !self.finished && !self.disowned {
            let _ = write_dev_progress_in(&self.path, &self.op_id, true, false, 0, "Failed", Some("Installation ended unexpectedly"));
        }
    }
}
