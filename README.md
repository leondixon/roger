# roger-rust

Roger as a native Rust app: a Metal GPU UI (`crates/roger-app`) and the backend it runs (`crates/roger-backend`). Nothing else is needed to build or run it.

## Quick Start

```bash
# Build both programs, then run the app. It starts the backend itself and stops it on quit
cargo build --release
cargo run --release -p roger-app

# Demo data, without a backend
cargo run --release -p roger-app -- --demo

# Override animation refresh rate (default: active display Hz)
cargo run --release -p roger-app -- --demo --fps 120
```

| Flags | What the app shows |
| --- | --- |
| none | Your data, through its own backend |
| `--read-only` | The same, without changing anything from the UI |
| `--demo` | Demo data |
| `--snapshot FILE` | An exported snapshot |
| `--live`, `--backend-url URL` | A backend you run yourself. `--live` is read-only unless you add `--writable` |

`test`, `snapshot` and `--bench` never start a backend.

## Backend

The app looks for a backend on port 47821 (`--port` or `ROGER_PORT` to change it). If none answers, it starts one with a random token and restarts it up to three times if it crashes. A backend that is already running is used only if it accepts the app's token (`--token`, `--token-file` or `ROGER_AUTH_TOKEN`), and is left running on quit.

Data lives in `~/Library/Application Support/Clankers`, the same folder as the older Electron app, so do not run both at once. Set `ROGER_DATA_DIR` for separate data.

Inside a Roger thread (`ROGER_SESSION_TOKEN` is set) the app shows demo data unless `ROGER_DATA_DIR` is set, so agents cannot run unfinished code on your data.

`crates/roger-backend` was imported from `roger` at `3d69d5d4`, plus the then-uncommitted video explainer work.

## Development

```bash
scripts/dev.sh
```

This one command builds and runs the app and its backend with `ROGER_DEV=1`. The app then watches the source and, after you save a file, does the following:

| What changed | What happens |
| --- | --- |
| `roger-views`, `roger-kit`, `roger-layout` | The views are rebuilt and swapped into the running app. |
| `tokens/default.toml` | The running app reads it again. |
| `roger-backend` | A "Backend update" button appears. It rebuilds and swaps the backend, which pauses running threads and then continues them. |
| Any other crate | The app is rebuilt, and then a "Restart app" button appears. The backend and its threads keep running during the restart. |
| `Cargo.toml` or `Cargo.lock` of the workspace | Both of the last two. |

Once another crate has changed, edits to views also need the restart, because new views may no longer fit the running app. A failed build shows the compiler error in the same button and leaves everything running. The watcher only runs when the app starts its own backend, so not with `--demo`, `--live` or `--backend-url`.

Dev mode also reports backend crashes and panics in the app to the backend's auto-fix, which starts a thread to fix them. Nothing is reported outside dev mode.

### Without a window

`--headless` (or `ROGER_HEADLESS=1`) runs the whole app, with its backend and hot reload, but shows no window, Dock icon, dialog or notification, never takes the focus, and leaves the clipboard alone. `scripts/dev.sh --headless` works too. Inside an agent session (`CLAUDECODE`, `ROGER_SESSION_TOKEN` and similar variables) this is the default, and `--show` opens a window anyway.

With `--stdin-steps` it reads test steps from stdin, one JSON object a line, and quits at the end of the input. A step waits up to a minute for what it names to appear:

```bash
printf '%s\n' \
  '{"op":"click","test_id":"open-settings-btn"}' \
  '{"op":"shot","path":"/tmp/settings.png"}' \
  '{"op":"dump_tree"}' | cargo run -p roger-app -- --demo --headless --stdin-steps
```

Sandboxes ("Try it live") inject `crates/roger-backend/src/coordination/sandbox/client.js`, which is committed. After changing `crates/roger-backend/sandbox-client`, rebuild it with `scripts/build-sandbox-client.sh` (needs [bun](https://bun.sh)).

## macOS app

```bash
scripts/bundle-macos.sh
```

This empties `release/` and builds into it, on an Apple silicon Mac:

| File | What it is |
| --- | --- |
| `Roger.app` | Both programs, the design tokens and the icon, signed ad hoc |
| `Roger-<version>-arm64.dmg` | The first install |
| `Roger-<version>-arm64-mac.zip` | What the updater downloads |
| `latest-mac.yml` | What the updater reads to find the zip and check it |

Nothing is uploaded. To release, attach the last three to a GitHub release tagged `v<version>` in the repository named in `packaging/app-update.yml`. The other bundle settings are in `packaging/Info.plist`.

## Verification & Benchmarks

```bash
cargo clippy --workspace --exclude roger-backend --all-targets -- -D warnings
cargo build -p roger-backend --bins  # the sandbox tests start the real program
cargo test --workspace
cargo run --release -p roger-app -- --demo --bench
cargo run --release -p roger-app -- --demo --size 1280x820 --test shot /tmp/roger-rust.png
```
