# Roger Domain Map

Agent-first overview of Roger's architectural domains, owning crates/paths, enforced dependency boundaries, and cross-domain wiring. Companion event catalog: [event.md](event.md).

## System Topology

```text
┌─────────────────────────────────────────────────────────────────────────┐
│ desktop-ui  (roger-app · roger-views · roger-kit · roger-gpu · shell)   │
└───────────────────────────────┬─────────────────────────────────────────┘
                                │ UiAction / AppState / HotViewEngine
┌───────────────────────────────▼─────────────────────────────────────────┐
│ client-protocol  (roger-state · roger-protocol)                         │
└──────────┬────────────────────▲────────────────────┬────────────────────┘
     REST / SSE / ClientWsMsg   │ ServerEvent (/api/ws)   │ Hub / Sync API
┌──────────▼────────────────────┴────────────────────▼────────────────────┐
│ workspace-persistence  (roger-backend/http,server,app,events ·          │
│                         roger-workspace · roger-db)                     │
└───┬──────────────────┬──────────────────┬──────────────────┬────────────┘
    │                  │                  │                  │
    ▼                  ▼                  ▼                  ▼
coordination        runtime       mcp-integrations    distributed-sync
(orchestrator,     (roger-runtime,  (mcp server/      (roger-sync,
 auto_fix,          backend-models,  relay/setup,      backend/sync,
 sandbox, creator)  auth, setup)     roger-integrations) hub, worker)
```

## Domains

| Domain | Doc | Owning Crates & Paths | Responsibility | Primary State / Persistence |
|---|---|---|---|---|
| **Coordination** | [domain.md](domains/coordination/domain.md) | `crates/roger-coordination/src/`, `crates/roger-backend/src/sandbox_mode/`, `crates/roger-backend/sandbox-client/`, `crates/roger-creator/` | Multi-agent thread lifecycle, sub-threads/writers, decisions/plans, artifacts, side-chats, autonomy/loops, explainer videos, dev auto-fix, Try-It-Live sandboxes | `orch_*` & `slack_threads` tables, `artifact_media_dir/`, `worker_pair_cards.json`, `<tmp>/roger-sandboxes/` |
| **Runtime** | [domain.md](domains/runtime/domain.md) | `crates/roger-runtime/`, `crates/roger-backend-models/`, `crates/roger-backend/src/auth/` | ACP JSON-RPC child sessions, Claude/Antigravity/custom provider adapters, model catalog, usage/limit tracking, build-slot & compute throttling, process-tree cleanup, engine setup/sign-in, HTTP/session auth | `agents.json`, `acp_sessions`, `settings` (`provider_limits`, `claude_acp_usage`), `SessionTokenStore` (in-memory) |
| **MCP & Integrations** | [domain.md](domains/mcp-integrations/domain.md) | `crates/roger-mcp/`, `crates/roger-backend/src/mcp/`, `crates/roger-integrations/` | Built-in MCP servers (`/mcp/orchestrator`, `/mcp/integrations`), external MCP registry/OAuth/AES-256-GCM secret relay/setup cards, Linear/Slack/Browser Capture integrations, human-in-the-loop `ApprovalGate` | `mcp_servers.json`, `mcp_secrets.json`, `mcp_setups.json`, `trusted_workspaces.json`, `approval_requests`, `screenshots`, `~/.config/roger` key files |
| **Workspace & Persistence** | [domain.md](domains/workspace-persistence/domain.md) | `crates/roger-workspace/`, `crates/roger-coordination/src/workspace/`, `crates/roger-db/`, `crates/roger-backend/src/http/`, `crates/roger-backend/src/{app,lib,main,ports,server}.rs`, `crates/roger-coordination/src/{events,ports,state}.rs` | Git worktrees/merge/diff, deterministic + AI review ranking, repo domain indexing, safe file/skill serving, PTY terminals, SQLite schema/migrations, `EventHub`, Axum HTTP/WS server bootstrap | `clankers.db` (WAL), `attachments_dir/`, `worktrees_dir/`, `projects`, `project_repo_indexes`, `chats`, `review_rankings`, `work_*` |
| **Distributed Sync** | [domain.md](domains/distributed-sync/domain.md) | `crates/roger-sync/`, `crates/roger-backend/src/sync/`, `crates/roger-backend/src/hub/`, `crates/roger-worker/src/` *(coordinator hooks in `coordination/orchestrator/{nodes,node_routing,pair_card,home}.rs`, `http/workers.rs`)* | Multi-Mac SQLite hub-spoke replication, outbox/away-request forwarding, clash cards, hub daemon & 24h backups, headless remote worker daemon (`/worker/session` WS, MCP tunnel, git bundle/origin sync, auto-routing) | `sync_*` tables & triggers, `machine_id`, `backups/`, `worker_nodes`, `repos/<project>.git`, `synced_config.json` |
| **Client Protocol & State** | [domain.md](domains/client-protocol/domain.md) | `crates/roger-protocol/`, `crates/roger-state/` | Shared wire DTOs (`ServerEvent`, `OrchEvent`, `ClientWsMessage`, `ApiCommand`, `StreamCommand`), REST/SSE/WS `BackendClient`, client `AppState`, 23 feature reducers, `BackendEffect`/`HubEffect`, local prefs | In-memory `AppState` & `FeatureState`, local `UiPrefs` / `HubPrefs` / `LinearPanePrefs` |
| **Desktop UI & Shell** | [domain.md](domains/desktop-ui/domain.md) | `crates/roger-core/`, `crates/roger-tokens/`, `crates/roger-text/`, `crates/roger-layout/`, `crates/roger-gpu/`, `crates/roger-kit/`, `crates/roger-views/`, `crates/roger-shell/`, `crates/roger-app/`, `crates/roger-test/`, `tokens/` | Pure view builders (`roger-views`, hot-reloadable cdylib), reusable interactive widgets (`roger-kit`), layout/typography/tokens/wgpu 2.5D renderer, macOS native shell (`roger-shell`), app host & dev supervisor (`roger-app`), headless test harness | `tokens/default.toml`, `Interaction` frame state, `libroger_views.dylib` hot-swap, single-instance lock |

