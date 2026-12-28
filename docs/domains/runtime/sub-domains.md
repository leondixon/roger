# Runtime — Sub-Domains & Events

ACP JSON-RPC agent session lifecycle, Claude/Antigravity/custom provider adapters, model & usage catalogs, engine setup/readiness, compute & build-slot throttling, shared backend models, and HTTP/session auth.
Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-runtime/src/` — `lib.rs`, `acp_transport.rs`, `acp_manager.rs`, `oneshot.rs`, `agent_registry.rs`, `agent_updates.rs`, `engine_probe.rs`, `engine_errors.rs`, `build_team.rs`, `provider_limits.rs`, `compute_monitor.rs`, `build_slots.rs`, `keep_awake.rs`, `process_tree.rs`
- `crates/roger-runtime/src/providers/` — `mod.rs`, `cli.rs`, `antigravity.rs`, `claude.rs`, `models.rs`, `usage.rs`
- `crates/roger-backend-models/src/` — `lib.rs`, `events.rs`, `llm.rs`, `models.rs`, `sandbox_env.rs`, `ticket_prefix.rs`, `worker_types.rs`
- `crates/roger-backend/src/auth.rs` — Axum auth & CORS middleware, `AuthContext`, least-privileged `clks_*` route allowlist, `PreviewSigner` HMAC-SHA256 tokens, bind guard
- `crates/roger-backend/src/setup.rs` — required/optional tool & engine readiness checks, auto-installers (`brew`/scripts), interactive sign-in launcher
- **Primary State / Persistence:** `agents.json` (`AgentRegistry`), `acp_sessions` SQLite table, `settings` (`provider_limits`, `claude_acp_usage`), build-slot lock dir (`build_slots`), in-memory `SessionTokenStore` & live `AcpSessionManager` pools.

## Sub-Domains

| Sub-Domain | Owning Paths | Responsibility | Core Types / State Machines |
|---|---|---|---|
| **ACP Transport & Session Manager** | `roger-runtime/src/{acp_transport,acp_manager}.rs` | Line-delimited JSON-RPC 2.0 over child stdio, `initialize` capability negotiation, session reopen chain (`fork->resume->load->new`), MCP server injection, credential stripping, per-chat live session pool, permission gates (300s timeout), `clks_*` session tokens, git diff publishing | `AcpTransport`, `AcpSessionManager`, `AcpTurnRequest`, `AcpStreamEvent`, `SessionTokenStore`, `SessionTokenInfo`, `ChatMcpProfile`, `McpServerProvider`, `AcpMcpCapabilities`, `AcpSessionCapabilities`, `AcpSessionOpenMode`, `McpSignInRequest`, `DetachedSessions` |
| **Provider Adapters & Model Catalog** | `roger-runtime/src/providers/{mod,cli,antigravity,claude,models,usage}.rs`, `oneshot.rs` | Provider CLI binary resolution (`claude`, `agy`), warm Antigravity ACP pool, Claude CLI `stream-json` runner & resume, dynamic ACP model catalog parsing, quota/usage polling & window pruning, one-shot non-chat LLM turns | `AcpSessionKey`, `AcpSessionRequest`, `ClaudeSessionRequest`, `ScopeContextUsage`, `ReceiverStream<T>` |
| **Agent Registry, Updates & Readiness** | `roger-runtime/src/{agent_registry,agent_updates,engine_probe,engine_errors}.rs`, `roger-backend/src/setup.rs` | Persistent `agents.json` definitions & executable resolution, CLI version checks & in-place updates, real ACP session readiness probes, actionable error mapping, onboarding tool/engine status, installers & sign-in flows | `AgentRegistry`, `AgentUpdateService`, `AgentUpdateInfo`, `ProbedSession`, `ReadyEngine`, `ProbeError`, `EngineProblem`, `SetupStatus`, `SetupEngine`, `EngineState`, `SetupTool`, `SetupGroup`, `InstallAction` |
| **Routing Teams & Provider Limits** | `roger-runtime/src/{build_team,provider_limits}.rs` | Model-to-agent routing (`BuildTeam`, `ClaudeBuilder`), provider rate-limit/quota detection (`Anthropic`/`Antigravity`), cooldown/reset window persistence in `settings`, Claude quota update parsing | `BuildTeam`, `ClaudeBuilder`, `LimitProvider`, `LimitWindow`, `ExceededWindow`, `LimitObservation`, `ClaudeUsageUpdate` |
| **Resource Control** | `roger-runtime/src/{compute_monitor,build_slots,keep_awake,process_tree}.rs` | CPU/RAM/GPU/thermal sampling, auto-pause triggers & hardware profiling, file-locked build-slot `PATH` shims (`cargo`/`rustc`/etc.) with throttled cap, macOS `caffeinate` sleep prevention while busy, orphan child process-tree snapshotting & cleanup | `ComputeMonitor`, `RawComputeSample`, `GpuSample`, `WorkerLoadSnapshot`, `AutoPauseTrigger`, `LocalHardwareProfile`, `ProcessSnapshot` |
| **Shared Backend Models** | `roger-backend-models/src/{events,llm,models,sandbox_env,ticket_prefix,worker_types}.rs` | Core backend DTOs shared across workspace crates (`AppSettings`, `Chat`, `Project`, `AgentConfig`, `ChangeGuideResponse`, `ProjectRepoIndex`, `ProviderLimitsStatus`, `WorkerNodeRecord`), `CoreEvent`/`CoreEventPublisher` bridge, prompt/history helpers, ticket prefix validation, sandbox env override | `CoreEvent`, `CoreEventPublisher`, `CoreEventHub`, `AcpHistoryTurn`, `AppSettings`, `Chat`, `ChatMessage`, `PermissionRequestEvent`, `ProviderLimitsStatus`, `WorkerNodeRecord`, `WorkerNodeStatus` |
| **Auth & Preview Signing** | `roger-backend/src/auth.rs` | Axum auth & CORS wrapping (`wrap_router`), `ROGER_AUTH_TOKEN` constant-time checks, `clks_*` agent-session route allowlist (blocks mutating UI/admin routes), single-artifact `?pt=` HMAC-SHA256 preview tokens, non-loopback bind guard | `AuthContext` (`UiClient \| AgentSession`), `PreviewSigner`, `validate_bind_auth`, `wrap_router` |

## Sub-Domain Wiring

```text
  HTTP / Coordination / Worker ──► auth::wrap_router (AuthContext + PreviewSigner)
         │                                     │ lookup clks_*
         ▼                                     ▼
  AcpSessionManager ──► SessionTokenStore  ·  McpServerProvider (mcp/registry -> MCP config)
    ├──► AcpTransport (stdio JSON-RPC 2.0) ──► claude / agy / custom ACP child processes
    ├──► providers/{claude (stream-json), antigravity (warm pool), models, usage} + oneshot
    ├──► provider_limits (settings + limits_changed Notify) · process_tree (cleanup)
    └──► CoreEventPublisher ──► CoreEvent ──► EventHub::publish_core ──► ServerEvent (/api/ws)

  ComputeMonitor (changed_notify) ──► build_slots (throttled PATH shims) · server.rs (3s WS)
  setup.rs ──► engine_probe + AgentRegistry + providers::cli (EngineState readiness & sign-in)
