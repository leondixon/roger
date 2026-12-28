# Resource Control — Sub-Domain

Part of [Runtime](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`roger-runtime/src/{compute_monitor,build_slots,keep_awake,process_tree}.rs`

## Core Types

`ComputeMonitor`, `RawComputeSample`, `GpuSample`, `WorkerLoadSnapshot`, `AutoPauseTrigger`, `LocalHardwareProfile`, `ProcessSnapshot`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `system:compute_updated` (`ComputeStatsUpdated`) | `ServerEvent` (`EventHub` -> `/api/ws`, 3s / `changed_notify`) | `ComputeMonitor` via `server.rs::spawn_compute_monitor` -> `roger-state`, `plan_explainer.rs` | `ComputeSnapshot` (CPU/RAM/GPU/thermal/slots/throttle state) |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `compute.changed` | `Arc<Notify>` (`ComputeMonitor::changed_notify`) | `ComputeMonitor` -> `server.rs::spawn_compute_monitor` | Wakes WS compute broadcast immediately on auto-pause or throttle change |
