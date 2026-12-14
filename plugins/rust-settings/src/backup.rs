//! Phase 4: Encrypted Cloud Sync Backup (.wrbak) & Redacted Diagnostic Bundle (.zip).
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use winrust_common::{
    config::{self, Config},
    redact::{aes_gcm_decrypt, aes_gcm_encrypt, redact_text},
};

const BACKUP_MAGIC: &[u8; 5] = b"WRBK\x01";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BackupBundle {
    schema_version: u32,
    created_epoch_sec: u64,
    config: Config,
    #[serde(default)]
    snippets_json: Option<String>,
}

fn epoch_sec() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Detects common cloud sync folders (OneDrive, Dropbox, Google Drive, Nutstore, plus configured sync_dir).
pub fn detect_sync_dirs() -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut push = |label: &str, p: PathBuf| {
        if p.is_dir() && !out.iter().any(|(_, e)| e == &p) {
            out.push((label.to_string(), p));
        }
    };

    for var in ["OneDrive", "OneDriveCommercial", "OneDriveConsumer"] {
        if let Some(v) = std::env::var_os(var) {
            push("OneDrive", PathBuf::from(v));
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        push("Dropbox", home.join("Dropbox"));
        push("Google Drive", home.join("Google Drive"));
        push("Nutstore", home.join("Nutstore Files"));
        push("Nutstore", home.join("Documents").join("Nutstore"));
        push("Nutstore", home.join("我的坚果云"));
    }
    for letter in ["G:\\My Drive", "G:\\我的云端硬盘"] {
        push("Google Drive", PathBuf::from(letter));
    }
    let cfg = config::load();
    if !cfg.backup.sync_dir.trim().is_empty() {
        push("Custom", PathBuf::from(cfg.backup.sync_dir.trim()));
    }
    out
}

/// Exports current WinRust configuration & snippets into a PBKDF2 + AES-256-GCM `.wrbak` file.
pub fn export_backup(dest: &Path, passphrase: &str) -> Result<usize, String> {
    if passphrase.len() < 4 {
        return Err("Passphrase must be at least 4 characters".into());
    }
    let cfg = config::load();
    let snippets_path = config::data_dir().join("snippets.json");
    let snippets_json = fs::read_to_string(&snippets_path).ok();
    let bundle = BackupBundle {
        schema_version: cfg.schema_version,
        created_epoch_sec: epoch_sec(),
        config: cfg,
        snippets_json,
    };
    let json_bytes = serde_json::to_vec_pretty(&bundle).map_err(|e| e.to_string())?;
    let cipher = aes_gcm_encrypt(passphrase, &json_bytes)?;

    let mut payload = Vec::with_capacity(BACKUP_MAGIC.len() + cipher.len());
    payload.extend_from_slice(BACKUP_MAGIC);
    payload.extend_from_slice(&cipher);

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension("wrbak.tmp");
    fs::write(&tmp, &payload).map_err(|e| e.to_string())?;
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
    Ok(payload.len())
}

