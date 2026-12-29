"""Fail-closed preparation and ordered publication for signed rolling `dev` pre-releases.

Security & monotonicity guarantees:
- Immutable versioned binaries (`WinRust-<arch>-run<run_number>-<run_id>.exe`) prevent overwriting
  live downloads during an upload or interrupted publication.
- A durable monotonic publication record (`winrust-dev-state` JSON embedded in the release body)
  is recorded BEFORE any asset upload, and combined with versioned asset names + existing manifests
  so an older run can NEVER downgrade even when an earlier publication crashed before uploading
  `dev-manifest-<arch>.txt`.
- Unversioned legacy partial assets (`WinRust-<arch>.exe` or `dev-manifest-<arch>.sig`) without a
  manifest or durable state record fail closed instead of guessing first publication.
- Assets upload in strict commit-point order: durable state record -> immutable binary -> `.sig` -> `.txt` last.
"""
from pathlib import Path
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys

REPO = "HuhDept/WinRust"
ARCHES = (("WinRust", "x64"), ("WinRust-arm64", "arm64"))
KEY_RE = re.compile(r"^[0-9a-fA-F]{64}$")
SHA_RE = re.compile(r"^[0-9a-fA-F]{40}$")
STATE_RE = re.compile(r"<!--\s*winrust-dev-state:(.*?)-->", re.DOTALL)
VERSIONED_BIN_RE = re.compile(r"^WinRust-(x64|arm64)-run(\d+)-(\d+)\.exe$")
KEEP_OLD_BINARIES = 2


def versioned_exe_name(arch: str, run_number: int, run_id: int) -> str:
    return f"WinRust-{arch}-run{run_number}-{run_id}.exe"


def parse_manifest_order(text: str) -> tuple[int, int]:
    """Extracts monotonic `(run_number, run_id)` from an existing `dev-manifest-<arch>.txt`, or raises ValueError."""
    rn = re.search(r"(?m)^run_number (\d+)$", text)
    ri = re.search(r"(?m)^run_id (\d+)$", text)
    if not rn or not ri:
        raise ValueError("existing dev manifest missing run_number or run_id")
    run_number, run_id = int(rn.group(1)), int(ri.group(1))
    if run_number <= 0 or run_id <= 0:
        raise ValueError("existing dev manifest has non-positive run metadata")
    return run_number, run_id


def parse_release_state(body: str) -> dict[str, tuple[int, int]]:
    """Parses the durable monotonic highwater map from the `dev` release body; fails closed on corruption."""
    m = STATE_RE.search(body or "")
    if not m:
        return {}
    try:
        raw = json.loads(m.group(1))
    except json.JSONDecodeError as e:
        raise RuntimeError(f"corrupt winrust-dev-state record in release body: {e}") from e
    if not isinstance(raw, dict):
        raise RuntimeError("corrupt winrust-dev-state record: expected object")
    out: dict[str, tuple[int, int]] = {}
    for arch, entry in raw.items():
        if arch not in ("x64", "arm64"):
            continue
        if not isinstance(entry, dict):
            raise RuntimeError(f"corrupt winrust-dev-state entry for {arch}")
        rn = entry.get("run_number")
        ri = entry.get("run_id")
        if not (isinstance(rn, int) and isinstance(ri, int) and rn > 0 and ri > 0):
            raise RuntimeError(f"invalid run_number/run_id in winrust-dev-state for {arch}")
        out[arch] = (rn, ri)
    return out


def format_release_notes(sha: str, run_number: int, state: dict[str, tuple[int, int]]) -> str:
    short = sha[:7]
    payload = {a: {"run_number": rn, "run_id": ri} for a, (rn, ri) in sorted(state.items())}
    encoded = json.dumps(payload, separators=(",", ":"), sort_keys=True)
    return (
        f"Rolling developer pre-release from `main` (commit `{short}`, run `#{run_number}`). "
        "Signed with the separate developer-channel Ed25519 key (not the Stable release key).\n\n"
        f"<!-- winrust-dev-state: {encoded} -->"
    )


