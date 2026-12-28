# Reusable Widget Kit & Interaction — Sub-Domain

Part of [Desktop UI & Shell](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-kit/src/{interaction,editor,rich_edit,scroll,popover,modal,controls,surfaces,primitives,code,rich,table,dnd,focus,motion,selection,terminal}.rs`

## Core Types

`Interaction` (`FocusState`, `Editors`, `Scrolls`, `Popovers`, `DragState`, `Motions`, `PageSelection`, `Capture`), `Host`, `Response`, `KitSnapshot`, `EditCommand`, `EditState`, `Clipboard`/`MemoryClipboard`, `Terminal` (`alacritty_terminal`)

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `UiAction` | `Response.actions` / shortcuts / menus -> `RogerAppHandler::dispatch_action` | `roger-kit` / `roger-views` / `roger-app` -> `AppState::apply_action` | Top-level UI intents, `Feature(FeatureAction)` (23 sub-enums), `Run(ApiCommand)`, `Stream(StreamCommand)`, `StopStream(StreamTarget)`, `Native(NativeAction)`, `Ui(UiCommand)` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `EditCommand` | `editor::command_for_key` / `gui/native/menu.rs::edit_command` | Keyboard / AppKit menu -> `roger-app/input` -> `roger-kit::editor` | `Move { motion, extend }`, `Delete(Motion)`, `Newline`, `Submit`, `DeleteSelection`, `SelectAll`, `Copy`/`Cut`/`Paste`/`PasteText`, `Undo`/`Redo`, `ToggleStyle(InlineStyle)`, `Kill`/`Yank`/`Transpose` |
