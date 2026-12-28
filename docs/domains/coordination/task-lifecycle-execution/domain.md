# Task Lifecycle & Execution — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`orchestrator/{spawn,runner,task_lifecycle,settle,merging,restart_resume,sleep,worktree_gc,test_runner,origin_sync,outcome_text,status_refs,workspace_files}.rs`, `work.rs`

## Core Types

`SpawnTaskRequest`/`Outcome`/`Error`, `PromoteWorktreeResult`, `ClaimedThreads`, `OrphanWorktreeReport`, `TaskTestRunner`, `SafeFileError`, `extract_linear_keys`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `task_created`, `task_updated` | `OrchEvent` (P) -> `/api/ws` | `spawn`, `runner`, `task_lifecycle`, `settle`, `merging`, `decisions`, `blockers`, `linear_blockers`, `loop_runner`, `nodes`, `work_types`, `auto_fix`, MCP -> `orch_events`, `subthreads::on_event`, UI | `{ task: OrchTask }` |
| `task_progress` | `OrchEvent` (E, 250ms throttle; instant on tool call) -> `/api/ws` | `runner.rs` -> UI WS | `{ task_id, activity, tool_call?, delta_preview? }` |
| `task_turn_finished`, `task_completed`, `task_failed` | `OrchEvent` (P, W, S) -> `/api/ws` | `settle.rs`, `runner.rs`, MCP `task_complete` -> `wakeups`, `plan_explainer`, `activity_summary` (Immediate), UI | `{ task_id, title, summary/error, assistant_message?/artifacts[]? }` |
| `task_cancelled`, `task_deleted` | `OrchEvent` (P; S on cancelled) -> `/api/ws` | `task_lifecycle.rs` -> `activity_summary`, `plan_explainer` (cancel on delete), UI | `{ task_id, title, merged? }` |
| `task_merge_completed`, `task_merge_blocked` | `OrchEvent` (P) -> `/api/ws` | `merging.rs`, `settle.rs`, `routes/merges.rs` -> `orch_events`, UI | `{ task_id, title, merge }` / `{ task_id, title, error, blocker? }` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `active_tasks` / `active_loop_checks` cancel channels | `oneshot<()>` / `oneshot<LoopCheckAbortReason>` | `stop`/`cancel`/`reload`/`compute_pause`/`supersede` -> `runner.rs` / `loop_runner.rs` | Cancels live turn (`TaskCancelReason::{DevReload,Superseded,ComputePause}`) or loop check |
