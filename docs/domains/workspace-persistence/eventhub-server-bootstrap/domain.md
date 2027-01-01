# EventHub & Server Bootstrap — Sub-Domain

Part of [Workspace & Persistence](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/{main,lib,server,app,ports}.rs`, `crates/roger-coordination/src/{state,events,ports}.rs`

## Core Types

`ServeConfig`, `AppState`, `ActiveStreamEntry`, `EventHub`, `ServerEvent` (27 wire variants), `CoreEventPublisher`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `system:compute_updated` (`ComputeStatsUpdated`) | `EventHub` -> `/api/ws` | `server.rs::spawn_compute_monitor` (3s tick / `changed_notify`) -> `roger-state`, `plan_explainer.rs` | `ComputeSnapshot` (CPU/RAM/pressure, throttled state, active/queued/paused task counts) |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `CoreEvent::*` (8 variants) | `CoreEventPublisher::publish_core` (`events.rs`) | `roger-runtime` (`acp_manager.rs`), `roger-integrations` (`approval_gate.rs`, `external.rs`) -> `EventHub` | Bridges `ChatDiff`, `Permission{Requested,Resolved}`, `Approval{Requested,Resolved}`, `BrowserScreenshot`, `SkillsUpdated`, `ClaudeUsageUpdated` to `ServerEvent` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `EventHub` fan-out | `tokio::sync::broadcast::channel(512)` (`events.rs`) | All backend producers -> `http/ws.rs`, `orchestrator/bus.rs`, `plan_explainer.rs` | Broadcasts all 27 `ServerEvent` variants (`{ "type", "payload" }` JSON on `/api/ws`; a lagged WebSocket is closed, and the approval bridge in `bus.rs` recovers from the pending requests) |
| Compute Monitor Loop | `tokio::spawn` in `server.rs` (3s tick / `ComputeMonitor::changed_notify`) | `server.rs` -> `EventHub`, `ticket_manager`, `linear_blockers` (45s sweep) | Samples `ComputeSnapshot`, auto-pauses/releases queued tasks, runs autopilot tick, sweeps Linear waits |
