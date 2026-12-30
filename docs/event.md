# Roger Global Event Catalog

Agent-first reference of events, wire frames, streams, and internal buses across Roger. Companion domain map: [domain.md](domain.md).

## Event Transports

| Transport | Mechanism / Endpoint | Direction | Primary Consumers |
|---|---|---|---|
| **Backend Broadcast -> UI WS** | `EventHub` (`broadcast::channel(512)`) -> `GET /api/ws` JSON `{ "type", "payload" }` | Backend -> UI / Sandbox client | `roger-state` (`BackendClient::spawn_link`), `sandbox-client/ws.ts`, `orchestrator/bus.rs`, `plan_explainer.rs` |
| **Core Event Bridge** | `CoreEventPublisher` (`CoreEvent` -> `EventHub::publish_core`) | `roger-runtime` / `roger-integrations` -> `EventHub` | `roger-backend` `EventHub` (zero reverse crate dependency) |
| **Orchestrator Bus** | `OrchestratorCoordinator::publish_event` -> `orch_events` DB (non-ephemeral) + `bus_tx` (256) + `EventHub` + direct hooks | Coordination / MCP / Sync -> Internal + UI WS | `subthreads::on_event`, `plan_explainer::on_event`, `wakeup_queue`, `activity_summary`, `/api/ws` |
| **Client WS Inbound** | `ClientWsMessage` JSON `{ "type", "payload" }` on `/api/ws` | UI / Sandbox client -> Backend | `http/ws.rs` -> `acp_manager`, `approval_gate`, `terminals` |
| **HTTP SSE Streams** | `POST /api/chats/{id}/messages/stream` & side/decision/standalone chat stream endpoints | Backend -> UI | `roger-state` (`SseParser` -> `StreamEvent`) |
| **ACP JSON-RPC Stdio** | Line-delimited JSON-RPC 2.0 on child `stdin`/`stdout` | Backend / Worker <-> `claude`, `agy`, custom ACP | `AcpSessionManager`, `providers/*`, `mcp/sign_in.rs` |
| **Hub <-> Worker WS** | `ws(s)://<worker>/worker/session` JSON `{ "type", "payload" }` (`WORKER_PROTOCOL_VERSION = 2`) | Coordinator <-> Worker daemon | `WorkerNodeManager` (`nodes.rs`) <-> `WorkerServerState` (`worker/server.rs`) |
| **Hub <-> Member Sync** | `POST /api/sync/{pull,push,run,repo-updated}` + SQLite `AFTER` triggers (`sync_rows`) | Member Mac <-> Hub Mac | `SyncService` (`sync/member.rs`, `sync/hub_side.rs`, `sync/arrivals.rs`) |
| **Desktop / Native Loop** | `EventLoopProxy<AppUserEvent>`, `UiAction` -> `BackendEffect`, `BackendEvent`, iframe `postMessage` | OS / User / Dev Supervisor <-> `roger-app` | `NativeApp`, `RogerAppHandler`, `AppState`, `WebHost` |

## `ServerEvent` Catalog (`/api/ws`)

Defined in `crates/roger-coordination/src/events.rs` and `crates/roger-protocol/src/events.rs`. On WS connect, `http/ws.rs` replays active `chat:stream_snapshot`, pending `permission:requested`, and pending `approval:requested`.

