# Distributed Sync — Sub-Domains & Events

Multi-Mac SQLite hub-spoke replication, away-Mac mutation outbox/clashes, hub daemon & backups, and headless remote worker execution over Tailscale.
Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-sync/` — `src/{lib,catalog,change,exchange,journal,marks,merge,rows}.rs` *(SQLite journal, triggers, merge, protocol v1)*
- `crates/roger-backend/src/sync/` — `{mod,catalog,wire,link,member,hub_side,arrivals,files,away,requests,clashes}.rs` *(hub-spoke HTTP sync, away middleware, outbox, clash cards)*
- `crates/roger-backend/src/hub/` — `{mod,cli,backup}.rs` *(machine identity, `hub` CLI subcommands, 24h online SQLite backups)*
- `crates/roger-backend/src/worker/` — `{mod,cli,server,protocol,git_sync,mcp_proxy,config_sync,builds,self_update,launchd,systemd}.rs` *(remote worker daemon, WS protocol v2, git/config sync, MCP proxy, self-update)*
- Coordinator-side bridges *(owned by `coordination` / `workspace-persistence`, tightly coupled here)*:
  - `crates/roger-backend/src/coordination/orchestrator/{nodes,node_routing,pair_card,home}.rs`
  - `crates/roger-backend/src/http/workers.rs`
- Primary persistence artifacts: SQLite `sync_state` / `sync_rows` / `sync_shared` / `sync_marks` / `sync_machines` / `sync_requests` / `sync_request_results` / `sync_clashes` / `sync_adopted`, `machine_id` (`0600`), `backups/roger-hub-backup-*.db`, `worker_nodes`, `worker_pair_cards.json`, worker `repos/<project_id>.git`, `worktrees/`, `research-scratch/`, `synced_config.json`.

## Sub-Domains

| Sub-Domain | Owning Paths | Responsibility | Core Types / State Machines |
|---|---|---|---|
| **SQLite Sync Engine** | `crates/roger-sync/src/{lib,catalog,journal,exchange,merge,marks,change,rows}.rs` | Installs `AFTER` triggers on catalog tables into `sync_rows`/`sync_state`/`sync_shared`/`sync_marks`; computes FNV-1a schema fingerprint (`PROTOCOL = 1`); 3-way column merge for `Home::Shared`; random restore-detection marks (`Mark::{Pull,Push}`); paginated change exchange, sweep, and refusal handling | `Catalog`, `Table`, `Home` (`Column`/`Parent`/`Shared`), `Journal`, `Audience` (`Hub`/`Machine`), `Change`, `Page`, `Refusal`/`RefusalReason` (`Taken`/`Stale`/`NotYours`/`MissingParent`), `Hooks`, `Accepted`, `Applied`, `Mark`, `SyncError` |
| **Hub Identity, CLI & Backups** | `crates/roger-backend/src/hub/{mod,cli,backup}.rs` | Race-safe `machine_id` creation (`0600` hard-link); `GET /api/hub`; `roger-backend hub {init,serve,status,install,uninstall}` (`DEFAULT_HUB_PORT = 47820`, `rgh_` token, Tailscale bind check, `com.roger.hub` launchd / `roger-hub.service` systemd); 24h online SQLite backups (`MAX_BACKUPS = 14`, single-file `DELETE` journal mode in `backups/`) | `HubIdentity`, `HubConfigFile`, `ResolvedHubServe`, `HubCliError`, `InstallOutcome` |
| **Hub-Spoke Sync Service** | `crates/roger-backend/src/sync/{mod,catalog,wire,link,member,hub_side,arrivals,files}.rs` | 18-table `CATALOG` (+ local `sync_adopted`); `SyncService` lifecycle (`resume`, `start`, `PUT/DELETE /api/sync/hub`, `GET /api/sync/status`); member pull/push loops (`PAGE_ROWS = 400`, `PAGE_BYTES = 6 MiB`, 25s long-poll, retry `[1,2,5,15,30]s`); hub HTTP API (`/api/sync/{pull,push,run,repo-updated,files/{name}}`); attachment replication (up to 256 MiB); `Arrivals` hooks (ticket renumbering, same-project joining, `give_way`, WS announce); `RepoUpdatedSignal` -> `origin_sync` | `SyncService`, `SyncStatus`, `SyncState` (`Off`/`Connecting`/`UpToDate`/`Syncing`/`Unreachable`/`Refused`/`NeedsUpdate`), `Link`, `LinkError`, `Caller`, `Marks`, `Asks`, `MachineSeen`, `Arrivals`, `Subject` |
| **Away Middleware, Outbox & Clashes** | `crates/roger-backend/src/sync/{away,requests,clashes}.rs` | `away_middleware` & `away_tool` enforce home-Mac execution: local synced reads, live `pass_on` proxy (stripping auth/preview tokens) for hub-homed calls & pending asks, durable outbox (`sync_requests`, `sync_request_results`) for `send`/`resolve`/`dismiss`/`PATCH artifact` with optimistic `show()`, exactly-once `claim()`, crash `recover_interrupted()`, 30d stale guard (`ASK_AFTER_DAYS`) & 60d retention; `git merge-file` auto-merge or human-only `VERSIONS_KIND` clash cards (`sync_clashes`) | `Request`, `Outcome`, `OutcomeState` (`Running`/`Done`/`Failed`/`Clash`/`Held`/`Gone`), `clashes::Kind` (`Answer`/`Edit`/`NotDone`/`Removed`), `clashes::Clash`, `clashes::Step` (`Run`/`Already`/`Gone`/`Clash`) |
| **Remote Worker Daemon** | `crates/roger-backend/src/worker/{cli,server,protocol,git_sync,mcp_proxy,config_sync,builds,self_update,launchd,systemd}.rs` | Headless `roger-backend worker {init,install,serve,status,rotate,uninstall}` (`DEFAULT_WORKER_PORT = 47822`, Tailscale bind check, `com.roger.worker` / `roger-worker.service`); `/worker/*` HTTP + `/worker/session` WS (`WORKER_PROTOCOL_VERSION = 2`); bare repo & worktree git bundle/origin sync (`repos/<id>.git`, `worktrees/`); loopback HTTP-to-WS `WorkerMcpProxy` with media staging; config/secret sync (`synced_config.json`); binary push (`BuildsManifest`) & git self-update (`exit(75)` restart) | `WorkerServerState`, `WorkerServerConfig`, `WorkerConfigFile`, `WorkerMcpProxy`, `HubToWorkerFrame`, `WorkerToHubFrame`, `RemoteTurnDispatch`, `WorkerHeartbeat`, `WorkerNodeView`, `WorkerConfigSyncBundle`, `WorkerUpdatePlan`, `BuildsManifest`, `UpdateTarget` |
| **Coordinator Worker Bridge** *(hooks)* | `crates/roger-backend/src/coordination/orchestrator/{nodes,node_routing,pair_card,home}.rs`, `crates/roger-backend/src/http/workers.rs` | `WorkerNodeManager` outbound WS supervisor (3s tick, 15s stale heartbeat, 2–30s backoff, RPC mux, tunneled MCP execution, load admission, auto-update tracker); stack routing & offline-fallback decision cards (`node_routing`); pairing cards (`/api/workers/pair-cards*`, `worker_pair_cards.json`); `/api/workers*` routes; thread home lookup (`away_home`, `must_run_here`) | `WorkerNodeManager`, `LocalNodeState`, `NodePlacement` (`Local`/`Remote`/`WaitForNode`), `RemoteTurnEvent`, `WorkerNodeStatus`, `WorkerUpdateState`, `WorkerMismatchKind`, `NodeRoutingDecisionMeta`, `StackProposal`, `WorkerPairCards`, `AwayHome` |

## Sub-Domain Wiring

```text
Member Mac (UI -> Axum)                      Hub Mac (hub serve)
  away_middleware ─► sync_requests (outbox)     hub_side (/api/sync/{pull,push,run,files,repo-updated})
  member::keep_pulling / keep_pushing ◄══HTTP══► roger-sync::Journal (18 CATALOG tables + triggers)
  arrivals::announce ─► EventHub (/api/ws)       requests::run ─► clashes::check/raise ─► local Router
                                                 hub/backup (24h SQLite copy, 14 kept)
Hub Coordinator (WorkerNodeManager)          Remote Worker Daemon (worker serve)
  http/workers + pair_card + node_routing        worker/server (/worker/* + /worker/session WS v2)
  WorkerNodeManager ◄═════WS + HTTP════════════► AcpSessionManager + git_sync + config_sync
  /mcp/orchestrator ◄══mcp:http_request/resp═══  WorkerMcpProxy (127.0.0.1 loopback + media stage)
```

- **Catalog & replication scope:** `CATALOG` syncs 18 tables in FK parent-first order (`sync_machines`, `projects` [shared with local `path`/`default_node_id`], `orch_tasks`, `orch_task_messages`, `orch_queued_messages`, `orch_task_waits`, `orch_decisions`, `orch_decision_chat_messages`, `orch_plan_replies`, `orch_plan_side_chats`, `orch_artifacts`, `orch_artifact_revisions`, `orch_artifact_annotations`, `orch_artifact_side_chats`, `orch_artifact_side_chat_messages`, `sync_requests`, `sync_request_results`, `sync_clashes`). Settings, keys, ACP sessions, workers, caches, standalone chats, and Slack threads remain machine-local.
- **Sync activation & recovery:** `sync::resume` installs `Journal` at boot if `hub_mode` or `sync_state` exists; `sync::start` runs `requests::recover_interrupted`, drains `requests::run_waiting`, and prunes 30d tombstones / 60d results every 6h. Member loops hold `SyncService::exchanging` across DB apply/push, transition `SyncState` (`Off -> Connecting -> UpToDate <-> Syncing | Unreachable | Refused | NeedsUpdate`), and reset from `pulled = 0` on `lost_track` (hub backup restore).
- **Away-Mac mutation & clash flow:** `away_middleware` proxies hub-homed mutations via `POST /api/sync/run` (`act_now`) after uploading referenced attachments (`files::send`); when offline/busy it persists to `sync_requests`, applies optimistic `requests::show`, and relies on `keep_pushing`. `OutcomeState` progresses `Running -> Done | Failed | Clash | Held | Gone`. Only UI clients (`AuthContext::UiClient`) may settle `sync_clashes` via `away_middleware::settle_or_run`; agents and Turbo cannot choose. `away_tool` allows `task_get`/`status_get`/`task_list` locally, proxies `task_send`, and rejects other away-thread mutations.
- **Worker lifecycle & MCP tunneling:** `WorkerNodeManager` maintains per-node WS sessions (`WorkerNodeStatus`: `Offline -> Online | Degraded | Draining`), drives self-update (`WorkerUpdateState`: `Idle -> WaitingForIdle -> Uploading | Building -> Restarting -> Idle | Failed | Unsupported`), places turns via `NodePlacement`, syncs git (origin or bundle), dispatches `task:start_turn`, streams `RemoteTurnEvent` to `runner.rs`, and executes tunneled agent MCP HTTP calls (`mcp:http_request` -> local `/mcp/*` -> `mcp:http_response`).
- **Enforced boundaries (`scripts/lint-boundaries.py`):**
  - Workspace crate layer: `roger-sync` -> `roger-protocol` only.
  - Backend module layer: `worker` may import `models, events, ticket_prefix, db, workspace, llm, runtime, auth, integrations, mcp` (forbidden: `coordination`, `sync`, `http`, `hub`); `coordination` may import `worker` + `app`; `sync` may import `models, events, ticket_prefix, db, llm, coordination, app` (forbidden: `worker`, `http`, `hub`); `hub` and `http` have full access.
  - Tracked `KNOWN_EXCEPTIONS`: `events -> worker` (1), `mcp -> sync` (1).

## Condensed Events

### Produced (Backend -> UI WS)

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `workers:updated` | `EventHub` -> `/api/ws` | `orchestrator/nodes.rs` -> `roger-state` | `Vec<WorkerNodeView>` (status, capabilities, telemetry, config sync & update state) |
| `permission:requested` / `permission:resolved` | `EventHub` -> `/api/ws` | `sync::take_asks`, `orchestrator/nodes.rs` -> `roger-state`, `orchestrator/bus.rs`, `worker/server.rs` | `PermissionRequestEvent` / `{ id, chat_id, outcome, option_id }` |
| `approval:requested` / `approval:resolved` | `EventHub` -> `/api/ws` | `sync::take_asks` -> `roger-state`, `orchestrator/bus.rs` | `ApprovalRequestRecord` (hub-hosted pending approvals mirrored onto member Macs) |
| `orchestrator:event` (`task_updated`, `task_deleted`, `task_turn_finished`, `decision_requested`, `decision_resolved`, `artifact_updated`) | `EventHub` / `OrchBus` -> `/api/ws` | `sync/arrivals.rs` (direct to `EventHub`), `sync/clashes.rs` (via `publish_event`) -> `roger-state` | Synced task/decision/artifact deltas and `VERSIONS_KIND` clash cards |
| `orchestrator:event` (`worker_pair_card_updated`) | `OrchBus` -> `/api/ws` | `orchestrator/pair_card.rs` -> `roger-state` | `WorkerPairCardUpdate` (`card_id`, `card?`) |
| `orchestrator:event` (`task_created`, `decision_requested`, `decision_resolved`, `settings:updated`) | `OrchBus` / `EventHub` -> `/api/ws` | `orchestrator/node_routing.rs` -> `roger-state` | Stack routing proposal / offline-fallback cards & applied `AppSettings` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| SQLite `AFTER INSERT/UPDATE/DELETE` triggers | SQLite (`sync_rows`) | Any local write to 18 `CATALOG` tables -> `roger-sync::Journal` | Row `(tbl, row_id, home, source, seq, deleted, parent_id)` recorded when `sync_state.muted = 0` |
| `POST /api/sync/{pull,push,run,repo-updated}`, `GET/PUT /api/sync/files/{name}` | Member HTTP -> Hub Axum | `sync/link.rs` -> `sync/hub_side.rs` (`AuthContext::UiClient` + schema fingerprint check) | `PullAsk`/`PushAsk`/`RunAsk`/`RepoUpdatedAsk` / raw attachment bytes |
| `PUT/DELETE /api/sync/hub`, `GET /api/sync/status`, `GET /api/hub` | UI HTTP -> Local Axum | `roger-state` (`client/hub.rs`) -> `sync/mod.rs`, `hub/mod.rs` | `{ address, token }`, `SyncStatus`, `HubIdentity` |
| `ServerEvent::PermissionRequested` & `AcpStreamEvent` (on worker) | Worker `EventHub` / ACP | Worker `AcpSessionManager` -> `worker/server.rs` | Forwarded to hub as `task:permission_requested` and 200ms-batched `task:progress` |
| `/api/workers*` & `/api/workers/pair-cards*` | UI HTTP -> Hub Axum | `roger-state` -> `http/workers.rs`, `orchestrator/pair_card.rs` -> `WorkerNodeManager` | Pair/patch/delete/drain/test/update/sync-config/evaluate-routing & pair-card mutations |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `PullAsk` / `PullReply` | `POST /api/sync/pull` (25s long-poll) | `sync/member.rs` <-> `sync/hub_side.rs` | `{ caller, since, marks, asks_seen, repo_updates_since, wait }` <-> `{ lost_track, mark, hub, hub_name, page, asks, asks_mark, machines, repo_updates_seq, repo_updates }` |
| `PushAsk` / `PushReply` | `POST /api/sync/push` | `sync/member.rs` <-> `sync/hub_side.rs` | `{ caller, pulled, marks, changes[] }` <-> `{ lost_track, mark, refusals[] }` |
| `RunAsk` / `Outcome` | `POST /api/sync/run` | `sync/away.rs` <-> `sync/hub_side.rs` -> `sync/requests.rs` | `{ caller, request: Request }` <-> `{ state: OutcomeState, status?, body }` (`x-roger-synced-request` header on local dispatch) |
| `RepoUpdatedAsk` / `RepoUpdatedSignal` | `POST /api/sync/repo-updated` & `PullReply` | Member <-> Hub `SyncService` -> `origin_sync::sync_project_origin_for_branch` | `{ project_id, base_branch }` / `{ seq, project_id, base_branch, from_machine }` |
| `HubToWorkerFrame` — turn & control | WS `/worker/session` JSON (v2) | `WorkerNodeManager` (`nodes.rs`) -> `worker/server.rs` | `task:start_turn` (`RemoteTurnDispatch`), `task:cancel`, `task:permission_respond`, `config:sync` (`WorkerConfigSyncBundle`), `repo:sync` |
| `HubToWorkerFrame` — RPC & MCP | WS `/worker/session` JSON (v2) | `WorkerNodeManager` (`nodes.rs`) -> `worker/server.rs` | `task:{diff,file,image,cleanup}_request`, `worktree:cleanup`, `mcp:http_response` |
| `WorkerToHubFrame` — telemetry & turns | WS `/worker/session` JSON (v2) | `worker/server.rs` -> `WorkerNodeManager` (`nodes.rs`) | `worker:heartbeat` (3s), `task:progress` (200ms), `task:permission_requested`, `task:turn_finished` |
| `WorkerToHubFrame` — RPC & MCP | WS `/worker/session` JSON (v2) | `worker/server.rs` -> `WorkerNodeManager` (`nodes.rs`) | `task:{diff,file,image,cleanup}_response`, `worktree:cleanup_response`, `config:sync_response`, `mcp:http_request` (`StagedMediaFile[]`) |
| `RemoteTurnEvent` | Tokio `mpsc` (`ActiveRemoteRun`) | `WorkerNodeManager` (`nodes.rs`) -> `orchestrator/runner.rs` | `Delta`, `Thought`, `ToolCall`, `FilesChanged`, `Finished { outcome, acp_session_id, head_sha, dirty, error }`, `Disconnected` |
| Worker HTTP Data/Control Plane | HTTP `/worker/*` (Bearer token) | `WorkerNodeManager` -> `worker/server.rs` | `/worker/{health,probe}`, `/worker/repos/{id}/{refs,seed-origin,sync-origin,bundle}`, `/worker/tasks/{id}/{export-bundle,push-branch,media}`, `/worker/config/sync`, `/worker/update`, `/worker/update/from-git` |
