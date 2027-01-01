# ACP Transport & Session Manager — Sub-Domain

Part of [Runtime](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`roger-runtime/src/{acp_transport,acp_manager}.rs`

## Core Types

`AcpTransport`, `AcpSessionManager`, `TurnSilenceLimits`, `AcpTurnRequest`, `AcpStreamEvent`, `SessionTokenStore`, `SessionTokenInfo`, `ChatMcpProfile`, `McpServerProvider`, `AcpMcpCapabilities`, `AcpSessionCapabilities`, `AcpSessionOpenMode`, `McpSignInRequest`, `DetachedSessions`

## Lost Connection

When a turn ends because the agent could not reach its API (`engine_errors::is_connection_lost`), `run_turn` waits 2s, 15s, 30s, 60s, 120s, then 300s, and each time asks the same live session to continue. A tool call resets the count. Stopping the turn ends the wait. After the last try the turn fails with the agent's error. The `claude_cli` transport has no such retry.

## Silent Turns

`run_turn` restarts its silence timer on every line from the agent, with a limit based on the latest state: 10 minutes while compacting (`_meta.claudeCode.toolName == "compact"`), no limit while any other tool call is open, 15 minutes while waiting for the model, and `CANCEL_GRACE_SECS` (5s) while cancelling. Any later message, thought, or other tool call ends the compaction state even if the adapter left the compaction call open. Reaching the limit marks open tool calls `failed`, stops the agent and its background child processes, preserves the persisted session id for the next message, and fails the turn.

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `CoreEvent::ChatDiff` -> `chat:diff` | `CoreEventPublisher` -> `EventHub` (`/api/ws`) | `acp_manager.rs` (after write tool / turn end) -> `roger-state` | `{ chat_id, diff: GitDiffResponse }` |
| `CoreEvent::PermissionRequested` -> `permission:requested` | `CoreEventPublisher` -> `EventHub` (`/api/ws`) | `acp_manager.rs` (`session/request_permission`) -> `roger-state`, `orchestrator/bus.rs`, `worker/server.rs` | `PermissionRequestEvent` (`id, chat_id, agent_id, tool_call_id, title, kind, options[]`) |
| `CoreEvent::PermissionResolved` -> `permission:resolved` | `CoreEventPublisher` -> `EventHub` (`/api/ws`) | `acp_manager.rs` (decision/timeout/cancel) -> `roger-state`, `orchestrator/bus.rs` | `{ id, chat_id, outcome, option_id }` |
| `CoreEvent::SkillsUpdated` -> `skills:updated` | `CoreEventPublisher` -> `EventHub` (`/api/ws`) | `acp_manager.rs` (`available_commands_update`) -> `roger-state` | `{ agent_id, workspace_dir, skills: Vec<SkillInfo> }` |
| `CoreEvent::ClaudeUsageUpdated` -> `usage:claude_updated` | `CoreEventPublisher` -> `EventHub` (`/api/ws`) | `acp_manager.rs` (`quota/status` / `quota/status_update`) -> `roger-state` | `AntigravityUsageResponse` (Claude quota windows) |
| `AcpStreamEvent::Delta`, `AcpStreamEvent::Thought` | `mpsc::Sender<AcpStreamEvent>` | `acp_manager.rs::stream_turn` -> `http/chats.rs`, `orchestrator/runner.rs`, side-chats, `worker/server.rs` | Incremental assistant text / reasoning chunk (`String`) |
| `AcpStreamEvent::ToolCall`, `Plan`, `Usage`, `Error` | `mpsc::Sender<AcpStreamEvent>` | `acp_manager.rs::stream_turn` -> `http/chats.rs`, `orchestrator/runner.rs`, side-chats, `worker/server.rs` | `ToolCallRecord`, `Vec<PlanEntry>`, `ContextWindowUsage`, error string |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `session/update` (`agent_message_chunk`, `agent_thought_chunk`, `plan`, `plan_update`, `plan_removed`, `available_commands_update`, `notice`, `usage_update`, `tool_call`, `tool_call_update`) | ACP JSON-RPC 2.0 stdio (inbound) | Child agent (`claude`, `agy`, custom ACP) -> `acp_manager.rs`, `providers/antigravity.rs` | Translated to `AcpStreamEvent`, `CoreEvent::SkillsUpdated`, and live tool/usage state |
| `quota/status_update` | ACP JSON-RPC 2.0 stdio (inbound) | `claude` ACP child -> `acp_manager.rs` | Parsed via `providers::usage::parse_claude_acp_quota_pools` -> `CoreEvent::ClaudeUsageUpdated` |
| `session/request_permission` | ACP JSON-RPC 2.0 stdio (inbound) | Child agent -> `acp_manager.rs` | Auto-approved per mode or suspended on `perm_rx` + emits `CoreEvent::PermissionRequested` |
| `elicitation/create`, `elicitation/complete`, `$/cancel_request` | ACP JSON-RPC 2.0 stdio (inbound) | Child agent -> `acp_manager.rs` | MCP OAuth sign-in notices (`McpSignInRequest`) and peer request cancellation |
| `PermissionDecisionReq` | `oneshot<PermissionDecisionReq>` via `acp_manager.resolve_permission` | `http/ws.rs` (`permission:respond`), `orchestrator` -> `acp_manager.rs` | `{ outcome, option_id }` resolving pending `session/request_permission` |
| Turn cancel signal | `oneshot<()>` (`cancel_rx`) | `http/chats.rs`, `orchestrator/runner.rs`, `worker/server.rs` -> `acp_manager.rs` | Sends `session/cancel`; kills child after `CANCEL_GRACE_SECS` (5s) |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `initialize` | ACP JSON-RPC 2.0 stdio (outbound) | `AcpTransport`, `acp_manager`, `engine_probe`, `providers/{antigravity,models,usage}` -> child stdin | Negotiates `AcpMcpCapabilities` & `AcpSessionCapabilities` (30s timeout) |
| `session/{fork,resume,load,new}` | ACP JSON-RPC 2.0 stdio (outbound) | `AcpTransport` -> child stdin | Reopens persisted session or starts fresh with `McpServerProvider` server list |
| `session/{set_mode,set_model,set_config_option,prompt,cancel}`, `quota/status` | ACP JSON-RPC 2.0 stdio (outbound) | `AcpTransport`, `acp_manager`, `providers/{antigravity,usage}` -> child stdin | Configures mode/model/effort, dispatches turns, cancels runs, polls quota pools |
| `limits_changed` | `Arc<Notify>` (`AcpSessionManager::limits_changed`) | `acp_manager.rs` (limit hit/cleared) -> `orchestrator/fallback.rs` | Wakes `FallbackEngine` for immediate `ProviderLimitsStatus` publish & failover |
| `perm_tx` / `perm_rx` | `oneshot<PermissionDecisionReq>` (`PERMISSION_TIMEOUT_SECS=300`) | `acp_manager::resolve_permission` -> suspended ACP reader loop | Bridges async UI/coordinator permission answer back to JSON-RPC response |
