# Pure Feature Views & Hot-Reload Dylib — Sub-Domain

Part of [Desktop UI & Shell](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-views/src/{lib,main_view,quick_entry,overlays,abi}.rs`, `features/*` (17 modules)

## Core Types

`render_view()`, `render_view_with()`, `render_request()`, `RenderCtx`, C exports `roger_views_{abi_version,warmup,render_json,free_buf}` (`SNAPSHOT_CACHE` keyed by `snapshot_key`)

## Phone Layout

Below 600pt (`FormFactor::Compact`) the app is a 44pt top strip, one tab's content (`CompactTab::{Threads, Cards, Orbit, Linear, More}`) and a 56pt tab bar, all in `features/shell/compact.rs`. The strip's **+** (`ShellAction::OpenNewThread`) opens the full-screen **New thread** sheet (`features/shell/new_thread.rs`, state in `features.shell.new_thread_open`), which replaces the tab content and tab bar. The sheet edits the same launcher draft as the desktop and sends it through `UiAction::SubmitComposer`, so the hub starts the thread the same way. There is no inline launcher on phone; the pending "Dispatching…" line shows at the top of the Threads tab. Start is off unless `ConnectionStatus` is Connected, and the draft is kept in `UiPrefs.new_thread_draft` (browser local storage) until it is sent.

## Events

No events of its own.