def versioned_assets_for_arch(existing_assets: set[str], arch: str) -> list[tuple[int, int, str]]:
    found = []
    for name in existing_assets:
        m = VERSIONED_BIN_RE.match(name)
        if m and m.group(1) == arch:
            rn, ri = int(m.group(2)), int(m.group(3))
            if rn > 0 and ri > 0:
                found.append((rn, ri, name))
    found.sort()
    return found


def decide_arch_action(
    arch: str,
    new_run_number: int,
    new_run_id: int,
    release_exists: bool,
    existing_assets: set[str],
    body_state: dict[str, tuple[int, int]],
    fetch_existing_manifest,
) -> str:
    """Returns `'publish'` or `'skip'`, failing closed on any unexpected error or unrecorded partial state."""
    m_name = f"dev-manifest-{arch}.txt"
    s_name = f"dev-manifest-{arch}.sig"
    legacy_bin = f"WinRust-{arch}.exe"
    versioned = versioned_assets_for_arch(existing_assets, arch)
    known_orders: list[tuple[int, int]] = []
    if arch in body_state:
        known_orders.append(body_state[arch])
    if versioned:
        known_orders.append((versioned[-1][0], versioned[-1][1]))

    manifest_order: tuple[int, int] | None = None
    if release_exists and m_name in existing_assets:
        raw = fetch_existing_manifest(m_name)
        if raw is None:
            raise RuntimeError(f"failed to retrieve existing {m_name} from dev release")
        manifest_order = parse_manifest_order(raw)
        known_orders.append(manifest_order)
    elif release_exists and not known_orders and (legacy_bin in existing_assets or s_name in existing_assets):
        # Interrupted legacy/partial publication with missing manifest and no monotonic record: fail closed.
        raise RuntimeError(
            f"existing dev release has partial {arch} assets without {m_name} or durable highwater record"
        )

    if not known_orders:
        return "publish"

    highwater = max(known_orders)
    cand = (new_run_number, new_run_id)
    if cand < highwater:
        return "skip"
    if cand == highwater:
        # Allow same-run repair ONLY when manifest, signature, or its versioned binary is missing.
        want_bin = versioned_exe_name(arch, new_run_number, new_run_id)
        complete = (
            manifest_order == cand
            and (s_name in existing_assets)
            and ((want_bin in existing_assets) or (legacy_bin in existing_assets))
        )
        return "skip" if complete else "publish"
    return "publish"


def plan_upload_phases(out_dir: Path, arches: list[str], run_number: int, run_id: int) -> list[tuple[str, list[Path]]]:
    """Builds ordered upload batches: immutable versioned binaries -> `.sig` -> `.txt` manifests last."""
    bins = [out_dir / versioned_exe_name(a, run_number, run_id) for a in arches]
    sigs = [out_dir / f"dev-manifest-{a}.sig" for a in arches]
    mans = [out_dir / f"dev-manifest-{a}.txt" for a in arches]
    for p in bins + sigs + mans:
        if not p.is_file():
            raise FileNotFoundError(f"missing required release asset: {p}")
    return [("binaries", bins), ("signatures", sigs), ("manifests", mans)]


def stale_versioned_assets(existing_assets: set[str], arch: str, current_rn: int, current_ri: int) -> list[str]:
    """Returns older versioned binaries beyond KEEP_OLD_BINARIES to prune after the new manifest commits."""
    items = versioned_assets_for_arch(existing_assets | {versioned_exe_name(arch, current_rn, current_ri)}, arch)
    if len(items) <= KEEP_OLD_BINARIES:
        return []
    return [name for rn, ri, name in items[:-KEEP_OLD_BINARIES] if (rn, ri) < (current_rn, current_ri)]


