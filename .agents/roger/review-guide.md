# Review guide

How much each part of this repo needs a human reviewer. Roger's Review guide reads this file.

A `##` heading sets the level. Each bullet is one area: a name in bold, the folders in backticks, then why it matters. Removed checks, weakened tests, secrets and database changes are always shown, whatever this file says.

## Critical

- **Security and access**: `crates/roger-backend/src/main.rs`, `crates/roger-backend/src/integrations/approval_gate.rs`, `crates/roger-backend/src/integrations/external.rs`, `crates/roger-backend/src/mcp/sign_in.rs`, `crates/roger-app/src/backend/**`, `crates/roger-shell/src/web/**`, `crates/roger-shell/src/url_policy.rs`, `crates/roger-shell/src/opener.rs` decides who can call the app and what agents and web pages are allowed to do
- **Updates**: `crates/roger-shell/src/updater.rs`, `packaging/app-update.yml` decides what code an installed app downloads and runs
- **Agent-facing tools**: `crates/roger-backend/src/mcp/server/**`, `crates/roger-backend/src/mcp/registry.rs` agents and scripts outside the app depend on these

## High

- **Stored data**: `crates/roger-backend/src/db.rs`, `crates/roger-backend/src/coordination/orchestrator/store.rs`, `crates/roger-shell/src/window_state.rs`, `crates/roger-shell/src/quick_entry.rs` saved chats, threads and settings must survive an update
- **Running agents**: `crates/roger-backend/src/runtime/**`, `crates/roger-backend/src/coordination/orchestrator/runner.rs`, `crates/roger-backend/src/coordination/orchestrator/bus.rs` starts processes on the user's machine and tracks their state
- **Worktrees and git**: `crates/roger-backend/src/workspace/git_diff.rs`, `crates/roger-backend/src/workspace/terminal.rs`, `crates/roger-backend/src/coordination/orchestrator/mod.rs` a mistake here can lose uncommitted work

## Medium

- **App logic**: `crates/roger-backend/**`, `crates/roger-app/**`, `crates/roger-state/**`, `crates/roger-protocol/**`, `crates/roger-shell/**` behaviour behind what the user sees

## Low

- **Interface**: `crates/roger-views/**`, `crates/roger-kit/**`, `crates/roger-layout/**`, `crates/roger-text/**`, `crates/roger-gpu/**`, `crates/roger-core/**`, `crates/roger-tokens/**`, `tokens/**` visible as soon as it breaks
- **Tooling**: `scripts/**`, `packaging/**`, `crates/roger-test/**` builds, packages and checks the app

## Notes

- A change to what a thread is allowed to do, merge or delete matters more than how it looks.
- Changes to shared types matter only when stored data or agent-facing tools depend on them.
