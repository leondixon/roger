---
name: testing
description: >-
  Roger's integration-first and headless UI testing philosophy, test locations
  across the 20 workspace crates, `test-support` features, and fast execution
  with `cargo-nextest`. Use whenever adding, updating, or running tests.
---

# Roger Testing Guide

## Philosophy

- **Focus on integration tests and headless UI testing.** Write tests that prove real end-to-end user-visible behavior: HTTP/WS endpoints, SQLite migrations & persistence, MCP relay/OAuth, worker/orchestrator/sync lifecycles, backend/UI wire contracts, and headless UI flows (see the `headless-ui` skill).
- **Do not add trivial unit tests.** Skip micro-unit tests for private helpers, getters, builders, formatters, enum labels, color math, or pure data-mapping details. Keep the test suite lightweight, fast, and high-signal.

## Where Tests Live (20 Workspace Crates)

- **Backend HTTP, E2E & orchestrator integration (`crates/roger-backend`)**: `src/e2e_tests.rs`, `src/slack_server_tests.rs`, `src/coordination/orchestrator/{lifecycle,fallback,status_refs,turbo}_tests.rs`, `src/mcp/{oauth,relay}.rs`, `src/worker/`, `src/sandbox_mode/`.
- **Persistence & sync (`crates/roger-db`, `crates/roger-sync`)**: SQLite schema/migration/persistence tests (`migrations_tests.rs`, `projects_tests.rs`, `settings_tests.rs`) and sync merge tests.
- **Runtime, integrations & workspace (`crates/roger-runtime`, `crates/roger-integrations`, `crates/roger-workspace`)**: `build_slots` concurrency/process tests, ACP/provider integration tests, HTTP-stub integration tests (`external.rs`, `approval_gate.rs`), and git diff/merge tests (`git_diff.rs`, `cargo_seed.rs`).
- **UI contracts, headless harness & app E2E (`crates/roger-state`, `crates/roger-test`, `crates/roger-views`, `crates/roger-app`, `crates/roger-kit`, `crates/roger-gpu`, `crates/roger-shell`)**: `roger-state/tests/backend_contract.rs`, `client/{urls,socket}.rs`, `prefs/store.rs`, `roger-test` offscreen harness, `roger-views` screen/a11y tree tests, `roger-app` headless/hot-reload/backend-lifecycle tests, `roger-kit` interaction & terminal tests, `roger-gpu` offscreen render tests.

### `test-support` Features

Crates that expose test stubs or CLI-isolation guards (`roger-integrations`, `roger-runtime`) gate them behind `features = ["test-support"]`, enabled under `[dev-dependencies]` in `crates/roger-backend/Cargo.toml` so production builds stay lean.

## Running Tests

```bash
cargo build -p roger-backend --bins                   # sandbox tests start the real binary
env -u GIT_EDITOR cargo nextest run --workspace       # fast parallel runner (isolated processes)
cargo test --workspace --doc                          # doc-tests
```

- Pass `env -u GIT_EDITOR` if your shell sets `GIT_EDITOR=false`, which otherwise overrides `-c core.editor=true` in git lifecycle tests.
- `cargo test --workspace` also works if `cargo-nextest` is unavailable (use `-- --test-threads=4` to avoid scheduler saturation in `turbo_tests`).
- Never touch `~/Library/Application Support/Clankers` or port `47821`, and never open a window (`--headless` always).
