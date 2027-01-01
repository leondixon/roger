# Desktop UI & Shell — Domain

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
- `crates/roger-shell/src/` — native macOS AppKit/Carbon/WebKit/AccessKit integration (`lib.rs`, `macos.rs`, `menu.rs`, `shortcut.rs`, `quick_entry.rs`, `notifications.rs`, `web/{mod,macos,diagram,media,unsupported}.rs`, `updater.rs`, `a11y.rs`, `clipboard.rs`, `dialogs.rs`, `files.rs`, `input.rs`, `hub_token.rs`, `opener.rs`, `perf.rs`, `spelling.rs`, `url_policy.rs`, `window_state.rs`)
- `crates/roger-app/src/` — CLI & launch modes (`main.rs`), `flock`+FIFO single-instance lock (`instance.rs`), backend & dev-reload supervisor (`backend/{mod,dev_reload,process,env,crash_reports}.rs`), `HotViewEngine` (`hot_loader.rs`), GUI & headless host (`gui.rs`, `gui/{events,frame,input_dispatch,effects,hub,images,prefs,window,native.rs}`, `gui/native/{actions,capture,headless,menu,quick_entry,restart,safe_point,session,updates}.rs`), and input bridge (`input/mod.rs`)
- `crates/roger-test/src/lib.rs` — off-screen GPU `TestHarness<R: ViewRenderer>` and JSON `TestStep` script runner

## Sub-Domains

| Sub-Domain | Responsibility |
|---|---|
| [**Core UI Primitives**](core-ui-primitives/domain.md) | Shared geometry, paint/tree/hit/interaction/web/native contracts, orbit math, and action enums across all UI crates |
| [**Design Tokens**](design-tokens/domain.md) | Parses embedded/disk TOML tokens, resolves dark/light themes + 4 accents, hot-reloads on mtime/content change |
| [**Text, Markdown & Diffs**](text-markdown-diffs/domain.md) | System font loading, subpixel glyph rasterization & rich layout, markdown/mrkdwn parsing, table-driven lexer highlighting, unified diff & composer token scanning |
| [**Layout Solver**](layout-solver/domain.md) | Converts `Element` trees into solved rects via `taffy`, positions anchored layers, wraps text/editors, emits `FrameOutput` |
| [**GPU Renderer & 2.5D Orbit**](gpu-renderer-orbit/domain.md) | Instanced `wgpu` quad/SDF/text/path/image/group rendering, glyph atlas & backdrop baking, procedural 2.5D orbit scene, off-screen PNG & GIF/MP4 capture |
| [**Reusable Widget Kit & Interaction**](reusable-widget-kit-interaction/domain.md) | Stateless widget builders + cross-frame UI state (`Interaction`): focus rings, rich/plain editors + undo/IME, virtual/sticky scroll, popovers/tooltips, DnD, motions, VT100 terminal |
| [**Pure Feature Views & Hot-Reload Dylib**](pure-feature-views-hot-reload-dylib/domain.md) | Pure `AppState` + `Interaction` -> `Element` -> `FrameOutput` builders for Main & QuickEntry; C-ABI JSON entrypoint for live `libroger_views.dylib` swapping |
| [**Native macOS Shell**](native-macos-shell/domain.md) | AppKit window chrome/traffic lights/swipes/dock clicks, app & context menus, Carbon `RegisterEventHotKey`, QuickEntry lifecycle, `UNUserNotificationCenter`, sandboxed `WKWebView`, zip auto-updater, AccessKit bridge |
| [**App Host, Backend Supervisor & Hot-Loader**](app-host-backend-supervisor-hot-loader/domain.md) | CLI & launch modes (`Demo`/`Snapshot`/`Attach`/`Supervised`), `flock`+FIFO single-instance lock, backend child supervision & dev auto-rebuild/safe-point restart handover, zero-copy/dylib view loader, winit/headless loop, async `BackendLink` & `HubManager` |
| [**Off-Screen Headless Test Harness**](off-screen-headless-test-harness/domain.md) | Deterministic off-screen rendering & interaction driver for integration tests and `roger-app --demo test {tree,shot,script}` (live `--headless --stdin-steps` via `gui/native/headless.rs`) |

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
- **Backend restarts:** the supervisor restarts a backend that dies, up to 3 times in a row; a run of 60 s or more resets the count. When it gives up it publishes `BackendEvent::Stopped`, and the app shows a banner whose **Restart** button (`ShellAction::RestartBackend` -> `BackendEffect::RestartBackend`) starts the count again.
- **Dev auto-reload & safe-point restart (`DevBackendState`):** `backend/dev_reload.rs` watches `Cargo.{toml,lock}` + `crates/*/src/*.{rs,wgsl}` and routes edits to `DevBuildTarget::{Views, Backend, App}` (`Clean` -> `Stale` -> `Building` -> `WaitingSafePoint` -> `Reloading` -> `Clean` | `Error`). `App` restarts wait on `safe_point.rs` (`SafePointBlocker`: IME, pointer/drag, native menu/picker, recording/encoding, in-flight mutation, 1200 ms typing quiet window) before handing the live backend child + serialized `Carried` window/kit state (`Restart`) across `exec` (`process.rs::Handover`), protected by a 15 s crash-loop guard.
- **Native shell state machines:**
  - `QuickEntryVisibility`: `show` -> `focus` -> `hide`/`blur` (returns focus to prior app unless Roger was active) -> `should_close` after 5 min idle when empty.
  - `Updater` (`AppUpdateState`): `Idle` -> `Checking` -> `UpToDate` | `Available` -> `Downloading` (SHA-512 verified zip) -> `Ready` -> `SWAP_SCRIPT` bundle replace | `Error`.
  - `FrameCapture` (`CaptureState`): `Idle` -> `Recording` -> `Encoding` -> `Idle` (compositing `WebHost` PNG snapshots on top of GPU frames).
  - `BackendLink` (`gui/effects.rs`): tracks active SSE streams by monotonic `id` per `StreamTarget`, dropping stale chunks after `StopStream` or superseding stream.
  - `HubManager` (`gui/hub.rs`): generation-gates `Test` vs `Poll`/`Sync`/`Connect` replies, keeps the hub or `rgd_` device token in `<data_dir>/hub_token` (`0600`; memory only when headless), re-pushes `SyncHubConfig` from it on backend reconnect, sends nothing when the token can't be read (`SecretStoreError`), and polls at visible vs background intervals with exponential backoff.
