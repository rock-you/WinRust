//! Atomic binary storage with CRC-32 verification, `.bak` fallback, SHA-256 hashing, and optional Windows DPAPI encryption.
use crc32fast::Hasher;
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs,
    io::Write,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::HLOCAL,
    Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW},
};

const MAGIC: &[u8; 4] = b"WRST";

#[repr(C)]
struct CryptoBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(
        p_data_in: *const CryptoBlob,
        sz_data_descr: *const u16,
        p_optional_entropy: *const CryptoBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *mut c_void,
        dw_flags: u32,
        p_data_out: *mut CryptoBlob,
    ) -> i32;
    fn CryptUnprotectData(
        p_data_in: *const CryptoBlob,
        ppsz_data_descr: *mut *mut u16,
        p_optional_entropy: *const CryptoBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *mut c_void,
        dw_flags: u32,
        p_data_out: *mut CryptoBlob,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(hmem: HLOCAL) -> HLOCAL;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// Writes `bytes` atomically to `path` using a temporary file, `sync_all`, `.bak` rotation, and `MoveFileExW`.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let bak = bak_path(path);
    {
        let mut f = fs::File::create(&tmp).map_err(|e| format!("create tmp: {e}"))?;
        f.write_all(bytes).map_err(|e| format!("write tmp: {e}"))?;
        f.sync_all().map_err(|e| format!("sync tmp: {e}"))?;
    }
    if path.exists() {
        let _ = fs::copy(path, &bak);
    }
    let src_w = wide(&tmp.to_string_lossy());
    let dst_w = wide(&path.to_string_lossy());
    let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) };
    if ok == 0 {
        let err = std::io::Error::last_os_error();
        let _ = fs::remove_file(&tmp);
        return Err(format!("MoveFileExW failed: {err}"));
    }
    Ok(())
}

pub fn bak_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

/// Serializes `[MAGIC(4)][version(u32 LE)][flags(u32 LE)][len(u64 LE)][crc32(u32 LE)][payload]` atomically.
/// If `dpapi` is true, encrypts `payload` with Windows DPAPI (current user scope).
pub fn write_checked(path: &Path, version: u32, payload: &[u8], dpapi: bool) -> Result<(), String> {
    let body = if dpapi { dpapi_protect(payload)? } else { payload.to_vec() };
    let flags: u32 = if dpapi { 1 } else { 0 };
    let mut h = Hasher::new();
    h.update(&body);
    let crc = h.finalize();

    let mut buf = Vec::with_capacity(24 + body.len());
    buf.extend_from_slice(MAGIC);
    buf.extend_from_slice(&version.to_le_bytes());
    buf.extend_from_slice(&flags.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u64).to_le_bytes());
    buf.extend_from_slice(&crc.to_le_bytes());
    buf.extend_from_slice(&body);
    write_atomic(path, &buf)
}

fn decode_checked(raw: &[u8], expected_version: u32) -> Result<Vec<u8>, String> {
    if raw.len() < 24 || &raw[..4] != MAGIC {
        return Err("invalid magic or truncated header".into());
    }
    let ver = u32::from_le_bytes(raw[4..8].try_into().unwrap());
    if ver != expected_version {
        return Err(format!("version mismatch: {ver} != {expected_version}"));
    }
    let flags = u32::from_le_bytes(raw[8..12].try_into().unwrap());
    let len = u64::from_le_bytes(raw[12..20].try_into().unwrap()) as usize;
    let crc = u32::from_le_bytes(raw[20..24].try_into().unwrap());
    if raw.len() != 24 + len {
        return Err("payload length mismatch".into());
    }
    let body = &raw[24..];
    let mut h = Hasher::new();
    h.update(body);
    if h.finalize() != crc {
        return Err("checksum mismatch".into());
    }
    if flags & 1 != 0 {
        dpapi_unprotect(body)
    } else {
        Ok(body.to_vec())
    }
}

/// Reads and verifies checked binary file, automatically falling back to `.bak` if primary is damaged.
pub fn read_checked(path: &Path, expected_version: u32) -> Result<Vec<u8>, String> {
    match fs::read(path) {
        Ok(raw) => match decode_checked(&raw, expected_version) {
            Ok(data) => Ok(data),
            Err(primary_err) => {
                let bak = bak_path(path);
                let bak_raw = fs::read(&bak).map_err(|e| format!("{primary_err}; backup read failed: {e}"))?;
                decode_checked(&bak_raw, expected_version).map_err(|be| format!("{primary_err}; backup invalid: {be}"))
            }
        },
        Err(e) => {
            let bak = bak_path(path);
            if let Ok(bak_raw) = fs::read(&bak) {
                decode_checked(&bak_raw, expected_version)
            } else {
                Err(e.to_string())
            }
        }
    }
}

/// Encrypts `plain` for the current Windows user via DPAPI (`CRYPTPROTECT_UI_FORBIDDEN`).
pub fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    let mut in_blob = CryptoBlob {
        cb_data: plain.len() as u32,
        pb_data: plain.as_ptr() as *mut u8,
    };
    let mut out_blob = CryptoBlob { cb_data: 0, pb_data: null_mut() };
    let descr = wide("WinRust");
    let ok = unsafe {
        CryptProtectData(
            &mut in_blob,
            descr.as_ptr(),
            null(),
            null_mut(),
            null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err(format!("CryptProtectData failed: {}", std::io::Error::last_os_error()));
    }
    let out = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) }.to_vec();
    unsafe { LocalFree(out_blob.pb_data as HLOCAL) };
    Ok(out)
}

/// Decrypts bytes protected by `dpapi_protect`.
pub fn dpapi_unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    let mut in_blob = CryptoBlob {
        cb_data: cipher.len() as u32,
        pb_data: cipher.as_ptr() as *mut u8,
    };
    let mut out_blob = CryptoBlob { cb_data: 0, pb_data: null_mut() };
    let ok = unsafe {
        CryptUnprotectData(
            &mut in_blob,
            null_mut(),
            null(),
            null_mut(),
            null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err(format!("CryptUnprotectData failed: {}", std::io::Error::last_os_error()));
    }
    let out = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) }.to_vec();
    unsafe { LocalFree(out_blob.pb_data as HLOCAL) };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_file(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("winrust-store-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.join("data.bin")
    }

    #[test]
    fn checked_round_trip_and_bak_recovery() {
        let p = tmp_file("bak");
        write_checked(&p, 1, b"first payload", false).unwrap();
        assert_eq!(read_checked(&p, 1).unwrap(), b"first payload");

        // Second write creates .bak of first payload, then we corrupt primary.
        write_checked(&p, 1, b"second payload", false).unwrap();
        assert_eq!(read_checked(&p, 1).unwrap(), b"second payload");

        let mut corrupt = fs::read(&p).unwrap();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 0xFF;
        fs::write(&p, &corrupt).unwrap();

        assert_eq!(read_checked(&p, 1).unwrap(), b"first payload");
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn dpapi_round_trip() {
        let p = tmp_file("dpapi");
        let secret = b"winrust-secret-clipboard-entry-123";
        write_checked(&p, 2, secret, true).unwrap();
        let raw_on_disk = fs::read(&p).unwrap();
        assert!(!raw_on_disk.windows(secret.len()).any(|w| w == secret));
        assert_eq!(read_checked(&p, 2).unwrap(), secret);
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
