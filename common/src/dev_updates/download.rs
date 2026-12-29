//! Verified streaming download and strict single-installer archive inspection (never executes binaries).
use super::{
    DevBuild, DevError, HttpClient, INSTALLER_ENTRY, MAX_ARCHIVE_BYTES, MAX_INSTALLER_BYTES,
    Token, discovery::validate_artifact_url_for_id, hex_lower, is_valid_commit_sha,
};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedArtifact {
    pub zip_path: PathBuf,
    pub build: DevBuild,
    pub installer_name: String,
    pub installer_bytes: u64,
    pub installer_sha256: String,
}

struct TempGuard(Option<PathBuf>);
impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }
}

struct HashingWriter<'a> {
    inner: &'a mut File,
    hasher: Sha256,
    written: u64,
    limit: u64,
}

impl Write for HashingWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let next = self.written.checked_add(buf.len() as u64).ok_or_else(|| io::Error::other("size overflow"))?;
        if next > self.limit {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "archive exceeds limit"));
        }
        self.inner.write_all(buf)?;
        self.hasher.update(buf);
        self.written = next;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Validates that `zip_path` contains exactly one regular `plugin-launcher.exe` entry within `MAX_INSTALLER_BYTES`.
/// Returns `(uncompressed_bytes, installer_sha256_hex)`.
pub fn inspect_installer_archive(zip_path: &Path) -> Result<(u64, String), DevError> {
    let file = File::open(zip_path).map_err(|e| DevError::Io(e.to_string()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| DevError::InvalidArchive(e.to_string()))?;
    if archive.len() != 1 {
        return Err(DevError::InvalidArchive(format!("expected 1 entry, found {}", archive.len())));
    }
    let entry = archive.by_index(0).map_err(|e| DevError::InvalidArchive(e.to_string()))?;
    if entry.name().ok().as_deref() != Some(INSTALLER_ENTRY) {
        return Err(DevError::InvalidArchive("unexpected archive entry name".into()));
    }
    if entry.enclosed_name().as_deref() != Some(Path::new(INSTALLER_ENTRY)) {
        return Err(DevError::InvalidArchive("unsafe archive entry path".into()));
    }
    if entry.is_dir() || entry.is_symlink() {
        return Err(DevError::InvalidArchive("entry is not a regular file".into()));
    }
    if let Some(mode) = entry.unix_mode() {
        let kind = mode & 0o170000;
        if kind != 0 && kind != 0o100000 {
            return Err(DevError::InvalidArchive("entry has non-regular file mode".into()));
        }
    }
    let declared = entry.size();
    if declared == 0 || declared > MAX_INSTALLER_BYTES {
        return Err(DevError::InvalidArchive(format!("invalid installer size: {declared}")));
    }
    let mut bounded = entry.take(MAX_INSTALLER_BYTES + 1);
    let mut hasher = Sha256::new();
    let mut actual = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = bounded.read(&mut buf).map_err(|e| DevError::InvalidArchive(e.to_string()))?;
        if n == 0 { break; }
        actual += n as u64;
        if actual > MAX_INSTALLER_BYTES {
            return Err(DevError::InvalidArchive("decompressed installer exceeds limit".into()));
        }
        hasher.update(&buf[..n]);
    }
    if actual != declared {
        return Err(DevError::InvalidArchive(format!("decompressed size {actual} != declared {declared}")));
    }
    Ok((actual, hex_lower(&hasher.finalize())))
}

fn create_temp_exclusive(dst_dir: &Path) -> Result<(PathBuf, File), DevError> {
    let pid = std::process::id();
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    for attempt in 0u128..8 {
        let p = dst_dir.join(format!(".dev-dl-{pid}-{}.zip.part", nonce.wrapping_add(attempt)));
        match OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(DevError::Io(e.to_string())),
        }
    }
    Err(DevError::Io("could not create unique temporary download file".into()))
}

/// Downloads `build` into `dst_dir`, verifies GitHub's size and SHA-256 digest, inspects the archive, and cleans up on error.
pub fn download_and_verify(build: &DevBuild, dst_dir: &Path, http: &impl HttpClient, token: &Token) -> Result<VerifiedArtifact, DevError> {
    if !validate_artifact_url_for_id(&build.download_url, build.artifact_id) {
        return Err(DevError::InvalidRedirect("artifact URL does not match artifact ID".into()));
    }
    if !is_valid_commit_sha(&build.commit_sha) {
        return Err(DevError::InvalidResponse("invalid commit SHA".into()));
    }
    if build.run_number == 0 {
        return Err(DevError::InvalidResponse("invalid run number".into()));
    }
    if build.size_bytes == 0 || build.size_bytes > MAX_ARCHIVE_BYTES {
        return Err(DevError::SizeMismatch { expected: MAX_ARCHIVE_BYTES, actual: build.size_bytes });
    }
    if build.sha256.len() != 64 || !build.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DevError::InvalidResponse("invalid expected sha256".into()));
    }
    fs::create_dir_all(dst_dir).map_err(|e| DevError::Io(e.to_string()))?;
    let (part, mut f) = create_temp_exclusive(dst_dir)?;
    let mut guard = TempGuard(Some(part.clone()));
    let (actual_len, actual_sha) = {
        let mut hw = HashingWriter { inner: &mut f, hasher: Sha256::new(), written: 0, limit: build.size_bytes };
        let got = http.download_artifact(&build.download_url, token, build.size_bytes, &mut hw)?;
        hw.flush().map_err(|e| DevError::Io(e.to_string()))?;
        if got != hw.written {
            return Err(DevError::SizeMismatch { expected: hw.written, actual: got });
        }
        (hw.written, hex_lower(&hw.hasher.finalize()))
    };
    if actual_len != build.size_bytes {
        return Err(DevError::SizeMismatch { expected: build.size_bytes, actual: actual_len });
    }
    if !actual_sha.eq_ignore_ascii_case(&build.sha256) {
        return Err(DevError::DigestMismatch);
    }
    let (installer_bytes, installer_sha256) = inspect_installer_archive(&part)?;
    let short = build.short_sha().to_ascii_lowercase();
    let final_path = dst_dir.join(format!("WinRust-{}-{short}-run{}.zip", build.arch.label(), build.run_number));
    // Never delete an existing verified archive before rename succeeds; TempGuard cleans up `.part` on error.
    fs::rename(&part, &final_path).map_err(|e| DevError::Io(e.to_string()))?;
    guard.0 = None;
    Ok(VerifiedArtifact {
        zip_path: final_path,
        build: build.clone(),
        installer_name: INSTALLER_ENTRY.to_string(),
        installer_bytes,
        installer_sha256,
    })
}

