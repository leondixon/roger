# Desktop UI & Shell — Sub-Domains & Events

Native Rust GPU desktop client, pure view/widget stack, macOS native shell, backend/dev-reload supervisor, and off-screen headless test harness.
Global maps: [domain.md](../../domain.md) · [event.md](../../event.md)

## Owning Crates & Paths

- `crates/roger-core/src/` — shared UI primitives (`lib.rs`, `content.rs`, `document.rs`, `image_diff.rs`, `interaction.rs`, `native.rs`, `orbit.rs`, `web.rs`, and 23 `features/*` action enums)
- `crates/roger-tokens/src/lib.rs`, `tokens/default.toml` — TOML token bundle (`ThemeSet`, `AccentSet`, typography/radii/spacing/motion) and generation-tracked `TokenStore`
- `crates/roger-text/src/` — `FontEngine` (`font.rs`, `faces.rs`, `rich.rs`, `select.rs`), markdown & Slack mrkdwn (`markdown.rs`, `md/`, `slack_mrkdwn.rs`), syntax highlighter (`highlight.rs`, `highlight/langs.rs`), unified diffs (`diff.rs`), and composer tokenization (`composer.rs`)
- `crates/roger-layout/src/` — `taffy` layout solver & frame emitter (`element.rs`, `style.rs`, `solve.rs`, `emit.rs`, `floating.rs`, `editor.rs`, `interact.rs`, `text.rs`)
- `crates/roger-gpu/src/` — `wgpu` renderer (`device.rs`, `pipeline.rs`, `ui.wgsl`, `renderer/{mod,groups,instances}.rs`), glyph/image/sprite/icon caches (`atlas.rs`, `image.rs`, `image_diff.rs`, `icons.rs`, `sprites.rs`, `robot_faces.rs`, `path.rs`, `paint_hash.rs`), 2.5D orbit (`orbit25.rs`), off-screen renderer (`offscreen.rs`), and PNG/GIF/MP4 capture (`capture.rs`)
- `crates/roger-kit/src/` — reusable widgets (`controls.rs`, `surfaces.rs`, `primitives.rs`, `modal.rs`, `popover.rs`, `scroll.rs`, `editor.rs`, `rich.rs`, `rich_edit.rs`, `table.rs`, `code.rs`, `dnd.rs`, `focus.rs`, `motion.rs`, `selection.rs`, `terminal.rs`) and cross-frame `Interaction` state (`interaction.rs`)
- `crates/roger-views/src/` — pure view builders (`lib.rs`, `main_view.rs`, `quick_entry.rs`, `overlays.rs`), 17 feature view modules (`features/{artifacts,cards,chats,composer,define,diff,dock,guide,inspector,linear,orbit,settings,setup,shell,slack,status_chips,widgets}`), and C-ABI hot-reload exports (`abi.rs`)
- `crates/roger-shell/src/` — native macOS AppKit/Carbon/WebKit/AccessKit integration (`lib.rs`, `macos.rs`, `menu.rs`, `shortcut.rs`, `quick_entry.rs`, `notifications.rs`, `web/{mod,macos,diagram,media,unsupported}.rs`, `updater.rs`, `a11y.rs`, `clipboard.rs`, `dialogs.rs`, `files.rs`, `input.rs`, `keychain.rs`, `opener.rs`, `perf.rs`, `spelling.rs`, `url_policy.rs`, `window_state.rs`)
- `crates/roger-app/src/` — CLI & launch modes (`main.rs`), `flock`+FIFO single-instance lock (`instance.rs`), backend & dev-reload supervisor (`backend/{mod,dev_reload,process,env,crash_reports}.rs`), `HotViewEngine` (`hot_loader.rs`), GUI & headless host (`gui.rs`, `gui/{events,frame,input_dispatch,effects,hub,images,prefs,window,native.rs}`, `gui/native/{actions,capture,headless,menu,quick_entry,restart,safe_point,session,updates}.rs`), and input bridge (`input/mod.rs`)
- `crates/roger-test/src/lib.rs` — off-screen GPU `TestHarness<R: ViewRenderer>` and JSON `TestStep` script runner

## Sub-Domains

