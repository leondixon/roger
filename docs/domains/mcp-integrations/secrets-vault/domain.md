# Secrets Vault — Sub-Domain

Part of [MCP & Integrations](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/vault/`, `crates/roger-backend/src/http/vault.rs`, `crates/roger-backend/src/coordination/orchestrator/vault_cards.rs`

## Core Types

`VaultBroker`, `VaultError`, `BwsClient`, `VaultCardStore`, `VaultCard`, `ProjectSecrets`, `ProjectSecret`, `PutProjectSecretReq`

## Behaviour

- Bitwarden Secrets Manager (`bws`) is the only store for new values. Values under `vault/local/` from earlier builds still resolve, and go once Bitwarden holds them and no other project or thread uses the name.
- A project holds the allowed key names (`vault_secret_keys`) and its Bitwarden project (`vault_project_id`). Names are added and removed one at a time.
- `GET /api/projects/{id}/secrets`, `PUT` and `DELETE /api/projects/{id}/secrets/{key}` are UI only and never return a value. `DELETE` also drops thread grants and leaves Bitwarden untouched.
- Agent secret cards (`/api/vault/cards*`) save through the same Bitwarden path.
- Allowed values are injected into local and worker turns as environment variables.

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `OrchEvent::VaultCardUpdated` | `EventHub` -> `/api/ws` | `vault_cards.rs` -> `roger-state` | `card_id`, the card while pending; no values |
