---
name: release
description: >-
  Cut a standardized X.Y.Z-alpha.N or X.Y.Z semantic-version release of Roger (leondixon/roger):
  bump the workspace version, run lint/test gates, build and verify the macOS Apple
  Silicon DMG/zip + latest-mac.yml locally, confirm external GitHub actions,
  tag vX.Y.Z, publish the GitHub release, and verify the live updater feed.
  Use when the user says "/release", "cut a release", "publish a new version",
  or asks to release Roger.
argument-hint: "<X.Y.Z-alpha.N | X.Y.Z>"
---

# Release — Standardized `X.Y.Z` Release Workflow

Follow this checklist whenever cutting a release of Roger (`leondixon/roger`). Never publish a GitHub release, push a release tag, or delete existing releases/tags without explicit user confirmation (either directly in chat or via an approved Plan Card).

Nothing here needs a Roger window. Do not launch `release/Roger.app`.

## 1. Semantic Versioning Standard (`X.Y.Z`)

- **Current stage: alpha.** Versions are `0.1.0-alpha.N`, starting at `0.1.0-alpha.1`. Add 1 to `N` for every release, whatever changed. When the app is ready for wider testing move to `0.1.0-beta.1`, then `0.1.0`.
- **Version format:** Always use strict SemVer: `X.Y.Z-alpha.N`, `X.Y.Z-beta.N` or `X.Y.Z`. Below, `X.Y.Z` stands for the full version including any suffix.
  - Why: `crates/roger-shell/src/updater.rs` compares versions by SemVer precedence (`alpha.2` < `alpha.10` < `beta.1` < no suffix) and ignores a version it cannot parse.
  - Keep the dot before the number: `alpha.10` sorts after `alpha.9`, but `alpha10` sorts before `alpha9`.
  - Never use two-part tags like `v0.1` or `0.1`.
- **Git tag format:** `vX.Y.Z` (annotated tag, e.g. `v0.1.0-alpha.1`). The updater downloads from the `vX.Y.Z` release, so the tag must match.
- **Release title:** `Roger X.Y.Z` (e.g. `Roger 0.1.0-alpha.1`).
- **Canonical GitHub repository:** `leondixon/roger` (matches `packaging/app-update.yml`). Always pass `--repo leondixon/roger` to `gh` commands.
- **Always publish with `--latest`, including alphas.** The updater reads GitHub's `releases/latest`, which skips anything marked `--prerelease`, so installed copies would never see the update.

## 2. Pre-Flight Inspection

1. Check git state, current branch, tags, existing GitHub releases and visibility:
   ```bash
   git status --short
   git branch -vv
   git tag -l
   gh release list --repo leondixon/roger --limit 20
   gh repo view leondixon/roger --json visibility
   ```
   The updater downloads without signing in, so installed copies see no updates while the repository is private. Tell the user if it is.
2. Verify there are no unrelated uncommitted edits in the working tree.
3. Review commits since the previous release tag to draft accurate, user-facing release notes:
   ```bash
   git log --oneline <prev-tag>..HEAD
   ```

## 3. Bump the Version to `X.Y.Z`

Every crate takes its version from one place:

1. `Cargo.toml` — set `[workspace.package] version = "X.Y.Z"`.
2. `Cargo.lock` — run `cargo update --workspace` so only the workspace crates change.

```bash
git diff Cargo.toml Cargo.lock
cargo pkgid -p roger-app  # ends in X.Y.Z
```

## 4. Run Automated Verification Gates

All quality gates must pass before packaging:

```bash
cargo clippy --workspace --all-targets -- -D warnings
scripts/lint-comments.py
scripts/lint-boundaries.py
cargo build -p roger-backend --bins
cargo test --workspace
```

If `crates/roger-backend/sandbox-client` changed since the previous release, also run `scripts/build-sandbox-client.sh` and check that it leaves `git status` clean.

## 5. Build & Package Locally (macOS Apple Silicon)