def inspect_dev_release(run_gh) -> tuple[bool, set[str], dict[str, tuple[int, int]]]:
    """Queries `releases/tags/dev`. Returns `(False, set(), {})` ONLY on explicit HTTP 404; fails closed otherwise."""
    rc, stdout, stderr = run_gh(["api", "-i", f"repos/{REPO}/releases/tags/dev"])
    status = _extract_http_status(stdout) or _extract_http_status(stderr)
    if status == 404:
        return False, set(), {}
    if rc != 0 or status != 200:
        raise RuntimeError(f"GitHub API lookup of dev release failed (rc={rc}, status={status}): {stderr.strip()}")
    body = _split_http_body(stdout)
    try:
        data = json.loads(body)
    except json.JSONDecodeError as e:
        raise RuntimeError(f"invalid JSON from dev release API: {e}") from e
    assets = {a["name"] for a in data.get("assets", []) if isinstance(a, dict) and isinstance(a.get("name"), str)}
    state = parse_release_state(data.get("body") or "")
    return True, assets, state


def _extract_http_status(text: str):
    m = re.search(r"(?m)^HTTP/\S+\s+(\d{3})\b", text)
    if m:
        return int(m.group(1))
    m = re.search(r"\bHTTP\s+(\d{3})\b", text)
    return int(m.group(1)) if m else None


def _split_http_body(raw: str) -> str:
    for sep in ("\r\n\r\n", "\n\n"):
        if sep in raw:
            return raw.split(sep, 1)[1]
    return raw


def _run_gh(args: list[str]) -> tuple[int, str, str]:
    p = subprocess.run(["gh", *args], capture_output=True, text=True, encoding="utf-8", errors="replace")
    return p.returncode, p.stdout, p.stderr


def _fetch_manifest_asset(name: str, tmp_dir: Path) -> str:
    dst = tmp_dir / name
    if dst.exists():
        dst.unlink()
    rc, _, err = _run_gh(["release", "download", "dev", "--repo", REPO, "--pattern", name, "--dir", str(tmp_dir)])
    if rc != 0 or not dst.is_file():
        raise RuntimeError(f"gh release download {name} failed (rc={rc}): {err.strip()}")
    return dst.read_text(encoding="utf-8")


def _write_github_output(pairs: dict[str, str]):
    out = os.environ.get("GITHUB_OUTPUT")
    if not out:
        return
    with open(out, "a", encoding="utf-8") as f:
        for k, v in pairs.items():
            f.write(f"{k}={v}\n")


def cmd_prepare(args):
    pub = Path(args.key_file).read_text(encoding="utf-8").strip()
    if not KEY_RE.match(pub):
        print("Developer signing public key is not configured; skipping dev pre-release prepare.")
        _write_github_output({"skip": "true", "arches": "", "release_exists": "false"})
        return 0
    sha = args.sha.strip().lower()
    if not SHA_RE.match(sha):
        raise RuntimeError(f"invalid commit SHA: {args.sha}")
    ver = args.version.strip()
    if not re.match(r"^v\d+(\.\d+)+$", ver):
        raise RuntimeError(f"invalid version: {ver}")
    release_exists, existing_assets, body_state = inspect_dev_release(_run_gh)
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    prev_dir = out_dir / "_prev"
    prev_dir.mkdir(parents=True, exist_ok=True)
    selected = []
    for art_name, arch in ARCHES:
        src = Path(args.artifacts_dir) / art_name / "plugin-launcher.exe"
        if not src.is_file():
            continue
        decision = decide_arch_action(
            arch, args.run_number, args.run_id, release_exists, existing_assets, body_state,
            lambda name: _fetch_manifest_asset(name, prev_dir),
        )
        if decision != "publish":
            print(f"Skipping {arch}: existing dev release is newer than or equal to run {args.run_number}/{args.run_id}.")
            continue
        exe_name = versioned_exe_name(arch, args.run_number, args.run_id)
        exe_out = out_dir / exe_name
        shutil.copyfile(src, exe_out)
        digest = hashlib.sha256(exe_out.read_bytes()).hexdigest()
        lines = [
            "winrust-dev-manifest 1",
            "channel dev",
            f"version {ver}",
            f"commit {sha}",
            f"run_id {args.run_id}",
            f"run_number {args.run_number}",
            f"arch {arch}",
            f"{digest} {exe_name}",
        ]
        (out_dir / f"dev-manifest-{arch}.txt").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
        selected.append(arch)
    shutil.rmtree(prev_dir, ignore_errors=True)
    if not selected:
        print("No newer dev assets to publish.")
        _write_github_output({"skip": "true", "arches": "", "release_exists": str(release_exists).lower()})
        return 0
    _write_github_output({"skip": "false", "arches": ",".join(selected), "release_exists": str(release_exists).lower()})
    return 0


