# Client Protocol & State — Sub-Domains & Events

Shared backend/UI wire DTOs, typed REST/SSE/WS command contracts, async backend transport client, client `AppState` reducers, 23 feature sub-states, pure UI logic, and local preferences.
Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-protocol/src/` — `{lib,events,snapshot,tasks,decisions,artifacts,chats,common,define,files,hub,integrations,mcp,merge,projects,providers,review,routing,runs,settings,standalone_chats,thread_proposals,tool_activity,workers}.rs` *(shared wire DTOs & event schemas)*
- `crates/roger-protocol/src/commands/` — `{mod,artifacts,chats,decisions,file_paths,linear,mcp,plans,projects,reviews,runs,settings,slack,streams,tasks,workers}.rs` *(13 typed HTTP command/reply groups + 5 SSE stream contracts)*
- `crates/roger-state/src/` — `{lib,actions,approvals,bootstrap,clock,decisions,deck,demo,effect,events,fields,followups,native,permissions,regressions,replies,requests,responses,side_chat,stick_to_bottom,threads}.rs` *(root `AppState`, reducers, `BackendEffect`/`HubEffect`)*
- `crates/roger-state/src/client/` — `{mod,bootstrap,discovery,error,hub,socket,stream,urls}.rs` *(REST, SSE, `/api/ws` link, bootstrap, hub probe/sync)*
- `crates/roger-state/src/features/` — `mod.rs`, `status_chips.rs`, and 23 sub-state modules (`artifact_stage`, `artifacts/`, `canvas`, `cards/`, `chats/`, `composer`, `define`, `diff`, `dock`, `documents`, `files`, `guide`, `impact`, `inspector`, `linear`, `review`, `run_to_test`, `scripts`, `settings/`, `setup`, `shell/`, `slack`, `terminal`)
- `crates/roger-state/src/logic/` — `{mod,text}.rs`, `integrations/`, `plan/`, `review/`, `threads/` *(pure stateless projections, parsers, formatters)*
- `crates/roger-state/src/prefs/` — `{mod,store}.rs` *(atomic local `ui-prefs.json` storage)*

## Sub-Domains

| Sub-Domain | Owning Paths | Responsibility | Core Types / State Machines |
|---|---|---|---|
| **Wire DTOs & Event Schema** | `crates/roger-protocol/src/{lib,events,snapshot,tasks,decisions,artifacts,chats,common,define,files,hub,integrations,mcp,merge,projects,providers,review,routing,runs,settings,standalone_chats,thread_proposals,tool_activity,workers}.rs` | Canonical serde wire types shared by backend and UI; forward-compatible `ServerEvent::Unknown` / `OrchEvent::Unknown`; outbound `ClientWsMessage`; offline-sanitizable `StateSnapshotBundle` (`SNAPSHOT_BUNDLE_SCHEMA_VERSION = 1`); hub/sync DTOs (`HubInfo`, `SyncStatus`) | `ServerEvent`, `OrchEvent`, `ClientWsMessage`, `OrchestratorSnapshot`, `StateSnapshotBundle`, `LoadFailure`, `RuntimeDiscoveryManifest`, `HealthResponse`, `HubInfo`, `SyncHubConfig`, `SyncStatus`, `SyncState` |
| **Typed Command & Stream Contracts** | `crates/roger-protocol/src/commands/{mod,artifacts,chats,decisions,file_paths,linear,mcp,plans,projects,reviews,runs,settings,slack,streams,tasks,workers}.rs` | Macro-generated (`api_commands!`, `command_groups!`) typed HTTP request/response pairs across 13 groups (`Task`, `Decision`, `Plan`, `Artifact`, `Chat`, `Review`, `Project`, `Settings`, `Mcp`, `Linear`, `Slack`, `Run`, `Worker`) with read/write tagging & URL encoding; 5 SSE stream targets + incremental byte-safe `SseParser` | `ApiCommand`, `ApiResponse`, `ApiRequest`, `HttpMethod`, `Ack`, `StreamCommand`, `StreamTarget` (`Orchestrator`/`DecisionChat`/`PlanSideChat`/`ArtifactSideChat`/`StandaloneChat`), `StreamEvent`, `SseParser` |
| **Backend Transport Client** | `crates/roger-state/src/client/{mod,bootstrap,discovery,error,hub,socket,stream,urls}.rs` | `runtime.json` discovery (`DEFAULT_BACKEND_URL = http://127.0.0.1:47821`); read-only mutation guard; REST `execute`, raw `/api/attachments/raw` upload, parallel 10-call `fetch_bootstrap`, SSE `stream`; `/api/ws` `spawn_link` (25s ping / 10s pong timeout, 5s sleep-jump watchdog >15s drift, 1s–10s backoff, 5-try reconnect resync); `probe_hub` (`GET /api/hub`, Tailscale/localhost HTTP gate, no-redirect/no-proxy) & loopback-only `/api/sync/hub\|status` | `BackendClient`, `ApiError`, `LinkEvent` (`Status`/`Server`/`Resynced`/`ResyncFailed`), `WakeCallback`, `HubProbeOutcome`, `SyncApiOutcome`, `ArtifactPreviewOptions` |
| **Client Store & Reducers** | `crates/roger-state/src/{lib,actions,bootstrap,effect,events,native,requests,responses,approvals,clock,decisions,deck,demo,fields,followups,permissions,replies,side_chat,stick_to_bottom,threads}.rs` | Single-source-of-truth `AppState` & `SharedAppState` (`Arc<RwLock<AppState>>`); `ConnectionStatus` lifecycle; `apply_action` -> `BackendEffect` / `HubEffect`; `Requests` in-flight dedup & failed-mutation bootstrap refresh; `apply_response` / `apply_failure` / `apply_server_event` / `apply_orch_event` / `apply_bootstrap` / `resync_after_reconnect` / `apply_native_event`; `hot_view_projection()` trim for cdylib UI; OS notification derivation | `AppState`, `SharedAppState`, `ConnectionStatus` (`Demo`/`Snapshot`/`Connecting`/`Connected`/`Reconnecting`/`Offline`), `BackendEffect`, `HubEffect`, `Requests`, `RequestStatus`, `NativeState`, `WebSurfaceState`, `ChatNotification`, `DeckCard`, `StickToBottomState` |
| **Feature Sub-States & Pure Logic** | `crates/roger-state/src/features/` *(23 states)*, `crates/roger-state/src/logic/{integrations,plan,review,threads}/` | 23 modular `FeatureState` reducers (`shell`, `canvas`, `composer`, `define`, `cards`, `chats`, `inspector`, `artifacts`, `diff`, `guide`, `linear`, `slack`, `settings`, `setup`, `documents`, `review`, `artifact_stage`, `run_to_test`, `terminal`, `dock`, `scripts`, `files`, `impact`) dispatched via `FeatureAction`; `HubState` / `HubEvent` sync UI state; stateless projection & formatting logic | `FeatureState`, `HubEvent`, `HubStatusTone`, `ThreadProposalEditDraft`, `WorkerMismatchAlert`, `WorkerAlertSeverity`, `WorkTypeRoutingPreview` |
| **Local Preferences** | `crates/roger-state/src/prefs/{mod,store}.rs` | Atomic temp-file + `sync_all` + rename persistence of `ui-prefs.json` (`PREFS_VERSION = 1`); refuses to overwrite damaged JSON; write-gated by `prefs_writable` (off in demo/snapshot/read-only modes) | `UiPrefs`, `HubPrefs`, `LinearPanePrefs`, `OpenedPrefs`, `Notice` |

