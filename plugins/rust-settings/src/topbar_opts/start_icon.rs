//! Custom Start button icon management in WinRust Settings (managed AppData copy + file picker).

use crate::*;
use std::path::{Path, PathBuf};

pub(super) const PATH_FILE: &str = "topbar-start-icon-path.txt";
const MANAGED_DIR: &str = "WinRust";
const MANAGED_STEM: &str = "start-icon";
const ALLOWED_EXTS: &[&str] = &["ico", "png", "bmp", "jpg", "jpeg", "gif"];
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn normalized_ext(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    ALLOWED_EXTS.iter().copied().find(|&e| e.eq_ignore_ascii_case(ext))
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Copies `src` into `<appdata>\WinRust\start-icon.<ext>`, cleans up any stale extension,
/// and records the managed path in `<appdata>\topbar-start-icon-path.txt`.
pub(super) fn copy_into(appdata: &Path, src: &Path) -> std::io::Result<PathBuf> {
    let ext = normalized_ext(src).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "unsupported image extension"))?;
    if !std::fs::symlink_metadata(src).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file() && m.len() <= MAX_FILE_BYTES) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "unreadable or oversized image"));
    }
    let dir = appdata.join(MANAGED_DIR);
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{MANAGED_STEM}.{ext}"));
    if !same_file_path(src, &dest) {
        if std::fs::symlink_metadata(&dest).is_ok_and(|m| m.file_type().is_symlink()) {
            let _ = std::fs::remove_file(&dest);
        }
        std::fs::copy(src, &dest)?;
    }
    for &other in ALLOWED_EXTS {
        if other != ext {
            let _ = std::fs::remove_file(dir.join(format!("{MANAGED_STEM}.{other}")));
        }
    }
    std::fs::write(appdata.join(PATH_FILE), dest.to_string_lossy().as_bytes())?;
    Ok(dest)
}

/// Removes the stored path file and any managed `start-icon.<ext>` copies under `appdata`.
pub(super) fn clear_in(appdata: &Path) {
    let _ = std::fs::remove_file(appdata.join(PATH_FILE));
    let dir = appdata.join(MANAGED_DIR);
    for &ext in ALLOWED_EXTS {
        let _ = std::fs::remove_file(dir.join(format!("{MANAGED_STEM}.{ext}")));
    }
}

pub(super) fn icon_filter() -> String {
    format!(
        "{}\0*.ico;*.png;*.bmp;*.jpg;*.jpeg;*.gif",
        t!("Изображения", "Images", zh: "图片", tw: "圖片", ja: "画像", pt: "Imagens", cs: "Obrázky", es: "Imágenes", de: "Bilder", fr: "Images", tr: "Resimler", ko: "이미지", uk: "Зображення", ar: "الصور", pl: "Obrazy")
    )
}

/// Opens the native file picker, copies the chosen image into AppData, and switches Start logo to Custom (3).
pub(super) fn pick_and_apply(owner: HWND) {
    let Some(picked) = sys::pick_file(owner, &icon_filter()) else { return; };
    let Some(dir) = super::appdata_dir() else { return; };
    if copy_into(&dir, Path::new(&picked)).is_ok() {
        super::write_opt("topbar-start-icon.txt", 3, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_into_and_clear_in_manage_appdata_copy() {
        let base = std::env::temp_dir().join(format!("wr_rs_start_icon_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let src = base.join("badge.PNG");
        std::fs::write(&src, b"img").unwrap();

        let dest = copy_into(&base, &src).unwrap();
        assert_eq!(dest, base.join("WinRust").join("start-icon.png"));
        assert_eq!(std::fs::read_to_string(base.join(PATH_FILE)).unwrap(), dest.to_string_lossy());

        clear_in(&base);
        assert!(!dest.exists());
        assert!(!base.join(PATH_FILE).exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn icon_filter_includes_supported_extensions() {
        let f = icon_filter();
        assert!(f.contains('\0'));
        for ext in ["*.ico", "*.png", "*.bmp", "*.jpg", "*.jpeg", "*.gif"] {
            assert!(f.contains(ext), "missing {ext} in {f}");
        }
    }
}
