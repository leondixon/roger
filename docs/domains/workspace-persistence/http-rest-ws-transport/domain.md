# HTTP REST & WS Transport — Sub-Domain

Part of [Workspace & Persistence](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/http/{mod,ws,chats,projects,settings,system,workers,workspace,integrations,devices,web,view,view_sessions}.rs`, `crates/roger-phone/` (session and wire), `crates/roger-web/` (the page)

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

## Phone view

The page at `/m/` holds no app state. It opens one WebSocket, `GET /api/view` (`?demo=1` for demo data), paints what arrives and sends touches and typing back.

```text
page -> hub   Hello { version, viewport } | Resize | Input([InputEvent]) | Painted { seq }
hub -> page   Outdated { version } | Frame { seq, background, paint, surfaces, caret, text_fields, status } | Open { url } | Copy { text }
```

- **Keyboard:** `text_fields` lists where a tap may raise the keyboard: visible text fields, and buttons that open one (`OPENS_A_TEXT_FIELD`). iOS allows it only while the page handles the tap, before the hub can answer.
- **Encoding:** `roger_phone::wire`, postcard; messages to the page are deflated. `paint` is a patch on the frame before it. Raise `WIRE_VERSION` when a wire type, `PaintCommand` or `InputEvent` changes; an older page is told `Outdated` and updates itself.
- **Session:** `http/view_sessions.rs` keeps one session per device, each on its own thread, running `AppState` and `roger-views`. At most 30 frames a second, and one unpainted frame at a time. A closed page pauses it; after 30 minutes away it ends. At most 16 sessions (`503`).
- **Access:** a paired phone or the hub token (`401`), from an allowed origin (`403`). The session calls `/api/*` with the phone's own cookie, so it can do no more than the phone may.
- **Close codes:** `4000` opened elsewhere, `1008` revoked, `1003` unreadable, `1001` silent for 60 s or shutting down, `1011` session ended.
- **Preferences:** `<data_dir>/phone-views/<device id>/ui-prefs.json`, deleted when the phone is revoked.
- **Stays on the phone:** GPU painting and fonts, embedded pages (iframes), turning touches into `InputEvent`s, the keyboard, the pairing form and the offline shell.
