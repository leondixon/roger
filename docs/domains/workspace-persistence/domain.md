# Workspace & Persistence — Domain

Git worktrees/merges/diffs, deterministic + AI hunk review ranking, repository domain indexing, safe workspace file & PTY terminal hosting, SQLite schema/migrations, `EventHub`, and Axum HTTP/WS server bootstrap.

Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-workspace/src/` — `lib.rs`, `git_diff.rs`, `cargo_seed/`, `run_targets.rs`, `attachments.rs`, `file_range.rs`, `skills.rs`, `change_guide.rs`, `review_hunks.rs`, `repo_index.rs`
- `crates/roger-backend/src/workspace/` — `mod.rs`, `locate.rs`, `markdown_files.rs`, `review_ranking.rs`, `terminal.rs`
- `crates/roger-db/src/` — `lib.rs`, `migrations.rs`, `orchestrator_schema.rs`, `settings.rs`, `projects.rs`, `chats.rs`, `acp_sessions.rs`, `approvals.rs`, `screenshots.rs`, `repo_indexes.rs`, `review_rankings.rs`, `work_tables.rs`, `worker_nodes.rs`
- `crates/roger-backend/src/http/` — `mod.rs`, `ws.rs`, `chats.rs`, `projects.rs`, `settings.rs`, `system.rs`, `workers.rs`, `workspace.rs`, `integrations.rs`
- `crates/roger-backend/src/` — `main.rs`, `server.rs`, `app.rs`, `events.rs`
- **Persisted state**: `<data_dir>/clankers.db` (SQLite WAL), `<data_dir>/{attachments,worktrees,artifact-media}/`, `<data_dir>/dev-reload-resume.json`

## Sub-Domains

| Sub-Domain | Responsibility |
|---|---|
| [**Git Worktrees, Merge & Diffs**](git-worktrees-merge-diffs/domain.md) | Worktree create/attach/remove (`worktrees_dir`), copy-on-write Cargo target seeding from the warmest sibling worktree (`cargo_seed`: clonefile on macOS, btrfs/XFS reflinks on Linux, both cargo target layouts, 10s budget, no copy fallback), origin base sync/push, squash/merge + conflict/zombie detection, scoped/branch/worktree diffs, manifest run-target detection, attachment sanitization (`attachments_dir`), HTTP `Range` streaming (`file_range`), ACP slash-command parsing (`skills`) |
| [**Review Guide & Hunk Ranking**](review-guide-hunk-ranking/domain.md) | Deterministic diff hunk parsing and risk classification (security/secrets, schema DDL, removed guards, lockfiles/generated), repo review-guide glob matching (`RepoGuide`), AI-assisted story/hunk ranking via prompt builder + parser, SQLite caching in `review_rankings` keyed by `(subject, fingerprint)` |
| [**Repo Domain Indexer**](repo-domain-indexer/domain.md) | Deterministic repository scan building domain boundaries, ownership cadence, and architecture summaries; path-to-domain matching; LLM refinement prompt/parser; worktree change listing |
| [**Workspace File Access & PTY Terminals**](workspace-file-access-pty-terminals/domain.md) | Workspace root resolution (`locate`), safe chat/worktree file reads & raw media serving (blocks sensitive paths; caps: 2 MB read, 512 KB preview, 512 MB raw), interactive login-shell and script PTY sessions (`openpty`, 256 KB scrollback, canonical-mode prompt readiness, `0o700` temp scripts, cached login `PATH`) |
| [**SQLite Persistence & Migrations**](sqlite-persistence-migrations/domain.md) | Manages `clankers.db` (`PRAGMA foreign_keys = ON`, `journal_mode = WAL`, 5s busy timeout), 3 data subdirs (`attachments`, `worktrees`, `artifact-media`), 8 logical table groups, and idempotent `SAVEPOINT` migrations + `trg_orch_tasks_ticket_number` trigger; exposes `Database::with_conn` for `orchestrator/store` and `sync` |
| [**EventHub & Server Bootstrap**](eventhub-server-bootstrap/domain.md) | CLI dispatch (`build_slots`, `worker`, `hub`, default local server), env token stripping (`ROGER_AUTH_TOKEN`, `ROGER_EXIT_WITH_LAUNCHER`), `AppState` wiring, `EventHub` (`broadcast::channel(512)`) + `CoreEvent` -> `ServerEvent` bridge, middleware stack (`auth::wrap_router` -> `sync::away_middleware` -> `PreviewSigner`), background loops & startup recovery, graceful shutdown handoff |
| [**HTTP REST & WS Transport**](http-rest-ws-transport/domain.md) | Thin Axum router composition (`build_router`), `/api/ws` upgrade with linearized snapshot replay + inbound `ClientWsMessage` dispatch, chat SSE streaming & `dev-reload-resume.json` reload/shutdown handoff (`chats.rs`), projects/repo-index, settings/agents/limits, compute, worker admin, files/skills/terminals, and MCP/external integration REST endpoints |

## Sub-Domain Wiring

```text
Client / UI ──HTTP/SSE/WS──► auth::wrap_router ──► sync::away_middleware ──► http::build_router
                                                                                │
  ┌─────────────────────────┬──────────────────────────┬────────────────────────┼───────────────────────┐
  ▼                         ▼                          ▼                        ▼                       ▼
