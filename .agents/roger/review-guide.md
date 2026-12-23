# Review guide

How much each part of this repo needs a human reviewer. Roger's Review guide reads this file, and `/check` should read it too.

A `##` heading sets the level. Each bullet is one area: a name in bold, the folders in backticks, then why it matters. Removed checks, weakened tests, secrets and database changes are always shown, whatever this file says.

## Critical

- **Security and access**: `backend/src/main.rs`, `backend/src/integrations/approval_gate.rs`, `backend/src/integrations/external.rs`, `backend/src/mcp/sign_in.rs`, `electron/main.cjs`, `electron/preload.cjs`, `electron/updater.cjs` decides who can call the app and what agents and the window are allowed to do
- **Agent-facing tools**: `backend/src/mcp/server/**`, `backend/src/mcp/registry.rs` agents and scripts outside the app depend on these

## High

- **Stored data**: `backend/src/db.rs`, `backend/src/coordination/orchestrator/store.rs` saved chats and threads must survive an update
- **Running agents**: `backend/src/runtime/**`, `backend/src/coordination/orchestrator/runner.rs`, `backend/src/coordination/orchestrator/bus.rs` starts processes on the user's machine and tracks their state
- **Worktrees and git**: `backend/src/workspace/git_diff.rs`, `backend/src/workspace/terminal.rs`, `backend/src/coordination/orchestrator/mod.rs` a mistake here can lose uncommitted work

## Medium

- **App logic**: `backend/src/**` behaviour behind what the user sees

## Low

- **Interface**: `src/**`, `public/**`, `index.html`, `quick-entry.html` visible as soon as it breaks
- **Tooling**: `scripts/**`, `build/**`, `docs/**` not shipped to users

## Notes

- A change to what a thread is allowed to do, merge or delete matters more than how it looks.
- Changes to shared types matter only when stored data or agent-facing tools depend on them.
