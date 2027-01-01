# Coordinator Worker Bridge — Sub-Domain

Part of [Distributed Sync](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-coordination/src/orchestrator/{nodes,node_routing,pair_card,home}.rs`, `crates/roger-backend/src/http/workers.rs`

## Core Types

`WorkerNodeManager`, `LocalNodeState`, `NodePlacement` (`Local`/`Remote`/`WaitForNode`), `RemoteTurnEvent`, `WorkerNodeStatus`, `WorkerUpdateState`, `WorkerMismatchKind`, `NodeRoutingDecisionMeta`, `StackProposal`, `WorkerPairCards`, `AwayHome`

## The Hub Is Never Automatic

When `hub_identity.hub` is set, `Local` is not a candidate unless the thread is pinned to `local` or already ran there. This holds for every routing mode, Start now and local-only threads. The worker offline card may list the hub, never recommended, when it is not excluded and project work is on. With project work off, a hub pick is refused.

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
| `HubToWorkerFrame` — turn & control | WS `/worker/session` JSON (v2) | `WorkerNodeManager` (`nodes.rs`) -> `worker/server.rs` | `task:start_turn` (`RemoteTurnDispatch`), `task:cancel`, `task:permission_respond`, `config:sync` (`WorkerConfigSyncBundle`), `repo:sync` |
| `HubToWorkerFrame` — RPC & MCP | WS `/worker/session` JSON (v2) | `WorkerNodeManager` (`nodes.rs`) -> `worker/server.rs` | `task:{diff,file,image,cleanup}_request`, `worktree:cleanup` (`only_if_exported` for merged threads), `mcp:http_response` |
| `RemoteTurnEvent` | Tokio `mpsc` (`ActiveRemoteRun`) | `WorkerNodeManager` (`nodes.rs`) -> `orchestrator/runner.rs` | `Delta`, `Thought`, `ToolCall`, `FilesChanged`, `Finished { outcome, acp_session_id, head_sha, dirty, error }`, `Disconnected` |
| Worker HTTP Data/Control Plane | HTTP `/worker/*` (Bearer token) | `WorkerNodeManager` -> `worker/server.rs` | `/worker/{health,probe}`, `/worker/repos/{id}/{refs,seed-origin,sync-origin,bundle}`, `/worker/tasks/{id}/{export-bundle,push-branch,media}`, `/worker/config/sync`, `/worker/update`, `/worker/update/from-git`, `/worker/exec` (merge gates and checks for a hub that runs no project work) |
