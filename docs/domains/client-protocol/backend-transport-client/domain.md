# Backend Transport Client — Sub-Domain

Part of [Client Protocol & State](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-state/src/client/{mod,bootstrap,discovery,error,hub,socket,stream,urls}.rs`

## Core Types

`BackendClient`, `ApiError`, `LinkEvent` (`Status`/`Server`/`SyncStarted`/`Resynced`/`ResyncFailed`), `WakeCallback`, `HubProbeOutcome`, `SyncApiOutcome`, `ArtifactPreviewOptions`

## Events

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `LinkEvent` | Tokio `mpsc::UnboundedSender` + `WakeCallback` | `BackendClient::spawn_link` (`client/socket.rs`) -> `roger-app` -> `AppState` | `Status(ConnectionStatus)`, `Server(ServerEvent)`, `SyncStarted`, `Resynced(Box<StateSnapshotBundle>)`, `ResyncFailed(String)` |
| Bootstrap & Hub Sync HTTP | Parallel REST (`fetch_bootstrap`, `probe_hub`, `*_sync_hub`) | `BackendClient` <-> `roger-backend` | `OrchestratorSnapshot` + 11 secondary endpoints (incl. `GET /api/hub/workers`) (`StateSnapshotBundle` with per-part `LoadFailure[]`); `GET /api/hub`; loopback `PUT/DELETE /api/sync/hub`, `GET /api/sync/status` |
