# Client Protocol & State — Domain

Shared backend/UI wire DTOs, typed REST/SSE/WS command contracts, async backend transport client, client `AppState` reducers, 23 feature sub-states, pure UI logic, and local preferences.
Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-protocol/src/` — `{lib,events,snapshot,tasks,decisions,artifacts,chats,common,define,files,hub,integrations,mcp,merge,projects,providers,review,routing,runs,settings,standalone_chats,thread_proposals,tool_activity,workers}.rs` *(shared wire DTOs & event schemas)*
- `crates/roger-protocol/src/commands/` — `{mod,artifacts,chats,decisions,file_paths,linear,mcp,plans,projects,reviews,runs,settings,slack,streams,tasks,workers}.rs` *(13 typed HTTP command/reply groups + 5 SSE stream contracts)*
- `crates/roger-state/src/` — `{lib,actions,approvals,bootstrap,clock,decisions,deck,demo,effect,events,fields,followups,native,permissions,regressions,replies,requests,responses,side_chat,stick_to_bottom,threads}.rs` *(root `AppState`, reducers, `BackendEffect`/`HubEffect`)*
- `crates/roger-state/src/client/` — `{mod,bootstrap,discovery,error,hub,socket,socket_native,socket_web,stream,urls}.rs` *(REST, SSE, `/api/ws` link, bootstrap, hub probe/sync; `socket_native` uses tokio-tungstenite, `socket_web` uses `web_sys::WebSocket` on wasm32)*
- `crates/roger-state/src/features/` — `mod.rs`, `status_chips.rs`, and 23 sub-state modules (`artifact_stage`, `artifacts/`, `canvas`, `cards/`, `chats/`, `composer`, `define`, `diff`, `dock`, `documents`, `files`, `guide`, `impact`, `inspector`, `linear`, `review`, `run_to_test`, `scripts`, `settings/`, `setup`, `shell/`, `slack`, `terminal`)
- `crates/roger-state/src/logic/` — `{mod,text}.rs`, `integrations/`, `plan/`, `review/`, `threads/` *(pure stateless projections, parsers, formatters)*
- `crates/roger-state/src/prefs/` — `{mod,store}.rs` *(atomic local `ui-prefs.json` storage; `window.localStorage` key `roger.ui-prefs` on wasm32)*

## Sub-Domains

| Sub-Domain | Responsibility |
|---|---|
| [**Wire DTOs & Event Schema**](wire-dtos-event-schema/domain.md) | Canonical serde wire types shared by backend and UI; forward-compatible `ServerEvent::Unknown` / `OrchEvent::Unknown`; outbound `ClientWsMessage`; offline-sanitizable `StateSnapshotBundle` (`SNAPSHOT_BUNDLE_SCHEMA_VERSION = 1`); hub/sync DTOs (`HubInfo`, `SyncStatus`) |
| [**Typed Command & Stream Contracts**](typed-command-stream-contracts/domain.md) | Macro-generated (`api_commands!`, `command_groups!`) typed HTTP request/response pairs across 13 groups (`Task`, `Decision`, `Plan`, `Artifact`, `Chat`, `Review`, `Project`, `Settings`, `Mcp`, `Linear`, `Slack`, `Run`, `Worker`) with read/write tagging & URL encoding; 5 SSE stream targets + incremental byte-safe `SseParser` |
| [**Backend Transport Client**](backend-transport-client/domain.md) | `runtime.json` discovery (`DEFAULT_BACKEND_URL = http://127.0.0.1:47821`); read-only mutation guard; REST `execute`, raw `/api/attachments/raw` upload, parallel 10-call `fetch_bootstrap`, SSE `stream`; `/api/ws` `spawn_link` (25s ping / 10s pong timeout, 5s sleep-jump watchdog >15s drift, 1s–10s backoff, 5-try reconnect resync); `probe_hub` (`GET /api/hub`, Tailscale/localhost HTTP gate, no-redirect/no-proxy) & loopback-only `/api/sync/hub\|status` |
| [**Client Store & Reducers**](client-store-reducers/domain.md) | Single-source-of-truth `AppState` & `SharedAppState` (`Arc<RwLock<AppState>>`); `ConnectionStatus` lifecycle; `apply_action` -> `BackendEffect` / `HubEffect`; `Requests` in-flight dedup & failed-mutation bootstrap refresh; `apply_response` / `apply_failure` / `apply_server_event` / `apply_orch_event` / `apply_bootstrap` / `resync_after_reconnect` / `apply_native_event`; `hot_view_projection()` trim for cdylib UI; OS notification derivation |
| [**Feature Sub-States & Pure Logic**](feature-sub-states-pure-logic/domain.md) | 23 modular `FeatureState` reducers (`shell`, `canvas`, `composer`, `define`, `cards`, `chats`, `inspector`, `artifacts`, `diff`, `guide`, `linear`, `slack`, `settings`, `setup`, `documents`, `review`, `artifact_stage`, `run_to_test`, `terminal`, `dock`, `scripts`, `files`, `impact`) dispatched via `FeatureAction`; `HubState` / `HubEvent` sync UI state; stateless projection & formatting logic |
| [**Local Preferences**](local-preferences/domain.md) | Atomic temp-file + `sync_all` + rename persistence of `ui-prefs.json` (`PREFS_VERSION = 1`); refuses to overwrite damaged JSON; write-gated by `prefs_writable` (off in demo/snapshot/read-only modes) |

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

