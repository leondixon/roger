# SQLite Persistence & Migrations — Sub-Domain

Part of [Workspace & Persistence](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-db/src/`

## Core Types

`Database`, `PersistedAcpSession`, `ProjectWriteError`

## Events

No events of its own.

- **Devices:** `roger-db/src/devices.rs` owns the `devices` table (id, name, `token_hash` SHA-256 BLOB, scope, created_at, last_seen_at, revoked_at). It is machine-local and not in the sync `CATALOG` (asserted in `devices_tests`).
