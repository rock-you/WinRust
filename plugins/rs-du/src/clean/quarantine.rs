use super::{QUAR_DAYS, linked, now, size_of, subdirs};
use crate::*;

fn qroot(drive: char) -> PathBuf { PathBuf::from(format!(r"{}:\.rs-du-quarantine", drive.to_ascii_uppercase())) }

/// The list of quarantined items lives next to rs-du.exe (Program Files, admin-only), not in the quarantine folder: under a
/// drive root any user can create and edit files, and a forged row would make this elevated process delete or move any path.
fn mpath(drive: char) -> PathBuf {
    env::current_exe().expect("exe path").with_file_name(format!("quarantine-{}.tsv", drive.to_ascii_uppercase()))
}

/// The drives with a non-empty list of quarantined items.
pub fn quarantined() -> Vec<char> {
    ('A'..='Z').filter(|&d| non_empty_list(&mpath(d))).collect()
}

pub(crate) fn non_empty_list(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.len() > 0)
}

/// Closes the quarantine folder to everyone but administrators and SYSTEM (inherited from a drive root, users could edit it).
/// The owner goes too: whoever created the folder first could otherwise grant themselves access again.
fn lock(root: &Path) {
    static DONE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(vec![]); // one folder on every drive
    let mut done = DONE.lock().unwrap();
    if !done.iter().any(|d| d == root) {
        done.push(root.into());
        let icacls = winrust_common::launch::system_program("icacls");
        let run = |args: &[&str]| { let _ = std::process::Command::new(&icacls).arg(root).args(args).output(); };
        run(&["/setowner", "*S-1-5-32-544", "/Q"]);
        run(&["/inheritance:r", "/grant:r", "*S-1-5-32-544:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F", "/Q"]);
    }
}

pub(super) fn quarantine(p: &Path, stamp: u64, n: usize) -> bool {
    let drive = p.to_string_lossy().chars().next().unwrap_or('C');
    let Some(list) = LockedList::open(mpath(drive)) else { return false };
    let root = qroot(drive);
    if linked(&root) { return false; } // before icacls, which would change the target's access list
    if fs::create_dir_all(&root).is_err() { return false; }
    lock(&root);
    list.store(&root, p, stamp, n)
}

/// The hourly purge, restore and cleaner run in separate processes. Lock a stable sibling:
/// save replaces the list itself, and a lock on the old file would not cover its replacement.
struct LockedList {
    path: PathBuf,
    _guard: fs::File,
}

impl LockedList {
    fn open(path: PathBuf) -> Option<Self> {
        let result = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
            .open(path.with_extension("lock")).and_then(|f| { f.lock()?; Ok(f) });
        match result {
            Ok(guard) => Some(Self { path, _guard: guard }),
            Err(e) => { eprintln!("{}: {e}", path.display()); None }
        }
    }

    fn store(&self, root: &Path, p: &Path, stamp: u64, n: usize) -> bool {
        // Each process starts numbering at one, and the timestamp has only second precision.
        let dir = root.join(format!("{stamp}-{}", std::process::id()));
        let to = dir.join(format!("{n}_{}", p.file_name().unwrap_or_default().to_string_lossy()));
        if fs::create_dir_all(&dir).is_err() || linked(&dir) || !matches!(to.try_exists(), Ok(false)) { return false; }
        // Flush the row before moving. Keep the lock until the file is in place so purge cannot prune the row.
        self.append_row(|f| writeln!(f, "{stamp}\t{}\t{}", p.display(), to.display())).is_ok()
            && fs::rename(p, &to).is_ok()
    }

    fn append_row(&self, write: impl FnOnce(&mut fs::File) -> std::io::Result<()>) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind, Read, Seek, SeekFrom};
        let mut f = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&self.path)?;
        let len = f.metadata()?.len();
        // An interrupted append can leave half a row. Joining the next row to it
        // would move another file without a usable restore path. Leave both alone.
        if len != 0 {
            f.seek(SeekFrom::End(-1))?;
            let mut last = [0];
            f.read_exact(&mut last)?;
            if last[0] != b'\n' { return Err(Error::from(ErrorKind::InvalidData)); }
        }
        // The drive lock covers the end check, the write and any rollback.
        write(&mut f).and_then(|_| f.sync_all()).inspect_err(|_| {
            let _ = f.set_len(len).and_then(|_| f.sync_all());
        })
    }
}

type Row = (u64, PathBuf, PathBuf); // (when, original path, quarantined path)

