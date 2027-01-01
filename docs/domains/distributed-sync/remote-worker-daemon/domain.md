# Remote Worker Daemon — Sub-Domain

Part of [Distributed Sync](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-worker/src/{cli,server,protocol,outbox,exec,git_sync,mcp_proxy,config_sync,builds,git_build,boot_guard,self_update,launchd,systemd}.rs`

## Core Types

`WorkerServerState`, `WorkerServerConfig`, `WorkerConfigFile`, `WorkerMcpProxy`, `HubToWorkerFrame`, `WorkerToHubFrame`, `RemoteTurnDispatch`, `WorkerHeartbeat`, `WorkerNodeView`, `WorkerConfigSyncBundle`, `WorkerUpdatePlan`, `BuildsManifest`, `UpdateTarget`

## Merged Worktrees

The worker records the last commit the hub took from each thread (`exported_sha`). When the hub says a thread is merged (`worktree:cleanup` with `only_if_exported`, or `remove_if_exported` in the catch-up frame), the worker stores `removal_requested_at` and removes the worktree only if it is clean and the hub has every commit. It retries at start and hourly. A new turn withdraws the request.

## Frame Sizes

Both ends accept frames up to 64 MiB. A kept result is cut to about 8 MiB by leaving out the details of its oldest tool calls; the reply is never cut. One tool call carries at most 4 MiB of files inline. The hub fetches larger ones from `/worker/tasks/{id}/media`, which serves a file outside the thread's folders only while a pending call names it.

## Events

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ServerEvent::PermissionRequested` & `AcpStreamEvent` (on worker) | Worker `EventHub` / ACP | Worker `AcpSessionManager` -> `worker/server.rs` | Forwarded to hub as `task:permission_requested` and 200ms-batched `task:progress` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `WorkerToHubFrame` — telemetry & turns | WS `/worker/session` JSON (v3) | `worker/server.rs` -> `WorkerNodeManager` (`nodes.rs`) | `worker:heartbeat` (3s), `task:progress` (200ms), `task:permission_requested`, `task:turn_finished`, return report and recovered turns (answered by the hub's catch-up frame) |
| `WorkerToHubFrame` — RPC & MCP | WS `/worker/session` JSON (v3) | `worker/server.rs` -> `WorkerNodeManager` (`nodes.rs`) | `task:{diff,file,image,cleanup}_response`, `worktree:cleanup_response`, `config:sync_response`, `mcp:http_request` (`StagedMediaFile[]`), `mcp:http_cancel` |

## Tools on a Worker

The hub sends tool names (`WorkerCreateTerminalReq.install`), never a command; the worker builds the command from its own program and list. `supports_tool_install` says the worker can do this and `missing_tools` what it lacks. Both need terminals to be allowed on the worker. The state travels back as the `action` message on the terminal stream, before `exit`.
