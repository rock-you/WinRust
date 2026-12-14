//! Privacy redaction for diagnostic exports and Windows BCrypt AES-256-GCM + PBKDF2-SHA256
//! authenticated encryption for `.wrbak` configuration backup bundles.
use std::{ffi::c_void, ptr::{null, null_mut}};

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptOpenAlgorithmProvider(ph: *mut *mut c_void, id: *const u16, impl_name: *const u16, flags: u32) -> i32;
    fn BCryptCloseAlgorithmProvider(h: *mut c_void, flags: u32) -> i32;
    fn BCryptSetProperty(h: *mut c_void, prop: *const u16, val: *const u8, len: u32, flags: u32) -> i32;
    fn BCryptGenerateSymmetricKey(alg: *mut c_void, key: *mut *mut c_void, obj: *mut u8, obj_len: u32, secret: *const u8, secret_len: u32, flags: u32) -> i32;
    fn BCryptDestroyKey(key: *mut c_void) -> i32;
    fn BCryptEncrypt(key: *mut c_void, input: *const u8, in_len: u32, info: *mut c_void, iv: *mut u8, iv_len: u32, out: *mut u8, out_len: u32, res: *mut u32, flags: u32) -> i32;
    fn BCryptDecrypt(key: *mut c_void, input: *const u8, in_len: u32, info: *mut c_void, iv: *mut u8, iv_len: u32, out: *mut u8, out_len: u32, res: *mut u32, flags: u32) -> i32;
    fn BCryptDeriveKeyPBKDF2(prf: *mut c_void, pass: *const u8, pass_len: u32, salt: *const u8, salt_len: u32, iters: u64, out: *mut u8, out_len: u32, flags: u32) -> i32;
    fn BCryptGenRandom(alg: *mut c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
}