fn open_verified_regular_file(path: &Path) -> Result<File, DevError> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, GetFileInformationByHandle,
    };
    let f = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)
        .map_err(|e| DevError::Io(e.to_string()))?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) } == 0 {
        return Err(DevError::Io("GetFileInformationByHandle failed".into()));
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || info.nNumberOfLinks != 1 || !f.metadata().is_ok_and(|m| m.is_file()) {
        return Err(DevError::InvalidArchive("archive must be a plain regular file with no links".into()));
    }
    Ok(f)
}

/// Opens `zip_path` once (rejecting symlinks/junctions/hardlinks), verifies its exact size and SHA-256
/// on that same handle, and extracts the sole regular `plugin-launcher.exe` entry into `dst_exe`.
pub fn extract_verified_installer_to(
    zip_path: &Path,
    expected_sha256: &str,
    expected_size: u64,
    dst_exe: &Path,
) -> Result<(u64, String), DevError> {
    use std::io::{Seek, SeekFrom};
    if expected_size == 0 || expected_size > MAX_ARCHIVE_BYTES || expected_sha256.len() != 64 {
        return Err(DevError::InvalidResponse("invalid expected archive metadata".into()));
    }
    let mut f = open_verified_regular_file(zip_path)?;
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| DevError::Io(e.to_string()))?;
        if n == 0 { break; }
        total = total.checked_add(n as u64).ok_or(DevError::SizeMismatch { expected: expected_size, actual: total })?;
        if total > expected_size {
            return Err(DevError::SizeMismatch { expected: expected_size, actual: total });
        }
        hasher.update(&buf[..n]);
    }
    if total != expected_size {
        return Err(DevError::SizeMismatch { expected: expected_size, actual: total });
    }
    if !hex_lower(&hasher.finalize()).eq_ignore_ascii_case(expected_sha256) {
        return Err(DevError::DigestMismatch);
    }
    f.seek(SeekFrom::Start(0)).map_err(|e| DevError::Io(e.to_string()))?;
    let mut archive = zip::ZipArchive::new(f).map_err(|e| DevError::InvalidArchive(e.to_string()))?;
    if archive.len() != 1 {
        return Err(DevError::InvalidArchive(format!("expected 1 entry, found {}", archive.len())));
    }
    let entry = archive.by_index(0).map_err(|e| DevError::InvalidArchive(e.to_string()))?;
    if entry.name().ok().as_deref() != Some(INSTALLER_ENTRY)
        || entry.enclosed_name().as_deref() != Some(Path::new(INSTALLER_ENTRY))
        || entry.is_dir() || entry.is_symlink()
    {
        return Err(DevError::InvalidArchive("unexpected or unsafe archive entry".into()));
    }
    if let Some(mode) = entry.unix_mode() {
        let kind = mode & 0o170000;
        if kind != 0 && kind != 0o100000 {
            return Err(DevError::InvalidArchive("entry has non-regular file mode".into()));
        }
    }
    let declared = entry.size();
    if declared == 0 || declared > MAX_INSTALLER_BYTES {
        return Err(DevError::InvalidArchive(format!("invalid installer size: {declared}")));
    }
    if let Some(parent) = dst_exe.parent() {
        fs::create_dir_all(parent).map_err(|e| DevError::Io(e.to_string()))?;
    }
    let mut out = OpenOptions::new().write(true).create_new(true).open(dst_exe).map_err(|e| DevError::Io(e.to_string()))?;
    let mut guard = TempGuard(Some(dst_exe.to_path_buf()));
    let mut bounded = entry.take(MAX_INSTALLER_BYTES + 1);
    let mut hw = HashingWriter { inner: &mut out, hasher: Sha256::new(), written: 0, limit: MAX_INSTALLER_BYTES };
    std::io::copy(&mut bounded, &mut hw).map_err(|e| DevError::InvalidArchive(e.to_string()))?;
    hw.flush().map_err(|e| DevError::Io(e.to_string()))?;
    let (actual, exe_sha) = (hw.written, hex_lower(&hw.hasher.finalize()));
    if actual != declared {
        return Err(DevError::InvalidArchive(format!("decompressed size {actual} != declared {declared}")));
    }
    out.sync_all().map_err(|e| DevError::Io(e.to_string()))?;
    guard.0 = None;
    Ok((actual, exe_sha))
}
