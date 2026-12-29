# External MCP Registry & Secret Relay — Sub-Domain

Part of [MCP & Integrations](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-mcp/src/{registry,secrets,oauth,client,sign_in}.rs`, `crates/roger-backend/src/mcp/relay.rs`

## Core Types

`McpRegistry`, `McpServerConfig`, `WorkspaceTrust`, `RelayRefusal`, `SecretStore`, `McpOAuth`, `GrantSlot::{Draft,Server}`, `GrantStatus::{None,Waiting,SignedIn,Failed}`, `ConnectErrorKind`, `McpSignIns`, `McpSignInStatus::{NeedsSignIn,SigningIn,SignedIn,Expired}`

## Events

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `GET /oauth/mcp/callback` | HTTP browser redirect (`mcp/relay.rs`) | OAuth provider -> `McpOAuth::finish` | `CallbackQuery { code?, state?, iss?, error? }` (single-use `state`, PKCE exchange, bumps `McpRegistry::version`) |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `GrantEvent` | `McpOAuth` `broadcast::channel(64)` (`mcp/oauth.rs`) | `McpOAuth::{begin,finish,access_token,promote,forget,report_sign_in_needed,expire}` -> `mcp/setup/background.rs::on_grant` | `{ slot: GrantSlot::{Draft,Server}, status: GrantStatus::{None,Waiting,SignedIn,Failed} }` |
| External MCP Relay HTTP | Streaming HTTP `POST`/`GET`/`DELETE /mcp/external/{id}` (25 MB cap) | ACP agent (`AgentSession`) -> `mcp/relay.rs` -> upstream HTTPS MCP | Forwards `content-type`, `accept`, `last-event-id`, `mcp-*` + injected credentials; returns `-32001` JSON-RPC on auth loss |
| Workspace Sign-In ACP Probe | Child `claude` ACP JSON-RPC stdio (`mcp/sign_in.rs`) | `claude-agent-acp` -> `McpSignIns` | `elicitation/create` (`NeedsSignIn`), `elicitation/complete` (`SignedIn` + `mcp.bump_version()`), `$/cancel_request` (`Expired`) |
