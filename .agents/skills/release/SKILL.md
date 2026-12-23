---
name: release
description: >-
  Cut a standardized X.Y.Z-alpha.N or X.Y.Z semantic-version release of Roger (leondixon/roger):
  sync version manifests, run lint/test gates, build and verify macOS Apple
  Silicon DMG/zip + latest-mac.yml locally, confirm external GitHub actions,
  tag vX.Y.Z, publish the GitHub release, and verify the live updater feed.
  Use when the user says "/release", "cut a release", "publish a new version",
  or asks to release Roger.
argument-hint: "<X.Y.Z-alpha.N | X.Y.Z>"
---

# Release — Standardized `X.Y.Z` Release Workflow

Follow this checklist whenever cutting a release of Roger (`leondixon/roger`). Never publish a GitHub release, push a release tag, or delete existing releases/tags without explicit user confirmation (either directly in chat or via an approved Plan Card).

## 1. Semantic Versioning Standard (`X.Y.Z`)

- **Current stage: alpha.** Versions are `0.1.0-alpha.N`, starting at `0.1.0-alpha.1`. Add 1 to `N` for every release, whatever changed. When the app is ready for wider testing move to `0.1.0-beta.1`, then `0.1.0`.
- **Version format:** Always use strict SemVer: `X.Y.Z-alpha.N`, `X.Y.Z-beta.N` or `X.Y.Z`. Below, `X.Y.Z` stands for the full version including any suffix.
  - Why: `electron/updater.cjs` compares versions by SemVer precedence (`alpha.2` < `alpha.10` < `beta.1` < no suffix), and `electron-builder` requires valid SemVer to generate `latest-mac.yml` and versioned artifact filenames.
  - Keep the dot before the number: `alpha.10` sorts after `alpha.9`, but `alpha10` sorts before `alpha9`.
  - Never use two-part tags like `v0.1` or `0.1`.
- **Git tag format:** `vX.Y.Z` (annotated tag, e.g. `v0.1.0-alpha.1`).
- **Release title:** `Roger X.Y.Z` (e.g. `Roger 0.1.0-alpha.1`).
- **Canonical GitHub repository:** `leondixon/roger` (matches `build.publish` in `package.json`). Always pass `--repo leondixon/roger` to `gh` commands.
- **Always publish with `--latest`, including alphas.** The updater reads GitHub's `releases/latest`, which skips anything marked `--prerelease`, so installed copies would never see the update. `detectUpdateChannel: false` in `package.json` keeps the feed named `latest-mac.yml` for alphas; without it `electron-builder` writes `alpha-mac.yml`.

## 2. Pre-Flight Inspection

1. Check git state, current branch, tags, and existing GitHub releases:
   ```bash
   git status --short
   git branch -vv
   git tag -l
   gh release list --repo leondixon/roger --limit 20
   ```
2. Verify there are no unrelated uncommitted edits in the working tree.
3. Review commits since the previous release tag to draft accurate, user-facing release notes:
   ```bash
   git log --oneline <prev-tag>..HEAD
   ```

## 3. Sync Version Manifests to `X.Y.Z`

Keep all application manifests in lockstep on the exact `X.Y.Z` version:

1. `package.json` — set top-level `"version": "X.Y.Z"`.
2. `package-lock.json` — set both root `"version"` and `packages[""].version` to `"X.Y.Z"`.
3. `backend/Cargo.toml` — set `[package] version = "X.Y.Z"`.
4. `backend/Cargo.lock` — if `backend/Cargo.toml` changed, run `cargo check --manifest-path backend/Cargo.toml` so `Cargo.lock` updates cleanly.

Verify no stale version references remain in those manifests:
```bash
git diff package.json package-lock.json backend/Cargo.toml backend/Cargo.lock
```

## 4. Run Automated Verification Gates

All quality gates must pass before packaging:

```bash
bun run lint
bun test
cargo build --manifest-path backend/Cargo.toml --bins
cargo test --manifest-path backend/Cargo.toml
```

