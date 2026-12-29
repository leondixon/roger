# Core Orchestrator & Bus — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`orchestrator/{bus,types,wakeups,home,domain_context}.rs`

## Core Types

`OrchestratorCoordinator`, `OrchEvent`, `OrchTask`, `OrchTaskStatus`, `WakeupQueue`, `LiveTaskTranscript`, `TaskCancelReason`, `FinishTaskOutcome`, `AwayHome`, `DomainContextDetail`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `permission_requested`, `permission_resolved`, `approval_requested`, `approval_resolved` | `OrchEvent` (P; S on requested) -> `/api/ws` | `bus.rs` (bridged from `ServerEvent`) -> `orch_events`, `activity_summary` (Immediate), UI | `{ task_id, task_title?, permission/permission_id/outcome/approval }` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `permission:requested`, `permission:resolved` | `ServerEvent` (`EventHub`) | `acp_manager`, `sync`, `nodes` -> `bus.rs::spawn_dispatcher` | Bridged to `OrchEvent::Permission{Requested,Resolved}` and updates `OrchTaskStatus` |
| `approval:requested`, `approval:resolved` | `ServerEvent` (`EventHub`) | `approval_gate`, `sync` -> `bus.rs::spawn_dispatcher` | Bridged to `OrchEvent::Approval{Requested,Resolved}` and toggles `NeedsApproval` |
| Orchestrator MCP callbacks | Streamable HTTP `/mcp/orchestrator` (`mcp/server/orchestrator.rs`) | Dispatcher & Worker agents -> `coordination/orchestrator/*` | Dispatcher: `task_{spawn,spawn_subthreads,group,promote_worktree,list,get,send,diff,read_file,stop,cancel,block,unblock,decide,publish_decision,publish_artifact}`, `models_*`, `worker_pair_open`, `phone_app_open`, `status_get`; Worker: `task_{complete,request_decision,publish_artifact,run_writers,spawn_subthreads,get_subthread,send_subthread,get_source,loop_retry,block}` |
| Sync arrivals & clashes | Internal Rust call | `sync/{arrivals,clashes}.rs` -> `bus.rs::publish_event` | Replays remote `task_updated`, `task_turn_finished`, `task_deleted`, `artifact_updated`, `decision_{requested,resolved}` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `bus_tx` | `broadcast::Sender<OrchEvent>` (256) | `OrchestratorCoordinator::publish_event` -> internal subscribers/tests | In-process broadcast of all `OrchEvent`s |
| `wakeup_notify` + `wakeup_queue` | `Arc<Notify>` + bounded `Vec` (`MAX_PENDING_WAKEUPS=50`) | `queue_wakeup` -> `wakeups::try_flush_wakeups` | Wakes dispatcher on `TaskCompleted`, `TaskTurnFinished`, `TaskFailed` (non-subthread) |
