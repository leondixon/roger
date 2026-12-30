# Coordination — Domain

Multi-agent thread orchestration, sub-threads/writers, plan & decision cards, artifacts/side-chats, autonomy/loops, explainer videos, dev auto-fix, and Try-It-Live sandboxes.
Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-coordination/src/{lib,state,access,ports,work}.rs` — `AppState`, `AuthContext`, the `ServerPorts` seam, domain exports and Linear issue-key parser (`extract_linear_keys`)
- `crates/roger-coordination/src/orchestrator/` — 51 runtime modules, `store/` (11 files), `routes/` (9 files)
- `crates/roger-coordination/src/auto_fix.rs`, `auto_fix/{prompt,report,revive}.rs` — dev-mode error-report auto-fix (`POST /api/dev/error-reports`)
- `crates/roger-coordination/src/sandbox/` — `mod.rs`, `launch.rs`, `egress.rs`, `preview.rs`, `profile.rs`, `record.rs`, `routes.rs`, `sweep.rs`, `tools.rs`, `client.js` (`/api/sandboxes/*`)
- `crates/roger-backend/src/sandbox_mode/` — `mod.rs`, `agent.rs`, `guard.rs`, `seed/{mod,repo,threads}.rs`, `stand_ins/{mod,linear,slack}.rs`, `shop/` (`/sandbox/linear`, `/sandbox/slack/{method}`, `/api/sandbox/reseed`)
- `crates/roger-backend/sandbox-client/` — TypeScript client (`api.ts`, `ws.ts`, `types.ts`, `mockClient.ts`) compiled via `scripts/build-sandbox-client.sh` -> `crates/roger-coordination/src/sandbox/client.js`
- `crates/roger-creator/src/` — `lib.rs`, `video/{mod,storyboard,renderer,voice}.rs`, `video/assets/{capture.mjs,capture_sites.mjs,infographic.html}`
- **Primary State / Persistence:** 21 `orch_*` SQLite tables (`orch_tasks`, `orch_ticket_counter`, `orch_task_messages`, `orch_queued_messages`, `orch_decisions`, `orch_decision_chat_messages`, `orch_plan_replies`, `orch_plan_side_chats`, `orch_artifacts`, `orch_artifact_revisions`, `orch_artifact_annotations`, `orch_artifact_side_chats`, `orch_artifact_side_chat_messages`, `orch_standalone_chats`, `orch_standalone_chat_messages`, `orch_thread_proposals`, `orch_events`, `orch_activity_summaries`, `orch_plan_change_summaries`, `orch_routing_feedback`, `orch_task_waits`) + `slack_threads`, `artifact_media_dir/`, `worker_pair_cards.json`, `<tmp>/roger-sandboxes/`.

## Sub-Domains

| Sub-Domain | Responsibility |
|---|---|
| [**Core Orchestrator & Bus**](core-orchestrator-bus/domain.md) | Central `OrchEvent` fan-out, persistent `orch_events` log, bounded wakeup queue & dispatcher turn loop, away-Mac home checks, domain-first prompt blocks |
| [**Task Lifecycle & Execution**](task-lifecycle-execution/domain.md) | Worktree spawn/promotion, streaming turn runner & stale watchdog, handback/settle/close, serialized repo merges & conflict recovery, restart resume, idle sleep, orphan worktree GC, live test runs, origin sync, safe workspace file I/O |
| [**Sub-Threads, Writers & Waits**](sub-threads-writers-waits/domain.md) | Parallel sub-threads & results cards, `task_run_writers` slice teams, machine runs (one action, one thread per machine, one card), unattended Turbo lead/slice contract (`MAX_OPEN_SLICES=12`), thread & Linear blocker sweeps, ticket wave planner & batch spawn, `source_task_ids` cross-repo handoff |
| [**Decisions, Autonomy, Loops & Routing**](decisions-autonomy-loops-routing/domain.md) | Plan/decision resolution, `AutonomyMode` auto-resolve policy, shell/self-check repeat loops, 2-layer `work_type`->`RoutingSlot` resolver, model presets, provider-limit failover, remote `WorkerNodeManager`, node routing & pair cards |
| [**Artifacts, Side-Chats & Summaries**](artifacts-side-chats-summaries/domain.md) | Artifact serving/preview HTML/CSP/media snapshots/stills, background activity/plan-change/catch-up summaries, review jobs, plan/research explainer triggers, term definitions, streaming side-chats & live edit tag scanning, thread proposals, Slack thread watching |
| [**Orchestrator Store & Routes**](orchestrator-store-routes/domain.md) | SQLite CRUD over `orch_*` tables + `slack_threads`; Axum router (`orchestrator_router()`) mounting `/api/orchestrator/*`, `/api/orchestrator/{tasks,decisions,artifacts,plan-replies,side-chats,thread-proposals,slack-threads,routing-feedback}/*` |
| [**Dev Auto-Fix**](dev-auto-fix/domain.md) | Dev-mode (`ROGER_DEV=1`) error-report ingestion, deduplication/rate-limiting (`MAX_RUNNING=2`, `5/hr`, 10m cooldown, 24h mute, 7d give-up), `autofix/<sig>` thread spawn, post-merge revival sweeps |
| [**Try-It-Live Sandboxes**](try-it-live-sandboxes/domain.md) | Disposable isolated `ROGER_SANDBOX=1` backends (`MAX_RUNNING=2`) for `mockup`/`design` previews: macOS sandbox profile, egress proxy, `client.js` injection & CSP, Linear/Slack stand-ins, seeded fruit-shop repo & reseed |
| [**Explainer Video Creator**](explainer-video-creator/domain.md) | Renders `Storyboard` JSON into MP4 explainer videos via Playwright HTML/site capture (`capture.mjs`, `capture_sites.mjs`), Kokoro TTS/fallback voice timing, and ffmpeg |

## Sub-Domain Wiring

```text
  REST (/api/orchestrator/*, /api/sandboxes/*, /api/dev/error-reports) · MCP (/mcp/orchestrator) · Sync
                                                │
                 ┌──────────────────────────────┼──────────────────────────────┐
                 ▼                              ▼                              ▼
    Task Lifecycle & Sub-Threads    Decisions · Autonomy · Loops    Artifacts · Side-Chats · Summaries
    (spawn/runner/settle/merging    (work_types/fallback/nodes/     (artifacts/side_chat_common/
     waits/subthreads/turbo)         node_routing/loop_runner)       activity_summary/plan_explainer)
                 │                              │                              │
                 └──────────────────────────────▼──────────────────────────────┘
                    OrchestratorCoordinator::publish_event (bus.rs)  ◄─── ServerEvent bridge (perm/approval)
                      ├──► orch_events DB (non-ephemeral)    ├──► subthreads::on_event · plan_explainer::on_event
                      ├──► bus_tx (256) + EventHub (/api/ws) └──► wakeup_queue (W) · activity_summary (S)
```

- **State Machines:**
  - `OrchTaskStatus`: `Queued -> Running -> {Paused | NeedsDecision | NeedsApproval | Testing | ReadyToShip | Failed | Cancelled}`; `ReadyToShip -> Shipping -> Completed` (or `TaskMergeBlocked`).
  - `LoopPhase`: `Idle -> Running -> Checking -> WaitingRetry | Stopped` (`LoopStopReason`: `Passed | MaxIterations | RepeatedFailure | CheckTimeout | UserStopped | Cancelled | TurnError`).
  - `SandboxStatus`: `Starting -> Ready | Failed`.
- **Execution, Routing & Failover:** `spawn` resolves `work_type` -> `RoutingSlot` (`work_types.rs`) and execution node (`node_routing.rs` -> local or remote `WorkerNodeManager`); `runner` streams via `fallback::FallbackEngine` -> `AcpSessionManager::stream_turn`; `settle` runs loop checks / handback / merge queue; `merge_gate` runs the affected tests of a gated repo; `merging` serializes per-repo git merges via `repo_merge_locks`.
- **Background Loops (`bus.rs::spawn_dispatcher`, `sleep.rs`):** 30s watchdog reconciles stale runtime tasks (`15s` min age) and sweeps `blockers` + `subthreads`; wakeup dispatcher drains `wakeup_queue` (cap 50) on `wakeup_notify` or `2s` retry; 30s `spawn_sleeper` prunes idle ACP workers and detaches idle `otask_*` sessions.
- **Explainer & Sandbox Hooks:** `plan_explainer::on_event` builds a `Storyboard` (`helium-medium`), renders via `roger_creator::video::render_explainer_video` (semaphore cap `2`), and publishes a `video` artifact. `SandboxManager` spawns a child `ROGER_SANDBOX=1` backend, injects `client.js` + CSP, and pins `haiku`.
- **Enforced Boundaries (`scripts/lint-boundaries.py`):**
  - `roger-creator` is a zero-dep leaf crate (`CRATE_ALLOWED["roger-creator"] = {}`).
  - `roger-coordination` may use `roger-worker`, `roger-mcp`, `roger-runtime`, `roger-integrations`, `roger-db`, `roger-workspace`, `roger-creator` and the model crates, never `roger-backend` or `roger-sync`. It asks for those through `ServerPorts` (`ports.rs`).
  - `sandbox_mode` stays in `roger-backend` with full module access.
- **Tests:** tests that need the whole server (MCP endpoints, sign-in, settings routes) live in `crates/roger-backend/src/orchestrator_tests/` and share fixtures with this crate.

### Links

| From -> To | Seam / Contract | Purpose |
|---|---|---|
| `task-lifecycle-execution` <-> `core-orchestrator-bus` | `OrchestratorCoordinator::publish_event`, `reconcile_stale_runtime_tasks` | Turn lifecycle publishes `OrchEvent`s; the dispatcher watchdog reconciles stale tasks |
| `core-orchestrator-bus` -> `sub-threads-writers-waits` | `subthreads::on_event`, `blockers::sweep` | Events and the 30s watchdog advance waits and results cards |
| `core-orchestrator-bus` -> `artifacts-side-chats-summaries` | `plan_explainer::on_event`, `activity_summary` | Events trigger summaries and explainers |
| `core-orchestrator-bus` -> `decisions-autonomy-loops-routing` | `fallback`, `work_types::format_work_type_index_prompt`, `nodes::effective_max_slots` | Dispatcher turns use routing, failover and worker slots |
| `task-lifecycle-execution` -> `decisions-autonomy-loops-routing` | `work_type` -> `RoutingSlot`, `fallback::FallbackEngine`, `loop_runner::handle_turn_finished` | Spawn routes the task; the runner streams with failover and runs loop checks |
| `task-lifecycle-execution` <-> `sub-threads-writers-waits` | `build_teams`, `blockers`, `runner::continue_task_turn`, `settle` | Writers and sub-threads run through the turn runner; blockers hold and resume it |
| `sub-threads-writers-waits` -> `decisions-autonomy-loops-routing` | `work_types::resolve_work_type_routing`, `auto_resolve_pending_decisions_for_task` | Slices and ticket waves resolve their routing and pending gates |
| `decisions-autonomy-loops-routing` -> `task-lifecycle-execution` | `settle::close_task`, `task_lifecycle::cancel_task_impl`, `runner` | Resolved decisions and loops close, cancel or continue tasks |
| `decisions-autonomy-loops-routing` -> `artifacts-side-chats-summaries` | `artifacts`, `plan_replies`, `plan_side_chat`, `decision_chat` eviction | Decision resolution reads artifacts and closes open side-chats |
| `artifacts-side-chats-summaries` -> `explainer-video-creator` | `roger_creator::video::render_explainer_video`, `Storyboard` | `plan_explainer` renders explainer videos |
| `core-orchestrator-bus` & `task-lifecycle-execution` & `sub-threads-writers-waits` & `decisions-autonomy-loops-routing` & `artifacts-side-chats-summaries` -> `orchestrator-store-routes` | `orchestrator::store` | Persist and read `orch_*` rows |
| `orchestrator-store-routes` -> `task-lifecycle-execution` & `artifacts-side-chats-summaries` | `/api/orchestrator/*` handlers | Routes call task stop/reconcile and artifact preview functions |
| `orchestrator-store-routes` -> `try-it-live-sandboxes` | `sandbox::{inject_client, content_security_policy}` | Artifact preview routes connect a mockup to its sandbox |
| `try-it-live-sandboxes` -> `orchestrator-store-routes` | `orchestrator::store` | Sandbox routes and the seed read and write task rows |
| `dev-auto-fix` <-> `task-lifecycle-execution` | `runner::continue_task_turn`, `merging` -> `auto_fix::on_task_merged` | Auto-fix starts and revives `autofix/` threads; merges report back |
| `dev-auto-fix` -> `sub-threads-writers-waits` & `decisions-autonomy-loops-routing` | `waits`, `work_types::resolve_work_type_routing` | Auto-fix threads register waits and resolve routing |
| `task-lifecycle-execution` -> `runtime/acp-transport-session-manager` | `AcpSessionManager::stream_turn` | Runs agent turns |
| `decisions-autonomy-loops-routing` -> `runtime/routing-teams-provider-limits` | `build_team`, `provider_limits` | Team routing and provider-limit failover |
| `artifacts-side-chats-summaries` -> `runtime/provider-adapters-model-catalog` | `runtime::oneshot` | Background summaries and definitions |
| `try-it-live-sandboxes` -> `runtime/resource-control` | `process_tree` | Sandbox process lifetime |
| `task-lifecycle-execution` -> `workspace-persistence/git-worktrees-merge-diffs` | `workspace::git_diff` | Worktrees, diffs and merges |
| `core-orchestrator-bus` -> `workspace-persistence/eventhub-server-bootstrap` | `EventHub`, `ServerEvent` | WS fan-out and permission/approval bridge |
| `workspace-persistence/http-rest-ws-transport` -> `orchestrator-store-routes` | `orchestrator_router()` | Mounts `/api/orchestrator/*` |
| `orchestrator-store-routes` -> `workspace-persistence/sqlite-persistence-migrations` | `Database` | `orch_*` persistence |
| `decisions-autonomy-loops-routing` <-> `distributed-sync/coordinator-worker-bridge` | `WorkerNodeManager`, `node_routing` | Dispatches turns to remote workers |
| `distributed-sync/hub-spoke-sync-service` & `distributed-sync/away-middleware-outbox-clashes` -> `core-orchestrator-bus` | `bus.rs::publish_event` | Replays remote arrivals and clashes |
| `sub-threads-writers-waits` & `artifacts-side-chats-summaries` -> `mcp-integrations/external-integrations` | `ExternalIntegrations`, Slack client | Linear blocker sweeps, ticket graph and Slack thread watching |

## Condensed Events

Events are listed with the sub-domain that owns them:

Flags on `OrchEvent`: **P** = persisted in `orch_events`, **E** = ephemeral, **W** = wakes dispatcher (`triggers_wakeup()`), **S** = triggers `activity_summary` refresh (Immediate/Milestone).

- [Core Orchestrator & Bus](core-orchestrator-bus/domain.md#events)
- [Task Lifecycle & Execution](task-lifecycle-execution/domain.md#events)
- [Sub-Threads, Writers & Waits](sub-threads-writers-waits/domain.md#events)
- [Decisions, Autonomy, Loops & Routing](decisions-autonomy-loops-routing/domain.md#events)
- [Artifacts, Side-Chats & Summaries](artifacts-side-chats-summaries/domain.md#events)
- [Orchestrator Store & Routes](orchestrator-store-routes/domain.md#events)
- [Dev Auto-Fix](dev-auto-fix/domain.md#events)
- [Try-It-Live Sandboxes](try-it-live-sandboxes/domain.md#events)
- [Explainer Video Creator](explainer-video-creator/domain.md#events)
