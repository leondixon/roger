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

This sets `ROGER_DEV=1`. The app watches the backend's source and shows a button that rebuilds and reloads the backend when it changes. It also turns on the backend's auto-fix endpoint.

Sandboxes ("Try it live") inject `crates/roger-backend/src/coordination/sandbox/client.js`, which is committed. After changing `crates/roger-backend/sandbox-client`, rebuild it with `scripts/build-sandbox-client.sh` (needs [bun](https://bun.sh)).

## macOS app

```bash
scripts/bundle-macos.sh
```

This builds `release/Roger.app` with both programs, the design tokens and the icon, and signs it ad hoc. Its settings are in `packaging/Info.plist`.

## Verification & Benchmarks

```bash
cargo clippy --workspace --exclude roger-backend --all-targets -- -D warnings
cargo build -p roger-backend --bins  # the sandbox tests start the real program
cargo test --workspace
cargo run --release -p roger-app -- --demo --bench
cargo run --release -p roger-app -- --demo --size 1280x820 --test shot /tmp/roger-rust.png
```
