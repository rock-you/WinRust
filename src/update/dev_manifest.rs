//! Developer manifest signing integration tests.
use winrust_common::dev_updates::{Arch, verify_dev_manifest};

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

    const BODY: &str = "winrust-dev-manifest 1\nchannel dev\nversion v0.9.0\n\
        commit 0123456789abcdef0123456789abcdef01234567\nrun_id 555\nrun_number 100\n\
        arch x64\naaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa WinRust-x64.exe\n";

    #[test]
    fn verifies_signature_first_and_rejects_wrong_key_tamper_and_unconfigured() {
        let dev_sk = SigningKey::from_bytes(&[11; 32]);
        let stable_sk = SigningKey::from_bytes(&[22; 32]);
        let dev_pk = hex(dev_sk.verifying_key().as_bytes());
        let sig = hex(&dev_sk.sign(BODY.as_bytes()).to_bytes());
        let stable_sig = hex(&stable_sk.sign(BODY.as_bytes()).to_bytes());

        let m = verify_dev_manifest(BODY.as_bytes(), &sig, &dev_pk, Arch::X64).unwrap();
        assert_eq!((m.run_id, m.run_number, m.arch), (555, 100, Arch::X64));
        assert!(verify_dev_manifest(BODY.as_bytes(), &sig, "", Arch::X64).is_err());
        assert!(verify_dev_manifest(BODY.as_bytes(), &stable_sig, &dev_pk, Arch::X64).is_err());
        assert!(verify_dev_manifest(BODY.replace("100", "101").as_bytes(), &sig, &dev_pk, Arch::X64).is_err());
        assert!(verify_dev_manifest(BODY.as_bytes(), &sig, &dev_pk, Arch::Arm64).is_err());
    }
}
