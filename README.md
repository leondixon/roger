# roger-rust

Native Rust + Metal GPU UI for Roger and its backend, decoupled from the Electron/Svelte `roger` repository.

## Quick Start

```bash
# Run the interactive demo (release build, adaptive monitor Hz)
cargo run --release -p roger-app -- --demo

# Start the backend (port 47821), then connect from a second terminal
cargo run --release -p roger-backend
cargo run --release -p roger-app -- --live

# Override animation refresh rate (default: active display Hz)
cargo run --release -p roger-app -- --demo --fps 120
```

## Backend

`crates/roger-backend` was imported from `roger` at `3d69d5d4`, plus the then-uncommitted video explainer work. It uses the same data folder as the Electron app by default, so do not run both at once; set `ROGER_DATA_DIR` for separate data.

Sandboxes ("Try it live") bundle `src/lib/mockClient.ts` from the `roger` checkout, so they need `ROGER_DEV_ROOT` to point there.

## Verification & Benchmarks

```bash
cargo clippy --workspace --exclude roger-backend --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p roger-app -- --demo --bench
cargo run --release -p roger-app -- --demo --size 1280x820 --test shot /tmp/roger-rust.png
```
