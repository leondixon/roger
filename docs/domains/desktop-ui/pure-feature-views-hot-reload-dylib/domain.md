# Pure Feature Views & Hot-Reload Dylib — Sub-Domain

Part of [Desktop UI & Shell](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-views/src/{lib,main_view,quick_entry,overlays,abi}.rs`, `features/*` (17 modules)

## Core Types

`render_view()`, `render_view_with()`, `render_request()`, `RenderCtx`, C exports `roger_views_{abi_version,warmup,render_json,free_buf}` (`SNAPSHOT_CACHE` keyed by `snapshot_key`)

## Events

No events of its own.
