# Workspace File Access & PTY Terminals — Sub-Domain

Part of [Workspace & Persistence](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-backend/src/workspace/{locate,markdown_files,terminal}.rs`

## Core Types

`ResolvedChatFile`, `ReadMarkdownError`, `ChatFileContext`, `TerminalManager`, `CreateTerminalReq`, `CommandSessionParams`, `TerminalSessionInfo`, `TerminalBufferResponse`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `terminal:output` (`TerminalOutput`) | `EventHub` -> `/api/ws` | `workspace/terminal.rs` (PTY reader thread) -> `roger-state` | `{ id, data_b64 }` (base64 PTY stdout/stderr chunk; also appended to 256 KB scrollback) |
| `terminal:exit` (`TerminalExit`) | `EventHub` -> `/api/ws` | `workspace/terminal.rs` (PTY reader thread) -> `roger-state` | `{ id, exit_code: Option<i32> }` (temp script removed before publish) |
