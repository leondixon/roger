# Native macOS Shell — Sub-Domain

Part of [Desktop UI & Shell](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-shell/src/{lib,macos,menu,shortcut,quick_entry,notifications,updater,a11y,clipboard,dialogs,files,hub_token,legacy_keychain,opener,perf,spelling,url_policy,window_state}.rs`, `crates/roger-shell/src/web/`

## Core Types

`WindowConfig`/`WindowRole`, `AppMenu`/`MenuCommand`, `GlobalShortcut`/`Accelerator`, `QuickEntryShortcut`/`QuickEntryVisibility`, `Notifier`/`Notification`, `WebHost`/`WebBackend` (`HTML_CSP`), `Updater`, `AccessKitBridge`/`A11yTree`/`A11yCommand`, `ClipboardBridge`, `SecretStore`

## Events

No events of its own.
