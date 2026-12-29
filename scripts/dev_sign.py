"""Isolated Ed25519 manifest signer using system-installed OpenSSL 3.x (no repo-built binaries).

Never invokes Cargo, GitHub CLI, or any binary built by the CI `build` job.
Reads the 64-hex Ed25519 private seed strictly from `WINRUST_DEV_SIGNING_KEY` (never argv),
verifies the derived public key matches `dev-update-key.pub`, signs each manifest with
`openssl pkeyutl -sign -rawin`, self-verifies each signature with `openssl pkeyutl -verify -rawin`,
and overwrites + deletes temporary key material in a `finally` block.
"""
from pathlib import Path
import argparse
import base64
import os
import re
import shutil
import subprocess
import sys
import tempfile

# RFC 8410 Ed25519 PKCS#8 v1 prefix for a 32-byte raw seed.
ED25519_PKCS8_PREFIX = bytes.fromhex("302e020100300506032b657004220420")
HEX64_RE = re.compile(r"^[0-9a-fA-F]{64}$")


OPENSSL_CANDIDATES = (
    r"C:\Program Files\Git\mingw64\bin\openssl.exe",
    r"C:\Program Files\Git\usr\bin\openssl.exe",
)


def find_openssl() -> str:
    """Finds a trusted system-installed OpenSSL executable (prefers native mingw64 OpenSSL over MSYS usr/bin)."""
    for candidate in OPENSSL_CANDIDATES:
        if Path(candidate).is_file():
            return candidate
    found = shutil.which("openssl")
    if found:
        return found
    raise RuntimeError("system openssl executable not found")


def _seed_to_pkcs8_pem(seed_hex: str) -> bytes:
    raw = seed_hex.strip()
    if not HEX64_RE.match(raw):
        raise ValueError("signing key must be 64 hex characters")
    der = ED25519_PKCS8_PREFIX + bytes.fromhex(raw)
    b64 = base64.encodebytes(der).decode("ascii").strip()
    return f"-----BEGIN PRIVATE KEY-----\n{b64}\n-----END PRIVATE KEY-----\n".encode("ascii")


def _run_openssl(openssl: str, args: list[str]) -> bytes:
    p = subprocess.run([openssl, *args], capture_output=True)
    if p.returncode != 0:
        err = p.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"openssl {' '.join(args[:2])} failed: {err}")
    return p.stdout


def sign_manifests_with_openssl(
    seed_hex: str,
    expected_pub_hex: str,
    pairs: list[tuple[Path, Path]],
    openssl: str | None = None,
):
    """Signs `(manifest_path, sig_out_path)` pairs after checking derived pubkey and self-verifying signatures."""
    want_pub = expected_pub_hex.strip().lower()
    if not HEX64_RE.match(want_pub):
        raise ValueError("committed developer public key is missing or invalid")
    pem = _seed_to_pkcs8_pem(seed_hex)
    ossl = openssl or find_openssl()
    with tempfile.TemporaryDirectory(prefix="winrust-sign-") as td:
        key_file = Path(td) / "dev.pem"
        pub_der = Path(td) / "dev.pub.der"
        sig_bin = Path(td) / "sig.bin"
        try:
            key_file.write_bytes(pem)
            _run_openssl(ossl, ["pkey", "-in", str(key_file), "-pubout", "-outform", "DER", "-out", str(pub_der)])
            pub_bytes = pub_der.read_bytes()
            if len(pub_bytes) < 32 or pub_bytes[-32:].hex() != want_pub:
                raise ValueError("signing key does not match committed dev-update-key.pub")
            for manifest_path, sig_out in pairs:
                if sig_bin.exists():
                    sig_bin.unlink()
                _run_openssl(ossl, [
                    "pkeyutl", "-sign", "-inkey", str(key_file), "-rawin",
                    "-in", str(manifest_path), "-out", str(sig_bin),
                ])
                raw_sig = sig_bin.read_bytes()
                if len(raw_sig) != 64:
                    raise RuntimeError(f"unexpected Ed25519 signature length: {len(raw_sig)}")
                _run_openssl(ossl, [
                    "pkeyutl", "-verify", "-pubin", "-inkey", str(pub_der), "-keyform", "DER",
                    "-rawin", "-in", str(manifest_path), "-sigfile", str(sig_bin),
                ])
                sig_out.write_text(raw_sig.hex() + "\n", encoding="utf-8", newline="\n")
        finally:
            if key_file.exists():
                key_file.write_bytes(b"\x00" * len(pem))
                key_file.unlink()


def _write_github_output(key: str, value: str):
    out = os.environ.get("GITHUB_OUTPUT")
    if out:
        with open(out, "a", encoding="utf-8") as f:
            f.write(f"{key}={value}\n")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--env-var", default="WINRUST_DEV_SIGNING_KEY")
    ap.add_argument("--arches", required=True)
    ap.add_argument("--out-dir", required=True)
    ap.add_argument("--pub-file", required=True)
    ns = ap.parse_args()
    seed = os.environ.get(ns.env_var, "").strip()
    if not seed:
        print(f"{ns.env_var} is not configured; skipping signing and publish.")
        _write_github_output("signed", "false")
        return 0
    arches = [a.strip() for a in ns.arches.split(",") if a.strip()]
    if not arches:
        _write_github_output("signed", "false")
        return 0
    out_dir = Path(ns.out_dir)
    pairs = [(out_dir / f"dev-manifest-{a}.txt", out_dir / f"dev-manifest-{a}.sig") for a in arches]
    try:
        pub_hex = Path(ns.pub_file).read_text(encoding="utf-8")
        sign_manifests_with_openssl(seed, pub_hex, pairs)
    except Exception as e:
        print(f"dev_sign error: {e}", file=sys.stderr)
        return 1
    _write_github_output("signed", "true")
    return 0


if __name__ == "__main__":
    sys.exit(main())
