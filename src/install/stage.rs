//! Staging folder upkeep for `with_payload`: the plain-folder check on `home`, sweeping the leftovers of
//! dead installers (current and pre-#3657 names), and creating a fresh folder per run.
use crate::*;
use super::stage_dir;

/// `home` must be a plain folder, not a junction a planted link could redirect the staged exes through.
pub(crate) fn require_plain(home: &Path) -> Result<(), String> {
    match super::owned::plain_dir(home) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("{}: {}", home.display(), std::io::ErrorKind::NotFound)),
        Err(e) => Err(e),
    }
}

fn sweep(dir: &Path, pid_of: impl Fn(&str) -> Option<u32>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Some(pid) = pid_of(&e.file_name().to_string_lossy()) else { continue };
        if pid != std::process::id() && super::put::staging::owner_gone(pid) && super::owned::plain_dir(&e.path()) == Ok(true)
            && let Err(err) = fs::remove_dir_all(e.path())
        {
            log(&format!("with_payload: could not remove {}: {err}", e.path().display()));
        }
    }
}

/// Staging folders of installers that are gone (a killed run, a cleanup an antivirus held up): the current
/// name under `home`, and the pre-#3657 name at the Program Files root. Only a plain folder with our exact
/// name and a dead PID goes: a live installer's folder stays, a junction is never recursed into (#3657).
pub(crate) fn sweep_staging(home: &Path, root: &Path) {
    sweep(home, stage_dir::staging_pid);
    sweep(root, stage_dir::legacy_pid);
}

/// A fresh folder per run, never a reused one: a leftover of a killed run at a recycled PID (or a planted
/// junction) must not be written into. `create_dir` fails on anything already there; the nonce moves on.
pub(crate) fn fresh_dir(home: &Path) -> Result<PathBuf, String> {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs().saturating_mul(1_000_000_000).saturating_add(d.subsec_nanos() as u64));
    for n in 0..64u64 {
        let d = stage_dir::staging_dir(home, std::process::id(), nonce.wrapping_add(n));
        match fs::create_dir(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", d.display())),
        }
    }
    Err(tf!("не удалось создать временную папку в {}", "could not create a temporary folder in {}", ar: "تعذر إنشاء مجلد مؤقت في {}", ja: "{} に一時フォルダーを作成できませんでした", pt: "não foi possível criar uma pasta temporária em {}", zh: "无法在 {} 中创建临时文件夹", es: "no se pudo crear una carpeta temporal en {}", de: "Temporärer Ordner konnte in {} nicht erstellt werden", fr: "impossible de créer un dossier temporaire dans {}", tr: "{} içinde geçici klasör oluşturulamadı", tw: "無法在 {} 建立暫存資料夾", uk: "не вдалося створити тимчасову папку в {}", pl: "nie można utworzyć folderu tymczasowego w {}", cs: "dočasnou složku v {} se nepodařilo vytvořit", ko: "{}에 임시 폴더를 만들 수 없습니다", home.display()))
}

/// Deletes the staging folder. A failure is logged; the next run's sweep retries it.
pub(crate) fn discard(d: &Path) {
    if let Err(e) = fs::remove_dir_all(d) {
        log(&format!("with_payload: could not remove {}: {e} (swept on the next run)", d.display()));
    }
}

/// Takes `home` away again when this run created it: the trial promises nothing left in Program Files.
/// `remove_dir` only succeeds while the folder is empty, so a journal folder or a leftover still inside
/// keeps it, silently; anything else is logged.
pub(crate) fn discard_new_home(home: &Path, existed: bool) {
    if !existed && let Err(e) = fs::remove_dir(home) && !matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty) {
        log(&format!("with_payload: could not remove {}: {e}", home.display()));
    }
}
