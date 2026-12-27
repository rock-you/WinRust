//! Record what the shell actually copied, before the next item or conflict prompt.
use super::{Outcome, perform, portable::name_of};
use crate::undo::copies::Tracker;
use std::path::PathBuf;
use windows::{core::*, Win32::UI::Shell::*};

#[implement(IFileOperationProgressSink)]
struct CopySink {
    dir: PathBuf,
    tracker: Tracker,
}

impl IFileOperationProgressSink_Impl for CopySink_Impl {
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        if hr.is_ok() && hr != COPYENGINE_S_USER_IGNORED && hr != COPYENGINE_S_MERGE
            && let Some(path) = new.ok().ok().and_then(|it| unsafe { name_of(it, SIGDN_FILESYSPATH) }).map(PathBuf::from)
            {
            // by the number of parts: `dir` may be spelled short (8.3) and the new path in full
            let rel: PathBuf = path.components().skip(self.dir.components().count()).collect();
            self.tracker.copied(&rel, &path);
        }
        Ok(())
    }
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

pub(super) unsafe fn run(fo: IFileOperation, dir: &std::path::Path, tracker: Option<&Tracker>) -> Outcome {
    let Some(tracker) = tracker else { return unsafe { perform(fo) } };
    let sink: IFileOperationProgressSink = CopySink { dir: dir.to_owned(), tracker: tracker.clone() }.into();
    // A provider without progress events gets no verified entries. Undo leaves them alone.
    unsafe {
        let cookie = fo.Advise(&sink).ok();
        let outcome = perform(fo.clone());
        if let Some(cookie) = cookie { let _ = fo.Unadvise(cookie); }
        outcome
    }
}
