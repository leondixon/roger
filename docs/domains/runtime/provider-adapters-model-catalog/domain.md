# Provider Adapters & Model Catalog — Sub-Domain

Part of [Runtime](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`roger-runtime/src/providers/{mod,cli,antigravity,claude,models,usage}.rs`, `oneshot.rs`

## Core Types

`AcpSessionKey`, `AcpSessionRequest`, `ClaudeSessionRequest`, `ScopeContextUsage`, `ReceiverStream<T>`

## Events

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `stream_event` (`content_block_start`, `content_block_delta`), `assistant`, `result` | Claude CLI `stream-json` stdout lines | `claude` CLI child -> `providers/claude.rs` | Mapped to text deltas, token counts (`extract_claude_result_input_tokens`), and final result |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| Raw provider text stream | `mpsc::channel<Result<String, String>>` (`32`/`64`) + `ReceiverStream<T>` | `providers/{antigravity,claude}.rs` -> `acp_manager.rs`, `oneshot.rs` | Chunked text/error stream for Claude CLI and one-shot calls |