| Wire `type` | Variant | Producer(s) | Consumer(s) | Payload Summary |
|---|---|---|---|---|
| `chat:user_message` | `ChatUserMessage` | `http/chats.rs` | `roger-state` | `ChatMessage` |
| `chat:updated` | `ChatUpdated` | `http/chats.rs`, `orchestrator/{bus,routes/overview}.rs` | `roger-state` | `Chat` |
| `chat:stream_snapshot` | `ChatStreamSnapshot` | `http/ws.rs` (on connect) | `roger-state` | `ActiveStreamSnapshot` |
| `chat:delta` | `ChatDelta` | `http/chats.rs` | `roger-state` | `{ chat_id, text }` |
| `chat:thought` | `ChatThought` | `http/chats.rs` | `roger-state` | `{ chat_id, text }` |
| `chat:tool_call` | `ChatToolCall` | `http/chats.rs` | `roger-state` | `{ chat_id, tool_call: ToolCallRecord }` |
| `chat:plan` | `ChatPlan` | `http/chats.rs` | `roger-state` | `{ chat_id, entries: Vec<PlanEntry> }` |
| `chat:usage` | `ChatUsage` | `http/chats.rs` | `roger-state` | `{ chat_id, usage: ContextWindowUsage }` |
| `chat:diff` | `ChatDiff` | `acp_manager.rs` (via `CoreEvent`) | `roger-state` | `{ chat_id, diff: GitDiffResponse }` |
| `chat:done` | `ChatDone` | `http/chats.rs` | `roger-state` | `{ chat_id, message: Option<ChatMessage> }` |
| `chat:error` | `ChatError` | `http/chats.rs` | `roger-state` | `{ chat_id, error }` |
| `permission:requested` | `PermissionRequested` | `acp_manager.rs` (`CoreEvent`), `sync::take_asks`, `sandbox_mode`, `nodes.rs` | `roger-state`, `orchestrator/bus.rs`, `worker/server.rs` | `PermissionRequestEvent` (`id, chat_id, agent_id, tool_call_id, title, kind, options[]`) |
| `permission:resolved` | `PermissionResolved` | `acp_manager.rs` (`CoreEvent`), `sync::take_asks`, `sandbox_mode` | `roger-state`, `orchestrator/bus.rs` | `{ id, chat_id, outcome, option_id }` |
| `approval:requested` | `ApprovalRequested` | `approval_gate.rs` (`CoreEvent`), `sync::take_asks` | `roger-state`, `orchestrator/bus.rs` | `ApprovalRequestRecord` (`id, chat_id, source, action, summary, payload, status`) |
| `approval:resolved` | `ApprovalResolved` | `approval_gate.rs` (`CoreEvent`), `sync::take_asks` | `roger-state`, `orchestrator/bus.rs` | `ApprovalRequestRecord` (`status: approved\|rejected, reason, edited payload`) |
| `browser:screenshot` | `BrowserScreenshot` | `roger-integrations/src/external.rs` (`CoreEvent`) | `roger-state` | `BrowserScreenshot` (`id, chat_id, page_url, title, filename, path, url`) |
| `skills:updated` | `SkillsUpdated` | `acp_manager.rs` (`CoreEvent`) | `roger-state` | `{ agent_id, workspace_dir, skills: Vec<SkillInfo> }` |
| `usage:claude_updated` | `ClaudeUsageUpdated` | `acp_manager.rs` (`CoreEvent`) | `roger-state` | `AntigravityUsageResponse` (Claude quota windows) |
| `provider_limits:updated` | `ProviderLimitsUpdated` | `orchestrator/fallback.rs` | `roger-state` | `ProviderLimitsStatus` |
| `settings:updated` | `SettingsUpdated` | `http/settings.rs`, `mcp/server/orchestrator.rs`, `work_types.rs`, `node_routing.rs` | `roger-state` | `AppSettings` |
| `terminal:output` | `TerminalOutput` | `workspace/terminal.rs` | `roger-state` | `{ id, data_b64 }` |
| `terminal:exit` | `TerminalExit` | `workspace/terminal.rs` | `roger-state` | `{ id, exit_code }` |
| `repo_index:updated` | `RepoIndexUpdated` | `http/projects.rs`, `orchestrator/task_lifecycle.rs` | `roger-state` | `ProjectRepoIndex` |
| `slack_thread:updated` | `SlackThreadUpdated` | `orchestrator/slack_threads.rs` | `roger-state` | `SlackThread` |
| `system:compute_updated` | `ComputeStatsUpdated` / `SystemComputeUpdated` | `server.rs::spawn_compute_monitor` (3s / notify) | `roger-state`, `plan_explainer.rs` | `ComputeSnapshot` |
| `workers:updated` | `WorkersUpdated` | `orchestrator/nodes.rs` | `roger-state`; not sent to device sockets | `Vec<WorkerNodeView>` |
| `hub:workers_updated` | `HubWorkersUpdated` | `orchestrator/nodes.rs::publish_views` (with every `workers:updated`) | `roger-state` (`features.settings.hub.workers`), phones | `HubWorkersResponse` (no URL, token or telemetry) |
| `hub:update_changed` | `HubUpdateChanged` | `hub/updater.rs` | `roger-state` (`features.settings.hub.update`) | `HubUpdateStatus` |
| `devices:updated` | `DevicesUpdated` | `http/devices.rs` (pair, revoke) | desktop client; not sent to device sockets | `DevicesResponse` (`{"devices":[DeviceView…]}`) |
| `orchestrator:event` | `OrchestratorEvent` | `orchestrator/bus.rs`, `sync/arrivals.rs` | `roger-state`, `sandbox-client` | `OrchEvent` (tagged by `kind`) |

