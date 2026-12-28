# Workspace & Persistence — Sub-Domains & Events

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

| Sub-Domain | Owning Paths | Responsibility | Core Types / State Machines |
|---|---|---|---|
| **Git Worktrees, Merge & Diffs** | `crates/roger-workspace/src/{git_diff,run_targets,attachments,file_range,skills}.rs`, `crates/roger-workspace/src/cargo_seed/` | Worktree create/attach/remove (`worktrees_dir`), copy-on-write Cargo target seeding from the warmest sibling worktree (`cargo_seed`: clonefile on macOS, btrfs/XFS reflinks on Linux, both cargo target layouts, 10s budget, no copy fallback), origin base sync/push, squash/merge + conflict/zombie detection, scoped/branch/worktree diffs, manifest run-target detection, attachment sanitization (`attachments_dir`), HTTP `Range` streaming (`file_range`), ACP slash-command parsing (`skills`) | `CreatedWorktree`, `MergeStrategy`, `MergeWorktreeOptions`, `MergeWorktreeResult`, `MergeWorktreeError`, `MergeBlockerCode`, `MergeBlockerInfo`, `ScopedGitDiff`, `ResolvedRunTarget`, `SkillsResponse` |
| **Review Guide & Hunk Ranking** | `crates/roger-workspace/src/{change_guide,review_hunks}.rs`, `crates/roger-backend/src/workspace/review_ranking.rs` | Deterministic diff hunk parsing and risk classification (security/secrets, schema DDL, removed guards, lockfiles/generated), repo review-guide glob matching (`RepoGuide`), AI-assisted story/hunk ranking via prompt builder + parser, SQLite caching in `review_rankings` keyed by `(subject, fingerprint)` | `FileHunkInfo`, `ClassifiedFile`, `RepoGuide`, `GuideArea`, `HunkReview`, `StoryDraft`, `RatedDiff`, `ChangeIntent`, `RankingPrompt`, `Ranking`, `RankedHunk`, `RankedStory` |
| **Repo Domain Indexer** | `crates/roger-workspace/src/repo_index.rs` | Deterministic repository scan building domain boundaries, ownership cadence, and architecture summaries; path-to-domain matching; LLM refinement prompt/parser; worktree change listing | `ProjectRepoIndex`, `RepoDomainNode`, `WorktreeFileChanges`, `build_repo_index`, `build_refinement_prompt`, `parse_and_apply_refinement` |
| **Workspace File Access & PTY Terminals** | `crates/roger-backend/src/workspace/{locate,markdown_files,terminal}.rs` | Workspace root resolution (`locate`), safe chat/worktree file reads & raw media serving (blocks sensitive paths; caps: 2 MB read, 512 KB preview, 512 MB raw), interactive login-shell and script PTY sessions (`openpty`, 256 KB scrollback, canonical-mode prompt readiness, `0o700` temp scripts, cached login `PATH`) | `ResolvedChatFile`, `ReadMarkdownError`, `ChatFileContext`, `TerminalManager`, `CreateTerminalReq`, `CommandSessionParams`, `TerminalSessionInfo`, `TerminalBufferResponse` |
| **SQLite Persistence & Migrations** | `crates/roger-db/src/` | Manages `clankers.db` (`PRAGMA foreign_keys = ON`, `journal_mode = WAL`, 5s busy timeout), 3 data subdirs (`attachments`, `worktrees`, `artifact-media`), 8 logical table groups, and idempotent `SAVEPOINT` migrations + `trg_orch_tasks_ticket_number` trigger; exposes `Database::with_conn` for `orchestrator/store` and `sync` | `Database`, `PersistedAcpSession`, `ProjectWriteError` |
| **EventHub & Server Bootstrap** | `crates/roger-backend/src/{main,server,app,events}.rs` | CLI dispatch (`build_slots`, `worker`, `hub`, default local server), env token stripping (`ROGER_AUTH_TOKEN`, `ROGER_EXIT_WITH_LAUNCHER`), `AppState` wiring, `EventHub` (`broadcast::channel(512)`) + `CoreEvent` -> `ServerEvent` bridge, middleware stack (`auth::wrap_router` -> `sync::away_middleware` -> `PreviewSigner`), background loops & startup recovery, graceful shutdown handoff | `ServeConfig`, `AppState`, `ActiveStreamEntry`, `EventHub`, `ServerEvent` (27 wire variants), `CoreEventPublisher` |
| **HTTP REST & WS Transport** | `crates/roger-backend/src/http/{mod,ws,chats,projects,settings,system,workers,workspace,integrations}.rs` | Thin Axum router composition (`build_router`), `/api/ws` upgrade with linearized snapshot replay + inbound `ClientWsMessage` dispatch, chat SSE streaming & `dev-reload-resume.json` reload/shutdown handoff (`chats.rs`), projects/repo-index, settings/agents/limits, compute, worker admin, files/skills/terminals, and MCP/external integration REST endpoints | `ClientWsMessage`, `DevReloadHandoff`, `build_router`, `hand_off_threads_for_shutdown`, `resume_after_restart` |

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
  - Merged domain routers: `hub`, `sync`, `orchestrator::pair_card`, `mcp::setup::routes`, `orchestrator_router`, `mcp::server`, `mcp::relay`, `auto_fix`, `sandbox`, `sandbox_mode`.
