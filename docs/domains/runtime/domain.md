# Runtime — Domain

ACP JSON-RPC agent session lifecycle, Claude/Antigravity/custom provider adapters, model & usage catalogs, engine setup/readiness, compute & build-slot throttling, shared backend models, and HTTP/session auth.
Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-runtime/src/` — `lib.rs`, `acp_transport.rs`, `acp_manager.rs`, `oneshot.rs`, `agent_registry.rs`, `agent_updates.rs`, `engine_probe.rs`, `engine_errors.rs`, `build_team.rs`, `provider_limits.rs`, `compute_monitor.rs`, `build_slots.rs`, `keep_awake.rs`, `process_tree.rs`
- `crates/roger-runtime/src/providers/` — `mod.rs`, `cli.rs`, `antigravity.rs`, `claude.rs`, `models.rs`, `usage.rs`
- `crates/roger-backend-models/src/` — `lib.rs`, `events.rs`, `llm.rs`, `models.rs`, `sandbox_env.rs`, `ticket_prefix.rs`, `worker_types.rs`
- `crates/roger-backend/src/auth/` — `mod.rs` Axum auth & CORS middleware, `devices.rs` pairing codes + per-device cookie policy (Origin check, route deny-list, redaction), `AuthContext`, least-privileged `clks_*` route allowlist, `PreviewSigner` HMAC-SHA256 tokens, bind guard
- `crates/roger-backend/src/setup.rs` — required/optional tool & engine readiness checks, auto-installers (`brew`/scripts), interactive sign-in launcher
- **Primary State / Persistence:** `agents.json` (`AgentRegistry`), `acp_sessions` SQLite table, `settings` (`provider_limits`, `claude_acp_usage`), build-slot lock dir (`build_slots`), in-memory `SessionTokenStore` & live `AcpSessionManager` pools.

## Sub-Domains

| Sub-Domain | Responsibility |
|---|---|
| [**ACP Transport & Session Manager**](acp-transport-session-manager/domain.md) | Line-delimited JSON-RPC 2.0 over child stdio, `initialize` capability negotiation, session reopen chain (`fork->resume->load->new`), MCP server injection, credential stripping, per-chat live session pool, permission gates (300s timeout), `clks_*` session tokens, git diff publishing |
| [**Provider Adapters & Model Catalog**](provider-adapters-model-catalog/domain.md) | Provider CLI binary resolution (`claude`, `agy`), warm Antigravity ACP pool, Claude CLI `stream-json` runner & resume, dynamic ACP model catalog parsing, quota/usage polling & window pruning, one-shot non-chat LLM turns |
| [**Agent Registry, Updates & Readiness**](agent-registry-updates-readiness/domain.md) | Persistent `agents.json` definitions & executable resolution, CLI version checks & in-place updates, real ACP session readiness probes, actionable error mapping, onboarding tool/engine status, installers & sign-in flows |
| [**Routing Teams & Provider Limits**](routing-teams-provider-limits/domain.md) | Model-to-agent routing (`BuildTeam`, `ClaudeBuilder`), provider rate-limit/quota detection (`Anthropic`/`Antigravity`), cooldown/reset window persistence in `settings`, Claude quota update parsing |
| [**Resource Control**](resource-control/domain.md) | CPU/RAM/GPU/thermal sampling, auto-pause triggers & hardware profiling, file-locked build-slot `PATH` shims (`cargo`/`rustc`/etc.) with throttled cap, macOS `caffeinate` sleep prevention while busy, orphan child process-tree snapshotting & cleanup |
| [**Shared Backend Models**](shared-backend-models/domain.md) | Core backend DTOs shared across workspace crates (`AppSettings`, `Chat`, `Project`, `AgentConfig`, `ChangeGuideResponse`, `ProjectRepoIndex`, `ProviderLimitsStatus`, `WorkerNodeRecord`), `CoreEvent`/`CoreEventPublisher` bridge, prompt/history helpers, ticket prefix validation, sandbox env override |
| [**Auth & Preview Signing**](auth-preview-signing/domain.md) | Axum auth & CORS wrapping (`wrap_router`), `ROGER_AUTH_TOKEN` constant-time checks, `clks_*` agent-session route allowlist (blocks mutating UI/admin routes), single-artifact `?pt=` HMAC-SHA256 preview tokens, non-loopback bind guard |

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
- **Auth Enforcement (`auth.rs`):** Evaluates `clks_*` agent tokens *before* `ROGER_AUTH_TOKEN` even when auth is unset, restricting `AgentSession` to `/mcp/*`, `/api/integrations/{linear,slack,browser}/*` (except `/browser/install`), and read-only GETs (`/api/health`, `/api/orchestrator`, `/api/attachments/*`, `/api/agents`, `/api/integrations/models`, `/api/skills`, `/api/projects[/{id}]`, `/api/chats/{id}/messages`, `/api/streams`). Mockup previews accept `?pt=` signed by `PreviewSigner`. When neither a bearer nor `?token=` matches, the `roger_device` cookie (SHA-256 looked up in the `devices` table, never Tailscale headers, never when the master token is empty) yields `AuthContext::Device`: non-GET/HEAD requests and `/api/ws` upgrades need an allowed `Origin`, and `/mcp/*`, `/api/mcp*`, `/api/vault/*`, project secrets, `/api/workers*`, `/api/sync/*`, `/api/dev/*`, `/api/devices*` (except `GET /me`), non-GET `/api/hub`, `/api/integrations/{test,browser/install}` and terminal `handover-env` return 403; settings secrets are redacted and cannot be written. A bearer starting `rgd_` that matches an active `member` row yields `AuthContext::UiClient` plus a `MemberDevice { id, machine }` extension; members get 403 on `/api/sync/hub*` and `/api/hub/transfer*`, and sync's `welcome()` refuses a member whose `caller.machine` differs from its row. `validate_bind_auth` rejects non-loopback binds without `ROGER_AUTH_TOKEN`.
- **Readiness State Machine (`setup.rs`):** `EngineState`: `Ready | NotInstalled | NeedsSignIn | NeedsRuntime | Error`; `engine_probe::check_engine` opens a real `session/new` to verify auth & runtime; `agent_updates::AgentUpdateService` handles CLI version checks & updates.
- **Resource & Limit Control:** `ComputeMonitor` fires `changed_notify()` on load/throttle transitions -> `build_slots::apply_throttled_limit` updates shim concurrency and `server.rs::spawn_compute_monitor` broadcasts `ComputeStatsUpdated`; `keep_awake::spawn_keep_awake` runs macOS `caffeinate` while busy; `process_tree` reaps orphan descendants after detach/cancel; `AcpSessionManager` records `LimitObservation`s and fires `limits_changed`.
- **Enforced Boundaries (`scripts/lint-boundaries.py`):**
  - `roger-backend-models` -> `roger-protocol` only.
  - `roger-runtime` -> `{roger-protocol, roger-backend-models, roger-workspace, roger-db}` (never `roger-integrations` or `roger-backend`; communicates upward via `CoreEventPublisher` and `McpServerProvider` traits).
  - Backend module `runtime` -> `{models, events, ticket_prefix, db, workspace, llm}`; `auth` adds `runtime`; `setup` has full backend module access.
  - Tracked legacy exceptions (must not grow): `workspace -> runtime` (4), `coordination -> setup` (2).

### Links

| From -> To | Seam / Contract | Purpose |
|---|---|---|
| `acp-transport-session-manager` <-> `provider-adapters-model-catalog` | `providers` runners; `strip_integration_credentials` | Turns run through provider adapters; adapters launch CLIs with integration credentials stripped |
| `acp-transport-session-manager` <-> `agent-registry-updates-readiness` | `AgentRegistry`, `engine_errors`, `AcpTransport` | Sessions resolve agent definitions and map failures; readiness probes open a real ACP session |
| `agent-registry-updates-readiness` <-> `provider-adapters-model-catalog` | `providers::cli`, `probe_session`, `default_agents` | CLI resolution for agent definitions; Antigravity adapter probes sessions |
| `acp-transport-session-manager` -> `routing-teams-provider-limits` | `ClaudeBuilder`, `LimitObservation` | Apply build-team routing and record provider limits |
| `provider-adapters-model-catalog` <-> `routing-teams-provider-limits` | `lead_model`, `split_claude_model_and_effort`, `provider_limits` | Model selection and limit detection |
| `acp-transport-session-manager` -> `resource-control` | `ProcessSnapshot` (`process_tree`) | Reap orphan agent processes |
| `agent-registry-updates-readiness` -> `resource-control` | `build_slots` `PATH` shims | Agent CLIs run under the build-slot cap |
| `auth-preview-signing` -> `acp-transport-session-manager` | `SessionTokenStore`, `SessionTokenInfo` | Resolve `clks_*` agent tokens |
| `acp-transport-session-manager` & `provider-adapters-model-catalog` & `agent-registry-updates-readiness` & `routing-teams-provider-limits` & `resource-control` -> `shared-backend-models` | `AppSettings`, `AgentConfig`, `CoreEventPublisher` | Shared DTOs, events and prompt helpers |
| `acp-transport-session-manager` & `routing-teams-provider-limits` -> `workspace-persistence/sqlite-persistence-migrations` | `Database`, `PersistedAcpSession` | Persist ACP sessions and limit state |
| `acp-transport-session-manager` -> `workspace-persistence/git-worktrees-merge-diffs` | `git_diff`, `skills` | Publish chat diffs and slash commands |
| `acp-transport-session-manager` -> `workspace-persistence/eventhub-server-bootstrap` | `CoreEventPublisher` -> `EventHub` | Publish runtime events to `/api/ws` |
| `mcp-integrations/external-mcp-registry-secret-relay` -> `acp-transport-session-manager` | `McpServerProvider` | Supply MCP server config on session open |
| `resource-control` -> `client-protocol/wire-dtos-event-schema` | `WorkerLoad`, `LoadStage`, `LoadCaps` | Report machine load in wire types |
| `shared-backend-models` -> `client-protocol/wire-dtos-event-schema` | `roger_protocol` re-exports | Backend models build on the wire DTOs |

## Condensed Events

Events live with the sub-domain that owns them.

- [ACP Transport & Session Manager](acp-transport-session-manager/domain.md#events)
- [Provider Adapters & Model Catalog](provider-adapters-model-catalog/domain.md#events)
- [Agent Registry, Updates & Readiness](agent-registry-updates-readiness/domain.md#events)
- [Routing Teams & Provider Limits](routing-teams-provider-limits/domain.md#events)
- [Resource Control](resource-control/domain.md#events)
- [Shared Backend Models](shared-backend-models/domain.md#events)
- [Auth & Preview Signing](auth-preview-signing/domain.md#events)
