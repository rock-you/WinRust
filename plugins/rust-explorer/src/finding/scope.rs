use super::*;

/// Asks the rust-search service of drive `d` (see plugins/rust-search): terms in, one path per line out.
/// None = no service for that drive or no access (its pipe is admin-only unless started with --allow).
pub(crate) fn ask(d: char, q: &str) -> Option<String> {
    use std::{fs::OpenOptions, io::{Read, Write}};
    let mut p = OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\rs-search-{d}")).ok()?;
    p.write_all(q.as_bytes()).ok()?;
    let (mut out, mut chunk) = (Vec::new(), [0u8; 1 << 16]);
    // the server ends its reply by hanging up, which surfaces as a read error: treat any error as EOF
    while let Ok(n @ 1..) = p.read(&mut chunk) { out.extend_from_slice(&chunk[..n]); }
    Some(String::from_utf8_lossy(&out).into_owned())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SearchScope {
    Folder,
    Drive,
    All,
}

/// Drive letter (`'C'`, `'D'`, ...) of a local disk path, if it has one.
pub(crate) fn drive_of(dir: &Path) -> Option<char> {
    use std::path::{Component, Prefix};
    match dir.components().next()? {
        Component::Prefix(p) => match p.kind() {
            Prefix::Disk(b) | Prefix::VerbatimDisk(b) => Some((b as char).to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn is_drive_root(dir: &Path) -> bool {
    drive_of(dir).is_some() && dir.parent().is_none()
}

/// Resolves the active scope for `dir`: This PC can only search all drives, a drive root promotes
/// `Folder` to `Drive`, and paths without a drive letter fall back from `Drive` to `Folder`.
pub(crate) fn effective_scope(preferred: SearchScope, dir: &Path) -> SearchScope {
    if this_pc(dir) { return SearchScope::All; }
    match preferred {
        SearchScope::Folder if is_drive_root(dir) => SearchScope::Drive,
        SearchScope::Drive if drive_of(dir).is_none() => SearchScope::Folder,
        other => other,
    }
}

/// Cycles to the next usable scope for `dir`.
pub(crate) fn next_scope(current: SearchScope, dir: &Path) -> SearchScope {
    if this_pc(dir) { return SearchScope::All; }
    if is_drive_root(dir) {
        return match current {
            SearchScope::Drive => SearchScope::All,
            _ => SearchScope::Drive,
        };
    }
    if drive_of(dir).is_none() {
        return match current {
            SearchScope::Folder => SearchScope::All,
            _ => SearchScope::Folder,
        };
    }
    match current {
        SearchScope::Folder => SearchScope::Drive,
        SearchScope::Drive => SearchScope::All,
        SearchScope::All => SearchScope::Folder,
    }
}

pub(crate) fn search_hint(scope: SearchScope, dir: &Path) -> String {
    match effective_scope(scope, dir) {
        SearchScope::Folder => {
            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name.is_empty() {
                t!("Поиск в этой папке", "Search in this folder", ja: "このフォルダー内を検索", pt: "Pesquisar nesta pasta", zh: "在此文件夹中搜索", es: "Buscar en esta carpeta", de: "In diesem Ordner suchen", fr: "Rechercher dans ce dossier", tr: "Bu klasörde ara", tw: "在此資料夾中搜尋", ko: "이 폴더에서 검색", uk: "Пошук у цій теці").into()
            } else {
                tf!("Поиск в «{}»", "Search in {}", ja: "{} 内を検索", pt: "Pesquisar em {}", zh: "在 {} 中搜索", es: "Buscar en {}", de: "In {} suchen", fr: "Rechercher dans {}", tr: "{} içinde ara", tw: "在 {} 中搜尋", ko: "{}에서 검색", uk: "Пошук у «{}»", name)
            }
        }
        SearchScope::Drive => match drive_of(dir) {
            Some(d) => tf!("Поиск на диске {}:", "Search on {}:", ja: "{}: を検索", pt: "Pesquisar em {}:", zh: "在 {}: 中搜索", es: "Buscar en {}:", de: "Auf {}: suchen", fr: "Rechercher sur {} :", tr: "{}: üzerinde ara", tw: "在 {}: 中搜尋", ko: "{}:에서 검색", uk: "Пошук на диску {}:", d),
            None => t!("Поиск на этом диске", "Search on this drive", ja: "このドライブを検索", pt: "Pesquisar nesta unidade", zh: "在此驱动器中搜索", es: "Buscar en esta unidad", de: "Auf diesem Laufwerk suchen", fr: "Rechercher sur ce lecteur", tr: "Bu sürücüde ara", tw: "在此磁碟機中搜尋", ko: "이 드라이브에서 검색", uk: "Пошук на цьому диску").into(),
        },
        SearchScope::All => t!("Поиск файлов на всех дисках", "Search files on every drive", ja: "すべてのドライブのファイルを検索", pt: "Pesquisar arquivos em todas as unidades", zh: "在所有驱动器中搜索文件", es: "Buscar archivos en todas las unidades", de: "Dateien auf allen Laufwerken suchen", fr: "Rechercher des fichiers sur tous les lecteurs", tr: "Tüm sürücülerde dosya ara", tw: "在所有磁碟機中搜尋檔案", ko: "모든 드라이브에서 파일 검색", uk: "Пошук файлів на всіх дисках").into(),
    }
}

pub(crate) fn scope_chip_label(scope: SearchScope, dir: &Path) -> String {
    match effective_scope(scope, dir) {
        SearchScope::Folder => t!("Эта папка", "This folder", ja: "このフォルダー", pt: "Esta pasta", zh: "当前文件夹", es: "Esta carpeta", de: "Dieser Ordner", fr: "Ce dossier", tr: "Bu klasör", tw: "目前資料夾", ko: "이 폴더", uk: "Ця тека").into(),
        SearchScope::Drive => match drive_of(dir) {
            Some(d) => tf!("Диск {}:", "{}: drive", ja: "{}: ドライブ", pt: "Unidade {}:", zh: "{}: 驱动器", es: "Unidad {}:", de: "Laufwerk {}:", fr: "Lecteur {} :", tr: "{}: sürücüsü", tw: "{}: 磁碟機", ko: "{}: 드라이브", uk: "Диск {}:", d),
            None => t!("Этот диск", "This drive", ja: "このドライブ", pt: "Esta unidade", zh: "当前驱动器", es: "Esta unidad", de: "Dieses Laufwerk", fr: "Ce lecteur", tr: "Bu sürücü", tw: "目前磁碟機", ko: "이 드라이브", uk: "Цей диск").into(),
        },
        SearchScope::All => t!("Все диски", "All drives", ja: "全ドライブ", pt: "Todas as unidades", zh: "所有驱动器", es: "Todas las unidades", de: "Alle Laufwerke", fr: "Tous les lecteurs", tr: "Tüm sürücüler", tw: "所有磁碟機", ko: "모든 드라이브", uk: "Усі диски").into(),
    }
}

/// True for a path inside any drive's Recycle Bin (`$Recycle.Bin\<SID>\$R…`): deleted files are never search hits.
pub(super) fn in_recycle_bin(path: &str) -> bool {
    path.split(['\\', '/']).any(|c| c.eq_ignore_ascii_case("$Recycle.Bin"))
}

pub(super) fn query_pipes(drives: impl IntoIterator<Item = char>, q: &str) -> (Vec<Row>, String, bool) {
    let mut rows = vec![];
    let mut more = String::new();
    let mut indexed = false;
    // Ask the service to drop the Recycle Bin itself (one exclusion line after the query, common/src/search.rs `request`),
    // so deleted files cannot fill its 100-row cut. A service from before exclusions returns nothing for such a request:
    // ask the plain query then and filter here.
    let request = format!("{q}\n\\$Recycle.Bin");
    for d in drives {
        let reply = match ask(d, &request) {
            Some(r) if !r.trim().is_empty() => r,
            Some(_) => match ask(d, q) { Some(r) => r, None => continue },
            None => continue,
        };
        indexed = true;
        for line in reply.lines() {
            if line.starts_with("... ") { more = format!(", {}", line.trim_start_matches("... ")); continue; }
            if in_recycle_bin(line) { continue; }
            let m = fs::metadata(line).ok();
            rows.push(row(line.to_string(), m.as_ref()));
        }
    }
    (rows, more, indexed)
}