If dependencies are missing in a fresh worktree, install them first (`bun install --frozen-lockfile`) before running checks.

## 5. Build & Package Locally (macOS Apple Silicon)

Build the web frontend, Rust backend (`--release`), and macOS arm64 DMG/zip + `latest-mac.yml`:

```bash
rm -rf release/
npm run package:mac
```

Verify the generated artifacts exist in `release/`:
- `release/Roger-X.Y.Z-arm64.dmg`
- `release/Roger-X.Y.Z-arm64-mac.zip`
- `release/latest-mac.yml`

## 6. Validate `latest-mac.yml`, Checksums & Code Signature

1. **Inspect `release/latest-mac.yml`:**
   - Confirm `version: X.Y.Z`.
   - Confirm the `.zip` entry matches `Roger-X.Y.Z-arm64-mac.zip` with exact `size` and base64 `sha512` checksum matching the file on disk.
   - Quick check with Node (mirrors `electron/updater.cjs`'s `parseLatestMacYml` without needing Electron runtime):
     ```bash
     node -e '
       const fs = require("fs"), crypto = require("crypto");
       const yml = fs.readFileSync("release/latest-mac.yml", "utf8");
       const unquote = (s) => s.trim().replace(/^["'\'']|["'\'']$/g, "");
       let version = null, current = null;
       const files = [];
       for (const line of yml.split("\n")) {
         let m;
         if ((m = /^version:\s*(.+)$/.exec(line))) version = unquote(m[1]);
         else if ((m = /^\s*-\s*url:\s*(.+)$/.exec(line))) files.push((current = { url: unquote(m[1]) }));
         else if (current && (m = /^\s+sha512:\s*(.+)$/.exec(line))) current.sha512 = unquote(m[1]);
         else if (current && (m = /^\s+size:\s*(\d+)/.exec(line))) current.size = Number(m[1]);
         else if (/^\S/.test(line)) current = null;
       }
       const zip = files.find((f) => f.url.endsWith(".zip") && f.url.includes("arm64"));
       if (!version || !zip) throw new Error("Missing version or arm64 zip in latest-mac.yml");
       for (const f of files) {
         const buf = fs.readFileSync("release/" + f.url);
         const actual = crypto.createHash("sha512").update(buf).digest("base64");
         if (actual !== f.sha512 || buf.length !== f.size) {
           throw new Error("Checksum/size mismatch for " + f.url);
         }
       }
       console.log("OK:", version, files.map((f) => `${f.url} (${f.size} B)`).join(", "));
     '
     ```
2. **Verify ad-hoc macOS code signature:**
   ```bash
   codesign --verify --deep --strict release/mac-arm64/Roger.app
   ```
3. **Check for personal folder paths** (Rust embeds the build machine's home folder in panic messages; `build:rust` strips it). This must print nothing. Stop the release if it finds a match:
   ```bash
   LC_ALL=C grep -rlaF "$HOME/" release/mac-arm64/Roger.app
   ```

## 7. Confirmation Gate (Before External Side Effects)

Unless the user already approved these exact parameters in a Plan Card, pause and confirm:
- Version (`X.Y.Z`), git tag (`vX.Y.Z`) and release title.
- Target branch/commit being tagged.
- Assets to upload (`Roger-X.Y.Z-arm64.dmg`, `Roger-X.Y.Z-arm64-mac.zip`, `latest-mac.yml`).
- Any older releases or git tags to delete.

## 8. Commit, Tag & Publish to GitHub

1. Commit the version bump (and any release-prep files; never commit `release/`, which is gitignored):
   ```bash
   git add package.json package-lock.json backend/Cargo.toml backend/Cargo.lock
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
2. Verify the live updater feed endpoint that `electron/updater.cjs` polls:
   ```bash
   curl -fsSL https://github.com/leondixon/roger/releases/latest/download/latest-mac.yml
   ```
   Confirm HTTP 200 and `version: X.Y.Z` in the response.
3. Verify `git status` is clean.
