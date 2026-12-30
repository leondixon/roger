# HTTP REST & WS Transport — Sub-Domain

Part of [Workspace & Persistence](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/http/{mod,ws,chats,projects,settings,system,workers,workspace,integrations,devices,web}.rs`

## Core Types

`ClientWsMessage`, `DevReloadHandoff`, `build_router`, `hand_off_threads_for_shutdown`, `resume_after_restart`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `chat:stream_snapshot` (`ChatStreamSnapshot`) | `EventHub` / direct WS (`http/ws.rs`, `http/chats.rs`) | `http/ws.rs` (connect), `http/chats.rs` (resume) -> `roger-state` | `ActiveStreamSnapshot` (in-flight assistant text, thoughts, tool calls, plan, usage) |
| `chat:{user_message,updated,delta,thought,tool_call,plan,usage,done,error}` | `EventHub` -> `/api/ws` & Chat SSE | `http/chats.rs` -> `roger-state` | `ChatMessage`, `Chat`, streaming text/thought/tool/plan/usage deltas, terminal `done`/`error` |
| `repo_index:updated` (`RepoIndexUpdated`) | `EventHub` -> `/api/ws` | `http/projects.rs` (reindex/refine), `orchestrator/task_lifecycle.rs` -> `roger-state` | `ProjectRepoIndex` |
| `devices:updated` (`DevicesUpdated`) | `EventHub` -> `/api/ws` (desktop only) | `http/devices.rs` (`POST /m/pair`, `DELETE /api/devices/{id}`) | `DevicesResponse` |
| `settings:updated` (`SettingsUpdated`) | `EventHub` -> `/api/ws` | `http/settings.rs` (`PATCH /api/settings`) -> `roger-state` | `AppSettings` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ClientWsMessage::Ping` (`ping`) | `/api/ws` inbound JSON | UI (`roger-state`) -> `http/ws.rs` | `{}` keepalive |
| `ClientWsMessage::PermissionRespond` (`permission:respond`) | `/api/ws` inbound JSON | UI (`roger-state`) -> `http/ws.rs` -> `acp_manager.resolve_permission` | `{ id, outcome, option_id? }` (REST fallback: `POST /api/permissions/{id}/respond`) |
| `ClientWsMessage::ApprovalRespond` (`approval:respond`) | `/api/ws` inbound JSON | UI (`roger-state`) -> `http/ws.rs` -> `approval_gate.resolve` | `{ id, decision, edited_payload?, reason? }` (REST fallback: `POST /api/approvals/{id}/respond`) |
| `ClientWsMessage::Terminal{Input,Resize}` (`terminal:input`, `terminal:resize`) | `/api/ws` inbound JSON | UI (`roger-state`) -> `http/ws.rs` -> `TerminalManager::{write_input,resize}` | `{ id, data }` / `{ id, cols, rows }` (REST fallback: `POST /api/terminals/{id}/{input,resize}`) |
| `AcpStreamEvent::*` | `mpsc` stream from `AcpSessionManager::stream_turn` | `roger-runtime` -> `http/chats.rs` | `Delta`, `Thought`, `ToolCall`, `Plan`, `Usage`, `Error` fanned out to Chat SSE + `EventHub` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| Chat SSE stream | `POST /api/chats/{id}/messages/stream` (`http/chats.rs`) | `http/chats.rs::emit_sse` -> `roger-state` (`SseParser`) | `user_message`, `chat_updated`, `delta`, `thought`, `tool_call`, `plan`, `usage`, `done`, `error` |
| Reload / Shutdown Handoff | File `<data_dir>/dev-reload-resume.json` (`http/chats.rs`) | `prepare_dev_reload` / `hand_off_threads_for_shutdown` -> `server.rs::spawn_startup_recovery` -> `resume_after_restart` | `DevReloadHandoff { chat_ids, orchestrator_task_ids, shutdown_task_ids, created_at_unix }` |

- **Devices & PWA shell:** `http/devices.rs` serves `POST /api/devices/pairings`, `GET /api/devices`, `DELETE /api/devices/{id}`, `GET /api/devices/me` `GET|POST|DELETE /api/hub/devices*` (served on the hub, forwarded over the hub link on a member Mac) and the unauthenticated `POST /m/pair` (phones) and `POST /m/join` (Macs, which get a `member` bearer token); `http/web.rs` serves the PWA from `ROGER_WEB_DIR` | `<exe>/web` | `<exe>/../web` | `<exe>/../Resources/web` (where `scripts/bundle-macos.sh` puts it) at `GET /m[/*]` with CSP/nosniff headers and an `index.html` fallback. The `devices` table (`roger-db`) is never synced.