| Sub-Domain | Owning Paths | Responsibility | Core Types / State Machines |
|---|---|---|---|
| **Core UI Primitives** | `crates/roger-core/src/{lib,content,document,image_diff,interaction,native,orbit,web}.rs`, `features/*` | Shared geometry, paint/tree/hit/interaction/web/native contracts, orbit math, and action enums across all UI crates | `FrameOutput`, `PaintList`, `PaintCommand`, `UiTree`, `SemanticNode`, `HitRegion`, `FrameInteraction`, `InputEvent`, `UiAction`, `FeatureAction` (23 variants), `UiCommand`, `NativeAction`, `NativeEvent`, `WebSurface`, `WebEvent`, `HotViewRenderRequest`/`Response` (`HOT_VIEW_ABI_VERSION = 3`), `DevBackendStatus`/`DevBackendState`, `AppUpdateState`, `CaptureState` |
| **Design Tokens** | `crates/roger-tokens/src/lib.rs`, `tokens/default.toml` | Parses embedded/disk TOML tokens, resolves dark/light themes + 4 accents, hot-reloads on mtime/content change | `TokenBundle`, `TokenStore` (`RwLock` + monotonic `generation`), `ThemeSet`, `AccentSet` (`Indigo`/`Blue`/`Graphite`/`Amber`), `ResolvedTokens` |
| **Text, Markdown & Diffs** | `crates/roger-text/src/{font,faces,rich,select,markdown,slack_mrkdwn,highlight,diff,composer}.rs`, `crates/roger-text/src/md/` | System font loading, subpixel glyph rasterization & rich layout, markdown/mrkdwn parsing, table-driven lexer highlighting, unified diff & composer token scanning | `FontEngine` (`TextMeasurer` + `GlyphRasterizer`), `MdBlock`, `AlertKind`, `Language`/`TokenKind`, `DiffLine`/`DiffLineKind`, `TextBuffer`, `ComposerToken`/`ComposerTokenKind` |
| **Layout Solver** | `crates/roger-layout/src/{element,style,solve,emit,floating,editor,interact,text}.rs` | Converts `Element` trees into solved rects via `taffy`, positions anchored layers, wraps text/editors, emits `FrameOutput` | `Element`, `ElementKind`, `LayoutStyle`, `compute_frame()`, `Placement`/`Side`, `EditorSpec`, `ScrollSpec`, `LayerSpec`, `Effects`, `Interact` |
| **GPU Renderer & 2.5D Orbit** | `crates/roger-gpu/src/{device,pipeline,atlas,image,icons,sprites,robot_faces,path,orbit25,offscreen,capture,paint_hash}.rs`, `crates/roger-gpu/src/ui.wgsl`, `crates/roger-gpu/src/renderer/` | Instanced `wgpu` quad/SDF/text/path/image/group rendering, glyph atlas & backdrop baking, procedural 2.5D orbit scene, off-screen PNG & GIF/MP4 capture | `GpuDevice`, `UiRenderer`, `OffscreenRenderer`, `QuadInstance`, `GlyphAtlas`, `ImageStore`, `Orbit25Cache`, `FrameCapture`, `VideoEncoder` (`VideoFormat`) |
| **Reusable Widget Kit & Interaction** | `crates/roger-kit/src/{interaction,editor,rich_edit,scroll,popover,modal,controls,surfaces,primitives,code,rich,table,dnd,focus,motion,selection,terminal}.rs` | Stateless widget builders + cross-frame UI state (`Interaction`): focus rings, rich/plain editors + undo/IME, virtual/sticky scroll, popovers/tooltips, DnD, motions, VT100 terminal | `Interaction` (`FocusState`, `Editors`, `Scrolls`, `Popovers`, `DragState`, `Motions`, `PageSelection`, `Capture`), `Host`, `Response`, `KitSnapshot`, `EditCommand`, `EditState`, `Clipboard`/`MemoryClipboard`, `Terminal` (`alacritty_terminal`) |
| **Pure Feature Views & Hot-Reload Dylib** | `crates/roger-views/src/{lib,main_view,quick_entry,overlays,abi}.rs`, `features/*` (17 modules) | Pure `AppState` + `Interaction` -> `Element` -> `FrameOutput` builders for Main & QuickEntry; C-ABI JSON entrypoint for live `libroger_views.dylib` swapping | `render_view()`, `render_view_with()`, `render_request()`, `RenderCtx`, C exports `roger_views_{abi_version,warmup,render_json,free_buf}` (`SNAPSHOT_CACHE` keyed by `snapshot_key`) |
| **Native macOS Shell** | `crates/roger-shell/src/{lib,macos,menu,shortcut,quick_entry,notifications,updater,a11y,clipboard,dialogs,files,keychain,opener,perf,spelling,url_policy,window_state}.rs`, `crates/roger-shell/src/web/` | AppKit window chrome/traffic lights/swipes/dock clicks, app & context menus, Carbon `RegisterEventHotKey`, QuickEntry lifecycle, `UNUserNotificationCenter`, sandboxed `WKWebView`, zip auto-updater, AccessKit bridge | `WindowConfig`/`WindowRole`, `AppMenu`/`MenuCommand`, `GlobalShortcut`/`Accelerator`, `QuickEntryShortcut`/`QuickEntryVisibility`, `Notifier`/`Notification`, `WebHost`/`WebBackend` (`HTML_CSP`), `Updater`, `AccessKitBridge`/`A11yTree`/`A11yCommand`, `ClipboardBridge`, `SecretStore` |
| **App Host, Backend Supervisor & Hot-Loader** | `crates/roger-app/src/{main,instance,hot_loader}.rs`, `backend/*`, `gui.rs`, `gui/*`, `gui/native/*`, `input/mod.rs` | CLI & launch modes (`Demo`/`Snapshot`/`Attach`/`Supervised`), `flock`+FIFO single-instance lock, backend child supervision & dev auto-rebuild/safe-point restart handover, zero-copy/dylib view loader, winit/headless loop, async `BackendLink` & `HubManager` | `NativeApp`, `RogerAppHandler`, `Input`, `HotViewEngine`, `BackendHandle`/`Supervisor`/`DevProgress`, `InstanceLock`, `BackendLink`, `HubManager`, `SafePointBlocker`, `Restart`, `Offscreen`, `HeadlessOptions`, `SharedPrefs` |
| **Off-Screen Headless Test Harness** | `crates/roger-test/src/lib.rs` | Deterministic off-screen rendering & interaction driver for integration tests and `roger-app --demo test {tree,shot,script}` (live `--headless --stdin-steps` via `gui/native/headless.rs`) | `TestHarness<R: ViewRenderer>`, `ViewRenderer`/`FnViewRenderer`, `TestStep` (JSON-tagged ops), `TestRunSummary`, `assert_node()`, `point_on()` |

