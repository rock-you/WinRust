//! Ed25519 signature-first verification for Developer Channel manifests.
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use super::{DevError, DEV_UPDATE_PUBKEY, dev_signing_configured, get_public_dev_bytes, dev_manifest_url, dev_manifest_sig_url, Arch, DevManifest, dev_key_configured, parse_dev_manifest_body};

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Verifies the Developer Channel Ed25519 signature FIRST, then parses and binds channel/arch/commit/run/asset.
/// Never accepts the Stable release key (`update-key.pub` is kept completely separate).
pub fn verify_dev_manifest(text: &[u8], sig_hex: &str, key_hex: &str, want_arch: Arch) -> Result<DevManifest, String> {
    if !dev_key_configured(key_hex) {
        return Err("developer signing key is not configured".into());
    }
    let key_bytes: [u8; 32] = unhex(key_hex.trim()).and_then(|k| k.try_into().ok()).ok_or("bad developer public key")?;
    let key = VerifyingKey::from_bytes(&key_bytes).map_err(|_| "bad developer public key")?;
    let sig_bytes: [u8; 64] = unhex(sig_hex.trim()).and_then(|s| s.try_into().ok()).ok_or("bad developer signature format")?;
    key.verify(text, &Signature::from_bytes(&sig_bytes))
        .map_err(|_| "developer signature does not match")?;
    let body = std::str::from_utf8(text).map_err(|_| "developer manifest is not UTF-8")?;
    parse_dev_manifest_body(body, want_arch).map_err(|e| e.message())
}

pub fn probe_signed_dev(arch: Arch) -> Result<Option<DevManifest>, String> {
    if !dev_signing_configured() { return Ok(None); }
    let m_bytes = match get_public_dev_bytes(&dev_manifest_url(arch), 64 * 1024) {
        Ok(b) => b,
        Err(DevError::NotFound) => return Ok(None),
        Err(e) => return Err(e.message()),
    };
    let s_bytes = match get_public_dev_bytes(&dev_manifest_sig_url(arch), 4096) {
        Ok(b) => b,
        Err(e) => return Err(e.message()),
    };
    let sig_str = String::from_utf8(s_bytes).map_err(|_| "developer signature is not UTF-8".to_string())?;
    verify_dev_manifest(&m_bytes, &sig_str, DEV_UPDATE_PUBKEY, arch).map(Some)
}
