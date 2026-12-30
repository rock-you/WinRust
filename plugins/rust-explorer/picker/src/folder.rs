//! The folder chooser: WinRust Explorer's where it stands in for Windows Explorer, else the Windows one.
use super::*;

/// A folder on disk, None when cancelled. `title` in place of "Select folder"; `start` in place of where the last one was chosen.
pub fn choose_folder(owner: HWND, title: Option<&str>, start: Option<&Path>) -> Option<PathBuf> {
    let choice=if winrust_common::replacement_file_manager().is_some() {
        let last=LAST.with_borrow(Clone::clone);
        show(owner,start.or(last.as_deref()),&[],false,title)
    } else { Choice::Windows };
    finish(owner,choice,|| unsafe { windows_folder(owner,title,start) })
}

/// The Explorer window of Windows, not the small tree of SHBrowseForFolder.
unsafe fn windows_folder(owner: HWND, title: Option<&str>, start: Option<&Path>) -> Option<PathBuf> {
    use windows::{Win32::{System::Com::*, UI::Shell::*},core::HSTRING};
    let _=CoInitializeEx(None,COINIT_APARTMENTTHREADED);
    let d:IFileOpenDialog=CoCreateInstance(&FileOpenDialog,None,CLSCTX_INPROC_SERVER).ok()?;
    d.SetOptions(d.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
    if let Some(title)=title { let _=d.SetTitle(&HSTRING::from(title)); }
    if let Some(item)=start.and_then(|p| SHCreateItemFromParsingName::<_,_,IShellItem>(&HSTRING::from(p),None).ok()) { let _=d.SetFolder(&item); }
    d.Show(Some(windows::Win32::Foundation::HWND(owner as _))).ok()?;
    let path=d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let folder=path.to_string().ok().map(PathBuf::from);
    CoTaskMemFree(Some(path.0 as _));
    folder
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration,Instant};

    /// The actual window on a private, never switched-to desktop, driven as a user would.
    #[test]
    #[ignore="creates an isolated Windows desktop"]
    fn a_new_folder_is_named_opened_and_chosen() {
        use windows_sys::Win32::System::{StationsAndDesktops::*,Threading::GetCurrentThreadId};
        let root=std::env::temp_dir().join(format!("winrust-picker-{}-folders",std::process::id()));
        for name in ["One","Two"] { std::fs::create_dir_all(root.join(name)).unwrap(); }
        std::fs::write(root.join("file.txt"),"x").unwrap();
        let shots=root.join("Shots");
        unsafe {
            let desk=CreateDesktopW(w(&format!("FolderTest{}",std::process::id())).as_ptr(),null(),null(),0,GENERIC_ALL,null());
            assert!(!desk.is_null());
            let saved=GetThreadDesktop(GetCurrentThreadId());
            assert_ne!(SetThreadDesktop(desk),0);
            let (desktop,at,made)=(desk as isize,root.clone(),shots.clone());
            let user=std::thread::spawn(move || {
                assert_ne!(SetThreadDesktop(desktop as _),0);
                let start=Instant::now();
                let until=|what:&str,done:&dyn Fn()->bool| while !done() {
                    if start.elapsed()>Duration::from_secs(20) { // the dialog must not outlive a failed step
                        PostMessageW(FindWindowW(w(CLASS).as_ptr(),null()),WM_CLOSE,0,0);
                        panic!("{what}");
                    }
                    std::thread::sleep(Duration::from_millis(2));
                };
                until("a window",&|| { let h=FindWindowW(w(CLASS).as_ptr(),null()); !h.is_null() && IsWindowVisible(h)!=0 });
                let h=FindWindowW(w(CLASS).as_ptr(),null());
                let press=|id:i32| { PostMessageW(h,WM_COMMAND,id as usize,0); };
                let field=|id| { // text() asks another thread's control for nothing
                    let mut b=[0u16;1024];
                    let n=SendDlgItemMessageW(h,id,WM_GETTEXT,b.len(),b.as_mut_ptr() as _);
                    String::from_utf16_lossy(&b[..n as usize])
                };
                let rows=|| SendDlgItemMessageW(h,LIST,LB_GETCOUNT,0,0);
                until("the open folder is the choice",&|| field(NAME)==at.to_string_lossy());
                assert_eq!(rows(),2,"folders only");
                press(LAST_PLACE);
                until("the drives",&|| field(LOCATION)==shown(Path::new(THIS_PC)) && rows()>0);
                press(IDOK); // This PC is no folder
                press(BACK);
                until("back",&|| field(NAME)==at.to_string_lossy());
                press(NEW);
                until("a name to type over",&|| field(NAME)==new_folder());
                assert!(!made.exists());
                SendDlgItemMessageW(h,NAME,WM_SETTEXT,0,w("Shots").as_ptr() as _);
                press(IDOK);
                until("the new folder is open",&|| field(LOCATION)==made.to_string_lossy());
                press(IDOK);
            });
            let choice=show(null_mut(),Some(&root),&[],false,None);
            user.join().unwrap();
            assert_eq!(choice,Choice::File(shots));
            SetThreadDesktop(saved);
            CloseDesktop(desk);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