## Sub-Domain Wiring

```text
winit WindowEvent / NativeAppEvent / TestStep
   │
   ▼
roger-app (NativeApp -> RogerAppHandler -> Input::translate)
   ├──▶ roger-kit::Interaction::handle ──▶ UiAction ──▶ roger-state::AppState
   │       BackendEffect ─┬─ Api/Stream/Socket ──▶ BackendLink ──▶ roger-backend
   │                      ├─ Native/Hub/Prefs  ──▶ NativeApp ──▶ roger-shell / HubManager
   │                      ├─ Ui(UiCommand)     ──▶ Interaction::command
   │                      └─ Reload* / Dev*    ──▶ TokenStore / HotViewEngine / Supervisor
   ▼
HotViewEngine (static or libroger_views.dylib) -> roger-views -> roger-kit -> roger-layout (taffy/text)
   ──▶ FrameOutput ──▶ roger-gpu (UiRenderer/Offscreen) + roger-shell (WebHost + AccessKitBridge)
```

- **Multi-pass settle & frame sync:** `RogerAppHandler::layout_now` runs `Interaction::settle` (up to `MAX_PASSES = 5`) against `HotViewEngine::render`, syncs `AccessKitBridge`, `WebHost` (`WebSurface::visible_regions` with `occluders_after` hole subtraction), IME caret rect, and paints `FrameOutput::paint_list` via `UiRenderer` or `OffscreenRenderer`.
- **Frame pacing & stream coalescing:** `gui/events.rs` + `gui/input_dispatch.rs` coalesce `TaskProgress` and minor `TaskUpdated` at `STREAM_COALESCE_INTERVAL` (100 ms), pulse frames at `PULSE_INTERVAL` (80 ms), hot-reload checks at `HOT_CHECK_INTERVAL` (500 ms), and wake winit via `EventLoopProxy<AppUserEvent>`.
- **Zero-copy -> hot-dylib view loading:** `HotViewEngine::zero_copy_with_hot_watch` calls `roger_views::render_view_with` directly until `libroger_views.dylib` is rebuilt; on rebuild it stages a copy, checks `HOT_VIEW_ABI_VERSION == 3`, caches `AppState` across frames via `snapshot_key`, and unloads the previous dylib off-thread.
- **Dev auto-reload & safe-point restart (`DevBackendState`):** `backend/dev_reload.rs` watches `Cargo.{toml,lock}` + `crates/*/src/*.{rs,wgsl}` and routes edits to `DevBuildTarget::{Views, Backend, App}` (`Clean` -> `Stale` -> `Building` -> `WaitingSafePoint` -> `Reloading` -> `Clean` | `Error`). `App` restarts wait on `safe_point.rs` (`SafePointBlocker`: IME, pointer/drag, native menu/picker, recording/encoding, in-flight mutation, 1200 ms typing quiet window) before handing the live backend child + serialized `Carried` window/kit state (`Restart`) across `exec` (`process.rs::Handover`), protected by a 15 s crash-loop guard.
- **Native shell state machines:**
  - `QuickEntryVisibility`: `show` -> `focus` -> `hide`/`blur` (returns focus to prior app unless Roger was active) -> `should_close` after 5 min idle when empty.
  - `Updater` (`AppUpdateState`): `Idle` -> `Checking` -> `UpToDate` | `Available` -> `Downloading` (SHA-512 verified zip) -> `Ready` -> `SWAP_SCRIPT` bundle replace | `Error`.
  - `FrameCapture` (`CaptureState`): `Idle` -> `Recording` -> `Encoding` -> `Idle` (compositing `WebHost` PNG snapshots on top of GPU frames).
  - `BackendLink` (`gui/effects.rs`): tracks active SSE streams by monotonic `id` per `StreamTarget`, dropping stale chunks after `StopStream` or superseding stream.
  - `HubManager` (`gui/hub.rs`): generation-gates `Test` vs `Poll`/`Sync`/`Connect` replies, re-pushes `SyncHubConfig` from Keychain on backend reconnect, and polls at visible vs background intervals with exponential backoff.
