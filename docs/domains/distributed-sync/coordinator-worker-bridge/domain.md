# Coordinator Worker Bridge — Sub-Domain

Part of [Distributed Sync](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-coordination/src/orchestrator/{nodes,node_routing,pair_card,home}.rs`, `crates/roger-backend/src/http/workers.rs`

## Core Types

`WorkerNodeManager`, `LocalNodeState`, `NodePlacement` (`Local`/`Remote`/`WaitForNode`), `RemoteTurnEvent`, `WorkerNodeStatus`, `WorkerUpdateState`, `WorkerMismatchKind`, `NodeRoutingDecisionMeta`, `StackProposal`, `WorkerPairCards`, `AwayHome`

## The Hub Is Never Automatic

When `hub_identity.hub` is set, `Local` is not a candidate unless the thread is pinned to `local` or already ran there. This holds for every routing mode, Start now and local-only threads. The worker offline card may list the hub, never recommended, when it is not excluded and project work is on. With project work off, a hub pick is refused.

## When a Connection or the Hub Is Lost

- **A result is accepted only once it is saved.** The worker keeps every finished turn until the catch-up frame lists its run id in `accepted`. The hub stores the reply, brings the branch home and settles the thread before it settles the run and sends that. After a crash in between, the worker sends the turn again and it replaces the saved reply. A hub update waits for results being saved.
- **Cancels name a run.** For each reported turn the hub no longer awaits, it sends `task:cancel` before the catch-up frame. `CatchUp.cancel` stays empty.
- **Session tokens survive a hub restart.** `orch_remote_runs.session_token_hash` holds a SHA-256 hash, never the token. The first tool call of a reattached turn is checked against it, and only while the run is still awaited.
- **Approval cards follow their caller.** `mcp:http_cancel` aborts the hub's call and closes its card. A lost connection closes the unanswered cards of that worker; calls already approved run to their end.

## Mixed Versions

Protocol 3 differs from 2 as below. A worker on another version gets no new turns until it updates, but it stays connected and its running turns still come back.

| | Worker 2, hub 3 | Worker 3, hub 2 |
|---|---|---|
| Cancelled while away | `task:cancel` stops it | The run ids in `CatchUp.cancel` are understood |
| Approval over 290 s | The hub closes the card before the worker gives up at 300 s | The call waits; a dropped call leaves its card open |
| Finished turn | The worker drops its copy at the pong, before the hub has saved it | Kept until the next connection, then accepted |
| Kept results | Read from the report, up to 64 MiB in all | One frame each, at most about 8 MiB, sent before the report |

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `workers:updated` | `EventHub` -> `/api/ws` | `orchestrator/nodes.rs` -> `roger-state` | `Vec<WorkerNodeView>` (status, capabilities, telemetry, config sync & update state) |
| `orchestrator:event` (`worker_pair_card_updated`) | `OrchBus` -> `/api/ws` | `orchestrator/pair_card.rs` -> `roger-state` | `WorkerPairCardUpdate` (`card_id`, `card?`) |
| `orchestrator:event` (`task_created`, `decision_requested`, `decision_resolved`, `settings:updated`) | `OrchBus` / `EventHub` -> `/api/ws` | `orchestrator/node_routing.rs` -> `roger-state` | Stack routing proposal / offline-fallback cards & applied `AppSettings` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `/api/workers*` & `/api/workers/pair-cards*` | UI HTTP -> Hub Axum | `roger-state` -> `http/workers.rs`, `orchestrator/pair_card.rs` -> `WorkerNodeManager` | Pair/patch/delete/drain/test/update/sync-config/evaluate-routing & pair-card mutations |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `HubToWorkerFrame` — turn & control | WS `/worker/session` JSON (v3) | `WorkerNodeManager` (`nodes.rs`) -> `worker/server.rs` | `task:start_turn` (`RemoteTurnDispatch`), `task:cancel`, `task:permission_respond`, `config:sync` (`WorkerConfigSyncBundle`), `repo:sync` |
| `HubToWorkerFrame` — RPC & MCP | WS `/worker/session` JSON (v3) | `WorkerNodeManager` (`nodes.rs`) -> `worker/server.rs` | `task:{diff,file,image,cleanup}_request`, `worktree:cleanup` (`only_if_exported` for merged threads), `mcp:http_response` |
| `RemoteTurnEvent` | Tokio `mpsc` (`ActiveRemoteRun`) | `WorkerNodeManager` (`nodes.rs`) -> `orchestrator/runner.rs` | `Delta`, `Thought`, `ToolCall`, `FilesChanged`, `Finished { outcome, acp_session_id, head_sha, dirty, error }`, `Disconnected` |
| Worker HTTP Data/Control Plane | HTTP `/worker/*` (Bearer token) | `WorkerNodeManager` -> `worker/server.rs` | `/worker/{health,probe}`, `/worker/repos/{id}/{refs,seed-origin,sync-origin,bundle}`, `/worker/tasks/{id}/{export-bundle,push-branch,media}`, `/worker/config/sync`, `/worker/update`, `/worker/update/from-git`, `/worker/exec` (merge gates and checks for a hub that runs no project work) |