## Build Features

`roger-coordination` and `roger-backend` have a `desktop` feature (default) and a `hub` feature. Hub and worker self-updates build `--no-default-features --features hub`, which leaves out sandboxes, `sandbox_mode`, `auto_fix`, `plan_explainer` (and so `roger-creator`), artifact and standalone side chats and the terminal, repo and vault cards. Plan side chats and pair cards are in both builds. `roger-protocol`, `roger-db` and the wire routes the hub keeps are identical in both builds. See [sync.md](sync.md#the-hub-build).

## Enforced Dependency Boundaries

Boundaries are checked in CI by [`scripts/lint-boundaries.py`](../scripts/lint-boundaries.py) across both workspace crates and `roger-backend` internal modules.

### Workspace Crate Layering (`CRATE_ALLOWED`)

- **Zero-dep leaves:** `roger-protocol`, `roger-creator`.
- **Sync leaf:** `roger-sync` -> `roger-protocol` only.
- **Backend stack (bottom-up):**
  `roger-protocol` -> `roger-backend-models` -> `roger-workspace` -> `roger-db` -> `{roger-integrations, roger-runtime}` -> `roger-mcp` -> `roger-worker` -> `roger-coordination` (adds `roger-creator`) -> `roger-backend` (adds `roger-sync`).
- **Asking upwards:** `roger-coordination` reaches the server through the `ServerPorts` trait (`ports.rs`): MCP tunnel, starting a thread on the hub, sync peers and hub name. `roger-backend` binds it as `HubPorts`; with nothing bound there are no peers and no MCP answers.
- **Desktop UI stack (bottom-up):**
  `roger-protocol` -> `roger-core` -> `{roger-tokens, roger-text, roger-layout, roger-gpu, roger-shell}` -> `roger-kit` (no `gpu`/`shell`) -> `roger-state` (adds `roger-sync`, no `gpu`/`shell`/`views`) -> `roger-views` (no `gpu`/`shell`) -> `roger-app` (top-level host). `roger-phone` runs `roger-views` for phones inside `roger-backend`; `roger-web`, the page on the phone, uses only `protocol`/`core`/`text`/`gpu` and the wire types of `roger-phone`. `roger-test` sits beside `roger-app` (uses `gpu`, `kit`, `state`; no `views`/`shell` in prod deps).

### Backend Module Layering (`BACKEND_ALLOWED`)

`roger-backend` re-exports the crates below it under their old names (`db`, `runtime`, `mcp::*`, `coordination`, ...). The lint checks the modules it still owns:

```text
auth, build_stamp -> crates below only
mcp (request handlers, relay, sign-in, setup) -> crates below + app
sync -> coordination, app, storage
http, hub, app, ports, server, sandbox_mode, lib -> full access
main -> lib
```

`AppState` (`roger-coordination`) holds what threads need. `ServerState` (`roger-backend`) wraps it and adds sync, hub, devices and MCP sign-in, so handlers can take either one.

Tracked legacy exceptions (`KNOWN_EXCEPTIONS` in `scripts/lint-boundaries.py` — must not grow): `mcp -> sync` (1).

## Cross-Domain Dependencies & Seams

| From -> To | Seam / Contract | Purpose |
|---|---|---|
| `desktop-ui` -> `client-protocol` | `AppState`, `UiAction`, `BackendEffect`, `HotViewEngine` (static or C-ABI JSON dylib) | Renders pure views from state; translates input into actions and network/native effects |
| `client-protocol` -> `workspace-persistence` | HTTP JSON (`ApiCommand`), SSE (`StreamCommand`), `/api/ws` (`ServerEvent`, `ClientWsMessage`) | Full duplex client-backend communication, bootstrap, reconnect resync |
| `workspace-persistence` -> `coordination` | `http/` + `orchestrator_router()`, `EventHub`, `Database::with_conn` | Routes `/api/orchestrator*`, feeds WS fan-out, hosts `orch_*` persistence |
| `coordination` -> `runtime` | `AcpSessionManager::stream_turn`, `oneshot::*`, `fallback::run_turn_with_fallback`, `ComputeMonitor` | Runs agent turns, sub-threads, side-chats, summaries, provider-limit failover, compute admission |
| `coordination` -> `mcp-integrations` | `/mcp/orchestrator`, `ExternalIntegrations`, `ApprovalGate`, `McpSetups` | Agent tool callbacks back into coordinator; Linear blocker sweeps; Slack thread tracking; Turbo refusal check |
| `runtime` -> `mcp-integrations` | `McpServerProvider::assemble_acp_servers` (`McpRegistry`), `SessionTokenStore` | Injects scoped `clks_*` bearer tokens and built-in/external/workspace MCP entries into ACP child processes |
| `runtime` & `mcp-integrations` -> `workspace-persistence` | `CoreEventPublisher` (`CoreEvent` -> `EventHub`), `Database`, `git_diff` | Publishes permissions, approvals, screenshots, diffs, skills, and Claude usage without depending on `roger-backend` |
| `distributed-sync` <-> `coordination` & `workspace-persistence` | `away_middleware` + `away_tool`, `roger-sync::Journal` triggers on 18 tables, `WorkerNodeManager` (`/worker/session` WS + `WorkerMcpProxy`) | Replicates state across Macs, proxies away-Mac mutations/clashes, dispatches turns & tunnels MCP to remote workers |

## Crate & Module Lookup

| Path | Domain |
|---|---|
| `crates/roger-app`, `crates/roger-core`, `crates/roger-gpu`, `crates/roger-kit`, `crates/roger-layout`, `crates/roger-shell`, `crates/roger-test`, `crates/roger-text`, `crates/roger-tokens`, `crates/roger-views`, `tokens/` | [desktop-ui](domains/desktop-ui/domain.md) |
| `crates/roger-protocol`, `crates/roger-state` | [client-protocol](domains/client-protocol/domain.md) |
| `crates/roger-db`, `crates/roger-workspace`, `crates/roger-backend/src/{app,lib,main,ports,server}.rs`, `crates/roger-coordination/src/{events,ports,state}.rs`, `crates/roger-backend/src/http/`, `crates/roger-coordination/src/workspace/` | [workspace-persistence](domains/workspace-persistence/domain.md) |
| `crates/roger-runtime`, `crates/roger-backend-models`, `crates/roger-backend/src/auth/` | [runtime](domains/runtime/domain.md) |
| `crates/roger-integrations`, `crates/roger-mcp`, `crates/roger-backend/src/mcp/` | [mcp-integrations](domains/mcp-integrations/domain.md) |
| `crates/roger-creator`, `crates/roger-coordination/src/`, `crates/roger-backend/src/sandbox_mode/`, `crates/roger-backend/sandbox-client/` | [coordination](domains/coordination/domain.md) |
| `crates/roger-sync`, `crates/roger-backend/src/{sync,hub}/`, `crates/roger-worker/` | [distributed-sync](domains/distributed-sync/domain.md) |