```bash
scripts/bundle-macos.sh
```

It empties `release/`, builds into it and uploads nothing. It builds the phone app first, which needs the `wasm32-unknown-unknown` target and the `wasm-bindgen-cli` version in `Cargo.lock` (`scripts/build-web.sh --help`). Verify the generated artifacts exist:
- `release/Roger.app`
- `release/Roger-X.Y.Z-arm64.dmg`
- `release/Roger-X.Y.Z-arm64-mac.zip`
- `release/latest-mac.yml`

## 6. Validate `latest-mac.yml`, Checksums & Code Signature

1. **Compare `release/latest-mac.yml` with the files on disk.** `version` must be `X.Y.Z`, and each `size` and base64 `sha512` must match:
   ```bash
   cat release/latest-mac.yml
   for f in release/Roger-X.Y.Z-arm64-mac.zip release/Roger-X.Y.Z-arm64.dmg; do
     echo "$f size=$(stat -f %z "$f") sha512=$(openssl dgst -sha512 -binary "$f" | openssl base64 -A)"
   done
   ```
2. **Verify the ad-hoc macOS code signature:**
   ```bash
   codesign --verify --deep --strict release/Roger.app
   ```
3. **Check for personal folder paths.** This must print nothing. Stop the release if it finds a match:
   ```bash
   LC_ALL=C grep -rlaF "$HOME/" release/Roger.app
   ```
   The script's `--remap-path-prefix` does not cover `env!("CARGO_MANIFEST_DIR")`, which `roger-app` uses to find the checkout. Until that is compiled out of release builds, `roger-app` matches.

## 7. Confirmation Gate (Before External Side Effects)

Unless the user already approved these exact parameters in a Plan Card, pause and confirm:
- Version (`X.Y.Z`), git tag (`vX.Y.Z`) and release title.
- Target branch/commit being tagged.
- Assets to upload (`Roger-X.Y.Z-arm64.dmg`, `Roger-X.Y.Z-arm64-mac.zip`, `latest-mac.yml`).
- Any older releases or git tags to delete.

## 8. Commit, Tag & Publish to GitHub

1. Commit the version bump (never commit `release/`, which is gitignored):
   ```bash
   git add Cargo.toml Cargo.lock
   git commit -m "chore(release): vX.Y.Z"
   ```
2. Create an annotated git tag on the release commit and push the tag to `origin`:
   ```bash
   git tag -a vX.Y.Z -m "Roger vX.Y.Z"
   git push origin vX.Y.Z
   ```
   *(If releasing directly from `main`, also push `main`: `git push origin main`. If running in an isolated Orchestrator worktree branch, leave `main` untouched so the Review Card merge lands the tagged commit cleanly.)*
3. Publish the GitHub release with all three assets:
   ```bash
   gh release create vX.Y.Z \
     --repo leondixon/roger \
     --title "Roger X.Y.Z" \
     --latest \
     --notes-file <release-notes.md> \
     release/Roger-X.Y.Z-arm64.dmg \
     release/Roger-X.Y.Z-arm64-mac.zip \
     release/latest-mac.yml
   ```

## 9. Optional: Delete Superseded Releases & Tags

When explicitly asked to remove older releases and their git tags:

```bash
# Deletes both the GitHub Release and its remote git tag
gh release delete <old-tag> --repo leondixon/roger --yes --cleanup-tag

# Remove local tag copy if present
git tag -d <old-tag> 2>/dev/null || true
```

## 10. Post-Release Verification

1. Verify GitHub release listing and attached assets:
   ```bash
   gh release list --repo leondixon/roger --limit 20
   gh release view vX.Y.Z --repo leondixon/roger
   ```
2. Verify the live updater feed that installed copies poll:
   ```bash
   curl -fsSL https://github.com/leondixon/roger/releases/latest/download/latest-mac.yml
   ```
   Confirm `version: X.Y.Z` in the response. It fails with 404 while the repository is private.
3. Verify `git status` is clean.
