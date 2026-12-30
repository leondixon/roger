# Feature Sub-States & Pure Logic — Sub-Domain

Part of [Client Protocol & State](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-state/src/features/` *(23 states)*, `crates/roger-state/src/logic/{integrations,plan,review,threads}/`

## Core Types

`FeatureState`, `HubEvent`, `HubStatusTone`, `ThreadProposalEditDraft`, `WorkerMismatchAlert`, `WorkerAlertSeverity`, `WorkTypeRoutingPreview`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `HubEffect` | Wrapped in `BackendEffect::Hub` | `features/settings/hub.rs` -> `roger-app` (`gui/hub.rs`) -> `BackendClient` / `hub_token` file | `Test { address, token? }`, `Connect { address, token? }`, `Disconnect`, `ClearToken` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `HubEvent` | Async hub task -> `AppState::apply_hub_event` | `roger-app` (`gui/hub.rs`) -> `features/settings/hub.rs` | `TokenStatus`, `TestFinished`, `ConnectFinished`, `HealthCheck`, `SyncStatusUpdated`, `SyncUnsupported`, `SyncRefusedNonLoopback` |