#[repr(C)]
struct AuthCipherModeInfo {
    cb_size: u32,
    dw_info_version: u32,
    pb_nonce: *const u8,
    cb_nonce: u32,
    pb_auth_data: *const u8,
    cb_auth_data: u32,
    pb_tag: *mut u8,
    cb_tag: u32,
    pb_mac_context: *mut u8,
    cb_mac_context: u32,
    cb_aad: u32,
    cb_data: u64,
    dw_flags: u32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn gen_random(buf: &mut [u8]) -> Result<(), String> {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x2;
    let st = unsafe { BCryptGenRandom(null_mut(), buf.as_mut_ptr(), buf.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if st != 0 {
        return Err(format!("BCryptGenRandom failed: 0x{st:08X}"));
    }
    Ok(())
}

fn derive_key(passphrase: &str, salt: &[u8; 16]) -> Result<[u8; 32], String> {
    const BCRYPT_ALG_HANDLE_HMAC_FLAG: u32 = 0x8;
    let mut prf: *mut c_void = null_mut();
    let alg = wide("SHA256");
    let st = unsafe { BCryptOpenAlgorithmProvider(&mut prf, alg.as_ptr(), null(), BCRYPT_ALG_HANDLE_HMAC_FLAG) };
    if st != 0 {
        return Err(format!("BCryptOpenAlgorithmProvider(SHA256) failed: 0x{st:08X}"));
    }
    let mut key = [0u8; 32];
    let pass_b = passphrase.as_bytes();
    let st2 = unsafe { BCryptDeriveKeyPBKDF2(prf, pass_b.as_ptr(), pass_b.len() as u32, salt.as_ptr(), salt.len() as u32, 100_000, key.as_mut_ptr(), 32, 0) };
    unsafe { BCryptCloseAlgorithmProvider(prf, 0) };
    if st2 != 0 {
        return Err(format!("BCryptDeriveKeyPBKDF2 failed: 0x{st2:08X}"));
    }
    Ok(key)
}

fn open_aes_gcm_key(raw_key: &[u8; 32]) -> Result<(*mut c_void, *mut c_void), String> {
    let mut alg: *mut c_void = null_mut();
    let aes = wide("AES");
    let st = unsafe { BCryptOpenAlgorithmProvider(&mut alg, aes.as_ptr(), null(), 0) };
    if st != 0 {
        return Err(format!("BCryptOpenAlgorithmProvider(AES) failed: 0x{st:08X}"));
    }
    let prop = wide("ChainingMode");
    let mode = wide("ChainingModeGCM");
    let st_mode = unsafe { BCryptSetProperty(alg, prop.as_ptr(), mode.as_ptr().cast(), (mode.len() * 2) as u32, 0) };
    if st_mode != 0 {
        unsafe { BCryptCloseAlgorithmProvider(alg, 0) };
        return Err(format!("BCryptSetProperty(GCM) failed: 0x{st_mode:08X}"));
    }
    let mut hkey: *mut c_void = null_mut();
    let st_key = unsafe { BCryptGenerateSymmetricKey(alg, &mut hkey, null_mut(), 0, raw_key.as_ptr(), raw_key.len() as u32, 0) };
    if st_key != 0 {
        unsafe { BCryptCloseAlgorithmProvider(alg, 0) };
        return Err(format!("BCryptGenerateSymmetricKey failed: 0x{st_key:08X}"));
    }
    Ok((alg, hkey))
}

const BAK_MAGIC: &[u8; 4] = b"WRBK";

/// Encrypts `plain` using PBKDF2-SHA256 (100k iters) + AES-256-GCM.
/// Wire format: `[WRBK(4)][salt(16)][nonce(12)][tag(16)][ciphertext]`.
pub fn aes_gcm_encrypt(passphrase: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    gen_random(&mut salt)?;
    gen_random(&mut nonce)?;
    let raw_key = derive_key(passphrase, &salt)?;
    let (alg, hkey) = open_aes_gcm_key(&raw_key)?;

    let mut tag = [0u8; 16];
    let mut info = AuthCipherModeInfo {
        cb_size: size_of::<AuthCipherModeInfo>() as u32,
        dw_info_version: 1,
        pb_nonce: nonce.as_ptr(),
        cb_nonce: nonce.len() as u32,
        pb_auth_data: BAK_MAGIC.as_ptr(),
        cb_auth_data: BAK_MAGIC.len() as u32,
        pb_tag: tag.as_mut_ptr(),
        cb_tag: tag.len() as u32,
        pb_mac_context: null_mut(),
        cb_mac_context: 0,
        cb_aad: 0,
        cb_data: 0,
        dw_flags: 0,
    };

    let mut cipher = vec![0u8; plain.len()];
    let mut written = 0u32;
    let st = unsafe {
        BCryptEncrypt(
            hkey,
            plain.as_ptr(),
            plain.len() as u32,
            &mut info as *mut _ as *mut c_void,
            null_mut(),
            0,
            cipher.as_mut_ptr(),
            cipher.len() as u32,
            &mut written,
            0,
        )
    };
    unsafe {
        BCryptDestroyKey(hkey);
        BCryptCloseAlgorithmProvider(alg, 0);
    }
    if st != 0 {
        return Err(format!("BCryptEncrypt failed: 0x{st:08X}"));
    }
    cipher.truncate(written as usize);

    let mut out = Vec::with_capacity(4 + 16 + 12 + 16 + cipher.len());
    out.extend_from_slice(BAK_MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&tag);
    out.extend_from_slice(&cipher);
    Ok(out)
}

/// Decrypts `.wrbak` bytes produced by `aes_gcm_encrypt`.
pub fn aes_gcm_decrypt(passphrase: &str, blob: &[u8]) -> Result<Vec<u8>, String> {
    if blob.len() < 48 || &blob[..4] != BAK_MAGIC {
        return Err("invalid encrypted backup header".into());
    }
    let salt: [u8; 16] = blob[4..20].try_into().unwrap();
    let nonce: [u8; 12] = blob[20..32].try_into().unwrap();
    let mut tag: [u8; 16] = blob[32..48].try_into().unwrap();
    let cipher = &blob[48..];

    let raw_key = derive_key(passphrase, &salt)?;
    let (alg, hkey) = open_aes_gcm_key(&raw_key)?;

    let mut info = AuthCipherModeInfo {
        cb_size: size_of::<AuthCipherModeInfo>() as u32,
        dw_info_version: 1,
        pb_nonce: nonce.as_ptr(),
        cb_nonce: nonce.len() as u32,
        pb_auth_data: BAK_MAGIC.as_ptr(),
        cb_auth_data: BAK_MAGIC.len() as u32,
        pb_tag: tag.as_mut_ptr(),
        cb_tag: tag.len() as u32,
        pb_mac_context: null_mut(),
        cb_mac_context: 0,
        cb_aad: 0,
        cb_data: 0,
        dw_flags: 0,
    };

    let mut plain = vec![0u8; cipher.len()];
    let mut written = 0u32;
    let st = unsafe {
        BCryptDecrypt(
            hkey,
            cipher.as_ptr(),
            cipher.len() as u32,
            &mut info as *mut _ as *mut c_void,
            null_mut(),
            0,
            plain.as_mut_ptr(),
            plain.len() as u32,
            &mut written,
            0,
        )
    };
    unsafe {
        BCryptDestroyKey(hkey);
        BCryptCloseAlgorithmProvider(alg, 0);
    }
    if st != 0 {
        return Err("decryption failed (wrong passphrase or corrupted backup)".into());
    }
    plain.truncate(written as usize);
    Ok(plain)
}

/// Redacts sensitive PII/secrets from diagnostic logs (usernames, home dirs, emails, IPv4, API tokens).
pub fn redact_text(input: &str) -> String {
    let mut s = input.to_string();
    if let Ok(user) = std::env::var("USERNAME") {
        if !user.is_empty() {
            s = s.replace(&format!(r"C:\Users\{user}"), r"C:\Users\<USER>");
            s = s.replace(&format!(r"c:\users\{user}"), r"C:\Users\<USER>");
            s = s.replace(&format!("/{user}/"), "/<USER>/");
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE") {
        if !home.is_empty() {
            s = s.replace(&home, "<USERPROFILE>");
        }
    }
    // Redact known token prefixes, emails, and IPv4s in a single line-aware pass
    let mut out = String::with_capacity(s.len());
    for line in s.split_inclusive('\n') {
        let mut l = mask_tokens(line);
        l = mask_emails(&l);
        l = mask_ipv4(&l);
        out.push_str(&l);
    }
    out
}

fn mask_tokens(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    let bytes = line.as_bytes();
    while i < bytes.len() {
        let rest = &line[i..];
        let matched = ["ghp_", "gho_", "ghu_", "ghs_", "AKIA", "sk-", "Bearer "]
            .iter()
            .find(|p| rest.starts_with(*p));
        if let Some(prefix) = matched {
            out.push_str(prefix);
            out.push_str("<REDACTED>");
            i += prefix.len();
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'.')) {
                i += 1;
            }
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn mask_emails(line: &str) -> String {
    let mut out = Vec::new();
    for tok in line.split_inclusive(char::is_whitespace) {
        let trimmed = tok.trim_end();
        let ws = &tok[trimmed.len()..];
        if let Some((local, dom)) = trimmed.split_once('@') {
            if !local.is_empty() && dom.contains('.') && !dom.contains('@') {
                out.push(format!("<EMAIL>{ws}"));
                continue;
            }
        }
        out.push(tok.to_string());
    }
    out.concat()
}

fn mask_ipv4(line: &str) -> String {
    let mut res = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let cand: String = chars[start..i].iter().collect();
            let parts: Vec<&str> = cand.split('.').collect();
            if parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.parse::<u8>().is_ok()) {
                res.push_str("<IP>");
            } else {
                res.push_str(&cand);
            }
        } else {
            res.push(chars[i]);
            i += 1;
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aes_gcm_round_trip_and_wrong_passphrase() {
        let msg = br#"{"schema_version":1,"clipboard":{"max_items":1000}}"#;
        let enc = aes_gcm_encrypt("pass-1234", msg).unwrap();
        assert_ne!(&enc[48..], msg);
        let dec = aes_gcm_decrypt("pass-1234", &enc).unwrap();
        assert_eq!(dec, msg);
        assert!(aes_gcm_decrypt("wrong-pass", &enc).is_err());
    }

    #[test]
    fn redact_masks_pii_and_tokens() {
        let sample = "user alice@example.com from 192.168.1.42 token ghp_abc123XYZ999";
        let r = redact_text(sample);
        assert!(!r.contains("alice@example.com"));
        assert!(!r.contains("192.168.1.42"));
        assert!(!r.contains("ghp_abc123XYZ999"));
        assert!(r.contains("<EMAIL>") && r.contains("<IP>") && r.contains("<REDACTED>"));
    }
}
