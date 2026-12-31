# Away Middleware, Outbox & Clashes — Sub-Domain

Part of [Distributed Sync](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/sync/{away,requests,clashes}.rs`

## Core Types

`Request`, `requests::Ending` (`Cancel`/`Stop`/`CancelMerge`/`Delete`), `Outcome`, `OutcomeState` (`Running`/`Done`/`Failed`/`Clash`/`Held`/`Gone`), `clashes::Kind` (`Answer`/`Edit`/`NotDone`/`Removed`), `clashes::Clash`, `clashes::Step` (`Run`/`Already`/`Gone`/`Clash`)

## Events

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `RunAsk` / `Outcome` | `POST /api/sync/run` | `sync/away.rs` <-> `sync/hub_side.rs` -> `sync/requests.rs` | `{ caller, request: Request }` <-> `{ state: OutcomeState, status?, body }` (`x-roger-synced-request` header on local dispatch) |
| Ending actions | Hub's `/api/orchestrator/tasks/{id}` routes, else `sync_requests` | `sync/away.rs` -> hub, or `sync/requests.rs` at the home | Same replies as at home, plus `waiting_for?` on delete and cancel-merge |
