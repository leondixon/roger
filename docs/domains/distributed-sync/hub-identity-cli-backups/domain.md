# Hub Identity, CLI & Backups — Sub-Domain

Part of [Distributed Sync](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/hub/{mod,cli,backup,phone_app,project_work}.rs`

## Core Types

`HubIdentity`, `HubConfigFile`, `ResolvedHubServe`, `HubCliError`, `InstallOutcome`, `PhoneAppService`, `HubSite`

## Phone App

`POST /api/hub/phone-app` (window only) and the `phone_app_open` MCP tool serve the phone app and return `PhoneApp { hub_name, url, code, expires_at }`. A Mac on a hub sends its built client to the hub at `POST /api/sync/phone-app`; the hub installs it under `<data_dir>/phone-app` only when it ships none, publishes it with `tailscale serve`, and saves `public_url`.

## Project Work

The first `hub serve` on a machine picks `settings.local_no_project_work`: on below 15 GB of memory, off otherwise. The settings row `hub_project_work` then says `decided`, so later starts keep the user's choice. A hub transfer writes `undecided`, so the new machine picks again. With project work off the hub keeps no agents warm, sends project threads, checks and merge gates to workers, and refuses to lead Turbo threads.

## Events

No events of its own.
