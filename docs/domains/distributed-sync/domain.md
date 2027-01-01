# Distributed Sync — Domain

Multi-Mac SQLite hub-spoke replication, away-Mac mutation outbox/clashes, hub daemon & backups, and headless remote worker execution over Tailscale.
Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-sync/` — `src/{lib,catalog,change,exchange,journal,marks,merge,rows}.rs` *(SQLite journal, triggers, merge, protocol v1)*
- `crates/roger-backend/src/sync/` — `{mod,catalog,wire,link,member,hub_side,arrivals,files,away,requests,clashes}.rs` *(hub-spoke HTTP sync, away middleware, outbox, clash cards)*
- `crates/roger-backend/src/hub/` — `{mod,cli,backup,phone_app,project_work,updater}.rs` *(machine identity, following `origin/main`, whether the hub runs project threads, `hub` CLI subcommands, 24h online SQLite backups)*
- `crates/roger-backend/src/hub/transfer/` — `{run,routes,source,receive,host,wire,check_log}.rs` *(one-run hub transfer to a paired worker's Mac or Linux machine: `/api/hub/transfer*`, `/worker/hub/*`, record `hub-transfer.json`, event `hub:transfer_updated`; see [sync.md](../../sync.md))*
- `crates/roger-worker/src/` — `{lib,cli,server,protocol,git_sync,mcp_proxy,config_sync,builds,git_build,boot_guard,self_update,launchd,systemd}.rs` *(remote worker daemon, WS protocol v3, git/config sync, MCP proxy, self-update)*
- Coordinator-side bridges *(owned by `coordination` / `workspace-persistence`, tightly coupled here)*:
  - `crates/roger-coordination/src/orchestrator/{nodes,node_routing,pair_card,home}.rs`
  - `crates/roger-backend/src/http/workers.rs`
- Primary persistence artifacts: SQLite `sync_state` / `sync_rows` / `sync_shared` / `sync_marks` / `sync_machines` / `sync_requests` / `sync_request_results` / `sync_clashes` / `sync_adopted`, `machine_id` (`0600`), `backups/roger-hub-backup-*.db`, `worker_nodes`, `worker_pair_cards.json`, worker `repos/<project_id>.git`, `worktrees/`, `research-scratch/`, `synced_config.json`.

## Sub-Domains

| Sub-Domain | Responsibility |
|---|---|
| [**SQLite Sync Engine**](sqlite-sync-engine/domain.md) | Installs `AFTER` triggers on catalog tables into `sync_rows`/`sync_state`/`sync_shared`/`sync_marks`; computes FNV-1a schema fingerprint (`PROTOCOL = 1`); 3-way column merge for `Home::Shared`; random restore-detection marks (`Mark::{Pull,Push}`); paginated change exchange, sweep, and refusal handling |
| [**Hub Identity, CLI & Backups**](hub-identity-cli-backups/domain.md) | Race-safe `machine_id` creation (`0600` hard-link); `GET /api/hub`; `roger-backend hub {init,serve,status,install,uninstall}` (`DEFAULT_HUB_PORT = 47820`, `rgh_` token, Tailscale bind check, `com.roger.hub` launchd / `roger-hub.service` systemd); 24h online SQLite backups (`MAX_BACKUPS = 14`, single-file `DELETE` journal mode in `backups/`) |
| [**Hub-Spoke Sync Service**](hub-spoke-sync-service/domain.md) | 18-table `CATALOG` (+ local `sync_adopted`); `SyncService` lifecycle (`resume`, `start`, `PUT/DELETE /api/sync/hub`, `GET /api/sync/status`); member pull/push loops (`PAGE_ROWS = 400`, `PAGE_BYTES = 6 MiB`, 25s long-poll, retry `[1,2,5,15,30]s`); hub HTTP API (`/api/sync/{pull,push,run,repo-updated,files/{name}}`); attachment replication (up to 256 MiB); `Arrivals` hooks (ticket renumbering, same-project joining, `give_way`, WS announce); `RepoUpdatedSignal` -> `origin_sync` |
| [**Away Middleware, Outbox & Clashes**](away-middleware-outbox-clashes/domain.md) | `away_middleware` & `away_tool` enforce home-Mac execution: local synced reads, live `pass_on` proxy (stripping auth/preview tokens) for hub-homed calls & pending asks, durable outbox (`sync_requests`, `sync_request_results`) for `send`/`resolve`/`dismiss`/`PATCH artifact` with optimistic `show()`, exactly-once `claim()`, crash `recover_interrupted()`, 30d stale guard (`ASK_AFTER_DAYS`) & 60d retention; `git merge-file` auto-merge or human-only `VERSIONS_KIND` clash cards (`sync_clashes`) |
| [**Remote Worker Daemon**](remote-worker-daemon/domain.md) | Headless `roger-backend worker {init,install,serve,status,rotate,uninstall}` (`DEFAULT_WORKER_PORT = 47822`, Tailscale bind check, `com.roger.worker` / `roger-worker.service`); `/worker/*` HTTP + `/worker/session` WS (`WORKER_PROTOCOL_VERSION = 3`); bare repo & worktree git bundle/origin sync (`repos/<id>.git`, `worktrees/`); loopback HTTP-to-WS `WorkerMcpProxy` with media staging; config/secret sync (`synced_config.json`); binary push (`BuildsManifest`) & git self-update (`exit(75)` restart) |
| [**Coordinator Worker Bridge**](coordinator-worker-bridge/domain.md) *(hooks)* | `WorkerNodeManager` outbound WS supervisor (3s tick, 15s stale heartbeat, 2–30s backoff, RPC mux, tunneled MCP execution, load admission, auto-update tracker); stack routing & offline-fallback decision cards (`node_routing`); pairing cards (`/api/workers/pair-cards*`, `worker_pair_cards.json`); `/api/workers*` routes; thread home lookup (`away_home`, `must_run_here`) |

## Sub-Domain Wiring

```text
Member Mac (UI -> Axum)                      Hub Mac (hub serve)
  away_middleware ─► sync_requests (outbox)     hub_side (/api/sync/{pull,push,run,files,repo-updated})
  member::keep_pulling / keep_pushing ◄══HTTP══► roger-sync::Journal (18 CATALOG tables + triggers)
  arrivals::announce ─► EventHub (/api/ws)       requests::run ─► clashes::check/raise ─► local Router
                                                 hub/backup (24h SQLite copy, 14 kept)
Hub Coordinator (WorkerNodeManager)          Remote Worker Daemon (worker serve)
  http/workers + pair_card + node_routing        worker/server (/worker/* + /worker/session WS v3)
  WorkerNodeManager ◄═════WS + HTTP════════════► AcpSessionManager + git_sync + config_sync
  /mcp/orchestrator ◄══mcp:http_request/resp═══  WorkerMcpProxy (127.0.0.1 loopback + media stage)
```

- **Catalog & replication scope:** `CATALOG` syncs 18 tables in FK parent-first order (`sync_machines`, `projects` [shared with local `path`/`default_node_id`], `orch_tasks`, `orch_task_messages`, `orch_queued_messages`, `orch_task_waits`, `orch_decisions`, `orch_decision_chat_messages`, `orch_plan_replies`, `orch_plan_side_chats`, `orch_artifacts`, `orch_artifact_revisions`, `orch_artifact_annotations`, `orch_artifact_side_chats`, `orch_artifact_side_chat_messages`, `sync_requests`, `sync_request_results`, `sync_clashes`). Settings, keys, ACP sessions, workers, caches, standalone chats, and Slack threads remain machine-local.
- **Sync activation & recovery:** `sync::resume` installs `Journal` at boot if `hub_mode` or `sync_state` exists; `sync::start` runs `requests::recover_interrupted`, drains `requests::run_waiting`, and prunes 30d tombstones / 60d results every 6h. Member loops hold `SyncService::exchanging` across DB apply/push, transition `SyncState` (`Off -> Connecting -> UpToDate <-> Syncing | Unreachable | Refused | NeedsUpdate`), and reset from `pulled = 0` on `lost_track` (hub backup restore).
- **Away-Mac mutation & clash flow:** `away_middleware` proxies hub-homed mutations via `POST /api/sync/run` (`act_now`) after uploading referenced attachments (`files::send`); when offline/busy it persists to `sync_requests`, applies optimistic `requests::show`, and relies on `keep_pushing`. `OutcomeState` progresses `Running -> Done | Failed | Clash | Held | Gone`. Only UI clients (`AuthContext::UiClient`) may settle `sync_clashes` via `away_middleware::settle_or_run`; agents and Turbo cannot choose. `away_tool` allows `task_get`/`status_get`/`task_list` locally, proxies `task_send`, `task_cancel`, `task_stop` and `task_delete`, and rejects other away-thread mutations.
- **Ending a thread elsewhere (`requests::Ending`):** cancel, stop, cancel-merge and delete call the hub's plain route first (`end_now`), which works while versions differ, using the hub id saved by the last sync. Threads homed on another member, or an unreachable hub, go to `sync_requests` (`end_later`) and the reply names the machine in `waiting_for`. Late ones are safe: stop and cancel-merge expire after 10 minutes, cancel leaves merged or closed threads alone, and a waiting ending never triggers the "Deleted on another Mac" card. Repeats are harmless, so interrupted ones run again.
- **Worker lifecycle & MCP tunneling:** `WorkerNodeManager` maintains per-node WS sessions (`WorkerNodeStatus`: `Offline -> Online | Degraded | Draining`), drives self-update (`WorkerUpdateState`: `Idle -> WaitingForIdle -> Uploading | Building -> Restarting -> Idle | Failed | Unsupported`), places turns via `NodePlacement`, syncs git (origin or bundle), dispatches `task:start_turn`, streams `RemoteTurnEvent` to `runner.rs`, and executes tunneled agent MCP HTTP calls (`mcp:http_request` -> local `/mcp/*` -> `mcp:http_response`).
- **Enforced boundaries (`scripts/lint-boundaries.py`):**
  - Workspace crate layer: `roger-sync` -> `roger-protocol` only.
  - `roger-worker` sits below `roger-coordination` and never uses it, `sync`, `http` or `hub`. `roger-backend` passes the hub-transfer receiver in as `ExtraRoutes`, and the build stamp with `install_build_stamp`.
  - Inside `roger-backend`, `sync` may use storage, `coordination` and `app` (forbidden: `worker`, `http`, `hub`); `hub` and `http` have full access. Tracked exception: `mcp -> sync` (1).

### Links

| From -> To | Seam / Contract | Purpose |
|---|---|---|
| `hub-spoke-sync-service` <-> `sqlite-sync-engine` | `Journal`, `Catalog`, `Change`/`Page`, `Hooks` | Exchange changes and merge them into SQLite |
| `hub-identity-cli-backups` -> `hub-spoke-sync-service` | `machine_id`, `HubIdentity` | Identify each machine to `SyncService` |
| `hub-identity-cli-backups` -> `remote-worker-daemon` | `launchd` / `systemd` helpers, bind-IP check | `hub` CLI reuses the worker's service install code |
| `away-middleware-outbox-clashes` <-> `hub-spoke-sync-service` | `Link`, `RunAsk`/`Outcome`, `requests::run` | Forward away-Mac mutations to the hub and drain the outbox |
| `away-middleware-outbox-clashes` -> `sqlite-sync-engine` | `sync_requests`, `sync_request_results`, `sync_clashes` catalog tables | Outbox, results and clash cards replicate with other rows |
| `coordinator-worker-bridge` <-> `remote-worker-daemon` | `/worker/session` WS (v3) and `/worker/*` HTTP | Dispatch turns and stream telemetry and results |
| `coordinator-worker-bridge` -> `away-middleware-outbox-clashes` | `away_home`, `machine_name` | Look up a thread's home Mac |
| `workspace-persistence/sqlite-persistence-migrations` -> `sqlite-sync-engine` | `AFTER` triggers on catalog tables | Journal every local write |
| `workspace-persistence/eventhub-server-bootstrap` -> `away-middleware-outbox-clashes` | `away_middleware` layer | Intercept requests for away threads |
| `mcp-integrations/built-in-mcp-servers` -> `away-middleware-outbox-clashes` | `away_tool` | Apply the home-Mac rule to agent tool calls |
| `away-middleware-outbox-clashes` -> `coordination/orchestrator-store-routes` & `coordination/core-orchestrator-bus` | Store writes, `publish_event` | Run queued mutations and raise clash cards |
| `hub-spoke-sync-service` -> `workspace-persistence/eventhub-server-bootstrap` | `EventHub` | Announce arrived rows and mirrored asks to the UI |
| `hub-spoke-sync-service` -> `coordination/task-lifecycle-execution` | `sync_project_origin_for_branch` | Refresh a repo after another machine updates it |
| `client-protocol/backend-transport-client` -> `hub-spoke-sync-service` & `hub-identity-cli-backups` | `/api/sync/{hub,status}`, `/api/hub` | Connect a Mac to a hub and report status |
| `coordinator-worker-bridge` -> `coordination/task-lifecycle-execution` | `RemoteTurnEvent` | Feed remote turn output to the runner |
| `coordinator-worker-bridge` -> `coordination/decisions-autonomy-loops-routing` | Routing and offline-fallback decision cards | Ask where a thread should run |
| `coordinator-worker-bridge` -> `mcp-integrations/built-in-mcp-servers` | `mcp:http_request` / `mcp:http_response` | Execute tunneled agent MCP calls |
| `coordinator-worker-bridge` -> `client-protocol/client-store-reducers` | `workers:updated`, pair-card events | Show worker nodes and pairing cards |
| `coordination/task-lifecycle-execution` -> `remote-worker-daemon` | `ensure_readonly_worktree` | Local runs reuse the worker's read-only worktree helpers |
| `remote-worker-daemon` -> `runtime/acp-transport-session-manager` | `AcpSessionManager` | Run agent turns on the worker |
| `remote-worker-daemon` -> `runtime/provider-adapters-model-catalog` | `providers::check_all_integrations` | Report which providers the worker can run |
| `remote-worker-daemon` -> `runtime/resource-control` | `build_slots`, `compute_monitor`, `keep_awake` | Limit builds and report machine load |
| `remote-worker-daemon` -> `workspace-persistence/git-worktrees-merge-diffs` | `git_diff`, `cargo_seed` | Manage worktrees and capture diffs |
| `remote-worker-daemon` -> `workspace-persistence/workspace-file-access-pty-terminals` | `workspace::terminal` | Serve terminals for worker worktrees |
| `remote-worker-daemon` -> `mcp-integrations/external-mcp-registry-secret-relay` | `McpRegistry`, `SecretStore` | Apply synced MCP servers and secrets |

## Condensed Events

Events are documented with the sub-domain that owns them.

- [SQLite Sync Engine](sqlite-sync-engine/domain.md#events)
- [Hub Identity, CLI & Backups](hub-identity-cli-backups/domain.md#events)
- [Hub-Spoke Sync Service](hub-spoke-sync-service/domain.md#events)
- [Away Middleware, Outbox & Clashes](away-middleware-outbox-clashes/domain.md#events)
- [Remote Worker Daemon](remote-worker-daemon/domain.md#events)
- [Coordinator Worker Bridge](coordinator-worker-bridge/domain.md#events)
