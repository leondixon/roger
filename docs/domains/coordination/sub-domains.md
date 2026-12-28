# Coordination — Sub-Domains & Events

Multi-agent thread orchestration, sub-threads/writers, plan & decision cards, artifacts/side-chats, autonomy/loops, explainer videos, dev auto-fix, and Try-It-Live sandboxes.
Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-backend/src/coordination/mod.rs`, `work.rs` — domain exports and Linear issue-key parser (`extract_linear_keys`)
- `crates/roger-backend/src/coordination/orchestrator/` — 51 runtime modules, `store/` (11 files), `routes/` (9 files)
- `crates/roger-backend/src/coordination/auto_fix.rs`, `auto_fix/{prompt,report,revive}.rs` — dev-mode error-report auto-fix (`POST /api/dev/error-reports`)
- `crates/roger-backend/src/coordination/sandbox/` — `mod.rs`, `launch.rs`, `egress.rs`, `preview.rs`, `profile.rs`, `record.rs`, `routes.rs`, `sweep.rs`, `tools.rs`, `client.js` (`/api/sandboxes/*`)
- `crates/roger-backend/src/sandbox_mode/` — `mod.rs`, `agent.rs`, `guard.rs`, `seed/{mod,repo,threads}.rs`, `stand_ins/{mod,linear,slack}.rs`, `shop/` (`/sandbox/linear`, `/sandbox/slack/{method}`, `/api/sandbox/reseed`)
- `crates/roger-backend/sandbox-client/` — TypeScript client (`api.ts`, `ws.ts`, `types.ts`, `mockClient.ts`) compiled via `scripts/build-sandbox-client.sh` -> `coordination/sandbox/client.js`
- `crates/roger-creator/src/` — `lib.rs`, `video/{mod,storyboard,renderer,voice}.rs`, `video/assets/{capture.mjs,capture_sites.mjs,infographic.html}`
- **Primary State / Persistence:** 21 `orch_*` SQLite tables (`orch_tasks`, `orch_ticket_counter`, `orch_task_messages`, `orch_queued_messages`, `orch_decisions`, `orch_decision_chat_messages`, `orch_plan_replies`, `orch_plan_side_chats`, `orch_artifacts`, `orch_artifact_revisions`, `orch_artifact_annotations`, `orch_artifact_side_chats`, `orch_artifact_side_chat_messages`, `orch_standalone_chats`, `orch_standalone_chat_messages`, `orch_thread_proposals`, `orch_events`, `orch_activity_summaries`, `orch_plan_change_summaries`, `orch_routing_feedback`, `orch_task_waits`) + `slack_threads`, `artifact_media_dir/`, `worker_pair_cards.json`, `<tmp>/roger-sandboxes/`.

## Sub-Domains

| Sub-Domain | Owning Paths | Responsibility | Core Types / State Machines |
|---|---|---|---|
| **Core Orchestrator & Bus** | `orchestrator/{bus,types,wakeups,home,domain_context}.rs` | Central `OrchEvent` fan-out, persistent `orch_events` log, bounded wakeup queue & dispatcher turn loop, away-Mac home checks, domain-first prompt blocks | `OrchestratorCoordinator`, `OrchEvent`, `OrchTask`, `OrchTaskStatus`, `WakeupQueue`, `LiveTaskTranscript`, `TaskCancelReason`, `FinishTaskOutcome`, `AwayHome`, `DomainContextDetail` |
| **Task Lifecycle & Execution** | `orchestrator/{spawn,runner,task_lifecycle,settle,merging,restart_resume,sleep,worktree_gc,test_runner,origin_sync,outcome_text,status_refs,workspace_files}.rs`, `work.rs` | Worktree spawn/promotion, streaming turn runner & stale watchdog, handback/settle/close, serialized repo merges & conflict recovery, restart resume, idle sleep, orphan worktree GC, live test runs, origin sync, safe workspace file I/O | `SpawnTaskRequest`/`Outcome`/`Error`, `PromoteWorktreeResult`, `ClaimedThreads`, `OrphanWorktreeReport`, `TaskTestRunner`, `SafeFileError`, `extract_linear_keys` |
| **Sub-Threads, Writers & Waits** | `orchestrator/{waits,subthreads,build_teams,turbo,blockers,linear_blockers,ticket_graph,ticket_manager,handoff}.rs` | Parallel sub-threads & results cards, `task_run_writers` slice teams, unattended Turbo lead/slice contract (`MAX_OPEN_SLICES=12`), thread & Linear blocker sweeps, ticket wave planner & batch spawn, `source_task_ids` cross-repo handoff | `WaitRule`, `Wait`, `AutofixClaim`, `SubthreadSpec`, `Slice`, `ResolvedLinearBlockers`, `TicketReadiness`, `TicketWaveResponse`, `TicketBatchSpawnResponse`, `SourceThreadContext` |
| **Decisions, Autonomy, Loops & Routing** | `orchestrator/{decisions,autonomy,loop_runner,work_types,presets,fallback,nodes,node_routing,pair_card}.rs` | Plan/decision resolution, `AutonomyMode` auto-resolve policy, shell/self-check repeat loops, 2-layer `work_type`->`RoutingSlot` resolver, model presets, provider-limit failover, remote `WorkerNodeManager`, node routing & pair cards | `AutonomyMode`, `DecisionPolicy`, `OrchLoopConfig`/`State`, `LoopMode`/`Phase`/`StopReason`, `LoopDecision`, `ResolvedRouting`, `ResolvedPreset`, `FallbackEngine`, `WorkerNodeManager`, `NodePlacement`, `WorkerPairCards` |
| **Artifacts, Side-Chats & Summaries** | `orchestrator/{artifacts,media_snapshot,stills,activity_summary,plan_change_summary,thread_catch_up,review_jobs,plan_explainer,define,decision_chat,plan_replies,plan_side_chat,artifact_side_chat,standalone_chat,thread_proposals,slack_threads,side_chat_common}.rs` | Artifact serving/preview HTML/CSP/media snapshots/stills, background activity/plan-change/catch-up summaries, review jobs, plan/research explainer triggers, term definitions, streaming side-chats & live edit tag scanning, thread proposals, Slack thread watching | `OrchArtifact`, `SummaryRefreshPriority`, `ChangeSummary`, `ThreadCatchUp`, `ReviewJob`, `EditTagScanner`, `ScannerEvent`, `OrchThreadProposal` |
| **Orchestrator Store & Routes** | `orchestrator/store/{mod,tasks,decisions,artifacts,annotations,events,messages,plan_replies,routing_feedback,side_chats,thread_proposals}.rs`, `orchestrator/routes/{mod,tasks,decisions,artifacts,annotations,files,merges,overview,routing_feedback}.rs` | SQLite CRUD over `orch_*` tables + `slack_threads`; Axum router (`orchestrator_router()`) mounting `/api/orchestrator/*`, `/api/orchestrator/{tasks,decisions,artifacts,plan-replies,side-chats,thread-proposals,slack-threads,routing-feedback}/*` | `CreateOrchTaskParams`, `UpdateOrchTaskParams`, `orchestrator_router` |
| **Dev Auto-Fix** | `auto_fix.rs`, `auto_fix/{prompt,report,revive}.rs` | Dev-mode (`ROGER_DEV=1`) error-report ingestion, deduplication/rate-limiting (`MAX_RUNNING=2`, `5/hr`, 10m cooldown, 24h mute, 7d give-up), `autofix/<sig>` thread spawn, post-merge revival sweeps | `AutoFix`, `Outcome`, `WORK_KEY_PREFIX` (`autofix/`) |
| **Try-It-Live Sandboxes** | `sandbox/*`, `sandbox_mode/*`, `sandbox-client/*` | Disposable isolated `ROGER_SANDBOX=1` backends (`MAX_RUNNING=2`) for `mockup`/`design` previews: macOS sandbox profile, egress proxy, `client.js` injection & CSP, Linear/Slack stand-ins, seeded fruit-shop repo & reseed | `SandboxManager`, `Sandbox`, `SandboxStatus`, `SandboxConnection`, `EgressProxy`, `StandIns`, `RogerWsClient` |
| **Explainer Video Creator** | `crates/roger-creator/src/video/{mod,storyboard,renderer,voice}.rs`, `assets/*` | Renders `Storyboard` JSON into MP4 explainer videos via Playwright HTML/site capture (`capture.mjs`, `capture_sites.mjs`), Kokoro TTS/fallback voice timing, and ffmpeg | `Storyboard`, `InfographicScene`, `SceneLayout`, `RenderOptions`, `RenderedVideo`, `VoiceTrack` |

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
- **Execution, Routing & Failover:** `spawn` resolves `work_type` -> `RoutingSlot` (`work_types.rs`) and execution node (`node_routing.rs` -> local or remote `WorkerNodeManager`); `runner` streams via `fallback::FallbackEngine` -> `AcpSessionManager::stream_turn`; `settle` runs loop checks / handback / merge queue; `merging` serializes per-repo git merges via `repo_merge_locks`.
- **Background Loops (`bus.rs::spawn_dispatcher`, `sleep.rs`):** 30s watchdog reconciles stale runtime tasks (`15s` min age) and sweeps `blockers` + `subthreads`; wakeup dispatcher drains `wakeup_queue` (cap 50) on `wakeup_notify` or `2s` retry; 30s `spawn_sleeper` prunes idle ACP workers and detaches idle `otask_*` sessions.
- **Explainer & Sandbox Hooks:** `plan_explainer::on_event` builds a `Storyboard` (`helium-medium`), renders via `roger_creator::video::render_explainer_video` (semaphore cap `2`), and publishes a `video` artifact. `SandboxManager` spawns a child `ROGER_SANDBOX=1` backend, injects `client.js` + CSP, and pins `haiku`.
- **Enforced Boundaries (`scripts/lint-boundaries.py`):**
  - `roger-creator` is a zero-dep leaf crate (`CRATE_ALLOWED["roger-creator"] = {}`).
  - Backend module `coordination` may import `{models, events, ticket_prefix, db, workspace, llm, runtime, auth, integrations, mcp, worker, app}` — must NOT import `http`, `hub`, `sync`, `server`, `main`.
  - Tracked legacy exceptions (must not grow): `coordination -> sandbox_mode` (4), `coordination -> setup` (2), `mcp -> coordination` (21), `events -> coordination` (1). `sandbox_mode` has full backend module access.

## Condensed Events

Flags on `OrchEvent`: **P** = persisted in `orch_events`, **E** = ephemeral, **W** = wakes dispatcher (`triggers_wakeup()`), **S** = triggers `activity_summary` refresh (Immediate/Milestone).

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `task_created`, `task_updated` | `OrchEvent` (P) -> `/api/ws` | `spawn`, `runner`, `task_lifecycle`, `settle`, `merging`, `decisions`, `blockers`, `linear_blockers`, `loop_runner`, `nodes`, `work_types`, `auto_fix`, MCP -> `orch_events`, `subthreads::on_event`, UI | `{ task: OrchTask }` |
| `task_progress` | `OrchEvent` (E, 250ms throttle; instant on tool call) -> `/api/ws` | `runner.rs` -> UI WS | `{ task_id, activity, tool_call?, delta_preview? }` |
| `task_turn_finished`, `task_completed`, `task_failed` | `OrchEvent` (P, W, S) -> `/api/ws` | `settle.rs`, `runner.rs`, MCP `task_complete` -> `wakeups`, `plan_explainer`, `activity_summary` (Immediate), UI | `{ task_id, title, summary/error, assistant_message?/artifacts[]? }` |
| `task_cancelled`, `task_deleted` | `OrchEvent` (P; S on cancelled) -> `/api/ws` | `task_lifecycle.rs` -> `activity_summary`, `plan_explainer` (cancel on delete), UI | `{ task_id, title, merged? }` |
| `decision_requested`, `decision_updated`, `decision_resolved` | `OrchEvent` (P; S on requested/resolved) -> `/api/ws` | MCP, `decisions`, `subthreads`, `loop_runner`, `work_types`, `node_routing`, `plan_side_chat`, `sync/clashes` -> `subthreads::on_event`, `plan_explainer`, `activity_summary`, UI | `{ decision: OrchDecision, task_title, artifacts[]? }` |
| `artifact_published`, `artifact_updated` | `OrchEvent` (P, S) -> `/api/ws` | MCP, `routes/artifacts`, `plan_explainer`, `plan_side_chat`, `artifact_side_chat` -> `activity_summary` (Milestone), UI | `{ artifact: OrchArtifact, task_title, by_roger }` |
| `permission_requested`, `permission_resolved`, `approval_requested`, `approval_resolved` | `OrchEvent` (P; S on requested) -> `/api/ws` | `bus.rs` (bridged from `ServerEvent`) -> `orch_events`, `activity_summary` (Immediate), UI | `{ task_id, task_title?, permission/permission_id/outcome/approval }` |
| `task_merge_completed`, `task_merge_blocked` | `OrchEvent` (P) -> `/api/ws` | `merging.rs`, `settle.rs`, `routes/merges.rs` -> `orch_events`, UI | `{ task_id, title, merge }` / `{ task_id, title, error, blocker? }` |
| `task_activity_summary_updated` | `OrchEvent` (E) -> `/api/ws` | `activity_summary.rs` -> UI WS | `{ summary: OrchActivitySummary }` |
| `plan_reply_{updated,progress}`, `plan_side_chat_{updated,progress}`, `artifact_side_chat_updated`, `standalone_chat_updated` | `OrchEvent` (E) -> `/api/ws` | `plan_replies`, `plan_side_chat`, `artifact_side_chat`, `standalone_chat` -> UI WS | `{ reply/side_chat }` or `{ task_id, decision_id, reply_id/chat_id, activity?, preview }` |
| `thread_proposal_updated`, `plan_explainer_status`, `worker_pair_card_updated`, `wakeup_status`, `task_test_run_updated`, `project_origin_status` | `OrchEvent` (E) -> `/api/ws` | `thread_proposals`, `plan_explainer`, `pair_card`, `wakeups`, `test_runner`, `origin_sync` -> UI WS | Proposal, explainer status, pair card update, wakeup banner, `TaskTestRun`, origin sync status |
| `settings:updated`, `provider_limits:updated`, `workers:updated`, `slack_thread:updated`, `repo_index:updated`, `chat:updated`, `permission:resolved` | `ServerEvent` -> `EventHub` (`/api/ws`) | `work_types`/`node_routing`, `fallback`, `nodes`, `slack_threads`, `task_lifecycle`, `bus`/`routes/overview`, `sandbox_mode/seed/threads` -> `roger-state` | `AppSettings`, `ProviderLimitsStatus`, `Vec<WorkerNodeView>`, `SlackThread`, `ProjectRepoIndex`, `Chat`, `{ id, chat_id, outcome, option_id }` |
| `user_message`, `delta`, `thought`, `tool_call`, `live_edit`, `thread_proposal`, `done`, `error` | HTTP SSE (`side_chat_common::emit_sse`) | `decision_chat`, `plan_side_chat`, `artifact_side_chat`, `standalone_chat` -> `roger-state` | Streamed JSON chunks & live-edit blocks extracted by `EditTagScanner` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `permission:requested`, `permission:resolved` | `ServerEvent` (`EventHub`) | `acp_manager`, `sync`, `nodes` -> `bus.rs::spawn_dispatcher` | Bridged to `OrchEvent::Permission{Requested,Resolved}` and updates `OrchTaskStatus` |
| `approval:requested`, `approval:resolved` | `ServerEvent` (`EventHub`) | `approval_gate`, `sync` -> `bus.rs::spawn_dispatcher` | Bridged to `OrchEvent::Approval{Requested,Resolved}` and toggles `NeedsApproval` |
| `system:compute_updated` | `ServerEvent` (`EventHub`) | `server.rs::spawn_compute_monitor` -> `plan_explainer.rs` | `ComputeSnapshot`; gates/waits explainer rendering when host load is high |
| Orchestrator MCP callbacks | Streamable HTTP `/mcp/orchestrator` (`mcp/server/orchestrator.rs`) | Dispatcher & Worker agents -> `coordination/orchestrator/*` | Dispatcher: `task_{spawn,spawn_subthreads,group,promote_worktree,list,get,send,diff,read_file,stop,cancel,block,unblock,decide,publish_decision,publish_artifact}`, `models_*`, `worker_pair_open`, `status_get`; Worker: `task_{complete,request_decision,publish_artifact,run_writers,spawn_subthreads,get_subthread,send_subthread,get_source,loop_retry,block}` |
| Sync arrivals & clashes | Internal Rust call | `sync/{arrivals,clashes}.rs` -> `bus.rs::publish_event` | Replays remote `task_updated`, `task_turn_finished`, `task_deleted`, `artifact_updated`, `decision_{requested,resolved}` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `bus_tx` | `broadcast::Sender<OrchEvent>` (256) | `OrchestratorCoordinator::publish_event` -> internal subscribers/tests | In-process broadcast of all `OrchEvent`s |
| `wakeup_notify` + `wakeup_queue` | `Arc<Notify>` + bounded `Vec` (`MAX_PENDING_WAKEUPS=50`) | `queue_wakeup` -> `wakeups::try_flush_wakeups` | Wakes dispatcher on `TaskCompleted`, `TaskTurnFinished`, `TaskFailed` (non-subthread) |
| `active_tasks` / `active_loop_checks` cancel channels | `oneshot<()>` / `oneshot<LoopCheckAbortReason>` | `stop`/`cancel`/`reload`/`compute_pause`/`supersede` -> `runner.rs` / `loop_runner.rs` | Cancels live turn (`TaskCancelReason::{DevReload,Superseded,ComputePause}`) or loop check |
| `summary_semaphore` (4) / `plan_explainer` semaphore (2) / `repo_merge_locks` | Tokio `Semaphore` / per-repo `Mutex` | `activity_summary`, `plan_explainer`, `merging` -> background tasks | Bounds concurrent LLM summaries, video renders, and serializes git merges per repo |
| `roger:{ready,variant-changed,pin-click,pin-select,text-selection}` / `roger:{set-mode,set-variant,sync-pins,focus-pin,focus-selector,apply-live-html}` | Iframe `window.postMessage` (`artifacts.rs`) | Mockup preview iframe <-> Desktop/Web host | Bidirectional variant switching, pin annotations, text selection, live HTML edits |
| Sandbox API & WS (`/api/sandboxes/*`, `wsClient`) | HTTP JSON + `/api/ws` (`sandbox-client/ws.ts`) | Mockup preview (`client.js`) <-> disposable `sandbox_mode` backend | Scoped sandbox token & port; `RogerWsClient` subscribes to `ServerEvent`s + `POST /api/sandbox/reseed` |
