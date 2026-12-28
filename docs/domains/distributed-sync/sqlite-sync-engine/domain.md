# SQLite Sync Engine — Sub-Domain

Part of [Distributed Sync](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-sync/src/{lib,catalog,journal,exchange,merge,marks,change,rows}.rs`

## Core Types

`Catalog`, `Table`, `Home` (`Column`/`Parent`/`Shared`), `Journal`, `Audience` (`Hub`/`Machine`), `Change`, `Page`, `Refusal`/`RefusalReason` (`Taken`/`Stale`/`NotYours`/`MissingParent`), `Hooks`, `Accepted`, `Applied`, `Mark`, `SyncError`

## Events

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| SQLite `AFTER INSERT/UPDATE/DELETE` triggers | SQLite (`sync_rows`) | Any local write to 18 `CATALOG` tables -> `roger-sync::Journal` | Row `(tbl, row_id, home, source, seq, deleted, parent_id)` recorded when `sync_state.muted = 0` |