- **Server bootstrap, WS linearization & reload handoff**:
  - `server.rs::serve` validates bind/auth, opens `Database` + `AgentRegistry`, builds `AppState`, resumes `sync`, starts `mcp_setups`, and spawns `dispatcher`, `limit_coordinator`, `sleeper`, `keep_awake`, `worktree_gc`, `compute_monitor` (3s tick + 45s Linear sweep), `workers.supervisor`, `acp_prewarm`, `media_snapshot_backfill`, and `startup_recovery`.
  - `http/ws.rs` subscribes to `EventHub` while holding `AppState::active_streams` mutex so reconnecting clients receive linearized `ChatStreamSnapshot` + pending `PermissionRequested` + pending `ApprovalRequested` before live frames.
  - `POST /api/dev/prepare-reload` cancels active streams/tasks (3s grace), waits for merges (8s grace), and writes `<data_dir>/dev-reload-resume.json`; plain shutdown runs `hand_off_threads_for_shutdown` (`shutdown_task_ids` without overwriting a dev-reload handoff). On boot, `spawn_startup_recovery` reconciles interrupted merges and calls `resume_after_restart` (deletes file immediately, claims interrupted threads, reconciles orphans, sweeps blockers/auto-fix, waits 450ms for WS reconnect, resumes streams <300s old).
- **Enforced boundaries (`scripts/lint-boundaries.py`)**:
  - Crate layer: `roger-workspace` -> `{roger-protocol, roger-backend-models}` only; `roger-db` -> `{roger-protocol, roger-backend-models, roger-workspace}` only.
  - Backend module layer: `events` -> `{models}`; `db` -> `{models, events, ticket_prefix}`; `workspace` -> `{models, events, ticket_prefix, db}`; `http`, `main`, `app`, `server` have full backend module access. Tracked legacy exceptions (`KNOWN_EXCEPTIONS`, must not grow): `workspace -> runtime` (4), `workspace -> app` (1), `events -> coordination` (1), `events -> worker` (1).

