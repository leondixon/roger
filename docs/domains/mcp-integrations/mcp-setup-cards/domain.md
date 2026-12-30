# MCP Setup Cards — Sub-Domain

Part of [MCP & Integrations](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/mcp/setup/{mod,routes,tool,flow,background,catalog,guard,command_line,backend}.rs`, `crates/roger-mcp/src/setup/types.rs`

## Core Types

`McpSetups`, `OpenRequest`, `SetupMode::{Add,Edit}`, `SetupStep::{Lookup,Address,Connect,Access,Manage}`, `AuthNeed::{None,SignIn,Key}`, `SetupTest::{Running,Passed,Failed}`, `McpSetup`, `McpSetupUpdate`, `Backend` trait

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `OrchEvent::McpSetupUpdated` (`mcp_setup_updated`) | `OrchestratorCoordinator::publish_event` -> `/api/ws` | `mcp/setup/mod.rs` (`commit`, `close`) -> `roger-state` | `McpSetupUpdate { setup_id, setup: Option<McpSetup> }` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| Setup card & registry REST mutations | HTTP (`mcp/setup/routes.rs`, `http/integrations.rs`) | UI (`UiOnly` for setups) -> `McpSetups`, `McpRegistry`, `McpSignIns` | Card transitions, server CRUD (`workers.on_hub_config_changed`), workspace trust toggles |
