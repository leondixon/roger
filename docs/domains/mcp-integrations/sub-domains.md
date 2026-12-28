# MCP & Integrations — Sub-Domains & Events

Built-in stateless MCP HTTP servers, external MCP registry with AES-256-GCM Keychain secret relay and OAuth 2.1 PKCE, guided MCP setup cards, human-in-the-loop `ApprovalGate`, and Linear/Slack/Browser Capture clients.

Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-backend/src/mcp/` — `mod.rs`, `registry.rs`, `secrets.rs`, `oauth.rs`, `relay.rs`, `client.rs`, `sign_in.rs`
- `crates/roger-backend/src/mcp/server/` — `mod.rs`, `protocol.rs`, `orchestrator.rs`, `integrations.rs`
- `crates/roger-backend/src/mcp/setup/` — `mod.rs`, `routes.rs`, `tool.rs`, `flow.rs`, `background.rs`, `catalog.rs`, `guard.rs`, `command_line.rs`, `backend.rs`, `types.rs`
- `crates/roger-integrations/src/` — `lib.rs`, `approval_gate.rs`, `external.rs`, `slack.rs`, `path_env.rs` *(re-exported as `crate::integrations` in `roger-backend`; REST routes mounted by `crates/roger-backend/src/http/integrations.rs`)*
- **Persisted state**: `<data_dir>/{mcp_servers.json, mcp_secrets.json (0o600), mcp_setups.json (0o600), trusted_workspaces.json}`, macOS Keychain (`service = "Roger MCP secrets"`, `account = <canonical data_dir>`), SQLite `approval_requests` & `screenshots` tables

## Sub-Domains

| Sub-Domain | Owning Paths | Responsibility | Core Types / State Machines |
|---|---|---|---|
| **Built-in MCP Servers** | `crates/roger-backend/src/mcp/server/{mod,protocol,orchestrator,integrations}.rs` | Stateless Streamable HTTP JSON-RPC 2.0 (`POST` only; `GET`/`DELETE` -> `405 Allow: POST`) on `/mcp/orchestrator` (`?role=orchestrator` 23 tools, `?role=task-worker` 12 tools) and `/mcp/integrations` (8 tools); protocol negotiation `2025-11-25`..`2024-11-05` (default `2025-03-26`); enforces role auth and away-Mac forwarding via `sync::away_tool` | `OrchestratorRole::{Orchestrator,TaskWorker}`, `ChatMcpProfile::{Normal,Orchestrator,TaskWorker}`, `ToolDef`, `ToolOutput::{Json,Error}` |
| **External MCP Registry & Secret Relay** | `crates/roger-backend/src/mcp/{registry,secrets,oauth,relay,client,sign_in}.rs` | Persists external servers & workspace `.mcp.json` trust (30s/256-entry cache); implements `McpServerProvider` for ACP injection; seals secrets in AES-256-GCM (`ring::aead`, AAD = secret name) with Keychain master key; runs OAuth 2.1 PKCE (`S256`) + RFC 9728/DCR (`/oauth/mcp/callback`, 10m pending TTL, 60s refresh window); relays `/mcp/external/{id}` injecting credentials; probes stdio/HTTP tools (`client.rs`, 90s/30s timeouts) and workspace Claude OAuth elicitations (`sign_in.rs`, 11m probe TTL) | `McpRegistry`, `McpServerConfig`, `WorkspaceTrust`, `RelayRefusal`, `SecretStore`, `McpOAuth`, `GrantSlot::{Draft,Server}`, `GrantStatus::{None,Waiting,SignedIn,Failed}`, `ConnectErrorKind`, `McpSignIns`, `McpSignInStatus::{NeedsSignIn,SigningIn,SignedIn,Expired}` |
| **MCP Setup Cards** | `crates/roger-backend/src/mcp/setup/{mod,routes,tool,flow,background,catalog,guard,command_line,backend,types}.rs` | Guided add/edit/remove setup cards (no secrets ever persisted or broadcast on cards); searches local Claude/Antigravity configs + `registry.modelcontextprotocol.io`; validates HTTPS/shell-free commands and rejects key-like strings (`guard`, `command_line`); enforces `UiOnly` on `/api/mcp/setups*` and verbatim user-message address check on `mcp_setup_open`; promotes draft OAuth grants and auto-opens re-auth cards on server grant expiry | `McpSetups`, `OpenRequest`, `SetupMode::{Add,Edit}`, `SetupStep::{Lookup,Address,Connect,Access,Manage}`, `AuthNeed::{None,SignIn,Key}`, `SetupTest::{Running,Passed,Failed}`, `McpSetup`, `McpSetupUpdate`, `Backend` trait |
| **Approval Gate** | `crates/roger-integrations/src/approval_gate.rs` | Pauses mutating external actions (`linear.comment`, `linear.update`, `slack.post`) and `slack.dm_access` for human approve (with optional payload edit) or reject; unbounded wait via `oneshot`; sync `CancelOnDrop` rejects dropped/aborted callers; Turbo refusal hook short-circuits unattended threads | `ApprovalGate`, `ApprovalOutcome::{Approved { edited, payload }, Rejected { reason }}`, `CancelOnDrop`, `RefusalCheck` (`orchestrator::turbo::refuses_outside_actions`) |
| **External Integrations** | `crates/roger-integrations/src/{external,slack,path_env}.rs` | **Linear GraphQL**: issue/workspace queries, 60s open/assigned cache (max 50×40 pages), mutations, identifier batch lookup; **Slack Web API**: user-over-bot token precedence, `SlackCache` (1h auth/users/groups, 60s conversations/failures), per-chat DM approval gate (`dm_locks`), `<@ID>` <-> `@Name` mention rewriting; **Browser Capture**: Playwright/Chromium lookup (`path_env`, 60s cache) & PNG capture/ingest to `screenshots` table | `ExternalIntegrations`, `LinearIssue`, `LinearAssignedIssues`, `LinearErrorCode`, `SlackStatus`, `TokenKind::{User,Bot}`, `PreparedSlackPost`, `ApprovedSlackPost`, `SlackReadError`, `BrowserCaptureReq`, `BrowserServiceStatus` |

## Sub-Domain Wiring

```text
ACP Child (Bearer clks_*) ─┬─► /mcp/orchestrator?role=... ──► coordination::orchestrator (or sync::away_tool)
                           ├─► /mcp/integrations ──► ApprovalGate (Turbo check + oneshot) ──► ExternalIntegrations
                           └─► /mcp/external/{id} ──► McpRegistry + SecretStore / McpOAuth ──► Upstream HTTPS MCP