```

- **ACP Session Open & Security Contract:** `AcpTransport` strips `STRIPPED_CREDENTIAL_ENV_VARS` (`ROGER_AUTH_TOKEN`, `LINEAR_API_KEY`, `SLACK_*`, `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`), injects `CLAUDE_MCP_WAIT_ENV` (`MCP_TOOL_TIMEOUT=2147483647`, `CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT=0`), runs `initialize` (`HANDSHAKE_TIMEOUT_SECS=30`), opens via `session/fork -> session/resume -> session/load -> session/new`, and mints a scoped `clks_*` token via `SessionTokenStore`.
- **Auth Enforcement (`auth.rs`):** Evaluates `clks_*` agent tokens *before* `ROGER_AUTH_TOKEN` even when auth is unset, restricting `AgentSession` to `/mcp/*`, `/api/integrations/{linear,slack,browser}/*` (except `/browser/install`), and read-only GETs (`/api/health`, `/api/orchestrator`, `/api/attachments/*`, `/api/agents`, `/api/integrations/models`, `/api/skills`, `/api/projects[/{id}]`, `/api/chats/{id}/messages`, `/api/streams`). Mockup previews accept `?pt=` signed by `PreviewSigner`. `validate_bind_auth` rejects non-loopback binds without `ROGER_AUTH_TOKEN`.
- **Readiness State Machine (`setup.rs`):** `EngineState`: `Ready | NotInstalled | NeedsSignIn | NeedsRuntime | Error`; `engine_probe::check_engine` opens a real `session/new` to verify auth & runtime; `agent_updates::AgentUpdateService` handles CLI version checks & updates.
- **Resource & Limit Control:** `ComputeMonitor` fires `changed_notify()` on load/throttle transitions -> `build_slots::apply_throttled_limit` updates shim concurrency and `server.rs::spawn_compute_monitor` broadcasts `ComputeStatsUpdated`; `keep_awake::spawn_keep_awake` runs macOS `caffeinate` while busy; `process_tree` reaps orphan descendants after detach/cancel; `AcpSessionManager` records `LimitObservation`s and fires `limits_changed`.
- **Enforced Boundaries (`scripts/lint-boundaries.py`):**
  - `roger-backend-models` -> `roger-protocol` only.
  - `roger-runtime` -> `{roger-protocol, roger-backend-models, roger-workspace, roger-db}` (never `roger-integrations` or `roger-backend`; communicates upward via `CoreEventPublisher` and `McpServerProvider` traits).
  - Backend module `runtime` -> `{models, events, ticket_prefix, db, workspace, llm}`; `auth` adds `runtime`; `setup` has full backend module access.
  - Tracked legacy exceptions (must not grow): `workspace -> runtime` (4), `coordination -> setup` (2).

## Condensed Events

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
| `system:compute_updated` (`ComputeStatsUpdated`) | `ServerEvent` (`EventHub` -> `/api/ws`, 3s / `changed_notify`) | `ComputeMonitor` via `server.rs::spawn_compute_monitor` -> `roger-state`, `plan_explainer.rs` | `ComputeSnapshot` (CPU/RAM/GPU/thermal/slots/throttle state) |
| `provider_limits:updated` (`ProviderLimitsUpdated`) | `ServerEvent` (`EventHub` -> `/api/ws`) | `provider_limits` + `limits_changed` via `orchestrator/fallback.rs` -> `roger-state` | `ProviderLimitsStatus` (per-provider cooldown & reset windows) |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `session/update` (`agent_message_chunk`, `agent_thought_chunk`, `plan`, `plan_update`, `plan_removed`, `available_commands_update`, `notice`, `usage_update`, `tool_call`, `tool_call_update`) | ACP JSON-RPC 2.0 stdio (inbound) | Child agent (`claude`, `agy`, custom ACP) -> `acp_manager.rs`, `providers/antigravity.rs` | Translated to `AcpStreamEvent`, `CoreEvent::SkillsUpdated`, and live tool/usage state |
| `quota/status_update` | ACP JSON-RPC 2.0 stdio (inbound) | `claude` ACP child -> `acp_manager.rs` | Parsed via `providers::usage::parse_claude_acp_quota_pools` -> `CoreEvent::ClaudeUsageUpdated` |
| `session/request_permission` | ACP JSON-RPC 2.0 stdio (inbound) | Child agent -> `acp_manager.rs` | Auto-approved per mode or suspended on `perm_rx` + emits `CoreEvent::PermissionRequested` |
| `elicitation/create`, `elicitation/complete`, `$/cancel_request` | ACP JSON-RPC 2.0 stdio (inbound) | Child agent -> `acp_manager.rs` | MCP OAuth sign-in notices (`McpSignInRequest`) and peer request cancellation |
| `stream_event` (`content_block_start`, `content_block_delta`), `assistant`, `result` | Claude CLI `stream-json` stdout lines | `claude` CLI child -> `providers/claude.rs` | Mapped to text deltas, token counts (`extract_claude_result_input_tokens`), and final result |
| `PermissionDecisionReq` | `oneshot<PermissionDecisionReq>` via `acp_manager.resolve_permission` | `http/ws.rs` (`permission:respond`), `orchestrator` -> `acp_manager.rs` | `{ outcome, option_id }` resolving pending `session/request_permission` |
| Turn cancel signal | `oneshot<()>` (`cancel_rx`) | `http/chats.rs`, `orchestrator/runner.rs`, `worker/server.rs` -> `acp_manager.rs` | Sends `session/cancel`; kills child after `CANCEL_GRACE_SECS` (5s) |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `initialize` | ACP JSON-RPC 2.0 stdio (outbound) | `AcpTransport`, `acp_manager`, `engine_probe`, `providers/{antigravity,models,usage}` -> child stdin | Negotiates `AcpMcpCapabilities` & `AcpSessionCapabilities` (30s timeout) |
| `session/{fork,resume,load,new}` | ACP JSON-RPC 2.0 stdio (outbound) | `AcpTransport` -> child stdin | Reopens persisted session or starts fresh with `McpServerProvider` server list |
| `session/{set_mode,set_model,set_config_option,prompt,cancel}`, `quota/status` | ACP JSON-RPC 2.0 stdio (outbound) | `AcpTransport`, `acp_manager`, `providers/{antigravity,usage}` -> child stdin | Configures mode/model/effort, dispatches turns, cancels runs, polls quota pools |
| `limits_changed` | `Arc<Notify>` (`AcpSessionManager::limits_changed`) | `acp_manager.rs` (limit hit/cleared) -> `orchestrator/fallback.rs` | Wakes `FallbackEngine` for immediate `ProviderLimitsStatus` publish & failover |
| `compute.changed` | `Arc<Notify>` (`ComputeMonitor::changed_notify`) | `ComputeMonitor` -> `server.rs::spawn_compute_monitor` | Wakes WS compute broadcast immediately on auto-pause or throttle change |
| `perm_tx` / `perm_rx` | `oneshot<PermissionDecisionReq>` (`PERMISSION_TIMEOUT_SECS=300`) | `acp_manager::resolve_permission` -> suspended ACP reader loop | Bridges async UI/coordinator permission answer back to JSON-RPC response |
| Raw provider text stream | `mpsc::channel<Result<String, String>>` (`32`/`64`) + `ReceiverStream<T>` | `providers/{antigravity,claude}.rs` -> `acp_manager.rs`, `oneshot.rs` | Chunked text/error stream for Claude CLI and one-shot calls |
