# Try-It-Live Sandboxes — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`sandbox/*`, `sandbox_mode/*`, `sandbox-client/*`

## Core Types

`SandboxManager`, `Sandbox`, `SandboxStatus`, `SandboxConnection`, `EgressProxy`, `StandIns`, `RogerWsClient`

## Events

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| Sandbox API & WS (`/api/sandboxes/*`, `wsClient`) | HTTP JSON + `/api/ws` (`sandbox-client/ws.ts`) | Mockup preview (`client.js`) <-> disposable `sandbox_mode` backend | Scoped sandbox token & port; `RogerWsClient` subscribes to `ServerEvent`s + `POST /api/sandbox/reseed` |