## Sub-Domain Wiring

```text
roger-views / roger-app (Desktop UI)
  │ UiAction / FeatureAction / NativeEvent / HubEvent          ▲ AppState / hot_view_projection()
  ▼                                                            │ + ChatNotification
AppState (roger-state) ──► Requests (in-flight dedup) ──► FeatureState (23) + logic/* + UiPrefs
  │ returns / queues pending_effects (take_effects())          ▲ apply_response / apply_failure
  ▼ BackendEffect / HubEffect                                  │ apply_stream_* / apply_server_event
roger-app effect runner ──► BackendClient (client/*) ──────────┤ apply_bootstrap / resync_after_reconnect
                              │ REST / SSE / /api/ws / /api/hub│ LinkEvent (socket.rs)
                              ▼                                │
                       roger-protocol (DTOs, ApiCommand, StreamCommand, ServerEvent, ClientWsMessage)
```

- **Pure reducer / effect boundary:** `AppState` performs zero network or disk I/O. `apply_action` mutates state, tracks in-flight reads in `Requests` (deduping concurrent identical reads except `TaskCommand::Define`), and emits an immediate `Option<BackendEffect>` plus queued `pending_effects` (drained via `take_effects()`). `roger-app` runs effects through `BackendClient`, `roger-shell`, or `prefs::save_prefs` and feeds outcomes back via `apply_response`, `apply_failure`, `apply_stream_event`, `apply_stream_end`, `apply_stream_stopped`, `apply_upload`, `apply_server_event`, `apply_bootstrap`, `resync_after_reconnect`, `apply_native_event`, and `apply_hub_event`.
- **Connection & reconnect resync:** `ConnectionStatus` tracks `Demo | Snapshot | Connecting -> Connected <-> Reconnecting { attempt } | Offline`. `BackendClient::spawn_link` sends WS ping every 25s (10s pong timeout) and runs a 5s watchdog detecting sleep jumps (`wall_elapsed > mono_elapsed + 15s`). Reconnects use exponential backoff (`1000ms * 1.6^attempt`, capped at `10s`) and trigger up to 5 `fetch_bootstrap()` attempts, emitting `LinkEvent::Resynced` -> `AppState::resync_after_reconnect` (reloading provider limits, repo activity, Linear issues, and active inspector/diff/artifact views).
- **Two-layer read-only protection:** Both `AppState::request` and `BackendClient::{prepare, upload_attachment, put_sync_hub, delete_sync_hub}` block mutating calls when `read_only = true`; `prefs_writable = false` blocks `ui-prefs.json` writes in demo, snapshot, and read-only modes.
- **Pure logic stratification (`logic/`):** `integrations/` handles Linear/Slack/shortcuts/slash-skills/redaction/provider limits/MCP setup; `plan/` handles deck cards, plan diffs/sections/replies/side-chats, inline quotes; `review/` handles change guide/impact, domain network, turn diff filter, status refs; `threads/` handles activity, crew, blocking, merge recovery, catch-up, search, toasts, video/thumbnails.
- **Hot-view projection:** `AppState::hot_view_projection()` + `FeatureState::trim_for_view()` strip off-screen diffs, task messages, artifacts, Slack conversations, screenshots, and excess chat messages (>200) before serializing state across the C-ABI `roger-views` dylib boundary.
- **Enforced boundaries (`scripts/lint-boundaries.py`):**
  - `roger-protocol` is a zero-workspace-dependency leaf (`CRATE_ALLOWED["roger-protocol"] = {}`).
  - `roger-state` may depend only on `{roger-protocol, roger-sync, roger-core, roger-tokens, roger-text, roger-layout, roger-kit}` — forbidden from importing `roger-gpu`, `roger-shell`, `roger-views`, `roger-app`, or backend crates (`roger-db`, `roger-runtime`, `roger-backend`).

