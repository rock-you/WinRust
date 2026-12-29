# Developer Channel Signing Setup (Repository Owner)

This guide explains the one-time configuration required for **signed, unattended** Developer Channel auto-updates in `HuhDept/WinRust`.

Until these steps are completed, Developer Channel remains safe:
- Discovery and update notifications continue to work.
- Unattended `SYSTEM` installation stays **disabled** (missing `dev-update-key.pub` / signature).
- Users may still explicitly download and run **"Install anyway"** with a per-build unsigned warning and confirmation dialog.

## Why a Separate Key Is Mandatory
- The **Stable** Ed25519 private key (`%USERPROFILE%\.winrust\update-signing.key`, matching `update-key.pub`) must stay **offline** forever.
- Never upload the Stable private key to GitHub Actions.
- The Developer Channel uses its own Ed25519 keypair (`dev-update-key.pub` in the repo root, private key in a protected GitHub Environment secret). Even if CI were compromised, **Stable users cannot be affected**.

## Step 1 — Generate the Separate Developer Keypair
Run this locally using a **separate** key path so you never overwrite your offline Stable key:

```powershell
cargo build --release -p winrust-sign
$env:WINRUST_SIGNING_KEY = "$env:USERPROFILE\.winrust\dev-update-signing.key"
.\target\release\winrust-sign.exe keygen dev-update-key.pub
```

- Back up `%USERPROFILE%\.winrust\dev-update-signing.key` offline.
- Verify `dev-update-key.pub` contains a single 64-character lowercase hex line (different from `update-key.pub`).
- Commit `dev-update-key.pub` to `main`.

## Step 2 — Create the Protected `dev-channel` GitHub Environment
In **GitHub → Settings → Environments**:
1. Create a new environment named **`dev-channel`**.
2. Under **Deployment branches and tags**, select **Selected branches and tags** and add only:
   - `main`
3. Under **Environment secrets**, add:
   - Name: `WINRUST_DEV_SIGNING_KEY`
   - Value: exact 64-character hex contents of `dev-update-signing.key` (no extra whitespace/newlines).

Do **not** add `WINRUST_DEV_SIGNING_KEY` as a repository-wide secret. Scoping it to the `dev-channel` environment (plus `if: github.event_name == 'push' && github.ref == 'refs/heads/main' && github.repository == 'HuhDept/WinRust'` in `.github/workflows/build.yml`) ensures PR workflows, forks, and untrusted build steps never see it.

## Step 3 — Verify Workflow Permissions & First Publish
1. Confirm `.github/workflows/build.yml` keeps `permissions: contents: read` at the workflow level and grants `permissions: contents: write` **only** to the `publish-dev` job.
2. Push or merge a commit to `main`.
3. Wait for `build` (`x64`), `build-arm64`, and `publish-dev` to succeed.
4. Confirm a **pre-release** tagged `dev` appears on GitHub Releases containing:
   - `WinRust-x64-run<run_number>-<run_id>.exe`, `dev-manifest-x64.txt`, `dev-manifest-x64.sig`
   - `WinRust-arm64-run<run_number>-<run_id>.exe`, `dev-manifest-arm64.txt`, `dev-manifest-arm64.sig`
5. Confirm **`/releases/latest`** still points to the latest Stable release (the workflow always passes `--prerelease --latest=false`).

## Security & Publishing Isolation
- **No build-job executable ever receives the secret:** `publish-dev` never runs `cargo`, never compiles Rust code, and never executes any binary produced by the `build` job. Downloaded installer artifacts are hashed purely as inert data.
- **System OpenSSL signing only:** `WINRUST_DEV_SIGNING_KEY` is passed exclusively to `scripts/dev_sign.py` (with zero `GH_TOKEN` and zero network calls), which invokes the runner's preinstalled Git for Windows OpenSSL 3.x (`openssl pkeyutl -sign -rawin`), verifies the derived public key against committed `dev-update-key.pub`, self-verifies the Ed25519 signature, and zeroes/deletes temporary key material in `finally`.
- **Immutable assets + durable monotonic state:** `scripts/dev_publish.py` records the monotonic `(run_number, run_id)` highwater in the `dev` release body BEFORE uploading immutable versioned binaries (`WinRust-<arch>-run<run_number>-<run_id>.exe`), then `.sig`, then `dev-manifest-<arch>.txt` last (commit point). Missing-manifest interrupted publications fail closed or respect the recorded highwater, so older runs can never downgrade a newer build.
- **Optional additional hardening:** Because `publish-dev` uses the `dev-channel` environment, you may optionally add required reviewers on `dev-channel` or split `publish-dev` into a separate default-branch `workflow_run` workflow if you want an additional workflow-file boundary beyond `main` branch protection.

## Key Rotation / Revocation
- **Planned rotation:** Generate a new keypair, update `dev-update-key.pub` on `main`, wait for one signed Stable/dev bridge build if needed, then update `WINRUST_DEV_SIGNING_KEY` in `dev-channel`.
- **Emergency stop:** Delete `WINRUST_DEV_SIGNING_KEY` from `dev-channel` (and optionally delete the `dev` pre-release). Clients immediately stop unattended dev installs without touching Stable updates.
- **Older CI runs:** `scripts/dev_publish.py` compares `(run_number, run_id)` against the published manifest and skips any run less than or equal to a complete published build.
