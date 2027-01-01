# App Host, Backend Supervisor & Hot-Loader — Sub-Domain

Part of [Desktop UI & Shell](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-app/src/{main,instance,hot_loader}.rs`, `backend/*`, `gui.rs`, `gui/*`, `gui/native/*`, `input/mod.rs`

## Core Types

`NativeApp`, `RogerAppHandler`, `Input`, `HotViewEngine`, `BackendHandle`/`Supervisor`/`DevProgress`, `InstanceLock`, `BackendLink`, `HubManager`, `SafePointBlocker`, `Restart`, `Offscreen`, `HeadlessOptions`, `SharedPrefs`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `InputEvent` | Direct call (`Input::translate` -> `Interaction::handle`) | `roger-app/input` -> `roger-kit::Interaction` | `PointerMove`, `PointerDown`/`Up`, `PointerLeave`, `Scroll`, `TextInput`, `KeyDown`, `Ime(ImeEvent)`, `Files{Hover,Drop,Leave}`, `Page{Entered,Left}`, `WindowFocus`, `Resize` |
| `UiCommand` | `BackendEffect::Ui` / `Input::assist` -> `Interaction::command` | `AppState` / `roger-app/input` -> `roger-kit::Interaction` | `{Open,Toggle,Close}Popover`, `Focus`, `ScrollIntoView`, `ScrollToEnd`, `ScrollToRow`, `ScrollToText`, `InsertText`, `ClearSelection`, `DismissTrigger` |
| `NativeRequest` | Per-session `Vec<NativeRequest>` drained by `NativeApp` | `RogerAppHandler` -> `NativeApp` -> `roger-shell` / `HubManager` / `SharedPrefs` | `Action(NativeAction)`, `Notify(ChatNotification)`, `ToggleQuickEntry`, `HideQuickEntry`, `ContextMenu`, `SubmitQuickEntry(QuickMessage)`, `SavePrefs`, `Hub(HubEffect)`, `Close` |
| `NativeAction` | Inside `NativeRequest::Action` | `AppState` (`BackendEffect::Native`) -> `NativeApp` (`gui/native/actions.rs`) | `OpenExternal`/`OpenPath`/`RevealInFinder`, `CopyText`/`CopyImage`, `SaveAttachment`, `PickFiles`/`PickDirectory`, `SetQuickEntry`, `{CheckFor,Download,Install}Update`, `WatchPerf`, `EnterPage`, `PostWebMessage`, `CaptureScreenshot`, `ToggleScreenRecording` |
| `ClientWsMessage` / `ApiCommand` / `StreamCommand` | `BackendEffect` -> `BackendLink::run` (Tokio) | `RogerAppHandler` -> `roger-state::BackendClient` -> `roger-backend` | Outbound `/api/ws` messages, REST requests (`Api`/`Batch`), SSE streams (`Stream`/`StopStream`), attachment `Upload`, `RefreshBootstrap`, `Reconnect` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `winit::WindowEvent` | `winit` event loop (`ApplicationHandler::window_event`) | macOS AppKit/winit -> `NativeApp` -> `RogerAppHandler` -> `Input::translate` | Keyboard, mouse, scroll, IME, file DnD, focus/occluded, moved/resized/scale, close, `RedrawRequested` |
| `AppUserEvent` | `winit::EventLoopProxy<AppUserEvent>` | Async workers / `AccessKitBridge` / `roger-shell` -> `NativeApp` & `RogerAppHandler` | `Wake`, `ImageReady`, `Native(NativeAppEvent)`, `Accessibility(A11yEvent)` |
| `NativeAppEvent` | `AppUserEvent::Native(...)` | `roger-shell` / `HubManager` / `Updater` / `capture` / FIFO / stdin -> `NativeApp` | `Session(SessionId, NativeEvent)`, `Menu(MenuCommand)`, `ContextMenu`/`ContextMenuClosed`, `ToggleQuickEntry`, `DockClicked`, `Swiped(ShellAction)`, `OpenedAgain`, `NotificationClicked(Option<chat_id>)`, `AppUpdate`/`UpdateChecked`/`UpdateDialogAnswered`, `Hub(HubMessage)`, `Step(Result<Option<TestStep>>)`, `ImageFetched`, `FileFetched`, `WebSnapshotReady`, `RecordingFinished` |
| `NativeEvent` | `NativeAppEvent::Session` -> `AppState::apply_native_event` | `NativeApp` / `roger-shell` -> `RogerAppHandler` -> `AppState` | `FilesPicked`, `DirectoryPicked`, `Info`, `Failed`, `Saved`, `QuickEntry(QuickEntryStatus)`, `AppUpdate(AppUpdateStatus)`, `PerfSample`, `WindowFocused`, `Web(WebEvent)`, `Capture(CaptureStatus)` |
| `WebEvent` (`WebEventKind`) | `WKWebView` delegate / JS `postMessage` -> `NativeEvent::Web` | `roger-shell::web::WebHost` -> `RogerAppHandler` -> `AppState` | `{ surface_id, kind: Loaded \| Failed(String) \| Message(json) \| Entered \| Left(PageExit) }` |
| `A11yCommand` | `AppUserEvent::Accessibility` -> `AccessKitBridge::command` -> `Input::assist` | macOS VoiceOver/AccessKit -> `RogerAppHandler` -> `Interaction` / `UiAction` | `Focus(id)`, `Press(id)`, `Reveal(id)`, `Select { id, anchor, head }`, `ReplaceSelection { id, text }`, `SetText { id, text }` |
| `MenuCommand` | `NativeAppEvent::{Menu,ContextMenu}` (`roger-shell/menu.rs`) | macOS AppKit menu / context menu -> `gui/native/menu.rs` -> `EditCommand` / `UiAction` | `CheckForUpdates`, `Setup`, `Settings`, `Quit`, `NewRequest`, `NewWindow`, `Close`, `Undo`/`Redo`/`Cut`/`Copy`/`Paste`/`PasteAndMatchStyle`/`Delete`/`SelectAll`, `Search`, `ToggleThreads`, `StopReply`, `Reload`, `ActualSize`/`ZoomIn`/`ZoomOut`, `ToggleFullscreen`, `KeyboardShortcuts`, `OpenLink`/`CopyLink`, `Correct(u8)`/`IgnoreSpelling`/`LearnSpelling` |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `Arrival::Link(LinkEvent)` | `tokio::sync::mpsc::unbounded_channel` + `WakeCallback` (`gui/effects.rs`) | `BackendLink` WS task -> `RogerAppHandler::drain_live_events` -> `AppState` | `Status(ConnectionStatus)`, `Server(ServerEvent)`, `Resynced(StateSnapshotBundle)`, `ResyncFailed` |
| `Arrival::Answer(Answer)` | `tokio::sync::mpsc::unbounded_channel` + `WakeCallback` (`gui/effects.rs`) | `BackendLink` HTTP/SSE/upload tasks -> `RogerAppHandler::drain_live_events` -> `AppState` | `Loaded(Result<StateSnapshotBundle>)`, `Finished(ApiCommand, Result<ApiResponse>, elapsed_ms)`, `Streamed(id, target, StreamEvent)`, `StreamEnded(id, target, Result)`, `Uploaded { draft, key, result }` |
| `HubMessage` (`HubEventKind`) | `NativeAppEvent::Hub` (`gui/hub.rs`, generation-gated) | `HubManager` async tasks -> `NativeApp` -> `AppState::apply_hub_event` | `kind`: `TokenStatus` \| `Test` \| `Connect` \| `Poll` \| `Sync`, `generation`, `event: HubEvent` |
| `BackendEvent` | `std::sync::mpsc` + `WakeCallback` (`backend/mod.rs`) | `Supervisor` -> `NativeApp` / `BackendEvent::apply(&mut AppState)` | `DevStatus(DevBackendStatus)`, `DevReload { resumed_threads, status }`, `ViewsBuilt` (reloads `HotViewEngine`), `ApplyReady` (triggers safe-point check), `Running` / `Stopped(reason)` (clears or shows the "Roger's backend stopped" banner), `RestartApp` (exits loop for `exec` handover) |