## Condensed Events

### Produced (Client -> Backend & Host)

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ClientWsMessage` (`ping`, `permission:respond`, `approval:respond`, `terminal:input`, `terminal:resize`) | Outbound `/api/ws` JSON (`BackendEffect::Socket`) | `AppState` -> `BackendClient::spawn_link` -> `roger-backend` `http/ws.rs` | Keepalive, permission/approval responses, PTY stdin & resize dimensions |
| `BackendEffect` — network & data | Return value & `pending_effects` | `AppState` -> `roger-app` -> `BackendClient` | `Api(ApiCommand)`, `Batch(Vec<ApiCommand>)`, `Stream(StreamCommand)`, `StopStream(StreamTarget)`, `Upload { draft, key, path }`, `Socket(ClientWsMessage)`, `RefreshBootstrap`, `Reconnect` |
| `BackendEffect` — host, UI & dev | Return value & `pending_effects` | `AppState` -> `roger-app` / `roger-shell` | `SavePrefs`, `Hub(HubEffect)`, `ReloadTokens`, `ReloadViews`, `ReloadDevBackend`, `SetDevAutoSync(bool)`, `ToggleQuickEntry`, `Native(NativeAction)`, `Ui(UiCommand)` |
| `HubEffect` | Wrapped in `BackendEffect::Hub` | `features/settings/hub.rs` -> `roger-app` (`gui/hub.rs`) -> `BackendClient` / Keychain | `Test { address, token? }`, `Connect { address, token? }`, `Disconnect`, `ClearToken` |
| `ChatNotification` | Pure derivation (`notification_for`) | `AppState` (`native.rs`) -> `roger-app` OS notification bridge | `{ title, body, chat_id }` derived for `ChatDone`, `WakeupStatus`, new `PermissionRequested` / `ApprovalRequested` |

### Consumed (Backend & Host -> Client Store)

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ServerEvent` (27 wire types + `Unknown`) | Inbound `/api/ws` JSON via `LinkEvent::Server` | `roger-backend` `EventHub` -> `socket.rs` -> `AppState::apply_server_event` | `chat:*`, `permission:*`, `approval:*`, `browser:screenshot`, `skills:updated`, `usage:claude_updated`, `provider_limits:updated`, `settings:updated`, `terminal:{output,exit}`, `repo_index:updated`, `slack_thread:updated`, `system:compute_updated`, `workers:updated`, `orchestrator:event` |
| `OrchEvent` (33 wire kinds + `Unknown`) | Wrapped in `ServerEvent::OrchestratorEvent` | `roger-backend` `OrchBus` / `sync/arrivals` -> `AppState::apply_orch_event` | Task lifecycle/progress/merge/test runs, decisions, artifacts, plan replies/side-chats/explainer, standalone chats, thread proposals, MCP setup, worker pair cards, origin status, wakeup status |
| `StreamEvent` | HTTP SSE (`SseParser` -> `BackendClient::stream`) | `roger-backend` chat/side-chat endpoints -> `AppState::apply_stream_event` | `UserMessage`, `ChatUpdated`, `Delta`, `Thought`, `ToolCall`, `Plan`, `Usage`, `LiveEdit`, `ThreadProposal`, `Done { message?, side_chat? }`, `Error`, `Unknown` |
| `NativeEvent` | Host event loop -> `AppState::apply_native_event` | `roger-shell` / `roger-app` -> `AppState` (`native.rs`) | `FilesPicked`, `DirectoryPicked`, `Info`, `Failed`, `Saved`, `QuickEntry`, `AppUpdate`, `PerfSample`, `WindowFocused`, `Web(WebEvent)`, `Capture` |
| `UiAction` / `FeatureAction` | Direct call (`apply_action`) | `roger-views` / `roger-app` -> `AppState` (`actions.rs`, `features/mod.rs`) | User interaction intents, `Run(ApiCommand)`, `Stream(StreamCommand)`, `StopStream`, 23 typed `FeatureAction` sub-enums |