- **Headless safety:** `main.rs::is_headless` enables headless mode (AppKit `ActivationPolicy::Prohibited`, `OffscreenRenderer`, `MemoryClipboard`, `headless::is_allowed` request filter) when `--headless`, `ROGER_HEADLESS=1`, or agent session env vars (`ROGER_SESSION_TOKEN`, `CLAUDECODE`, `CODEX_SANDBOX`, `CURSOR_AGENT`, `GEMINI_CLI`) are present unless `--show` is passed.
- **Enforced crate boundaries (`scripts/lint-boundaries.py` `CRATE_ALLOWED`):**
  - `roger-core` -> `roger-protocol` only; `{roger-tokens, roger-text, roger-layout, roger-gpu, roger-shell}` -> `{roger-protocol, roger-core}` only.
  - `roger-kit` -> `{protocol, core, tokens, text, layout}` (**no** `gpu`, `shell`, `state`, `views`).
  - `roger-views` -> `{protocol, sync, core, tokens, text, layout, kit, state}` (**no** `gpu`, `shell`).
  - `roger-test` -> `{protocol, sync, core, tokens, text, layout, gpu, kit, state}` (**no** `views`, `shell`; view rendering is injected via `ViewRenderer`).
  - `roger-app` -> desktop/client crates only (**zero** dependencies on `roger-backend*`, `roger-db`, `roger-workspace`, `roger-runtime`, `roger-integrations`, or `roger-creator`).

## Condensed Events