http/ws.rs             http/chats.rs              http/{projects,           http/workspace.rs     delegated routers
(snapshot + EventHub   (SSE + EventHub +           settings,system,         (files, skills,       (orchestrator, mcp,
 <-> ClientWsMessage)   dev-reload-resume.json)    workers,integrations}     TerminalManager)      hub, sync, sandbox)
         ▲                                                │                        │
         └────────────── EventHub (broadcast 512) ◄───────┴────────────────────────┘
                               ▲
     CoreEventPublisher (roger-runtime, roger-integrations) · server.rs (3s compute + 45s Linear sweep)
```

- **SQLite 8 logical table groups & write-ownership split**:
  1. `settings` (`settings.rs` — app JSON, cached usage, migration flags)
  2. `projects`, `project_repo_indexes` (`projects.rs`, `repo_indexes.rs`)
  3. `chats`, `chat_messages`, `acp_sessions` (`chats.rs`, `acp_sessions.rs`)
  4. `approval_requests`, `screenshots` (`approvals.rs`, `screenshots.rs`)
  5. `review_rankings` (`review_rankings.rs`)
  6. `work_items`, `work_notes`, `work_tasks` (`work_tables.rs`)
  7. `orch_*` (21 tables: tasks, ticket counter, messages, queued messages, decisions, decision chats, plan replies/side-chats/change summaries, artifacts/revisions/annotations/side-chats/messages, standalone chats/messages, thread proposals, events, activity summaries, routing feedback, task waits) + `slack_threads` (`orchestrator_schema.rs`)
  8. `worker_nodes`, `sync_machines` (`worker_nodes.rs`, `orchestrator_schema.rs`)
  - **Ownership**: `roger-db` owns all DDL/migrations (`drop_retired_tables`, `ticket_prefix` backfill, `two_layer_routing_v1`, `define_slot_v1`, `delete_normal_chats_v1`) and CRUD for groups 1–5 & `worker_nodes`; `coordination/orchestrator/store/` owns CRUD for groups 6–7 via `Database::with_conn`; `roger-sync::Journal` installs `sync_*` tables + `AFTER` triggers on 18 `CATALOG` tables via `Database::with_conn`.
- **HTTP route surface (`http/mod.rs::build_router`)**:
  - `ws.rs`: `GET /api/ws`.
  - `chats.rs`: `/api/dev/prepare-reload`, `/api/streams`, `/api/permissions{,/{id}/respond}`, `/api/chats/{id}/{messages,messages/stream,stop}`, `/api/attachments{,/raw,/{filename}}` (25 MB raw / 36 MB JSON caps).
  - `projects.rs`: `/api/projects{,/origin-status,/repo-indexes,/repo-indexes/reindex}`, `/api/projects/{id}{,/sync-origin,/origin,/repo-index,/repo-index/refine}`.
  - `settings.rs`: `/api/health`, `/api/agents{,/{id}}`, `/api/settings`, `/api/setup/{status,{id}/install,{id}/sign-in}`, `/api/integrations/{status,models,test,antigravity/usage,claude/usage}`, `/api/provider-limits{,/check}`.
  - `system.rs` & `workers.rs`: `/api/system/compute`; `/api/workers{,/pair,/evaluate-routing,/sync-all,/{id}/{drain,test,update,sync-config}}`.
  - `workspace.rs` & `integrations.rs`: `/api/chats/{id}/files/{read,raw}`, `/api/skills`, `/api/terminals{,/{id},/{id}/{buffer,input,resize}}`; MCP/trust/approvals/Linear/Slack/browser routes.
  - Merged domain routers: `hub`, `sync`, `orchestrator::pair_card`, `orchestrator::repo_card` (`/api/workspace-repo-cards{,/{id}/confirm,/{id}/dismiss}`, UI only, pending cards in `<data_dir>/workspace_repo_cards.json`; applies changes through `workspace/project_edits.rs`, shared with `projects.rs`), `mcp::setup::routes`, `orchestrator_router`, `mcp::server`, `mcp::relay`, `auto_fix`, `sandbox`, `sandbox_mode`.
- **Server bootstrap, WS linearization & reload handoff**:
  - `server.rs::serve` validates bind/auth, opens `Database` + `AgentRegistry`, builds `AppState`, resumes `sync`, starts `mcp_setups`, and spawns `dispatcher`, `limit_coordinator`, `sleeper`, `keep_awake`, `worktree_gc`, `compute_monitor` (3s tick + 45s Linear sweep), `workers.supervisor`, `acp_prewarm`, `media_snapshot_backfill`, and `startup_recovery`.
  - `http/ws.rs` subscribes to `EventHub` while holding `AppState::active_streams` mutex so reconnecting clients receive linearized `ChatStreamSnapshot` + pending `PermissionRequested` + pending `ApprovalRequested` before live frames.
  - `POST /api/dev/prepare-reload` cancels active streams/tasks (3s grace), waits for merges (8s grace), and writes `<data_dir>/dev-reload-resume.json`; plain shutdown runs `hand_off_threads_for_shutdown` (`shutdown_task_ids` without overwriting a dev-reload handoff). On boot, `spawn_startup_recovery` reconciles interrupted merges and calls `resume_after_restart` (deletes file immediately, claims interrupted threads, reconciles orphans, sweeps blockers/auto-fix, waits 450ms for WS reconnect, resumes streams <300s old).
- **Enforced boundaries (`scripts/lint-boundaries.py`)**:
  - Crate layer: `roger-workspace` -> `{roger-protocol, roger-backend-models}` only; `roger-db` -> `{roger-protocol, roger-backend-models, roger-workspace}` only.
  - Backend module layer: `events` -> `{models}`; `db` -> `{models, events, ticket_prefix}`; `workspace` -> `{models, events, ticket_prefix, db}`; `http`, `main`, `app`, `server` have full backend module access. Tracked legacy exceptions (`KNOWN_EXCEPTIONS`, must not grow): `workspace -> runtime` (4), `workspace -> app` (1), `events -> coordination` (1), `events -> worker` (1).

### Links

| From -> To | Seam / Contract | Purpose |
|---|---|---|
| `http-rest-ws-transport` <-> `eventhub-server-bootstrap` | `AppState`, `build_router`, `EventHub` | Server mounts the router; handlers publish and subscribe events |
| `http-rest-ws-transport` -> `git-worktrees-merge-diffs` & `workspace-file-access-pty-terminals` & `repo-domain-indexer` | `attachments`, `file_range`, `locate`, `TerminalManager`, `build_repo_index` | Serve attachment, file, terminal and repo-index routes |
| `http-rest-ws-transport` & `eventhub-server-bootstrap` & `workspace-file-access-pty-terminals` -> `sqlite-persistence-migrations` | `Database` | Read and write persisted state |
| `workspace-file-access-pty-terminals` <-> `eventhub-server-bootstrap` | `EventHub` `TerminalOutput` / `TerminalExit` | Stream PTY output; `AppState` owns `TerminalManager` |
| `review-guide-hunk-ranking` -> `git-worktrees-merge-diffs` | `git_diff` | Load the diff to rank |
| `review-guide-hunk-ranking` -> `sqlite-persistence-migrations` | `review_rankings` | Cache rankings by `(subject, fingerprint)` |
| `sqlite-persistence-migrations` -> `repo-domain-indexer` | `ProjectRepoIndex` | Store and load repo indexes |
| `git-worktrees-merge-diffs` & `review-guide-hunk-ranking` & `repo-domain-indexer` & `sqlite-persistence-migrations` -> `runtime/shared-backend-models` | `roger_backend_models::models` | Shared DTOs |
| `review-guide-hunk-ranking` -> `runtime/provider-adapters-model-catalog` | `providers`, Antigravity ACP stream | Request AI hunk ranking |
| `review-guide-hunk-ranking` & `workspace-file-access-pty-terminals` -> `runtime/acp-transport-session-manager` | `strip_integration_credentials`, `BACKEND_AUTH_TOKEN_ENV` | Keep credentials out of child processes |
| `workspace-file-access-pty-terminals` -> `runtime/resource-control` | `process_tree` | Clean up terminal process trees |
| `http-rest-ws-transport` -> `runtime/acp-transport-session-manager` | `AcpSessionManager::stream_turn`, `resolve_permission` | Stream chat turns and answer permissions |
| `http-rest-ws-transport` -> `runtime/agent-registry-updates-readiness` & `runtime/routing-teams-provider-limits` & `runtime/provider-adapters-model-catalog` | `AgentRegistry`, `AgentUpdateService`, `setup`, `provider_limits`, `oneshot` | Agent, setup, limit and one-shot routes |
| `http-rest-ws-transport` & `eventhub-server-bootstrap` -> `runtime/resource-control` | `ComputeMonitor`, `build_slots`, `keep_awake` | Compute routes, throttling and background loops |
| `eventhub-server-bootstrap` -> `runtime/auth-preview-signing` | `wrap_router`, `PreviewSigner` | Authenticate every request |
| `eventhub-server-bootstrap` -> `runtime/shared-backend-models` | `CoreEvent` -> `ServerEvent` | Bridge lower-crate events onto `EventHub` |
| `http-rest-ws-transport` & `eventhub-server-bootstrap` -> `client-protocol/wire-dtos-event-schema` | `ServerEvent`, `ClientWsMessage` JSON | Wire contract with the client |
| `http-rest-ws-transport` & `eventhub-server-bootstrap` -> `coordination/core-orchestrator-bus` | `orchestrator`, `spawn_dispatcher` | Run and hand off orchestrator tasks |
| `http-rest-ws-transport` -> `coordination/orchestrator-store-routes` | `orchestrator_router`, `orchestrator::store` | Merge task routes |
| `http-rest-ws-transport` -> `mcp-integrations/approval-gate` | `ApprovalGate::resolve` | Answer approval requests |
| `http-rest-ws-transport` -> `distributed-sync/coordinator-worker-bridge` | `http/workers.rs`, `node_routing` | Worker admin and routing |
| `eventhub-server-bootstrap` -> `distributed-sync/away-middleware-outbox-clashes` | `sync::away_middleware` | Intercept requests when away from the hub |

## Condensed Events

Events live with the sub-domain that owns them.

- [Git Worktrees, Merge & Diffs](git-worktrees-merge-diffs/domain.md#events)
- [Review Guide & Hunk Ranking](review-guide-hunk-ranking/domain.md#events)
- [Repo Domain Indexer](repo-domain-indexer/domain.md#events)
- [Workspace File Access & PTY Terminals](workspace-file-access-pty-terminals/domain.md#events)
- [SQLite Persistence & Migrations](sqlite-persistence-migrations/domain.md#events)
- [EventHub & Server Bootstrap](eventhub-server-bootstrap/domain.md#events)
- [HTTP REST & WS Transport](http-rest-ws-transport/domain.md#events)
