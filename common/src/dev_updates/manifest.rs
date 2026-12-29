//! Pure manifest parser and anti-downgrade rules for signed rolling `dev` pre-releases.
use super::{Arch, DevError, OFFICIAL_REPO, is_valid_commit_sha};

pub const DEV_RELEASE_BASE: &str = "https://github.com/HuhDept/WinRust/releases/download/dev";
pub const DEV_MANIFEST_MAGIC: &str = "winrust-dev-manifest 1";
/// Separate Developer Channel Ed25519 public key (empty placeholder until repository owner configures it).
pub const DEV_UPDATE_PUBKEY: &str = include_str!("../../../dev-update-key.pub");

pub fn dev_signing_configured() -> bool {
    dev_key_configured(DEV_UPDATE_PUBKEY)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevManifest {
    pub version: String,
    pub commit_sha: String,
    pub run_id: u64,
    pub run_number: u64,
    pub arch: Arch,
    pub asset_name: String,
    pub sha256: String,
}

impl DevManifest {
    pub fn short_sha(&self) -> &str {
        self.commit_sha.get(..7).unwrap_or(&self.commit_sha)
    }

    pub fn asset_url(&self) -> String {
        format!("{DEV_RELEASE_BASE}/{}", self.asset_name)
    }

    pub fn commit_url(&self) -> String {
        format!("https://github.com/{OFFICIAL_REPO}/commit/{}", self.commit_sha)
    }
}

pub fn dev_manifest_url(arch: Arch) -> String {
    format!("{DEV_RELEASE_BASE}/dev-manifest-{}.txt", arch.label())
}

pub fn dev_manifest_sig_url(arch: Arch) -> String {
    format!("{DEV_RELEASE_BASE}/dev-manifest-{}.sig", arch.label())
}

pub fn dev_asset_name(arch: Arch) -> String {
    format!("WinRust-{}.exe", arch.label())
}

pub fn dev_versioned_asset_name(arch: Arch, run_number: u64, run_id: u64) -> String {
    format!("WinRust-{}-run{run_number}-{run_id}.exe", arch.label())
}

/// True only when a non-empty 64-character hex Ed25519 public key is configured.
pub fn dev_key_configured(key_hex: &str) -> bool {
    let k = key_hex.trim();
    k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_semver(v: &str) -> bool {
    let Some(rest) = v.strip_prefix('v') else { return false };
    !rest.is_empty() && rest.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Strictly parses a `winrust-dev-manifest 1` body (called ONLY after Ed25519 verification).
/// Binds channel, version, commit SHA, run_id, run_number, architecture, and exact asset SHA-256.
pub fn parse_dev_manifest_body(text: &str, want_arch: Arch) -> Result<DevManifest, DevError> {
    let mut lines = text.lines().map(str::trim_end).filter(|l| !l.is_empty());
    if lines.next() != Some(DEV_MANIFEST_MAGIC) {
        return Err(DevError::InvalidResponse("bad dev manifest header".into()));
    }
    let (mut channel_ok, mut version, mut commit_sha, mut run_id, mut run_number, mut arch) = (false, None, None, None, None, None);
    let mut asset: Option<(String, String)> = None;
    for l in lines {
        if let Some(v) = l.strip_prefix("channel ") {
            if v != "dev" {
                return Err(DevError::InvalidResponse("unexpected manifest channel".into()));
            }
            channel_ok = true;
        } else if let Some(v) = l.strip_prefix("version ") {
            if !valid_semver(v) {
                return Err(DevError::InvalidResponse("invalid manifest version".into()));
            }
            version = Some(v.to_string());
        } else if let Some(v) = l.strip_prefix("commit ") {
            if !is_valid_commit_sha(v) {
                return Err(DevError::InvalidResponse("invalid manifest commit".into()));
            }
            commit_sha = Some(v.to_ascii_lowercase());
        } else if let Some(v) = l.strip_prefix("run_id ") {
            run_id = v.parse::<u64>().ok().filter(|&n| n > 0);
        } else if let Some(v) = l.strip_prefix("run_number ") {
            run_number = v.parse::<u64>().ok().filter(|&n| n > 0);
        } else if let Some(v) = l.strip_prefix("arch ") {
            arch = match v {
                "x64" => Some(Arch::X64),
                "arm64" => Some(Arch::Arm64),
                _ => return Err(DevError::InvalidResponse("unknown manifest arch".into())),
            };
        } else if let Some((sha, name)) = l.split_once(' ') {
            if asset.is_some() || sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(DevError::InvalidResponse("invalid manifest asset line".into()));
            }
            asset = Some((sha.to_ascii_lowercase(), name.to_string()));
        } else {
            return Err(DevError::InvalidResponse("unexpected manifest line".into()));
        }
    }
    if !channel_ok {
        return Err(DevError::InvalidResponse("missing manifest channel".into()));
    }
    let arch = arch.ok_or_else(|| DevError::InvalidResponse("missing manifest arch".into()))?;
    if arch != want_arch {
        return Err(DevError::InvalidResponse("manifest arch mismatch".into()));
    }
    let version = version.ok_or_else(|| DevError::InvalidResponse("missing manifest version".into()))?;
    let commit_sha = commit_sha.ok_or_else(|| DevError::InvalidResponse("missing manifest commit".into()))?;
    let run_id = run_id.ok_or_else(|| DevError::InvalidResponse("missing manifest run_id".into()))?;
    let run_number = run_number.ok_or_else(|| DevError::InvalidResponse("missing manifest run_number".into()))?;
    let want_legacy = dev_asset_name(want_arch);
    let want_versioned = dev_versioned_asset_name(want_arch, run_number, run_id);
    let (sha256, asset_name) = asset.ok_or_else(|| DevError::InvalidResponse("missing manifest asset".into()))?;
    if asset_name != want_legacy && asset_name != want_versioned {
        return Err(DevError::InvalidResponse("manifest asset name mismatch".into()));
    }
    Ok(DevManifest { version, commit_sha, run_id, run_number, arch, asset_name, sha256 })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = "winrust-dev-manifest 1\nchannel dev\nversion v0.9.0\n\
        commit 0123456789abcdef0123456789abcdef01234567\nrun_id 555\nrun_number 100\n\
        arch x64\naaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa WinRust-x64.exe\n";

    #[test]
    fn parses_valid_dev_manifest_and_rejects_mismatched_channel_arch_or_asset() {
        let m = parse_dev_manifest_body(VALID, Arch::X64).unwrap();
        assert_eq!(m.commit_sha, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!((m.run_id, m.run_number, m.asset_name.as_str()), (555, 100, "WinRust-x64.exe"));
        let ver_valid = VALID.replace("WinRust-x64.exe", "WinRust-x64-run100-555.exe");
        let mv = parse_dev_manifest_body(&ver_valid, Arch::X64).unwrap();
        assert_eq!(mv.asset_name, "WinRust-x64-run100-555.exe");
        assert!(parse_dev_manifest_body(&VALID.replace("WinRust-x64.exe", "WinRust-x64-run99-555.exe"), Arch::X64).is_err());
        assert!(parse_dev_manifest_body(&VALID.replace("WinRust-x64.exe", "WinRust-arm64-run100-555.exe"), Arch::X64).is_err());
        assert!(parse_dev_manifest_body(VALID, Arch::Arm64).is_err());
        assert!(parse_dev_manifest_body(&VALID.replace("channel dev", "channel stable"), Arch::X64).is_err());
        assert!(parse_dev_manifest_body(&VALID.replace("WinRust-x64.exe", "evil.exe"), Arch::X64).is_err());
        assert!(parse_dev_manifest_body(&VALID.replace("run_number 100", "run_number 0"), Arch::X64).is_err());
        assert!(parse_dev_manifest_body(&format!("{VALID}bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb WinRust-x64.exe\n"), Arch::X64).is_err());
        assert!(!dev_key_configured(""));
        assert!(!dev_key_configured("   \n"));
        assert!(!dev_key_configured("abcd"));
        assert!(dev_key_configured(&"a".repeat(64)));
    }
}
