# Hub-Spoke Sync Service — Sub-Domain

Part of [Distributed Sync](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/sync/{mod,catalog,wire,link,member,hub_side,arrivals,files,start}.rs`

## Core Types

`SyncService`, `SyncStatus`, `SyncState` (`Off`/`Connecting`/`UpToDate`/`Syncing`/`Unreachable`/`Refused`/`NeedsUpdate`), `Link`, `LinkError`, `Caller`, `Marks`, `Asks`, `MachineSeen`, `Arrivals`, `Subject`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `permission:requested` / `permission:resolved` | `EventHub` -> `/api/ws` | `sync::take_asks`, `orchestrator/nodes.rs` -> `roger-state`, `orchestrator/bus.rs`, `worker/server.rs` | `PermissionRequestEvent` / `{ id, chat_id, outcome, option_id }` |
| `approval:requested` / `approval:resolved` | `EventHub` -> `/api/ws` | `sync::take_asks` -> `roger-state`, `orchestrator/bus.rs` | `ApprovalRequestRecord` (hub-hosted pending approvals mirrored onto member Macs) |
| `orchestrator:event` (`task_updated`, `task_deleted`, `task_turn_finished`, `decision_requested`, `decision_resolved`, `artifact_updated`) | `EventHub` / `OrchBus` -> `/api/ws` | `sync/arrivals.rs` (direct to `EventHub`), `sync/clashes.rs` (via `publish_event`) -> `roger-state` | Synced task/decision/artifact deltas and `VERSIONS_KIND` clash cards |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `POST /api/sync/{pull,push,run,repo-updated}`, `GET/PUT /api/sync/files/{name}` | Member HTTP -> Hub Axum | `sync/link.rs` -> `sync/hub_side.rs` (`AuthContext::UiClient` + schema fingerprint check; a `member` device bearer must match `caller.machine`) | `PullAsk`/`PushAsk`/`RunAsk`/`RepoUpdatedAsk` / raw attachment bytes |
| `POST /api/sync/start` | Member HTTP -> Hub Axum | `orchestrator/spawn.rs` -> `sync/start.rs` | `StartAsk { caller, id, thread }` -> `SpawnTaskOutcome`; a repeated `id` returns the first thread. Sent for new top-level threads left on Auto while the hub is reachable |
| `PUT/DELETE /api/sync/hub`, `POST /api/sync/hub/join`, `GET /api/sync/status`, `GET /api/hub` | UI HTTP -> Local Axum | `roger-state` (`client/hub.rs`) -> `sync/mod.rs`, `hub/mod.rs` | `{ address, token }`, `JoinSyncHubRequest { address, code }` -> `JoinSyncHubResponse { token, status }`, `SyncStatus`, `HubIdentity` |
| `POST /m/join` | Member backend -> Hub Axum (public, code-gated) | `sync/mod.rs` -> `http/devices.rs` | `JoinHubRequest { code, device_name, machine_id }` -> `JoinHubResponse { device_id, token }` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `PullAsk` / `PullReply` | `POST /api/sync/pull` (25s long-poll) | `sync/member.rs` <-> `sync/hub_side.rs` | `{ caller, since, marks, asks_seen, repo_updates_since, wait }` <-> `{ lost_track, mark, hub, hub_name, page, asks, asks_mark, machines, repo_updates_seq, repo_updates }` |
| `PushAsk` / `PushReply` | `POST /api/sync/push` | `sync/member.rs` <-> `sync/hub_side.rs` | `{ caller, pulled, marks, changes[] }` <-> `{ lost_track, mark, refusals[] }` |
| `RepoUpdatedAsk` / `RepoUpdatedSignal` | `POST /api/sync/repo-updated` & `PullReply` | Member <-> Hub `SyncService` -> `origin_sync::sync_project_origin_for_branch` | `{ project_id, base_branch }` / `{ seq, project_id, base_branch, from_machine }` |
