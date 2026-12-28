# Routing Teams & Provider Limits — Sub-Domain

Part of [Runtime](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`roger-runtime/src/{build_team,provider_limits}.rs`

## Core Types

`BuildTeam`, `ClaudeBuilder`, `LimitProvider`, `LimitWindow`, `ExceededWindow`, `LimitObservation`, `ClaudeUsageUpdate`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `provider_limits:updated` (`ProviderLimitsUpdated`) | `ServerEvent` (`EventHub` -> `/api/ws`) | `provider_limits` + `limits_changed` via `orchestrator/fallback.rs` -> `roger-state` | `ProviderLimitsStatus` (per-provider cooldown & reset windows) |
