use std::{io, path::{Path, PathBuf}};

/// The screens with a picture of their own: `monitor key<TAB>file`, one per line.
fn screens_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\wallpaper-screens.txt"))
}

fn parse_screens(s: &str) -> Vec<(String, PathBuf)> {
    s.lines().filter_map(|l| l.split_once('\t')).filter(|(k, p)| !k.is_empty() && !p.is_empty()).map(|(k, p)| (k.to_owned(), PathBuf::from(p))).collect()
}

/// No file means no per-screen pictures. Read errors and invalid UTF-8 must not look like an empty list on update.
fn read_screens(f: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let bytes = match std::fs::read(f) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        r => r?,
    };
    let text = std::str::from_utf8(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if text.trim_start_matches('\u{feff}').lines().any(|line| !line.is_empty() && line.split_once('\t').is_none_or(|(key, path)| key.trim().is_empty() || key.contains(['\r', '\0']) || path.is_empty() || path.contains(['\t', '\r', '\0']))) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(parse_screens(text.trim_start_matches('\u{feff}')))
}

/// The desktop polls this file, so replace it atomically instead of exposing a partial list.
fn write_screens(f: &Path, list: &[(String, PathBuf)]) -> io::Result<()> {
    let (Some(dir), Some(name)) = (f.parent(), f.file_name()) else { return Err(io::ErrorKind::InvalidInput.into()) };
    crate::style::write_atomic(dir, &name.to_string_lossy(), &list.iter().map(|(k, p)| format!("{k}\t{}\n", p.display())).collect::<String>())
}

pub fn screens() -> Vec<(String, PathBuf)> {
    screens_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| parse_screens(s.trim_start_matches('\u{feff}'))).unwrap_or_default()
}

/// Gives the screen `key` its own picture and keeps other screens' pictures. An unreadable list is never overwritten.
pub fn set_screen(key: &str, p: &Path) -> io::Result<()> {
    let f = screens_file().ok_or(io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(f.parent().unwrap_or(&f))?;
    set_screen_at(&f, key, p)?;
    super::end_slideshow();
    Ok(())
}

fn set_screen_at(f: &Path, key: &str, p: &Path) -> io::Result<()> {
    let path = p.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    if key.trim().is_empty() || key.contains(['\t', '\r', '\n', '\0']) || path.is_empty() || path.contains(['\t', '\r', '\n', '\0']) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut list = read_screens(f)?;
    list.retain(|(k, _)| !k.eq_ignore_ascii_case(key));
    list.push((key.to_owned(), p.to_owned()));
    write_screens(f, &list)
}

/// Every screen shows the common picture again.
pub fn clear_screens() -> io::Result<()> {
    match screens_file().map(std::fs::remove_file) {
        Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Apply a common wallpaper without losing per-screen pictures if Windows refuses the new picture.
pub fn set_everywhere(path: &str) -> io::Result<()> {
    let f = screens_file().ok_or(io::ErrorKind::NotFound)?;
    everywhere(&f, || {
        if super::set(path) { Ok(()) } else { Err(io::Error::last_os_error()) }
    })
}

/// Clear overrides only after Windows accepts the new picture.
fn everywhere(f: &Path, set: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    set()?;
    match std::fs::remove_file(f) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::atomic::{AtomicUsize, Ordering}, time::{SystemTime, UNIX_EPOCH}};

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            let d = std::env::temp_dir().join(format!("winrust-wallpaper-screens-{name}-{}-{time}-{id}", std::process::id()));
            std::fs::create_dir(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0.join("list.txt"));
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    fn pair(k: &str, p: &str) -> (String, PathBuf) { (k.into(), p.into()) }

    #[test]
    fn screen_parser_keeps_its_existing_valid_line_behavior() {
        let list = parse_screens("A\tC:\\a b.png\r\nbroken line\n\tC:\\x.png\nB\tC:\\b.jpg\n");
        assert_eq!(list, [pair("A", r"C:\a b.png"), pair("B", r"C:\b.jpg")]);
    }

    #[test]
    fn per_screen_update_is_atomic_and_refuses_to_replace_an_unreadable_list() {
        let d = Dir::new("set");
        let f = d.0.join("list.txt");
        set_screen_at(&f, "A", Path::new(r"C:\a.png")).unwrap();
        set_screen_at(&f, "B", Path::new(r"C:\b.jpg")).unwrap();
        set_screen_at(&f, "a", Path::new(r"C:\new.png")).unwrap();
        assert_eq!(read_screens(&f).unwrap(), [pair("B", r"C:\b.jpg"), pair("a", r"C:\new.png")]);
        for bad in ["", " ", "a\tb", "a\nb"] { assert!(set_screen_at(&f, bad, Path::new(r"C:\x.png")).is_err()); }
        for bad in ["", "a\tb", "a\nb"] { assert!(set_screen_at(&f, "A", Path::new(bad)).is_err()); }
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1);
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 4).open(&f).unwrap();
        assert!(set_screen_at(&f, "A", Path::new(r"C:\x.png")).is_err());
        drop(held);
        assert_eq!(read_screens(&f).unwrap().len(), 2);
    }

    #[test]
    fn common_wallpaper_failure_does_not_touch_the_per_screen_file() {
        let d = Dir::new("every");
        let f = d.0.join("list.txt");
        let original = b"A\tC:\\a.png\nlegacy line\n";
        std::fs::write(&f, original).unwrap();
        let result = everywhere(&f, || Err(io::ErrorKind::Other.into()));
        assert!(result.is_err());
        assert_eq!(std::fs::read(&f).unwrap(), original);
        everywhere(&f, || Ok(())).unwrap();
        assert!(!f.exists());
    }

    #[test]
    fn malformed_lists_are_preserved_when_an_update_is_attempted() {
        let d = Dir::new("invalid-utf8");
        let f = d.0.join("list.txt");
        for original in [b"A\tC:\\a.png\n\xff".as_slice(), b"broken line\n", b" \tpath", b"A\tbroken\tpath", b"A\t"] {
            std::fs::write(&f, original).unwrap();
            assert!(set_screen_at(&f, "B", Path::new(r"C:\b.png")).is_err());
            assert_eq!(std::fs::read(&f).unwrap(), original);
        }
    }
}
