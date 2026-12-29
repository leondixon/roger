# Pure Feature Views & Hot-Reload Dylib — Sub-Domain

Part of [Desktop UI & Shell](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-views/src/{lib,main_view,quick_entry,overlays,abi}.rs`, `features/*` (17 modules)

## Core Types

`render_view()`, `render_view_with()`, `render_request()`, `RenderCtx`, C exports `roger_views_{abi_version,warmup,render_json,free_buf}` (`SNAPSHOT_CACHE` keyed by `snapshot_key`)

## Chat card

`features/chats/side_panel.rs` owns the Chat card's side panel: a Chat | Terminal toggle (`ChatPane`) above either the open-chat list (`AppState::side_chat_rows`, with an Archived section) or the terminal machine list. Chat and terminal rows linked to a thread show its `ThreadBadge`. At viewport width 780 or less the panel collapses to an icon strip and the list opens as an overlay.

## Events

No events of its own.
