# Remote Worker Daemon — Sub-Domain

Part of [Distributed Sync](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-worker/src/{cli,server,protocol,outbox,exec,git_sync,mcp_proxy,config_sync,builds,git_build,boot_guard,self_update,launchd,systemd}.rs`

## Core Types

`WorkerServerState`, `WorkerServerConfig`, `WorkerConfigFile`, `WorkerMcpProxy`, `HubToWorkerFrame`, `WorkerToHubFrame`, `RemoteTurnDispatch`, `WorkerHeartbeat`, `WorkerNodeView`, `WorkerConfigSyncBundle`, `WorkerUpdatePlan`, `BuildsManifest`, `UpdateTarget`

## Events

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ServerEvent::PermissionRequested` & `AcpStreamEvent` (on worker) | Worker `EventHub` / ACP | Worker `AcpSessionManager` -> `worker/server.rs` | Forwarded to hub as `task:permission_requested` and 200ms-batched `task:progress` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `WorkerToHubFrame` — telemetry & turns | WS `/worker/session` JSON (v2) | `worker/server.rs` -> `WorkerNodeManager` (`nodes.rs`) | `worker:heartbeat` (3s), `task:progress` (200ms), `task:permission_requested`, `task:turn_finished`, return report and recovered turns (answered by the hub's catch-up frame) |
| `WorkerToHubFrame` — RPC & MCP | WS `/worker/session` JSON (v2) | `worker/server.rs` -> `WorkerNodeManager` (`nodes.rs`) | `task:{diff,file,image,cleanup}_response`, `worktree:cleanup_response`, `config:sync_response`, `mcp:http_request` (`StagedMediaFile[]`) |

## Tools on a Worker

The hub sends tool names (`WorkerCreateTerminalReq.install`), never a command; the worker builds the command from its own program and list. `supports_tool_install` says the worker can do this and `missing_tools` what it lacks. Both need terminals to be allowed on the worker. The state travels back as the `action` message on the terminal stream, before `exit`.
