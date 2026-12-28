# Off-Screen Headless Test Harness — Sub-Domain

Part of [Desktop UI & Shell](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-test/src/lib.rs`

## Core Types

`TestHarness<R: ViewRenderer>`, `ViewRenderer`/`FnViewRenderer`, `TestStep` (JSON-tagged ops), `TestRunSummary`, `assert_node()`, `point_on()`

## Events

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `TestStep` | JSON file (`roger-app test script`) or NDJSON stdin (`--headless --stdin-steps`) | `roger-test` / `gui/native/headless.rs` -> `TestHarness` / `NativeApp` | Pointer (`click`, `click_point`, `double_click`, `right_click`, `shift_click`, `cmd_click`, `hover`, `pointer_{down,up,leave}`, `drag`, `drop_files`, `scroll`), text/keys/IME (`type_text`, `press_key`, `ime_{preedit,commit}`), state (`wait`, `set_{theme,accent,view_mode,time}`, `reload_tokens`), assertions (`assert_{node,absent,focus}`), capture (`shot`, `record_frames`, `dump_tree`) |