## `OrchEvent` Catalog (`orchestrator:event`)

Defined in `crates/roger-coordination/src/orchestrator/types.rs` and `crates/roger-protocol/src/events.rs`. Flags: **P** = persisted in `orch_events`, **E** = ephemeral, **W** = triggers dispatcher wakeup, **S** = triggers immediate/milestone `activity_summary`.

| Wire `kind` | Flags | Producer(s) | Key Internal Consumers (beyond UI WS) | Payload Summary |
|---|---|---|---|---|
| `task_created` | P | `spawn`, `subthreads`, `work_types`, `node_routing`, `ticket_manager`, `auto_fix`, MCP | `orch_events` | `{ task: OrchTask }` |
| `task_updated` | P | `runner`, `task_lifecycle`, `settle`, `merging`, `decisions`, `blockers`, `linear_blockers`, `loop_runner`, `nodes`, `sync/arrivals`, MCP | `subthreads::on_event` | `{ task: OrchTask }` |
| `task_progress` | E | `runner.rs` (250ms throttle; instant on tool call) | UI WS (coalesced by `roger-app`) | `{ task_id, activity, tool_call?, delta_preview? }` |
| `task_turn_finished` | P, W, S | `settle.rs`, `sync/arrivals.rs` | `wakeups.rs`, `activity_summary` | `{ task_id, title, summary, assistant_message }` |
| `task_completed` | P, W, S | `mcp/server/orchestrator.rs`, `settle.rs` | `plan_explainer`, `wakeups.rs`, `activity_summary` | `{ task_id, title, summary, artifacts[] }` |
| `task_failed` | P, W, S | `runner.rs` (`TaskRunGuard` / stream error) | `wakeups.rs`, `activity_summary` | `{ task_id, title, error }` |
| `task_cancelled` | P, S | `task_lifecycle.rs` | `activity_summary` | `{ task_id, title }` |
| `task_deleted` | P | `task_lifecycle.rs`, `sync/arrivals.rs` | `plan_explainer` (cancel) | `{ task_id, title, merged }` |
| `decision_requested` | P, S | MCP `task_request_decision`/`task_publish_decision`, `subthreads`, `loop_runner`, `work_types`, `node_routing`, `sync/clashes` | `plan_explainer` (`kind == "plan"`), `activity_summary` | `{ decision: OrchDecision, task_title, artifacts[] }` |
| `decision_updated` | P | `plan_side_chat.rs` | `orch_events` | `{ decision: OrchDecision, task_title }` |
| `decision_resolved` | P, S | `decisions.rs`, `runner.rs`, `subthreads.rs`, `node_routing.rs`, `sync/clashes`, MCP | `subthreads::on_event`, `plan_explainer` (cancel), `activity_summary` | `{ decision: OrchDecision, task_title }` |
| `artifact_published` | P, S | MCP `task_publish_artifact`/decision/complete, `plan_explainer`, `plan_side_chat` | `activity_summary` | `{ artifact: OrchArtifact, task_title, by_roger }` |
| `artifact_updated` | P, S | MCP `task_publish_artifact`, `routes/artifacts`, `plan_side_chat`, `artifact_side_chat`, `sync/arrivals` | `activity_summary` | `{ artifact: OrchArtifact, task_title, by_roger }` |
| `permission_requested` | P, S | `orchestrator/bus.rs` (from `ServerEvent`) | `activity_summary` | `{ task_id, task_title, permission }` |
| `permission_resolved` | P | `orchestrator/bus.rs` (from `ServerEvent`) | `orch_events` | `{ task_id, permission_id, outcome }` |
| `approval_requested` | P, S | `orchestrator/bus.rs` (from `ServerEvent`) | `activity_summary` | `{ task_id, task_title, approval }` |
| `approval_resolved` | P | `orchestrator/bus.rs` (from `ServerEvent`) | `orch_events` | `{ task_id, approval }` |
| `task_activity_summary_updated` | E | `activity_summary.rs` | UI WS | `{ summary: OrchActivitySummary }` |
| `task_merge_completed` | P | `merging.rs`, `routes/merges.rs` | `orch_events` | `{ task_id, title, merge: OrchTaskMergeResult }` (sent after the worktree removal attempt; `merge.worktree_kept?` says why it stayed) |
| `task_merge_blocked` | P | `merging.rs`, `settle.rs`, `routes/merges.rs` | `orch_events` | `{ task_id, title, error, blocker? }` |
| `plan_reply_updated` / `plan_reply_progress` | E | `plan_replies.rs` | UI WS | `{ reply }` / `{ task_id, decision_id, reply_id, activity?, preview }` |
| `plan_side_chat_updated` / `plan_side_chat_progress` | E | `plan_side_chat.rs` | UI WS | `{ side_chat }` / `{ task_id, decision_id, chat_id, activity?, preview }` |
| `artifact_side_chat_updated` | E | `artifact_side_chat.rs` | UI WS | `{ side_chat: OrchArtifactSideChat }` |
| `standalone_chat_updated` | E | `standalone_chat.rs` | UI WS | `{ side_chat: OrchStandaloneChat }` |
| `thread_proposal_updated` | E | `thread_proposals.rs` | UI WS | `{ proposal: OrchThreadProposal }` |
| `plan_explainer_status` | E | `plan_explainer.rs` | UI WS | `{ task_id, decision_id, scope, status, reason?, artifact_id? }` |
| `mcp_setup_updated` | E | `mcp/setup/mod.rs` | UI WS | `McpSetupUpdate` (`setup_id, setup?`) |
| `worker_pair_card_updated` | E | `orchestrator/pair_card.rs` | UI WS | `WorkerPairCardUpdate` |
| `workspace_repo_card_updated` | E | `orchestrator/repo_card.rs` | UI WS | `WorkspaceRepoCardUpdate` (`card_id, card?`) |
| `wakeup_status` | E | `wakeups.rs` | UI WS | `{ text }` |
| `task_test_run_updated` | E | `test_runner.rs` | UI WS | `{ task_id, run: Option<TaskTestRun> }` |
| `project_origin_status` | E | `origin_sync.rs` | UI WS | `{ project_id, origin_url?, hub, workers[] }` |
| `routing_corrected` | P | `routes/routing_feedback.rs` | `orch_events`, `roger-state` | `{ feedback: OrchRoutingFeedback, task: OrchTask, switched }` |
| `model_changed` | P | `model_changes.rs` | `orch_events`, `roger-state` | `{ task_id, change: ModelChange }` |