/// Rows whose quarantined path is not inside this drive's quarantine folder are dropped: purge deletes that path.
pub(super) fn parse(text: &str, drive: char) -> Vec<Row> {
    let root = qroot(drive);
    text.lines().filter_map(|l| {
        let mut s = l.splitn(3, '\t');
        Some((s.next()?.parse().ok()?, s.next()?.into(), s.next()?.into()))
    }).filter(|r: &Row| r.2.starts_with(&root) && !r.2.components().any(|c| c == std::path::Component::ParentDir)
        // the original path is where restore mkdirs and renames to: the same bar as the quarantined side,
        // so a forged manifest row (the file sits next to the exe, see mpath) cannot aim it anywhere
        && r.1.is_absolute() && !r.1.components().any(|c| c == std::path::Component::ParentDir)).collect()
}

/// None when a list exists but cannot be read: treating that as empty would let `save` erase it.
fn manifest(drive: char) -> Option<(LockedList, Vec<Row>)> {
    let m = LockedList::open(mpath(drive))?;
    match read_list(&m.path) {
        Ok(text) => {
            let rows = parse(&text, drive);
            // an unplugged or locked volume looks like "nothing left": saving then would forget what it holds (#2652)
            if !rows.is_empty() {
                if let Err(e) = fs::metadata(qroot(drive)) { eprintln!("{}: {e}", qroot(drive).display()); return None; }
            }
            Some((m, rows))
        }
        Err(e) => { eprintln!("{}: {e}", m.path.display()); None }
    }
}

pub(super) fn read_list(m: &Path) -> std::io::Result<String> {
    match fs::read_to_string(m) { Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()), r => r }
}

pub(super) fn save(m: &Path, rows: &[Row]) {
    let tmp = m.with_extension("tmp"); // a cut-off write must not lose the list
    let _ = fs::write(&tmp, rows.iter().map(|(t, a, b)| format!("{t}\t{}\t{}\n", a.display(), b.display())).collect::<String>()).and_then(|_| fs::rename(&tmp, m));
}

pub(super) fn remove(p: &Path) { let _ = if p.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) }; }

/// Deletes quarantined items older than 30 days (all of them with `all`). This is when the space really comes back.
pub fn purge(drive: char, all: bool) {
    let Some((m, rows)) = manifest(drive) else { return };
    let (mut keep, mut freed) = (vec![], 0);
    for r in rows {
        if all || now().saturating_sub(r.0) > QUAR_DAYS * 86400 {
            if r.2.parent().is_some_and(linked) { keep.push(r); continue; }
            let before = size_of(&r.2);
            remove(&r.2);
            freed += before.saturating_sub(size_of(&r.2));
            if !r.2.exists() { continue; }
        }
        keep.push(r);
    }
    save(&m.path, &keep);
    for d in subdirs(&qroot(drive), |_| true) { let _ = fs::remove_dir(d); } // only empty ones go
    if freed > 0 { println!("{}", tf!("карантин очищен: освобождено {}", "quarantine emptied: {} freed", ar: "أُفرغ الحجر: حُرّرت {}", ja: "隔離を空にしました: {} を解放", pt: "quarentena esvaziada: {} liberados", zh: "隔离区已清空：释放了 {}", es: "cuarentena vaciada: {} liberados", de: "Quarantäne geleert: {} freigegeben", fr: "quarantaine vidée : {} libérés", tr: "karantina boşaltıldı: {} alan açıldı", tw: "隔離區已清空：已釋放 {}", uk: "карантин очищено: звільнено {}", pl: "opróżniono kwarantannę: zwolniono {}", human(freed))); }
}