- **wasm32 client:** the stack builds for `wasm32-unknown-unknown`. `BackendClient::new(origin, None)` sends no token: fetches use the browser's same-origin credentials (HttpOnly cookie) and `ws_url()` is derived from the origin with no `?token=`. `spawn_link` returns a `LinkHandle` (`JoinHandle` natively, `AbortHandle` on wasm), drives the socket with `web_sys::WebSocket` and `gloo-timers`, and runs on `wasm_bindgen_futures::spawn_local`. Runtime-manifest discovery, `probe_hub` and the loopback `/api/sync/*` calls are native only. `roger-kit`'s terminal is backed by `alacritty_terminal` natively and `vt100` on wasm32 behind the same API; mouse reports, focus events and terminal query replies are not produced on wasm.

### Links

| From -> To | Seam / Contract | Purpose |
|---|---|---|
| `typed-command-stream-contracts` -> `wire-dtos-event-schema` | wire DTOs | Typed request and reply payloads |
| `backend-transport-client` -> `wire-dtos-event-schema` & `typed-command-stream-contracts` | `ApiCommand`, `StreamCommand`, `SseParser`, `ServerEvent` | Encode requests and decode responses, streams and socket frames |
| `client-store-reducers` -> `wire-dtos-event-schema` & `typed-command-stream-contracts` | `apply_server_event`, `apply_orch_event`, `apply_response` | Reduce wire data into `AppState` |
| `client-store-reducers` -> `backend-transport-client` | `client` types (`ApiError`, `LinkEvent`) | Consume transport outcomes |
| `client-store-reducers` <-> `feature-sub-states-pure-logic` | `FeatureAction`, `FeatureState`, `logic` | Dispatch feature reducers and projections |
| `client-store-reducers` -> `local-preferences` | `UiPrefs` | Hold and request saving of local preferences |
| `feature-sub-states-pure-logic` -> `wire-dtos-event-schema` & `typed-command-stream-contracts` | wire DTOs, `ApiCommand` | Feature state and commands |
| `feature-sub-states-pure-logic` -> `backend-transport-client` | `ApiError` | Surface request failures |
| `local-preferences` -> `feature-sub-states-pure-logic` | `logic::integrations::shortcuts` | Persist shortcut bindings |
| `backend-transport-client` -> `workspace-persistence/http-rest-ws-transport` | REST, SSE, `/api/ws` | Talk to the backend |
| `backend-transport-client` -> `distributed-sync/hub-identity-cli-backups` | `GET /api/hub` | Probe a hub |
| `backend-transport-client` -> `distributed-sync/hub-spoke-sync-service` | `/api/sync/hub`, `/api/sync/status` | Connect and check hub sync |
| `client-store-reducers` & `feature-sub-states-pure-logic` -> `desktop-ui/core-ui-primitives` | `roger_core` `UiAction` and UI vocabulary | Shared UI actions and enums |
| `feature-sub-states-pure-logic` -> `desktop-ui/reusable-widget-kit-interaction` | `roger_kit` `Terminal`, `EditState`, `slack_mrkdwn` | Terminal emulation, editing and Slack markup |
| `feature-sub-states-pure-logic` -> `desktop-ui/layout-solver` | `roger_layout::Element` | Terminal state layout element |

## Condensed Events

Events live with the sub-domain that owns them. Produced events flow Client -> Backend & Host; consumed events flow Backend & Host -> Client Store.

- [Wire DTOs & Event Schema](wire-dtos-event-schema/domain.md#events)
- [Typed Command & Stream Contracts](typed-command-stream-contracts/domain.md#events)
- [Backend Transport Client](backend-transport-client/domain.md#events)
- [Client Store & Reducers](client-store-reducers/domain.md#events)
- [Feature Sub-States & Pure Logic](feature-sub-states-pure-logic/domain.md#events)
- [Local Preferences](local-preferences/domain.md#events)