## Client Inbound WS & HTTP SSE Streams

- **`ClientWsMessage`** (`crates/roger-protocol/src/events.rs` -> `crates/roger-backend/src/http/ws.rs`):
  - `ping` (`{}`) -> keepalive
  - `permission:respond` (`{ id, outcome, option_id }`) -> `acp_manager.resolve_permission`
  - `approval:respond` (`{ id, decision, edited_payload?, reason?, attachments? }`) -> `approval_gate.resolve`
  - `terminal:input` (`{ id, data }`) / `terminal:resize` (`{ id, cols, rows }`) -> `TerminalManager`
- **Chat SSE** (`POST /api/chats/{id}/messages/stream`, `http/chats.rs`): `user_message`, `chat_updated`, `delta`, `thought`, `tool_call`, `plan`, `usage`, `done`, `error`.
- **Decision / Plan / Artifact / Standalone Side-Chat SSE** (`side_chat_common::emit_sse`): `user_message`, `delta`, `thought`, `tool_call`, `live_edit`, `thread_proposal`, `done`, `error`.

## Cross-Process, Distributed & Internal Events

- **ACP JSON-RPC (child stdio, `roger-runtime`)**:
  - Outbound: `initialize`, `session/{fork,resume,load,new,set_mode,set_model,set_config_option,prompt,cancel}`, `quota/status`.
  - Inbound: `session/update` (`agent_message_chunk`, `agent_thought_chunk`, `plan`/`plan_update`/`plan_removed`, `available_commands_update`, `notice`, `usage_update`, `tool_call`/`tool_call_update`), `quota/status_update`, `session/request_permission`, `elicitation/{create,complete}`, `$/cancel_request`.
  - Internal stream channel: `AcpStreamEvent` (`Delta`, `Thought`, `ToolCall`, `Plan`, `Usage`, `Error`).