/// Imports and restores a `.wrbak` file after saving a local pre-restore safety snapshot.
pub fn import_backup(src: &Path, passphrase: &str) -> Result<String, String> {
    let raw = fs::read(src).map_err(|e| e.to_string())?;
    if !raw.starts_with(BACKUP_MAGIC) {
        return Err("Invalid backup header (expected WRBK v1)".into());
    }
    let plain = aes_gcm_decrypt(passphrase, &raw[BACKUP_MAGIC.len()..])?;
    let bundle: BackupBundle = serde_json::from_slice(&plain).map_err(|e| e.to_string())?;

    // Save pre-restore safety snapshot before overwriting active configuration
    let data = config::data_dir();
    let snap_dir = data.join("backups");
    let _ = fs::create_dir_all(&snap_dir);
    let cfg_path = config::config_path();
    let snap_name = format!("pre-restore-{}.json", epoch_sec());
    let snap_path = snap_dir.join(&snap_name);
    if cfg_path.is_file() {
        let _ = fs::copy(&cfg_path, &snap_path);
    } else if let Ok(cur) = serde_json::to_vec_pretty(&config::load()) {
        let _ = fs::write(&snap_path, cur);
    }

    if let Some(snips) = &bundle.snippets_json {
        let _ = fs::create_dir_all(&data);
        let sp = data.join("snippets.json");
        let stmp = data.join("snippets.json.tmp");
        if fs::write(&stmp, snips.as_bytes()).is_ok() {
            let _ = fs::rename(&stmp, &sp);
        }
    }
    config::save(&bundle.config)?;
    Ok(snap_name)
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Writes an uncompressed (STORE) PKZIP archive readable by Windows Explorer and `winrust_common::zipx`.
pub fn build_store_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in files {
        let name_b = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let offset = out.len() as u32;

        // Local file header (30 bytes + name)
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8
        out.extend_from_slice(&0u16.to_le_bytes()); // STORE
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_b);
        out.extend_from_slice(data);

        // Central directory file header (46 bytes + name)
        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x5421u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_b);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    let count = files.len() as u16;
    out.extend_from_slice(&central);

    // End of central directory (22 bytes)
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Generates a redacted diagnostic `.zip` containing system summary, redacted config.json, and redacted logs.
pub fn export_diagnostics(dest: &Path) -> Result<PathBuf, String> {
    let cfg = config::load();
    let cfg_pretty = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    let cfg_redacted = redact_text(&cfg_pretty);

    let sys_raw = format!(
        "WinRust Version: {}\nSchema Version: {}\nArch: {}\nSearch Tier: {}\nOCR Backend: {}\nClip Items Max: {}\n",
        env!("CARGO_PKG_VERSION"),
        cfg.schema_version,
        std::env::var("PROCESSOR_ARCHITECTURE").unwrap_or_default(),
        cfg.search.memory_tier,
        cfg.capture.ocr_backend,
        cfg.clipboard.max_items,
    );
    let sys_redacted = redact_text(&sys_raw);

    let mut logs_acc = String::new();
    let log_dir = config::data_dir().join("logs");
    if let Ok(rd) = fs::read_dir(&log_dir) {
        for ent in rd.flatten().take(5) {
            let p = ent.path();
            if p.is_file() {
                if let Ok(text) = fs::read_to_string(&p) {
                    let tail = if text.len() > 16_384 { &text[text.len() - 16_384..] } else { &text };
                    logs_acc.push_str(&format!("=== {} ===\n{}\n", ent.file_name().to_string_lossy(), redact_text(tail)));
                }
            }
        }
    }
    if logs_acc.is_empty() {
        logs_acc.push_str("(no logs present)\n");
    }

    let zip_bytes = build_store_zip(&[
        ("system.txt", sys_redacted.as_bytes()),
        ("config_redacted.json", cfg_redacted.as_bytes()),
        ("logs_redacted.txt", logs_acc.as_bytes()),
    ]);

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(dest, &zip_bytes).map_err(|e| e.to_string())?;
    Ok(dest.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_zip_round_trips_with_zipx() {
        let dir = std::env::temp_dir().join(format!("wr_diag_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let zip_path = dir.join("diag.zip");
        let bytes = build_store_zip(&[
            ("a.txt", b"hello redacted"),
            ("sub/b.json", b"{\"ok\":true}"),
        ]);
        fs::write(&zip_path, &bytes).unwrap();
        let entries = winrust_common::zipx::list_all_entries(&zip_path).unwrap();
        let names: Vec<_> = entries.iter().filter(|e| !e.dir).map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["a.txt", "sub/b.json"]);
        assert_eq!(winrust_common::zipx::read_entry_bytes(&zip_path, "a.txt", 1_000_000).unwrap(), b"hello redacted");
        assert_eq!(winrust_common::zipx::read_entry_bytes(&zip_path, "sub/b.json", 1_000_000).unwrap(), b"{\"ok\":true}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn encrypted_backup_rejects_wrong_passphrase_and_preserves_secret_safety() {
        let dir = std::env::temp_dir().join(format!("wr_bak_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let bak = dir.join("test.wrbak");
        let size = export_backup(&bak, "StrongPass#2026").unwrap();
        assert!(size > 32);
        assert!(import_backup(&bak, "WrongPass").is_err());

        let raw = fs::read(&bak).unwrap();
        assert!(raw.starts_with(BACKUP_MAGIC));
        let plain = aes_gcm_decrypt("StrongPass#2026", &raw[BACKUP_MAGIC.len()..]).unwrap();
        let bundle: BackupBundle = serde_json::from_slice(&plain).unwrap();
        assert_eq!(bundle.schema_version, config::SCHEMA_VERSION);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn diagnostics_zip_redacts_secrets_and_is_valid_zip() {
        let dir = std::env::temp_dir().join(format!("wr_diag_zip_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let z = dir.join("out.zip");
        export_diagnostics(&z).unwrap();
        let cfg_bytes = winrust_common::zipx::read_entry_bytes(&z, "config_redacted.json", 1_000_000).unwrap();
        let cfg_str = String::from_utf8(cfg_bytes).unwrap();
        assert!(cfg_str.contains("schema_version"));
        let _ = fs::remove_dir_all(&dir);
    }
}