Browser (/oauth/mcp/callback) ──► McpOAuth::finish ──► GrantEvent (broadcast 64) ──► McpSetups::on_grant
UI (/api/mcp/setups*, UiOnly) ──► McpSetups (Lookup->Address->Connect->Access|Manage) ──► OrchEvent::McpSetupUpdated
UI (/api/ws approval:respond | POST /api/approvals/{id}/respond) ──► ApprovalGate::resolve ──► CoreEvent::ApprovalResolved
```

- **Built-in MCP tool surfaces**:
  - `roger-orchestrator` (`?role=orchestrator`, requires `is_orchestrator_session`, 23 tools): `mcp_setup_open`, `projects_list`, `models_{get,update,preset_manage}`, `task_{spawn,spawn_subthreads,group,promote_worktree,list,get,send,decide,publish_decision,publish_artifact,diff,read_file,stop,cancel,block,unblock}`, `status_get`, `worker_pair_open`.
  - `roger-task-worker` (`?role=task-worker`, requires `otask_*` or orchestrator session, 12 tools): `task_{run_writers,spawn_subthreads,get_subthread,get_source,send_subthread,request_decision,publish_artifact,complete,loop_retry,block}`, `status_get`, `worker_pair_open`.
  - `roger-integrations` (`/mcp/integrations`, 8 tools): `linear_{list,get,comment,update}`, `slack_{channels,history,post}`, `browser_capture`.
- **ACP injection & relay isolation**: `McpRegistry` implements `roger_runtime::acp_transport::McpServerProvider` and appends `mcp::server::acp_entries_for_chat`. Agents only receive local `Bearer clks_*` URLs; `/mcp/external/{id}` (`POST`/`GET`/`DELETE`, 25 MB cap, `AgentSession` only) enforces `relay_target` access rules, blocks repo-scoped servers from orchestrator chat, requires `is_secure_url` (HTTPS/loopback) for secrets/OAuth, retries `401` once with forced OAuth refresh, and converts auth failures to JSON-RPC `-32001` (`SIGN_IN_NEEDED_CODE`) + `report_sign_in_needed` so agents never initiate their own OAuth flow.
- **HTTP route surfaces**:
  - Setup cards (`mcp/setup/routes.rs`, `UiOnly`, 64 KB body cap): `GET/POST /api/mcp/setups`, `POST /api/mcp/setups/{id}/{select,custom,approve,connect/oauth,connect/values,test,finish,back,access,sign-out,remove,dismiss}`.
  - Registry, trust, approvals & integrations (`http/integrations.rs`): `/api/mcp`, `/api/mcp/{id,import,discover}`, `/api/mcp/sign-in{,/check,/start,/skip}`, `/api/workspace-trust{,/check}`, `/api/approvals{,/{id}/respond}`, `/api/integrations/{external/status,linear/*,slack/*,browser/{capture,install}}`.
- **Setup card state machine & guards**: `Add` flows `Lookup -> Address -> Connect -> Access` (saves server + promotes `GrantSlot::Draft` -> `GrantSlot::Server`, then closes); `Edit` opens on `Manage` and transitions to `Address`/`Connect` on target edit or `sign_in_expired`. `Card::generation` discards stale background lookups/probes; `McpSetups::start` subscribes to `McpOAuth` and recovers open cards on restart (wiping in-memory draft keys/grants). `guard.rs` & `command_line.rs` reject key-like tokens, control/bidi chars, non-HTTPS remote URLs, and shell metacharacters, and `background.rs::scrub` redacts echoed secrets.
- **Approval Gate & Slack DM gate**: `ApprovalGate::request_approval` checks `refuses_outside_actions` (Turbo auto-refusal), persists `approval_requests` (`pending`), emits `CoreEvent::ApprovalRequested`, and awaits a `oneshot`. `slack.rs` serializes per-chat `slack.dm_access` prompts under `dm_locks` and caches approvals in SQLite (`has_approved_approval`). After `slack_post` succeeds, `mcp/server/integrations.rs` invokes `orchestrator::slack_threads::record_sent`.
- **Enforced boundaries (`scripts/lint-boundaries.py`)**:
  - Crate layer: `roger-integrations` -> `{roger-protocol, roger-backend-models, roger-workspace, roger-db}` only (no `roger-runtime`, `roger-sync`, or `roger-backend`; publishes via `CoreEventPublisher`).
  - Backend module layer: `integrations` -> `{models, events, ticket_prefix, db, workspace, llm, runtime, auth}`; `mcp` adds `integrations`. Tracked legacy exceptions (`KNOWN_EXCEPTIONS`, must not grow): `mcp -> coordination` (21), `mcp -> app` (9), `mcp -> sync` (1).

## Condensed Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `CoreEvent::ApprovalRequested` (`approval:requested`) | `CoreEventPublisher` -> `EventHub` -> `/api/ws` | `roger-integrations/src/approval_gate.rs` -> `roger-state`, `orchestrator/bus.rs` | `ApprovalRequestRecord` (`id, chat_id, source, action, summary, payload, status: "pending"`) |
| `CoreEvent::ApprovalResolved` (`approval:resolved`) | `CoreEventPublisher` -> `EventHub` -> `/api/ws` | `approval_gate.rs` (`request_approval`, `CancelOnDrop`) -> `roger-state`, `orchestrator/bus.rs` | `ApprovalRequestRecord` (`status: approved\|rejected, reason, edited payload, resolved_at`) |
| `CoreEvent::BrowserScreenshot` (`browser:screenshot`) | `CoreEventPublisher` -> `EventHub` -> `/api/ws` | `roger-integrations/src/external.rs` -> `roger-state` | `BrowserScreenshot` (`id, chat_id, page_url, title, filename, path, url`) |
| `OrchEvent::McpSetupUpdated` (`mcp_setup_updated`) | `OrchestratorCoordinator::publish_event` -> `/api/ws` | `mcp/setup/mod.rs` (`commit`, `close`) -> `roger-state` | `McpSetupUpdate { setup_id, setup: Option<McpSetup> }` |
| `OrchEvent::TaskCreated` / `TaskUpdated` / `TaskCompleted` | `OrchestratorCoordinator::publish_event` -> `orch_events` + `/api/ws` | `mcp/server/orchestrator.rs` -> `subthreads`, `plan_explainer`, `wakeups`, `activity_summary`, `roger-state` | `{ task: OrchTask }` or `{ task_id, title, summary, artifacts[] }` |
| `OrchEvent::DecisionRequested` / `DecisionResolved` | `OrchestratorCoordinator::publish_event` -> `orch_events` + `/api/ws` | `mcp/server/orchestrator.rs` -> `subthreads`, `plan_explainer`, `activity_summary`, `roger-state` | `{ decision: OrchDecision, task_title, artifacts[]? }` |
| `OrchEvent::ArtifactPublished` / `ArtifactUpdated` | `OrchestratorCoordinator::publish_event` -> `orch_events` + `/api/ws` | `mcp/server/orchestrator.rs` -> `activity_summary`, `roger-state` | `{ artifact: OrchArtifact, task_title, by_roger }` |
| `ServerEvent::SettingsUpdated` (`settings:updated`) | `EventHub` -> `/api/ws` | `mcp/server/orchestrator.rs` (`models_update`, `models_preset_manage`) -> `roger-state` | Updated `AppSettings` |
| `ServerEvent::SlackThreadUpdated` (`slack_thread:updated`) | `EventHub` -> `/api/ws` | `mcp/server/integrations.rs` (`slack_post` -> `orchestrator/slack_threads::record_sent`) -> `roger-state` | `SlackThread` (tracked channel/DM thread metadata & unread count) |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ClientWsMessage::ApprovalRespond` (`approval:respond`) | `/api/ws` inbound JSON (`http/ws.rs`) | UI (`roger-state`) -> `ApprovalGate::resolve` | `{ id, decision: "approve"\|"reject", edited_payload?, reason? }` (REST fallback: `POST /api/approvals/{id}/respond`) |
| Setup card & registry REST mutations | HTTP (`mcp/setup/routes.rs`, `http/integrations.rs`) | UI (`UiOnly` for setups) -> `McpSetups`, `McpRegistry`, `McpSignIns` | Card transitions, server CRUD (`workers.on_hub_config_changed`), workspace trust toggles |
| `GET /oauth/mcp/callback` | HTTP browser redirect (`mcp/relay.rs`) | OAuth provider -> `McpOAuth::finish` | `CallbackQuery { code?, state?, iss?, error? }` (single-use `state`, PKCE exchange, bumps `McpRegistry::version`) |
| Linear blocker sweep (45s timer) | `server.rs::spawn_compute_monitor` -> `orchestrator/linear_blockers::sweep_linear_waits` | Compute monitor loop -> `ExternalIntegrations::get_linear_issues_by_identifier` | Polls open Linear issue states to release `orch_task_waits` blockers |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `GrantEvent` | `McpOAuth` `broadcast::channel(64)` (`mcp/oauth.rs`) | `McpOAuth::{begin,finish,access_token,promote,forget,report_sign_in_needed,expire}` -> `mcp/setup/background.rs::on_grant` | `{ slot: GrantSlot::{Draft,Server}, status: GrantStatus::{None,Waiting,SignedIn,Failed} }` |
| Built-in MCP JSON-RPC 2.0 | Stateless Streamable HTTP `POST /mcp/{orchestrator,integrations}` | ACP agent / remote worker tunnel -> `mcp/server/protocol.rs::handle_mcp_http` | `initialize`, `ping`, `tools/list`, `tools/call`, `notifications/*` (single object or batch) |
| External MCP Relay HTTP | Streaming HTTP `POST`/`GET`/`DELETE /mcp/external/{id}` (25 MB cap) | ACP agent (`AgentSession`) -> `mcp/relay.rs` -> upstream HTTPS MCP | Forwards `content-type`, `accept`, `last-event-id`, `mcp-*` + injected credentials; returns `-32001` JSON-RPC on auth loss |
| Workspace Sign-In ACP Probe | Child `claude` ACP JSON-RPC stdio (`mcp/sign_in.rs`) | `claude-agent-acp` -> `McpSignIns` | `elicitation/create` (`NeedsSignIn`), `elicitation/complete` (`SignedIn` + `mcp.bump_version()`), `$/cancel_request` (`Expired`) |
| Pull TTL Caches | In-memory caches (`external.rs`, `slack.rs`, `registry.rs`) | On-demand callers -> `ExternalIntegrations` / `McpRegistry` | Linear assigned/open (60s), Browser Playwright availability (60s), Slack conversations/failures (60s) & auth/users/groups (1h), workspace `.mcp.json` (30s) |