- **MCP OAuth Broadcast (`mcp/oauth.rs`)**: `GrantEvent { slot: Draft|Server, status: None|Waiting|SignedIn|Failed }` -> consumed by `mcp/setup/background.rs::on_grant`.
- **Hub <-> Worker WS (`/worker/session`, `worker/protocol.rs`)**:
  - `HubToWorkerFrame`: `task:start_turn`, `task:cancel`, `task:permission_respond`, `task:{diff,file,image,cleanup}_request`, `worktree:cleanup`, `config:sync`, `mcp:http_response`, `repo:sync`.
  - `WorkerToHubFrame`: `worker:heartbeat` (3s), `task:progress` (200ms batch), `task:permission_requested`, `task:turn_finished`, `task:{diff,file,image,cleanup}_response`, `worktree:cleanup_response`, `config:sync_response`, `mcp:http_request`.
- **Hub <-> Member Sync (`sync/wire.rs`, `roger-sync`)**:
  - SQLite triggers on 18 `CATALOG` tables write `sync_rows` -> exchanged via `POST /api/sync/pull` (`PullAsk`/`PullReply` with 25s long-poll + `Asks` + `RepoUpdatedSignal`), `POST /api/sync/push` (`PushAsk`/`PushReply` + `Refusal`), `POST /api/sync/run` (`RunAsk`/`Outcome`), `POST /api/sync/repo-updated`.
- **Desktop Client & Native Shell (`roger-state`, `roger-core`, `roger-shell`, `roger-app`)**:
  - `LinkEvent` (`Status`, `Server`, `Resynced`, `ResyncFailed`) -> `AppState::apply_server_event` / `apply_orch_event`.
  - `InputEvent` -> `UiAction` (`Feature`, `Run(ApiCommand)`, `Stream(StreamCommand)`, `Native(NativeAction)`, `Ui(UiCommand)`) -> `BackendEffect` / `HubEffect` -> `Answer` (`Finished`, `Streamed`, `StreamEnded`, `Uploaded`).
  - `NativeAppEvent` (`Menu`, `ContextMenu`, `ToggleQuickEntry`, `NotificationClicked`, `Session(NativeEvent::Web(WebEvent))`, `AppUpdate`) & dev `BackendEvent` (`DevStatus`, `DevReload`, `ViewsBuilt`, `ApplyReady`, `RestartApp`).
  - Mockup iframe `postMessage` (`orchestrator/artifacts.rs`): `roger:{ready,variant-changed,pin-click,pin-select,text-selection}` (iframe -> host) and `roger:{set-mode,set-variant,sync-pins,focus-pin,focus-selector,apply-live-html}` (host -> iframe).

## Per-Domain Event Details

- [Coordination](domains/coordination/domain.md#condensed-events)
- [Runtime](domains/runtime/domain.md#condensed-events)
- [MCP & Integrations](domains/mcp-integrations/domain.md#condensed-events)
- [Workspace & Persistence](domains/workspace-persistence/domain.md#condensed-events)
- [Distributed Sync](domains/distributed-sync/domain.md#condensed-events)
- [Client Protocol & State](domains/client-protocol/domain.md#condensed-events)
- [Desktop UI & Shell](domains/desktop-ui/domain.md#condensed-events)