### Produced (Desktop UI -> Client State / Native Shell / Backend)

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `InputEvent` | Direct call (`Input::translate` -> `Interaction::handle`) | `roger-app/input` -> `roger-kit::Interaction` | `PointerMove`, `PointerDown`/`Up`, `PointerLeave`, `Scroll`, `TextInput`, `KeyDown`, `Ime(ImeEvent)`, `Files{Hover,Drop,Leave}`, `Page{Entered,Left}`, `WindowFocus`, `Resize` |
| `UiAction` | `Response.actions` / shortcuts / menus -> `RogerAppHandler::dispatch_action` | `roger-kit` / `roger-views` / `roger-app` -> `AppState::apply_action` | Top-level UI intents, `Feature(FeatureAction)` (23 sub-enums), `Run(ApiCommand)`, `Stream(StreamCommand)`, `StopStream(StreamTarget)`, `Native(NativeAction)`, `Ui(UiCommand)` |
| `UiCommand` | `BackendEffect::Ui` / `Input::assist` -> `Interaction::command` | `AppState` / `roger-app/input` -> `roger-kit::Interaction` | `{Open,Toggle,Close}Popover`, `Focus`, `ScrollIntoView`, `ScrollToEnd`, `ScrollToRow`, `ScrollToText`, `InsertText`, `ClearSelection`, `DismissTrigger` |
| `NativeRequest` | Per-session `Vec<NativeRequest>` drained by `NativeApp` | `RogerAppHandler` -> `NativeApp` -> `roger-shell` / `HubManager` / `SharedPrefs` | `Action(NativeAction)`, `Notify(ChatNotification)`, `ToggleQuickEntry`, `HideQuickEntry`, `ContextMenu`, `SubmitQuickEntry(QuickMessage)`, `SavePrefs`, `Hub(HubEffect)`, `Close` |
| `NativeAction` | Inside `NativeRequest::Action` | `AppState` (`BackendEffect::Native`) -> `NativeApp` (`gui/native/actions.rs`) | `OpenExternal`/`OpenPath`/`RevealInFinder`, `CopyText`/`CopyImage`, `SaveAttachment`, `PickFiles`/`PickDirectory`, `SetQuickEntry`, `{CheckFor,Download,Install}Update`, `WatchPerf`, `EnterPage`, `PostWebMessage`, `CaptureScreenshot`, `ToggleScreenRecording` |
| `ClientWsMessage` / `ApiCommand` / `StreamCommand` | `BackendEffect` -> `BackendLink::run` (Tokio) | `RogerAppHandler` -> `roger-state::BackendClient` -> `roger-backend` | Outbound `/api/ws` messages, REST requests (`Api`/`Batch`), SSE streams (`Stream`/`StopStream`), attachment `Upload`, `RefreshBootstrap`, `Reconnect` |

### Consumed (OS / Native Shell / Client State / Supervisor -> Desktop UI)

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `winit::WindowEvent` | `winit` event loop (`ApplicationHandler::window_event`) | macOS AppKit/winit -> `NativeApp` -> `RogerAppHandler` -> `Input::translate` | Keyboard, mouse, scroll, IME, file DnD, focus/occluded, moved/resized/scale, close, `RedrawRequested` |
| `AppUserEvent` | `winit::EventLoopProxy<AppUserEvent>` | Async workers / `AccessKitBridge` / `roger-shell` -> `NativeApp` & `RogerAppHandler` | `Wake`, `ImageReady`, `Native(NativeAppEvent)`, `Accessibility(A11yEvent)` |
| `NativeAppEvent` | `AppUserEvent::Native(...)` | `roger-shell` / `HubManager` / `Updater` / `capture` / FIFO / stdin -> `NativeApp` | `Session(SessionId, NativeEvent)`, `Menu(MenuCommand)`, `ContextMenu`/`ContextMenuClosed`, `ToggleQuickEntry`, `DockClicked`, `Swiped(ShellAction)`, `OpenedAgain`, `NotificationClicked(Option<chat_id>)`, `AppUpdate`/`UpdateChecked`/`UpdateDialogAnswered`, `Hub(HubMessage)`, `Step(Result<Option<TestStep>>)`, `ImageFetched`, `FileFetched`, `WebSnapshotReady`, `RecordingFinished` |
| `NativeEvent` | `NativeAppEvent::Session` -> `AppState::apply_native_event` | `NativeApp` / `roger-shell` -> `RogerAppHandler` -> `AppState` | `FilesPicked`, `DirectoryPicked`, `Info`, `Failed`, `Saved`, `QuickEntry(QuickEntryStatus)`, `AppUpdate(AppUpdateStatus)`, `PerfSample`, `WindowFocused`, `Web(WebEvent)`, `Capture(CaptureStatus)` |
| `WebEvent` (`WebEventKind`) | `WKWebView` delegate / JS `postMessage` -> `NativeEvent::Web` | `roger-shell::web::WebHost` -> `RogerAppHandler` -> `AppState` | `{ surface_id, kind: Loaded \| Failed(String) \| Message(json) \| Entered \| Left(PageExit) }` |
| `A11yCommand` | `AppUserEvent::Accessibility` -> `AccessKitBridge::command` -> `Input::assist` | macOS VoiceOver/AccessKit -> `RogerAppHandler` -> `Interaction` / `UiAction` | `Focus(id)`, `Press(id)`, `Reveal(id)`, `Select { id, anchor, head }`, `ReplaceSelection { id, text }`, `SetText { id, text }` |
| `MenuCommand` | `NativeAppEvent::{Menu,ContextMenu}` (`roger-shell/menu.rs`) | macOS AppKit menu / context menu -> `gui/native/menu.rs` -> `EditCommand` / `UiAction` | `CheckForUpdates`, `Setup`, `Settings`, `Quit`, `NewRequest`, `NewWindow`, `Close`, `Undo`/`Redo`/`Cut`/`Copy`/`Paste`/`PasteAndMatchStyle`/`Delete`/`SelectAll`, `Search`, `ToggleThreads`, `StopReply`, `Reload`, `ActualSize`/`ZoomIn`/`ZoomOut`, `ToggleFullscreen`, `KeyboardShortcuts`, `OpenLink`/`CopyLink`, `Correct(u8)`/`IgnoreSpelling`/`LearnSpelling` |
| `EditCommand` | `editor::command_for_key` / `gui/native/menu.rs::edit_command` | Keyboard / AppKit menu -> `roger-app/input` -> `roger-kit::editor` | `Move { motion, extend }`, `Delete(Motion)`, `Newline`, `Submit`, `DeleteSelection`, `SelectAll`, `Copy`/`Cut`/`Paste`/`PasteText`, `Undo`/`Redo`, `ToggleStyle(InlineStyle)`, `Kill`/`Yank`/`Transpose` |

