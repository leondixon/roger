# External Integrations — Sub-Domain

Part of [MCP & Integrations](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-integrations/src/{external,slack,path_env}.rs`

## Core Types

`ExternalIntegrations`, `LinearIssue`, `LinearAssignedIssues`, `LinearErrorCode`, `SlackStatus`, `TokenKind::{User,Bot}`, `PreparedSlackPost`, `ApprovedSlackPost`, `SlackReadError`, `BrowserCaptureReq`, `BrowserServiceStatus`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `CoreEvent::BrowserScreenshot` (`browser:screenshot`) | `CoreEventPublisher` -> `EventHub` -> `/api/ws` | `roger-integrations/src/external.rs` -> `roger-state` | `BrowserScreenshot` (`id, chat_id, page_url, title, filename, path, url`) |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| Linear blocker sweep (45s timer) | `server.rs::spawn_compute_monitor` -> `orchestrator/linear_blockers::sweep_linear_waits` | Compute monitor loop -> `ExternalIntegrations::get_linear_issues_by_identifier` | Polls open Linear issue states to release `orch_task_waits` blockers |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| Pull TTL Caches | In-memory caches (`external.rs`, `slack.rs`, `registry.rs`) | On-demand callers -> `ExternalIntegrations` / `McpRegistry` | Linear assigned/open (60s), Browser Playwright availability (60s), Slack conversations/failures (60s) & auth/users/groups (1h), workspace `.mcp.json` (30s) |
