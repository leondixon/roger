# Hub Identity, CLI & Backups — Sub-Domain

Part of [Distributed Sync](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/hub/{mod,cli,backup,phone_app}.rs`

## Core Types

`HubIdentity`, `HubConfigFile`, `ResolvedHubServe`, `HubCliError`, `InstallOutcome`, `PhoneAppService`, `HubSite`

## Phone App

`POST /api/hub/phone-app` (window only) and the `phone_app_open` MCP tool serve the phone app and return `PhoneApp { hub_name, url, code, expires_at }`. A Mac on a hub sends its built client to the hub at `POST /api/sync/phone-app`; the hub installs it under `<data_dir>/phone-app` only when it ships none, publishes it with `tailscale serve`, and saves `public_url`.

## Events

No events of its own.