### Internal / Host Channels (`roger-app` & `roger-test`)

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `Arrival::Link(LinkEvent)` | `tokio::sync::mpsc::unbounded_channel` + `WakeCallback` (`gui/effects.rs`) | `BackendLink` WS task -> `RogerAppHandler::drain_live_events` -> `AppState` | `Status(ConnectionStatus)`, `Server(ServerEvent)`, `Resynced(StateSnapshotBundle)`, `ResyncFailed` |
| `Arrival::Answer(Answer)` | `tokio::sync::mpsc::unbounded_channel` + `WakeCallback` (`gui/effects.rs`) | `BackendLink` HTTP/SSE/upload tasks -> `RogerAppHandler::drain_live_events` -> `AppState` | `Loaded(Result<StateSnapshotBundle>)`, `Finished(ApiCommand, Result<ApiResponse>, elapsed_ms)`, `Streamed(id, target, StreamEvent)`, `StreamEnded(id, target, Result)`, `Uploaded { draft, key, result }` |
| `HubMessage` (`HubEventKind`) | `NativeAppEvent::Hub` (`gui/hub.rs`, generation-gated) | `HubManager` async tasks -> `NativeApp` -> `AppState::apply_hub_event` | `kind`: `TokenStatus` \| `Test` \| `Connect` \| `Poll` \| `Sync`, `generation`, `event: HubEvent` |
| `BackendEvent` | `std::sync::mpsc` + `WakeCallback` (`backend/mod.rs`) | `Supervisor` -> `NativeApp` / `BackendEvent::apply(&mut AppState)` | `DevStatus(DevBackendStatus)`, `DevReload { resumed_threads, status }`, `ViewsBuilt` (reloads `HotViewEngine`), `ApplyReady` (triggers safe-point check), `RestartApp` (exits loop for `exec` handover) |
| `TestStep` | JSON file (`roger-app test script`) or NDJSON stdin (`--headless --stdin-steps`) | `roger-test` / `gui/native/headless.rs` -> `TestHarness` / `NativeApp` | Pointer (`click`, `click_point`, `double_click`, `right_click`, `shift_click`, `cmd_click`, `hover`, `pointer_{down,up,leave}`, `drag`, `drop_files`, `scroll`), text/keys/IME (`type_text`, `press_key`, `ime_{preedit,commit}`), state (`wait`, `set_{theme,accent,view_mode,time}`, `reload_tokens`), assertions (`assert_{node,absent,focus}`), capture (`shot`, `record_frames`, `dump_tree`) |