- **Headless safety:** `main.rs::is_headless` enables headless mode (AppKit `ActivationPolicy::Prohibited`, `OffscreenRenderer`, `MemoryClipboard`, `headless::is_allowed` request filter) when `--headless`, `ROGER_HEADLESS=1`, or agent session env vars (`ROGER_SESSION_TOKEN`, `CLAUDECODE`, `CODEX_SANDBOX`, `CURSOR_AGENT`, `GEMINI_CLI`) are present unless `--show` is passed.
- **Enforced crate boundaries (`scripts/lint-boundaries.py` `CRATE_ALLOWED`):**
  - `roger-core` -> `roger-protocol` only; `{roger-tokens, roger-text, roger-layout, roger-gpu, roger-shell}` -> `{roger-protocol, roger-core}` only.
  - `roger-kit` -> `{protocol, core, tokens, text, layout}` (**no** `gpu`, `shell`, `state`, `views`).
  - `roger-views` -> `{protocol, sync, core, tokens, text, layout, kit, state}` (**no** `gpu`, `shell`).
  - `roger-test` -> `{protocol, sync, core, tokens, text, layout, gpu, kit, state}` (**no** `views`, `shell`; view rendering is injected via `ViewRenderer`).
  - `roger-app` -> desktop/client crates only (**zero** dependencies on `roger-backend*`, `roger-db`, `roger-workspace`, `roger-runtime`, `roger-integrations`, or `roger-creator`).

### Links

