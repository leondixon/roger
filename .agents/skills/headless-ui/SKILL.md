---
name: headless-ui
description: >-
  Drive, inspect, screenshot, and benchmark Roger's native UI headlessly
  (`roger-app test` and `--headless --stdin-steps`), or launch an isolated
  scratch backend without touching the user's data or opening a window. Use
  whenever inspecting UI layout, debugging interactions, taking screenshots, or
  testing frontend changes.
---

# Headless UI & Scratch Backend

Never open a Roger window unless the user asks to see it (`--headless` always, never `--show`), and never read, write, or connect to `~/Library/Application Support/Clankers` or port `47821`.

## Checking Roger's Own UI

There are two headless ways to drive it. Both use demo data here.

### 1. One Frame, Off Screen (`roger-app test`)

`roger-app test` draws the views and exits. Options go **before** `test`:

```bash
cargo run -p roger-app -- test tree                          # the accessibility tree
cargo run -p roger-app -- --size 1280x820 test shot out.png  # a screenshot
cargo run -p roger-app -- test script steps.json             # drive the views, then check them
cargo run --release -p roger-app -- --demo --bench           # frame timings
```

Other options include `--dark`, `--light`, `--orbit`, `--quick-entry`, `--scale 1`, and `--snapshot FILE`. Do **not** add `--live` or `--backend-url`. Every call starts from fresh state, so put a whole interaction into one script:

```json
{
  "steps": [
    { "op": "click", "test_id": "open-settings-btn" },
    { "op": "dump_tree" },
    { "op": "shot", "path": "settings.png" }
  ]
}
```

### 2. The Whole App, Without a Window (`--stdin-steps`)

`--stdin-steps` takes the same steps as one JSON object per line, runs them through the app's own input handling, and quits at the end of the input:

```bash
printf '%s\n' '{"op":"click","test_id":"open-settings-btn"}' '{"op":"dump_tree"}' |
  cargo run -p roger-app -- --demo --headless --stdin-steps
```

Keep `--demo`: without it the app starts a backend on the user's data.

### Operations & Targeting

- Supported operations: `click`, `double_click`, `right_click`, `hover`, `drag`, `scroll`, `type_text`, `press_key` (chords such as `cmd+a`), `wait`, `assert_node`, `assert_absent`, `assert_focus`, `shot`, and `dump_tree`. See `TestStep` in `crates/roger-test/src/lib.rs` for all fields.
- Target elements by the `id=` shown in the tree. Prefer the semantic tree over `x`/`y` pixel coordinates, here and when automating other apps.
- **Caveats**: Neither headless mode renders native menus, dialogs, notifications, web pages, or video. Cover those with Rust tests, and note what could not be checked visually.

## Running an Isolated Scratch Backend

If you need a live backend for API, WebSocket, or MCP testing, give it a scratch folder and a spare port, and stop it when finished:

```bash
cargo build -p roger-backend
ROGER_DATA_DIR=<scratch folder> ROGER_PORT=<spare port> ROGER_DISABLE_PREWARM=1 target/debug/roger-backend
```
