# Pure Feature Views & Hot-Reload Dylib — Sub-Domain

Part of [Desktop UI & Shell](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-views/src/{lib,main_view,quick_entry,overlays,abi}.rs`, `features/*` (17 modules)

## Core Types

`render_view()`, `render_view_with()`, `render_request()`, `RenderCtx`, C exports `roger_views_{abi_version,warmup,render_json,free_buf}` (`SNAPSHOT_CACHE` keyed by `snapshot_key`)

## Thread card

The card is the only view of what a thread is doing. `AppState::live_status` picks one line of text (merge state, then waits, then the latest tool label) and the card shows it under the title. A closed Steps section loads the recorded prompts, replies and tool calls when opened (`InspectorAction::ToggleSteps`), with a line where the thread changed model. The inspector holds only what the thread produced: Diff, Impact, Review guide, Artifacts and Run; the card's Diff button (Artifacts for a thread with no repo) opens it. Saved screens and history entries that name the retired `Activity` tab open the card.

## Chat card

`features/chats/side_panel.rs` owns the Chat card's side panel: a Chat | Terminal toggle (`ChatPane`) above either the open-chat list (`AppState::side_chat_rows`, most recent activity first, with an Archived section) or the terminal machine list. Chat and terminal rows linked to a thread show its `ThreadBadge`. At viewport width 780 or less the panel collapses to an icon strip and the list opens as an overlay.

## Phone Layout

Below 600pt (`FormFactor::Compact`) the app is a 44pt top strip, one tab's content (`CompactTab::{Threads, Cards, Orbit, Linear, More}`) and a 56pt tab bar, all in `features/shell/compact.rs`. The strip's **+** (`ShellAction::OpenNewThread`) opens the full-screen **New thread** sheet (`features/shell/new_thread.rs`, state in `features.shell.new_thread_open`), which replaces the tab content and tab bar. The sheet edits the same launcher draft as the desktop and sends it through `UiAction::SubmitComposer`, so the hub starts the thread the same way. The sheet's options scroll and its **Start thread** button stays pinned. There is no inline launcher on phone; the pending "Dispatching…" line shows in the Threads header, so it never moves the list. Start is off unless `ConnectionStatus` is Connected, and the draft is kept in `UiPrefs.new_thread_draft` (browser local storage) until it is sent.

Pulling the thread list down from its top by 64pt (`roger_kit::pull_to_refresh`), or tapping **↻** beside Threads, sends `ShellAction::Refresh`: it reloads the bootstrap when connected and reconnects otherwise. Resetting the Orchestrator is under **More**.

On a plan or decision card, **✕** returns to Threads and sends nothing. **Dismiss** sends `CardsAction::AskClose`, which asks "Close this thread?" (`features.cards.confirm_close`) when the answer would end the thread, and dismisses at once when it would not. Desktop dismisses without asking.

## Events

No events of its own.
