# Task Lifecycle & Execution — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`orchestrator/{spawn,runner,task_lifecycle,settle,merging,merge_gate,remote_exec,restart_resume,sleep,worktree_gc,test_runner,origin_sync,outcome_text,status_refs,workspace_files}.rs`, `work.rs`

## Core Types

`SpawnTaskRequest`/`Outcome`/`Error`, `PromoteWorktreeResult`, `ClaimedThreads`, `OrphanWorktreeReport`, `TaskTestRunner`, `SafeFileError`, `extract_linear_keys`

## Merge Gate

A repo is gated when `.agents/roger/merge-gate.toml` exists on its base branch; other repos merge as before.

- **Where:** `merging::run_queued_merge_inner` asks `merge_gate::clear_to_merge` before it takes the repo lock. Every merge route of a gated repo is queued through it.
- **What runs:** `affected_tests` maps the changed files to crates and adds every crate that depends on them. The gate brings the base branch into the thread's branch, runs the rule file's `prepare` steps, then `cargo nextest run` for those crates only.
- **What counts:** a pass is stored on the thread as `merge_check` and belongs to one branch commit. `still_clear` checks it again under the repo lock. If the base branch moved, the pass holds unless the new changes affect a tested crate.
- **Held merges:** `checks_failed` and `checks_unavailable` blockers. The user can have the agent fix the tests (`fix_checks`), run them again, or merge anyway (`override_checks`), which is recorded as `overridden`.
- **Pushing:** a gated merge leaves a receipt (`passed` or `overridden`) for its merge commit. Before the app pushes `main`, `gate_receipts::check_base_push` looks for commits without one. If they affect any crate, the merge stays local and `merge_push_error` names them.
- **Missing tool:** when `cargo` or cargo nextest cannot run, `merge_check.missing_tool` names the tool and the machine. The banner's Install button posts to `/api/machines/{node_id|local}/tools/{tool}/install`, which returns a Terminal Card.

## Continuing After an Install

The install request can carry `then` (`run_merge_again` or `retry_thread`). It is saved with the Terminal Card, and the hub acts on it once when the install succeeds, so closing the app does not lose it. It does nothing if the thread is no longer blocked on the same problem. Agents cannot call the route; paired phones can.

## Worktree Removal

A merge only merges. Once the thread is recorded as merged, `worktree_gc::remove_after_merge` makes one checked attempt to remove its worktree and branch. An hourly sweep retries whatever was kept.

- **Removed only when:** the work is on the base branch (local is enough, even if the push failed), nothing is uncommitted, no live thread, chat or project uses the folder, and no process runs in it. The primary checkout is always refused.
- **Merged outside Roger:** the sweep removes the worktree once its thread is closed, squash merges included.
- **Kept:** the thread keeps `worktree_path`, and `task_merge_completed` carries the reason in `merge.worktree_kept`. A kept worktree never fails the merge.
- **Branch:** stays while an open thread builds on it.
- **Worker threads:** the worker is asked through `cleanup_merged_remote_worktree`, now or when it next connects.

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `task_created`, `task_updated` | `OrchEvent` (P) -> `/api/ws` | `spawn`, `runner`, `task_lifecycle`, `settle`, `merging`, `decisions`, `blockers`, `linear_blockers`, `loop_runner`, `nodes`, `work_types`, `auto_fix`, MCP -> `orch_events`, `subthreads::on_event`, UI | `{ task: OrchTask }` |
| `task_progress` | `OrchEvent` (E, 250ms throttle; instant on tool call) -> `/api/ws` | `runner.rs` -> UI WS | `{ task_id, activity, tool_call?, delta_preview? }` |
| `task_turn_finished`, `task_completed`, `task_failed` | `OrchEvent` (P, W, S) -> `/api/ws` | `settle.rs`, `runner.rs`, MCP `task_complete` -> `wakeups`, `plan_explainer`, `activity_summary` (Immediate), UI | `{ task_id, title, summary/error, assistant_message?/artifacts[]? }` |
| `task_cancelled`, `task_deleted` | `OrchEvent` (P; S on cancelled) -> `/api/ws` | `task_lifecycle.rs` -> `activity_summary`, `plan_explainer` (cancel on delete), UI | `{ task_id, title, merged? }` |
| `task_merge_completed`, `task_merge_blocked` | `OrchEvent` (P) -> `/api/ws` | `merging.rs`, `settle.rs`, `routes/merges.rs` -> `orch_events`, UI | `{ task_id, title, merge }` (`merge.cleaned_worktree`, `merge.worktree_kept?`) / `{ task_id, title, error, blocker? }` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `active_tasks` / `active_loop_checks` cancel channels | `oneshot<()>` / `oneshot<LoopCheckAbortReason>` | `stop`/`cancel`/`reload`/`compute_pause`/`supersede` -> `runner.rs` / `loop_runner.rs` | Cancels live turn (`TaskCancelReason::{DevReload,Superseded,ComputePause}`) or loop check |
