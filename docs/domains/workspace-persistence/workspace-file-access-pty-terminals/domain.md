# Workspace File Access & PTY Terminals — Sub-Domain

Part of [Workspace & Persistence](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-coordination/src/workspace/markdown_files.rs`, `crates/roger-runtime/src/{locate,terminal}.rs`

## Core Types

`ResolvedChatFile`, `ReadMarkdownError`, `ChatFileContext`, `TerminalManager`, `CreateTerminalReq`, `CommandSessionParams`, `TerminalSessionInfo`, `TerminalBufferResponse`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `terminal:output` (`TerminalOutput`) | `EventHub` -> `/api/ws` | `workspace/terminal.rs` (PTY reader thread) -> `roger-state` | `{ id, data_b64 }` (base64 PTY stdout/stderr chunk; also appended to 256 KB scrollback) |
| `terminal:exit` (`TerminalExit`) | `EventHub` -> `/api/ws` | `workspace/terminal.rs` (PTY reader thread) -> `roger-state` | `{ id, exit_code: Option<i32> }` (temp script removed before publish) |

## Terminal Sessions

A terminal tab is a Terminal Card record (`<data_dir>/terminal_cards.json`, owned by `coordination/orchestrator/terminal_card.rs`). `origin` is set by the route: `User` for `POST /api/terminal-cards` (shown in the Chat card's Terminal tab, never in the Card Deck), `Agent` for `terminal_open` (deck, plus the tab once started). Each machine runs at most 8; `User` terminals stop after 8 idle hours. After a backend restart, worker terminals reconnect using the saved `terminal_id`; local ones end.

Run on a bash, sh or shell block in a Decision, Plan, Reply or Review Card sends a `block` (not a `command`) on `POST /api/terminal-cards`, so it opens as a `User` terminal in the thread's folder. Only a single line of up to 100 characters runs by itself; longer blocks and restarts are pasted and wait for Enter. Closing one sends the thread nothing, agent tokens cannot create one, and workers need `supports_block_run`.

### Action terminals

A card with an `action` (`TerminalAction`) runs its command as the terminal's own process instead of typing it into a shell, so the exit code is the command's. `action_state` (`ActionState`: running, may_need_input, needs_password, succeeded, failed) comes only from the process and whether typing is hidden, never from the output. It is the only part of the terminal that agents, thread messages, logs and saved files can see.

Output of an ended action stays in memory under `action_terminal_id` until its card closes, then it is wiped. Ordinary terminals wipe on exit. `title` names every action and agent terminal; terminals opened with **+** are "Shell N" until renamed.