def execute_publish(
    out_dir: Path,
    arches: list[str],
    sha: str,
    run_number: int,
    run_id: int,
    run_gh,
):
    phases = plan_upload_phases(out_dir, arches, run_number, run_id)
    release_exists, existing_assets, body_state = inspect_dev_release(run_gh)
    next_state = dict(body_state)
    for a in arches:
        prev = next_state.get(a, (0, 0))
        if (run_number, run_id) < prev:
            raise RuntimeError(f"refusing to publish older {a} run {run_number}/{run_id} over {prev[0]}/{prev[1]}")
        next_state[a] = max(prev, (run_number, run_id))
    notes = format_release_notes(sha, run_number, next_state)
    # Record durable monotonic highwater BEFORE uploading any asset so interrupted runs cannot be downgraded.
    if not release_exists:
        rc, _, err = run_gh([
            "release", "create", "dev", "--repo", REPO, "--prerelease", "--latest=false",
            "--target", sha, "--title", "WinRust Developer Builds (main)", "--notes", notes,
        ])
        if rc != 0:
            raise RuntimeError(f"failed to create dev release shell: {err.strip()}")
    else:
        rc, _, err = run_gh([
            "release", "edit", "dev", "--repo", REPO, "--prerelease", "--latest=false",
            "--target", sha, "--notes", notes,
        ])
        if rc != 0:
            raise RuntimeError(f"failed to persist monotonic highwater state: {err.strip()}")
    for phase_name, files in phases:
        rc, _, err = run_gh(["release", "upload", "dev", *[str(p) for p in files], "--repo", REPO, "--clobber"])
        if rc != 0:
            raise RuntimeError(f"failed uploading {phase_name}: {err.strip()}")
    for a in arches:
        for old_name in stale_versioned_assets(existing_assets, a, run_number, run_id):
            rc, _, err = run_gh(["release", "delete-asset", "dev", old_name, "--repo", REPO, "--yes"])
            if rc:
                print(f"Warning: could not delete {old_name} (exit {rc}): {err.strip()}", file=sys.stderr)


def cmd_publish(args):
    arches = [a.strip() for a in args.arches.split(",") if a.strip()]
    if not arches:
        return 0
    execute_publish(Path(args.out_dir), arches, args.sha.strip().lower(), args.run_number, args.run_id, _run_gh)
    return 0


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("prepare")
    p.add_argument("--sha", required=True)
    p.add_argument("--run-id", type=int, required=True)
    p.add_argument("--run-number", type=int, required=True)
    p.add_argument("--version", required=True)
    p.add_argument("--artifacts-dir", required=True)
    p.add_argument("--out-dir", required=True)
    p.add_argument("--key-file", required=True)
    pub = sub.add_parser("publish")
    pub.add_argument("--sha", required=True)
    pub.add_argument("--run-id", type=int, required=True)
    pub.add_argument("--run-number", type=int, required=True)
    pub.add_argument("--arches", required=True)
    pub.add_argument("--out-dir", required=True)
    ns = ap.parse_args()
    try:
        return cmd_prepare(ns) if ns.cmd == "prepare" else cmd_publish(ns)
    except Exception as e:
        print(f"dev_publish error: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