/// Puts quarantined items back where they were.
pub fn restore(drive: char) {
    let Some((m, rows)) = manifest(drive) else { return };
    let mut keep = vec![];
    for r in rows {
        if !r.2.exists() { continue; }
        if r.1.exists() { println!("{}", tf!("не восстановлено (место занято): {}", "not restored (the place is taken): {}", ar: "لم يُستعَد (الموضع مشغول): {}", ja: "復元できません (場所が使われています): {}", pt: "não restaurado (o local está ocupado): {}", zh: "未恢复（原位置已被占用）：{}", es: "no restaurado (el lugar está ocupado): {}", de: "nicht wiederhergestellt (Ziel bereits belegt): {}", fr: "non restauré (l’emplacement est occupé) : {}", tr: "geri yüklenmedi (konum dolu): {}", tw: "未還原（原位置已有檔案）：{}", uk: "не відновлено (місце зайняте): {}", pl: "nie przywrócono (miejsce jest zajęte): {}", r.1.display())); keep.push(r); continue; }
        let moved = !r.2.parent().is_some_and(linked) && r.1.parent().is_some_and(|d| !linked(d) && fs::create_dir_all(d).is_ok()) && fs::rename(&r.2, &r.1).is_ok();
        println!("{} {}", if moved { t!("восстановлено", "restored", ar: "تمت الاستعادة", ja: "復元しました", pt: "restaurado", zh: "已恢复", es: "restaurado", de: "wiederhergestellt", fr: "restauré", tr: "geri yüklendi", tw: "已還原", uk: "відновлено", pl: "przywrócono") } else { t!("ОШИБКА", "FAILED", ar: "فشل", ja: "失敗", pt: "FALHOU", zh: "失败", es: "FALLÓ", de: "FEHLER", fr: "ÉCHEC", tr: "BAŞARISIZ", tw: "失敗", uk: "ПОМИЛКА", pl: "BŁĄD") }, r.1.display());
        if !moved { keep.push(r); }
    }
    save(&m.path, &keep);
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_the_manifest_does_not_release_the_drive_lock() {
        let dir = env::temp_dir().join(format!("rs-du-list-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("list.tsv");
        fs::write(&path, "old").unwrap();
        let list = LockedList::open(path.clone()).unwrap();
        let other = fs::OpenOptions::new().read(true).write(true).open(path.with_extension("lock")).unwrap();
        assert!(matches!(other.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
        save(&list.path, &[]);
        assert_eq!(read_list(&path).unwrap(), "");
        assert!(matches!(other.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
        drop(list);
        other.try_lock().unwrap();
        drop(other);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_reused_slot_cannot_replace_a_file_or_append_a_second_owner() {
        let dir = env::temp_dir().join(format!("rs-du-slot-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("list.tsv");
        let list = LockedList::open(path.clone()).unwrap();
        let src = dir.join("notes.txt");
        fs::write(&src, "first").unwrap();
        assert!(list.store(&dir, &src, 42, 1));
        let row = read_list(&path).unwrap();
        let held = PathBuf::from(row.trim_end().rsplit_once('\t').unwrap().1);
        fs::write(&src, "second").unwrap();
        assert!(!list.store(&dir, &src, 42, 1));
        assert_eq!(read_list(&path).unwrap(), row);
        assert_eq!(fs::read_to_string(held).unwrap(), "first");
        assert_eq!(fs::read_to_string(src).unwrap(), "second");
        drop(list);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unavailable_drive_keeps_its_list() {
        let Some(drive) = ('A'..='Z').find(|d| fs::metadata(format!(r"{d}:\")).is_err()) else { return };
        let row = format!("1\tC:\\gone.txt\t{}\n", qroot(drive).join(r"1\0_gone.txt").display());
        fs::write(mpath(drive), &row).unwrap();
        restore(drive);
        purge(drive, true);
        assert_eq!(fs::read_to_string(mpath(drive)).unwrap(), row);
        fs::remove_file(mpath(drive)).unwrap();
    }

    #[test]
    fn a_failed_append_rolls_back_only_the_partial_row() {
        let dir = env::temp_dir().join(format!("rs-du-write-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("list.tsv");
        let list = LockedList::open(path.clone()).unwrap();
        let first = b"40\told\tstored\n";
        fs::write(&path, first).unwrap();
        let result = list.append_row(|f| {
            f.write_all(b"41\tpart")?;
            Err(std::io::ErrorKind::StorageFull.into())
        });
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::StorageFull);
        assert_eq!(fs::read(&path).unwrap(), first);
        drop(list);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn interrupted_record_does_not_swallow_the_next_restore_path() {
        let dir = env::temp_dir().join(format!("rs-du-tail-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("list.tsv");
        let src = dir.join("notes.txt");
        let list = LockedList::open(path.clone()).unwrap();
        let first = b"40\told\tstored\n";
        fs::write(&src, "only copy").unwrap();
        for tail in [b"41\tunfinished".as_slice(), b"41\tname\tpartial", b"41\t\xe2\x82"] {
            let partial = [first.as_slice(), tail].concat();
            fs::write(&path, &partial).unwrap();
            assert!(!list.store(&dir, &src, 42, 1));
            assert_eq!(fs::read(&src).unwrap(), b"only copy");
            assert_eq!(fs::read(&path).unwrap(), partial);
        }
        // Once the incomplete record is repaired, a retry appends a separate row.
        fs::write(&path, first).unwrap();
        assert!(list.store(&dir, &src, 42, 1));
        let text = read_list(&path).unwrap();
        assert!(text.as_bytes().starts_with(first));
        assert_eq!(text.lines().count(), 2);
        let row = text.lines().nth(1).unwrap().split('\t').collect::<Vec<_>>();
        assert_eq!(row.len(), 3);
        assert_eq!(Path::new(row[1]), src);
        assert_eq!(fs::read(row[2]).unwrap(), b"only copy");
        drop(list);
        fs::remove_dir_all(dir).unwrap();
    }
}