### Internal & Transport Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `LinkEvent` | Tokio `mpsc::UnboundedSender` + `WakeCallback` | `BackendClient::spawn_link` (`client/socket.rs`) -> `roger-app` -> `AppState` | `Status(ConnectionStatus)`, `Server(ServerEvent)`, `Resynced(Box<StateSnapshotBundle>)`, `ResyncFailed(String)` |
| `HubEvent` | Async hub task -> `AppState::apply_hub_event` | `roger-app` (`gui/hub.rs`) -> `features/settings/hub.rs` | `TokenStatus`, `TestFinished`, `ConnectFinished`, `HealthCheck`, `SyncStatusUpdated`, `SyncUnsupported`, `SyncRefusedNonLoopback` |
| `ApiCommand` / `ApiResponse` (13 groups) | HTTP JSON (`BackendClient::execute`) | `AppState::request` -> `roger-app` -> `AppState::apply_response` / `apply_failure` | `Task`, `Decision`, `Plan`, `Artifact`, `Chat`, `Review`, `Project`, `Settings`, `Mcp`, `Linear`, `Slack`, `Run`, `Worker`; failed mutations trigger `BackendEffect::RefreshBootstrap` |
| `StreamCommand` / `StreamTarget` (5 targets) | HTTP POST SSE (`BackendClient::stream`) | `AppState::start_stream` -> `roger-app` -> `apply_stream_event` / `apply_stream_end` / `apply_stream_stopped` | `/api/chats/{id}/messages/stream`, `/api/orchestrator/decisions/{id}/chat`, `/api/orchestrator/decisions/{id}/side-chats/{cid}/stream`, `/api/orchestrator/artifacts/{id}/side-chats/{cid}/stream`, `/api/orchestrator/side-chats/{id}/stream` (1 active stream per `StreamTarget::key()`) |
| Bootstrap & Hub Sync HTTP | Parallel REST (`fetch_bootstrap`, `probe_hub`, `*_sync_hub`) | `BackendClient` <-> `roger-backend` | `OrchestratorSnapshot` + 9 secondary endpoints (`StateSnapshotBundle` with per-part `LoadFailure[]`); `GET /api/hub`; loopback `PUT/DELETE /api/sync/hub`, `GET /api/sync/status` |
