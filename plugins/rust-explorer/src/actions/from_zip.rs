//! rust-explorer: things inside a .zip as files on disk, for the clipboard, a drag and "open".

use super::*;

/// Things from an archive as real files in a temp folder: the clipboard, drag and "open with" need files on disk. One path per name.
/// Folders of earlier days are cleaned up here.
pub(crate) fn materialize(arc: &Path, names: &[String]) -> Result<Vec<PathBuf>, String> {
    let out = temp_out();
    zipx::extract_some(arc, names, &out)?;
    Ok(taken_out(&out, names))
}

/// A new temp folder for things from an archive.
fn temp_out() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = env::temp_dir().join("WinRust-zip");
    clean_old(&root, std::time::SystemTime::now());
    // never into a folder an earlier run (same process id) left behind
    loop {
        let out = root.join(format!("{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
        if !out.exists() { break out; }
    }
}

/// `names` are in the temp folder `out` now: one path for each.
pub(crate) fn taken_out(out: &Path, names: &[String]) -> Vec<PathBuf> {
    let _ = fs::write(out.with_extension("done"), ""); // newer than anything just taken out
    // where the extraction put them: a name Windows cannot store was changed on the way out
    names.iter().filter_map(|n| zipx::safe_path(out, n.rsplit('/').next().unwrap_or(n)).ok().flatten()).collect()
}

/// Much to take out of an archive: a job with its progress and Cancel does it, then opens the file or fills the clipboard.
/// False: not in an archive, or small enough to do at once.
pub(super) fn taken_by_job(h: HWND, paths: &[PathBuf], open: bool) -> bool {
    const BIG: u64 = 32 << 20;
    let Some((arc, names)) = zip_names(paths).filter(|(arc, names)| zipx::size_of(arc, names) > BIG) else { return false };
    jobs::take_out(h as isize, arc, names, temp_out(), open);
    true
}

/// A drag needs the files on disk before it starts, and taking much out of an archive froze the window (#3529): the job
/// takes it out to the clipboard instead, and the user is told to paste.
pub(crate) fn drag_taken_by_job(h: HWND, paths: &[PathBuf]) -> bool {
    let busy = jobs::busy(); // then the job is refused with its own words
    if !taken_by_job(h, paths, false) { return false; }
    if !busy { warn(h, t!("Это слишком много, чтобы перетащить из архива сразу. Файлы распаковываются в буфер обмена: когда закончится, вставьте их (Ctrl+V).", "This is too much to drag out of the archive at once. It is being taken out to the clipboard: when that is done, paste it (Ctrl+V).", ar: "هذا أكبر من أن يُسحب من الأرشيف مباشرةً. يجري استخراجه إلى الحافظة: عند الانتهاء الصقه (Ctrl+V).", ja: "一度にドラッグして取り出すには大きすぎます。クリップボードに展開しています。完了したら貼り付けてください (Ctrl+V)。", pt: "É grande demais para arrastar do arquivo de uma vez. Está sendo extraído para a área de transferência: ao terminar, cole (Ctrl+V).", zh: "内容太大，无法直接从压缩包中拖出。正在解压到剪贴板：完成后请粘贴 (Ctrl+V)。", es: "Es demasiado para arrastrarlo del archivo de una vez. Se está extrayendo al portapapeles: cuando termine, péguelo (Ctrl+V).", tw: "內容太大，無法直接從壓縮檔中拖出。正在解壓縮到剪貼簿：完成後請貼上 (Ctrl+V)。", uk: "Це забагато, щоб перетягнути з архіву одразу. Файли розпаковуються в буфер обміну: коли завершиться, вставте їх (Ctrl+V).", fr: "C’est trop volumineux pour être glissé hors de l’archive d’un coup. L’extraction vers le presse-papiers est en cours : une fois terminée, collez (Ctrl+V).", de: "Das ist zu viel, um es direkt aus dem Archiv zu ziehen. Es wird in die Zwischenablage entpackt: danach einfügen (Strg+V).", tr: "Arşivden tek seferde sürüklemek için fazla büyük. Panoya çıkarılıyor: bitince yapıştırın (Ctrl+V).", pl: "To za dużo, by przeciągnąć z archiwum od razu. Trwa wypakowywanie do schowka: po zakończeniu wklej (Ctrl+V).", cs: "Na přetažení z archivu najednou je toho příliš. Rozbaluje se do schránky: po dokončení vložte (Ctrl+V).", ko: "압축 파일에서 한 번에 끌어내기에는 너무 큽니다. 클립보드로 압축을 푸는 중입니다. 끝나면 붙여넣으세요(Ctrl+V).")); }
    true
}

/// Copy / Cut of `paths`, things in an archive too.
pub(crate) fn copy_paths(h: HWND, paths: &[PathBuf], cut: bool) {
    if taken_by_job(h, paths, false) { return; }
    match real_paths(paths) {
        Ok(p) => if let Err(e) = sh::clip_set(h, &p, cut && !in_zip()) { warn(h, &e.message()) },
        Err(e) => warn(h, &e),
    }
}

/// Only a completion marker gives us a baseline. Directory creation time cannot tell us
/// whether someone edited a file during the first minute after extraction.
pub(super) fn clean_old(root: &Path, now: std::time::SystemTime) {
    use std::os::windows::fs::MetadataExt;
    use winrust_common::zip_temp::{remove_extraction, zip_marker};
    let Some(before) = now.checked_sub(std::time::Duration::from_secs(86_400)) else { return };
    if !std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0) { return; }
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(zip_marker) {
            let _ = remove_extraction(&entry.path(), Some(before));
        }
    }
}

/// `paths` as files on disk: unchanged, or taken out of the archive they are in first.
pub(crate) fn real_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    match zip_names(paths) {
        Some((arc, names)) => materialize(&arc, &names),
        None => Ok(paths.to_vec()),
    }
}

/// Such a job is done: the file opens, or the files are on the clipboard.
pub(crate) fn taken(h: HWND, mut files: Vec<PathBuf>, open: bool) {
    if open { unsafe { activate(h, files.remove(0), false) } } else if let Err(e) = sh::clip_set(h, &files, false) { warn(h, &e.message()) }
}
