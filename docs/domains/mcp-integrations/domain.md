# MCP & Integrations — Domain

Built-in stateless MCP HTTP servers, external MCP registry with AES-256-GCM secret relay and OAuth 2.1 PKCE, guided MCP setup cards, human-in-the-loop `ApprovalGate`, and Linear/Slack/Browser Capture clients.

Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-mcp/src/` — `registry.rs`, `secrets.rs`, `client.rs`, `oauth.rs`, `sign_in.rs`, `vault/`, `server/protocol.rs`, `setup/types.rs`
- `crates/roger-backend/src/mcp/` — `relay.rs`, `server/{mod,orchestrator,integrations}.rs` (request handlers), `setup/{mod,routes,tool,flow,background,catalog,guard,command_line,backend}.rs`
- `crates/roger-integrations/src/` — `lib.rs`, `approval_gate.rs`, `external.rs`, `slack.rs`, `path_env.rs` *(re-exported as `crate::integrations` in `roger-backend`; REST routes mounted by `crates/roger-backend/src/http/integrations.rs`)*
- **Persisted state**: `<data_dir>/{mcp_servers.json, mcp_secrets.json (0o600), mcp_setups.json (0o600), trusted_workspaces.json}`, key files (`0600`): macOS `~/.config/roger/keys/<sha256 of canonical data_dir>.key`, Linux `~/.config/roger/mcp_secrets.key`, SQLite `approval_requests` & `screenshots` tables

## Sub-Domains

| Sub-Domain | Responsibility |
|---|---|
| [**Built-in MCP Servers**](built-in-mcp-servers/domain.md) | Stateless Streamable HTTP JSON-RPC 2.0 (`POST` only; `GET`/`DELETE` -> `405 Allow: POST`) on `/mcp/orchestrator` (`?role=orchestrator` 23 tools, `?role=task-worker` 13 tools) and `/mcp/integrations` (8 tools); protocol negotiation `2025-11-25`..`2024-11-05` (default `2025-03-26`); enforces role auth and away-Mac forwarding via `sync::away_tool` |
| [**External MCP Registry & Secret Relay**](external-mcp-registry-secret-relay/domain.md) | Persists external servers & workspace `.mcp.json` trust (30s/256-entry cache); implements `McpServerProvider` for ACP injection; seals secrets in AES-256-GCM (`ring::aead`, AAD = secret name) with a local key file; runs OAuth 2.1 PKCE (`S256`) + RFC 9728/DCR (`/oauth/mcp/callback`, 10m pending TTL, 60s refresh window); relays `/mcp/external/{id}` injecting credentials; probes stdio/HTTP tools (`client.rs`, 90s/30s timeouts) and workspace Claude OAuth elicitations (`sign_in.rs`, 11m probe TTL) |
| [**MCP Setup Cards**](mcp-setup-cards/domain.md) | Guided add/edit/remove setup cards (no secrets ever persisted or broadcast on cards); searches local Claude/Antigravity configs + `registry.modelcontextprotocol.io`; validates HTTPS/shell-free commands and rejects key-like strings (`guard`, `command_line`); enforces `UiOnly` on `/api/mcp/setups*` and verbatim user-message address check on `mcp_setup_open`; promotes draft OAuth grants and auto-opens re-auth cards on server grant expiry |
| [**Approval Gate**](approval-gate/domain.md) | Pauses mutating external actions (`linear.comment`, `linear.update`, `slack.post`) and `slack.dm_access` for human approve (with optional payload edit) or reject; unbounded wait via `oneshot`; sync `CancelOnDrop` rejects dropped/aborted callers; Turbo refusal hook short-circuits unattended threads |
| [**External Integrations**](external-integrations/domain.md) | **Linear GraphQL**: issue/workspace queries, 60s open/assigned cache (max 50×40 pages), mutations, identifier batch lookup; **Slack Web API**: user-over-bot token precedence, `SlackCache` (1h auth/users/groups, 60s conversations/failures), per-chat DM approval gate (`dm_locks`), `<@ID>` <-> `@Name` mention rewriting; **Browser Capture**: Playwright/Chromium lookup (`path_env`, 60s cache) & PNG capture/ingest to `screenshots` table |
| [**Secrets Vault**](secrets-vault/domain.md) | Keeps API key values in Bitwarden Secrets Manager, per-project allowed names, agent secret cards and turn-time env injection |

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
  - `roger-orchestrator` (`?role=orchestrator`, requires `is_orchestrator_session`, 24 tools): `mcp_setup_open`, `projects_list`, `models_{get,update,preset_manage}`, `task_{spawn,spawn_subthreads,group,promote_worktree,list,get,send,decide,publish_decision,publish_artifact,diff,read_file,stop,cancel,block,unblock}`, `status_get`, `worker_pair_open`, `phone_app_open`.
  - `roger-task-worker` (`?role=task-worker`, requires `otask_*` or orchestrator session, 13 tools): `task_{run_writers,spawn_subthreads,get_subthread,get_source,send_subthread,request_decision,publish_artifact,complete,loop_retry,block}`, `status_get`, `worker_pair_open`, `phone_app_open`.
  - `roger-integrations` (`/mcp/integrations`, 9 tools): `linear_{list,get,comment,update}`, `slack_{channels,history,post}`, `browser_capture`, `workspace_repo_card` (only opens a confirm card; side chats allow it by exact tool name).
- **ACP injection & relay isolation**: `McpRegistry` implements `roger_runtime::acp_transport::McpServerProvider` and appends `mcp::server::acp_entries_for_chat`. Agents only receive local `Bearer clks_*` URLs; `/mcp/external/{id}` (`POST`/`GET`/`DELETE`, 25 MB cap, `AgentSession` only) enforces `relay_target` access rules, blocks repo-scoped servers from orchestrator chat, requires `is_secure_url` (HTTPS/loopback) for secrets/OAuth, retries `401` once with forced OAuth refresh, and converts auth failures to JSON-RPC `-32001` (`SIGN_IN_NEEDED_CODE`) + `report_sign_in_needed` so agents never initiate their own OAuth flow.
- **HTTP route surfaces**:
  - Setup cards (`mcp/setup/routes.rs`, `UiOnly`, 64 KB body cap): `GET/POST /api/mcp/setups`, `POST /api/mcp/setups/{id}/{select,custom,approve,connect/oauth,connect/values,test,finish,back,access,sign-out,remove,dismiss}`.
  - Registry, trust, approvals & integrations (`http/integrations.rs`): `/api/mcp`, `/api/mcp/{id,import,discover}`, `/api/mcp/sign-in{,/check,/start,/skip}`, `/api/workspace-trust{,/check}`, `/api/approvals{,/{id}/respond}`, `/api/integrations/{external/status,linear/*,slack/*,browser/{capture,install}}`.
- **Setup card state machine & guards**: `Add` flows `Lookup -> Address -> Connect -> Access` (saves server + promotes `GrantSlot::Draft` -> `GrantSlot::Server`, then closes); `Edit` opens on `Manage` and transitions to `Address`/`Connect` on target edit or `sign_in_expired`. `Card::generation` discards stale background lookups/probes; `McpSetups::start` subscribes to `McpOAuth` and recovers open cards on restart (wiping in-memory draft keys/grants). `guard.rs` & `command_line.rs` reject key-like tokens, control/bidi chars, non-HTTPS remote URLs, and shell metacharacters, and `background.rs::scrub` redacts echoed secrets.
- **Approval Gate & Slack DM gate**: `ApprovalGate::request_approval` checks `refuses_outside_actions` (Turbo auto-refusal), persists `approval_requests` (`pending`), emits `CoreEvent::ApprovalRequested`, and awaits a `oneshot`. `slack.rs` serializes per-chat `slack.dm_access` prompts under `dm_locks` and caches approvals in SQLite (`has_approved_approval`). After `slack_post` succeeds, `mcp/server/integrations.rs` invokes `orchestrator::slack_threads::record_sent`.
- **Enforced boundaries (`scripts/lint-boundaries.py`)**:
  - Crate layer: `roger-integrations` -> `{roger-protocol, roger-backend-models, roger-workspace, roger-db}` only (no `roger-runtime`, `roger-sync`, or `roger-backend`; publishes via `CoreEventPublisher`).
  - `roger-mcp` sits below `roger-worker` and `roger-coordination`, and never uses `roger-backend`. Tracked legacy exception: `mcp -> sync` (1) in `roger-backend`.
- **Key store:** the server asks for the key files outside the data folder with `secrets::use_system_key()`; without that call the key is a file in the data folder, so tests never touch the real key or the Keychain. `secrets/legacy_keychain.rs` moves an old macOS Keychain key into the key file once, then deletes the item; nothing writes to the Keychain.
- **Key failures:** a missing, damaged or wrong key, or a file other users can open, is an error that names the file, and saved entries are never overwritten. `roger-backend secrets reset [--data-dir <dir>] [--force]` moves unreadable saved keys aside.

### Links

| From -> To | Seam / Contract | Purpose |
|---|---|---|
| `built-in-mcp-servers` -> `approval-gate` | `ApprovalGate::request_approval` -> `ApprovalOutcome` | Mutating Linear and Slack tools wait for a human |
| `built-in-mcp-servers` -> `external-integrations` | `ExternalIntegrations`, `linear_*`, `slack_*`, `browser_capture` | Integration tools call Linear, Slack and Browser Capture |
| `built-in-mcp-servers` -> `mcp-setup-cards` | `mcp_setup_open` -> `setup::tool::open` | An agent opens a setup card |
| `external-mcp-registry-secret-relay` -> `built-in-mcp-servers` | `server::acp_entries_for_chat` | Adds the built-in servers to each agent's MCP list |
| `mcp-setup-cards` <-> `external-mcp-registry-secret-relay` | `McpRegistry`, `McpOAuth`, `mcp::client`, `GrantEvent` | Cards save servers, probe them and sign in; grant changes update cards |
| `external-integrations` -> `approval-gate` | `slack.dm_access` approval | DM reads and posts wait for approval |
| `built-in-mcp-servers` -> `coordination/task-lifecycle-execution` & `coordination/sub-threads-writers-waits` & `coordination/decisions-autonomy-loops-routing` & `coordination/artifacts-side-chats-summaries` | `/mcp/orchestrator` tool calls | Agent tool callbacks into the coordinator |
| `built-in-mcp-servers` -> `coordination/core-orchestrator-bus` | `OrchestratorCoordinator::publish_event` | Tool results publish `OrchEvent`s |
| `mcp-setup-cards` -> `coordination/core-orchestrator-bus` | `OrchEvent::McpSetupUpdated` | Card state reaches the UI |
| `approval-gate` -> `coordination/core-orchestrator-bus` | `CoreEvent::Approval{Requested,Resolved}` | Bridged to `OrchEvent` and `NeedsApproval` |
| `approval-gate` -> `coordination/sub-threads-writers-waits` | `turbo::refuses_outside_actions` | Unattended threads are refused outside actions |
| `external-mcp-registry-secret-relay` -> `runtime/acp-transport-session-manager` | `McpServerProvider` | Injects MCP entries into ACP child processes |
| `built-in-mcp-servers` -> `distributed-sync/away-middleware-outbox-clashes` | `sync::away_tool` | Away-Mac tool calls forward to home |
| `distributed-sync/remote-worker-daemon` -> `built-in-mcp-servers` & `external-mcp-registry-secret-relay` | `worker/{mcp_proxy,config_sync}.rs` | Workers tunnel `/mcp/*` calls and receive server config |
| `approval-gate` & `external-integrations` -> `workspace-persistence/eventhub-server-bootstrap` | `CoreEventPublisher` -> `EventHub` | Publishes approvals and screenshots |
| `approval-gate` & `external-integrations` -> `workspace-persistence/sqlite-persistence-migrations` | `approval_requests`, `screenshots` | Persists approvals and captures |
| `workspace-persistence/http-rest-ws-transport` -> `external-mcp-registry-secret-relay` & `approval-gate` & `external-integrations` | `http/{integrations,ws}.rs` | Registry, approval and integration routes |

## Condensed Events

Events are listed with the sub-domain that owns them:

- [Built-in MCP Servers](built-in-mcp-servers/domain.md#events)
- [External MCP Registry & Secret Relay](external-mcp-registry-secret-relay/domain.md#events)
- [MCP Setup Cards](mcp-setup-cards/domain.md#events)
- [Approval Gate](approval-gate/domain.md#events)
- [External Integrations](external-integrations/domain.md#events)
- [Secrets Vault](secrets-vault/domain.md)
