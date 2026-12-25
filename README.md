# roger-rust

Standalone native Rust + Metal GPU UI for Roger, decoupled from the Electron/Svelte `roger` repository.

## Quick Start

```bash
# Run the interactive demo (release build, adaptive monitor Hz)
cargo run --release -p roger-app -- --demo

# Connect to a running roger-backend instance
cargo run --release -p roger-app -- --live --backend-url http://127.0.0.1:43111

# Override animation refresh rate (default: active display Hz)
cargo run --release -p roger-app -- --demo --fps 120
```

## Verification & Benchmarks

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p roger-app -- --demo --bench
cargo run --release -p roger-app -- --demo --size 1280x820 --test shot /tmp/roger-rust.png
```