| From -> To | Seam / Contract | Purpose |
|---|---|---|
| `core-ui-primitives` -> `layout-solver` & `gpu-renderer-orbit` | `FrameOutput`, `PaintList`, `TextMeasurer`, `GlyphRasterizer` | Shared geometry, paint and text contracts between solving and drawing |
| `core-ui-primitives` -> `native-macos-shell` | `NativeAction`, `UiTree`, `WebSurface` | Platform-neutral contracts the AppKit shell implements |
| `design-tokens` -> `pure-feature-views-hot-reload-dylib` & `app-host-backend-supervisor-hot-loader` | `TokenBundle`, `TokenStore` | Resolved themes and accents for view building and token hot-reload |
| `text-markdown-diffs` -> `layout-solver` & `gpu-renderer-orbit` | `FontEngine` as `TextMeasurer` / `GlyphRasterizer` | Measure text while solving and rasterize glyphs while drawing |
| `text-markdown-diffs` -> `reusable-widget-kit-interaction` | `md`, `slack_mrkdwn`, `highlight`, `diff`, `select` | Parsed rich text, code and diffs for widgets |
| `reusable-widget-kit-interaction` -> `layout-solver` | `Element` trees | Widgets describe layout for the solver |
| `reusable-widget-kit-interaction` -> `pure-feature-views-hot-reload-dylib` | Widget builders, `Interaction` state | Feature views compose kit widgets |
| `pure-feature-views-hot-reload-dylib` -> `layout-solver` | `compute_frame()` | Solve the view tree into `FrameOutput` |
| `app-host-backend-supervisor-hot-loader` <-> `reusable-widget-kit-interaction` | `InputEvent` / `UiAction`, `UiCommand` | Route input into interaction state and actions back to the host |
| `app-host-backend-supervisor-hot-loader` <-> `pure-feature-views-hot-reload-dylib` | `HotViewEngine`, `HotViewRenderRequest`/`Response` | Render frames statically or through the reloaded dylib |
| `app-host-backend-supervisor-hot-loader` -> `gpu-renderer-orbit` | `UiRenderer` / `OffscreenRenderer`, `paint_list` | Paint each frame on screen or off screen |
| `app-host-backend-supervisor-hot-loader` <-> `native-macos-shell` | `NativeRequest` / `NativeAppEvent`, `WebHost`, `AccessKitBridge` | Drive macOS integrations and receive OS events |
| `app-host-backend-supervisor-hot-loader` -> `off-screen-headless-test-harness` | `TestHarness`, `TestStep`, `ViewRenderer` | `--demo test` and headless stdin steps, with view rendering injected |
| `off-screen-headless-test-harness` -> `gpu-renderer-orbit` & `reusable-widget-kit-interaction` | `OffscreenRenderer`, `Interaction` | Deterministic rendering and interaction for tests |
| `client-protocol/wire-dtos-event-schema` -> `core-ui-primitives` & `pure-feature-views-hot-reload-dylib` | `roger-protocol` DTOs | Wire types referenced by shared UI contracts and views |
| `client-protocol/client-store-reducers` <-> `app-host-backend-supervisor-hot-loader` | `UiAction` / `BackendEffect` | Apply actions to `AppState` and run the resulting effects |
| `client-protocol/client-store-reducers` -> `pure-feature-views-hot-reload-dylib` | `AppState` | Views are pure functions of client state |
| `app-host-backend-supervisor-hot-loader` <-> `client-protocol/backend-transport-client` | `BackendClient`, `BackendLink`, `HubManager` | REST, SSE, WS and hub traffic |
| `app-host-backend-supervisor-hot-loader` -> `client-protocol/local-preferences` | `SharedPrefs`, `UiPrefs` | Persist preferences shared by every window |
| `app-host-backend-supervisor-hot-loader` -> `workspace-persistence/eventhub-server-bootstrap` | `roger-backend` child process | Spawn, supervise and hand over the local backend |

## Condensed Events

Events are documented with the sub-domain that owns them.

- [Core UI Primitives](core-ui-primitives/domain.md#events)
- [Design Tokens](design-tokens/domain.md#events)
- [Text, Markdown & Diffs](text-markdown-diffs/domain.md#events)
- [Layout Solver](layout-solver/domain.md#events)
- [GPU Renderer & 2.5D Orbit](gpu-renderer-orbit/domain.md#events)
- [Reusable Widget Kit & Interaction](reusable-widget-kit-interaction/domain.md#events)
- [Pure Feature Views & Hot-Reload Dylib](pure-feature-views-hot-reload-dylib/domain.md#events)
- [Native macOS Shell](native-macos-shell/domain.md#events)
- [App Host, Backend Supervisor & Hot-Loader](app-host-backend-supervisor-hot-loader/domain.md#events)
- [Off-Screen Headless Test Harness](off-screen-headless-test-harness/domain.md#events)
