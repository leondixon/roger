# Client Store & Reducers — Sub-Domain

Part of [Client Protocol & State](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-state/src/{lib,actions,bootstrap,effect,events,native,requests,responses,approvals,clock,decisions,deck,demo,fields,followups,permissions,replies,side_chat,stick_to_bottom,threads}.rs`

## Core Types

`AppState`, `SharedAppState`, `ConnectionStatus` (`Demo`/`Snapshot`/`Connecting`/`Connected`/`Reconnecting`/`Offline`), `BackendEffect`, `HubEffect`, `Requests`, `RequestStatus`, `NativeState`, `WebSurfaceState`, `ChatNotification`, `DeckCard`, `StickToBottomState`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ClientWsMessage` (`ping`, `permission:respond`, `approval:respond`, `terminal:input`, `terminal:resize`) | Outbound `/api/ws` JSON (`BackendEffect::Socket`) | `AppState` -> `BackendClient::spawn_link` -> `roger-backend` `http/ws.rs` | Keepalive, permission/approval responses, PTY stdin & resize dimensions |
| `BackendEffect` — network & data | Return value & `pending_effects` | `AppState` -> `roger-app` -> `BackendClient` | `Api(ApiCommand)`, `Batch(Vec<ApiCommand>)`, `Stream(StreamCommand)`, `StopStream(StreamTarget)`, `Upload { draft, key, path }`, `Socket(ClientWsMessage)`, `RefreshBootstrap`, `Reconnect` |
| `BackendEffect` — host, UI & dev | Return value & `pending_effects` | `AppState` -> `roger-app` / `roger-shell` | `SavePrefs`, `Hub(HubEffect)`, `ReloadTokens`, `ReloadViews`, `ReloadDevBackend`, `SetDevAutoSync(bool)`, `ToggleQuickEntry`, `Native(NativeAction)`, `Ui(UiCommand)` |
| `ChatNotification` | Pure derivation (`notification_for`) | `AppState` (`native.rs`) -> `roger-app` OS notification bridge | `{ title, body, chat_id }` derived for `ChatDone`, `WakeupStatus`, new `PermissionRequested` / `ApprovalRequested` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ServerEvent` (27 wire types + `Unknown`) | Inbound `/api/ws` JSON via `LinkEvent::Server` | `roger-backend` `EventHub` -> `socket.rs` -> `AppState::apply_server_event` | `chat:*`, `permission:*`, `approval:*`, `browser:screenshot`, `skills:updated`, `usage:claude_updated`, `provider_limits:updated`, `settings:updated`, `terminal:{output,exit}`, `repo_index:updated`, `slack_thread:updated`, `system:compute_updated`, `workers:updated`, `orchestrator:event` |
| `OrchEvent` (33 wire kinds + `Unknown`) | Wrapped in `ServerEvent::OrchestratorEvent` | `roger-backend` `OrchBus` / `sync/arrivals` -> `AppState::apply_orch_event` | Task lifecycle/progress/merge/test runs, decisions, artifacts, plan replies/side-chats/explainer, standalone chats, thread proposals, MCP setup, worker pair cards, origin status, wakeup status |
| `StreamEvent` | HTTP SSE (`SseParser` -> `BackendClient::stream`) | `roger-backend` chat/side-chat endpoints -> `AppState::apply_stream_event` | `UserMessage`, `ChatUpdated`, `Delta`, `Thought`, `ToolCall`, `Plan`, `Usage`, `LiveEdit`, `ThreadProposal`, `Done { message?, side_chat? }`, `Error`, `Unknown` |
| `NativeEvent` | Host event loop -> `AppState::apply_native_event` | `roger-shell` / `roger-app` -> `AppState` (`native.rs`) | `FilesPicked`, `DirectoryPicked`, `Info`, `Failed`, `Saved`, `QuickEntry`, `AppUpdate`, `PerfSample`, `WindowFocused`, `Web(WebEvent)`, `Capture` |
| `UiAction` / `FeatureAction` | Direct call (`apply_action`) | `roger-views` / `roger-app` -> `AppState` (`actions.rs`, `features/mod.rs`) | User interaction intents, `Run(ApiCommand)`, `Stream(StreamCommand)`, `StopStream`, 23 typed `FeatureAction` sub-enums |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ApiCommand` / `ApiResponse` (13 groups) | HTTP JSON (`BackendClient::execute`) | `AppState::request` -> `roger-app` -> `AppState::apply_response` / `apply_failure` | `Task`, `Decision`, `Plan`, `Artifact`, `Chat`, `Review`, `Project`, `Settings`, `Mcp`, `Linear`, `Slack`, `Run`, `Worker`; failed mutations trigger `BackendEffect::RefreshBootstrap` |
| `StreamCommand` / `StreamTarget` (5 targets) | HTTP POST SSE (`BackendClient::stream`) | `AppState::start_stream` -> `roger-app` -> `apply_stream_event` / `apply_stream_end` / `apply_stream_stopped` | `/api/chats/{id}/messages/stream`, `/api/orchestrator/decisions/{id}/chat`, `/api/orchestrator/decisions/{id}/side-chats/{cid}/stream`, `/api/orchestrator/artifacts/{id}/side-chats/{cid}/stream`, `/api/orchestrator/side-chats/{id}/stream` (1 active stream per `StreamTarget::key()`) |