## Condensed Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `chat:stream_snapshot` (`ChatStreamSnapshot`) | `EventHub` / direct WS (`http/ws.rs`, `http/chats.rs`) | `http/ws.rs` (connect), `http/chats.rs` (resume) -> `roger-state` | `ActiveStreamSnapshot` (in-flight assistant text, thoughts, tool calls, plan, usage) |
| `chat:{user_message,updated,delta,thought,tool_call,plan,usage,done,error}` | `EventHub` -> `/api/ws` & Chat SSE | `http/chats.rs` -> `roger-state` | `ChatMessage`, `Chat`, streaming text/thought/tool/plan/usage deltas, terminal `done`/`error` |
| `terminal:output` (`TerminalOutput`) | `EventHub` -> `/api/ws` | `workspace/terminal.rs` (PTY reader thread) -> `roger-state` | `{ id, data_b64 }` (base64 PTY stdout/stderr chunk; also appended to 256 KB scrollback) |
| `terminal:exit` (`TerminalExit`) | `EventHub` -> `/api/ws` | `workspace/terminal.rs` (PTY reader thread) -> `roger-state` | `{ id, exit_code: Option<i32> }` (temp script removed before publish) |
| `repo_index:updated` (`RepoIndexUpdated`) | `EventHub` -> `/api/ws` | `http/projects.rs` (reindex/refine), `orchestrator/task_lifecycle.rs` -> `roger-state` | `ProjectRepoIndex` |
| `settings:updated` (`SettingsUpdated`) | `EventHub` -> `/api/ws` | `http/settings.rs` (`PATCH /api/settings`) -> `roger-state` | `AppSettings` |
| `system:compute_updated` (`ComputeStatsUpdated`) | `EventHub` -> `/api/ws` | `server.rs::spawn_compute_monitor` (3s tick / `changed_notify`) -> `roger-state`, `plan_explainer.rs` | `ComputeSnapshot` (CPU/RAM/pressure, throttled state, active/queued/paused task counts) |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `CoreEvent::*` (8 variants) | `CoreEventPublisher::publish_core` (`events.rs`) | `roger-runtime` (`acp_manager.rs`), `roger-integrations` (`approval_gate.rs`, `external.rs`) -> `EventHub` | Bridges `ChatDiff`, `Permission{Requested,Resolved}`, `Approval{Requested,Resolved}`, `BrowserScreenshot`, `SkillsUpdated`, `ClaudeUsageUpdated` to `ServerEvent` |
| `ClientWsMessage::Ping` (`ping`) | `/api/ws` inbound JSON | UI (`roger-state`) -> `http/ws.rs` | `{}` keepalive |
| `ClientWsMessage::PermissionRespond` (`permission:respond`) | `/api/ws` inbound JSON | UI (`roger-state`) -> `http/ws.rs` -> `acp_manager.resolve_permission` | `{ id, outcome, option_id? }` (REST fallback: `POST /api/permissions/{id}/respond`) |
| `ClientWsMessage::ApprovalRespond` (`approval:respond`) | `/api/ws` inbound JSON | UI (`roger-state`) -> `http/ws.rs` -> `approval_gate.resolve` | `{ id, decision, edited_payload?, reason? }` (REST fallback: `POST /api/approvals/{id}/respond`) |
| `ClientWsMessage::Terminal{Input,Resize}` (`terminal:input`, `terminal:resize`) | `/api/ws` inbound JSON | UI (`roger-state`) -> `http/ws.rs` -> `TerminalManager::{write_input,resize}` | `{ id, data }` / `{ id, cols, rows }` (REST fallback: `POST /api/terminals/{id}/{input,resize}`) |
| `AcpStreamEvent::*` | `mpsc` stream from `AcpSessionManager::stream_turn` | `roger-runtime` -> `http/chats.rs` | `Delta`, `Thought`, `ToolCall`, `Plan`, `Usage`, `Error` fanned out to Chat SSE + `EventHub` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `EventHub` fan-out | `tokio::sync::broadcast::channel(512)` (`events.rs`) | All backend producers -> `http/ws.rs`, `orchestrator/bus.rs`, `plan_explainer.rs` | Broadcasts all 27 `ServerEvent` variants (`{ "type", "payload" }` JSON on `/api/ws`; lagged receivers skip) |
| Chat SSE stream | `POST /api/chats/{id}/messages/stream` (`http/chats.rs`) | `http/chats.rs::emit_sse` -> `roger-state` (`SseParser`) | `user_message`, `chat_updated`, `delta`, `thought`, `tool_call`, `plan`, `usage`, `done`, `error` |
| Reload / Shutdown Handoff | File `<data_dir>/dev-reload-resume.json` (`http/chats.rs`) | `prepare_dev_reload` / `hand_off_threads_for_shutdown` -> `server.rs::spawn_startup_recovery` -> `resume_after_restart` | `DevReloadHandoff { chat_ids, orchestrator_task_ids, shutdown_task_ids, created_at_unix }` |
| Compute Monitor Loop | `tokio::spawn` in `server.rs` (3s tick / `ComputeMonitor::changed_notify`) | `server.rs` -> `EventHub`, `ticket_manager`, `linear_blockers` (45s sweep) | Samples `ComputeSnapshot`, auto-pauses/releases queued tasks, runs autopilot tick, sweeps Linear waits |
