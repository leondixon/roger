# Built-in MCP Servers — Sub-Domain

Part of [MCP & Integrations](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/mcp/server/{mod,orchestrator,integrations}.rs`, `crates/roger-mcp/src/server/protocol.rs`

## Core Types

`OrchestratorRole::{Orchestrator,TaskWorker}`, `ChatMcpProfile::{Normal,Orchestrator,TaskWorker}`, `ToolDef`, `ToolOutput::{Json,Error}`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `OrchEvent::TaskCreated` / `TaskUpdated` / `TaskCompleted` | `OrchestratorCoordinator::publish_event` -> `orch_events` + `/api/ws` | `mcp/server/orchestrator.rs` -> `subthreads`, `plan_explainer`, `wakeups`, `activity_summary`, `roger-state` | `{ task: OrchTask }` or `{ task_id, title, summary, artifacts[] }` |
| `OrchEvent::DecisionRequested` / `DecisionResolved` | `OrchestratorCoordinator::publish_event` -> `orch_events` + `/api/ws` | `mcp/server/orchestrator.rs` -> `subthreads`, `plan_explainer`, `activity_summary`, `roger-state` | `{ decision: OrchDecision, task_title, artifacts[]? }` |
| `OrchEvent::ArtifactPublished` / `ArtifactUpdated` | `OrchestratorCoordinator::publish_event` -> `orch_events` + `/api/ws` | `mcp/server/orchestrator.rs` -> `activity_summary`, `roger-state` | `{ artifact: OrchArtifact, task_title, by_roger }` |
| `ServerEvent::SettingsUpdated` (`settings:updated`) | `EventHub` -> `/api/ws` | `mcp/server/orchestrator.rs` (`models_update`, `models_preset_manage`) -> `roger-state` | Updated `AppSettings` |
| `ServerEvent::SlackThreadUpdated` (`slack_thread:updated`) | `EventHub` -> `/api/ws` | `mcp/server/integrations.rs` (`slack_post` -> `orchestrator/slack_threads::record_sent`) -> `roger-state` | `SlackThread` (tracked channel/DM thread metadata & unread count) |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| Built-in MCP JSON-RPC 2.0 | Stateless Streamable HTTP `POST /mcp/{orchestrator,integrations}` | ACP agent / remote worker tunnel -> `mcp/server/protocol.rs::handle_mcp_http` | `initialize`, `ping`, `tools/list`, `tools/call`, `notifications/*` (single object or batch) |
