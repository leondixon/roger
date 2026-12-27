# Agent Guidelines

## Product Validation Mode (Functionality First)
- **Prioritize end-to-end working functionality over implementation details right now.** The product idea is actively being validated, so focus on making features work reliably and visibly for the user rather than over-engineering abstractions, refactoring, or perfecting code structure.
- Keep changes pragmatic, minimal, and fast to verify.

## Never open a window
Work headless. **Never open a Roger window unless the user asks to see it.** It takes over their screen while they are doing something else.

- `roger-app` and `scripts/dev.sh` run headless inside an agent session. Pass `--headless` anyway, and never `--show` unless the user asks.
- These open a window regardless: `release/Roger.app` or an installed `Roger.app` opened with `open`, and `cargo run -p roger-shell --example web_view`.

## Never touch the user's data
The user's Roger keeps its data in `~/Library/Application Support/Clankers` and serves port `47821`. Do not read, write or connect to either. If you need a running backend, give it its own folder and a spare port, and stop it when you are done:

```bash
cargo build -p roger-backend
ROGER_DATA_DIR=<scratch folder> ROGER_PORT=<spare port> ROGER_DISABLE_PREWARM=1 target/debug/roger-backend
```

## Checking Roger's own UI
There are two headless ways to drive it. Both use demo data here.

**One frame, off screen.** `roger-app test` draws the views and exits. Options go before `test`:

```bash
cargo run -p roger-app -- test tree                          # the accessibility tree
cargo run -p roger-app -- --size 1280x820 test shot out.png  # a screenshot
cargo run -p roger-app -- test script steps.json             # drive the views, then check them
cargo run --release -p roger-app -- --demo --bench           # frame timings
```

Other options include `--dark`, `--light`, `--orbit`, `--quick-entry`, `--scale 1` and `--snapshot FILE`. Do not add `--live` or `--backend-url`. Every call starts from fresh state, so put a whole interaction into one script:

```json
{
  "steps": [
    { "op": "click", "test_id": "open-settings-btn" },
    { "op": "dump_tree" },
    { "op": "shot", "path": "settings.png" }
  ]
}
```

**The whole app, without a window.** `--stdin-steps` takes the same steps one JSON object a line, runs them through the app's own input handling, and quits at the end of the input:

```bash
printf '%s\n' '{"op":"click","test_id":"open-settings-btn"}' '{"op":"dump_tree"}' |
  cargo run -p roger-app -- --demo --headless --stdin-steps
```

Keep `--demo`: without it the app starts a backend on the user's data.

The operations include `click`, `double_click`, `right_click`, `hover`, `drag`, `scroll`, `type_text`, `press_key` (chords such as `cmd+a`), `wait`, `assert_node`, `assert_absent`, `assert_focus`, `shot` and `dump_tree`. `TestStep` in `crates/roger-test/src/lib.rs` lists them all with their fields.

- Target elements by the `id=` shown in the tree. Prefer the semantic tree over `x`/`y` pixel coordinates, here and when automating other apps.
- Neither way shows native menus, dialogs, notifications, or web pages and video. Cover those with Rust tests, and say what you could not check.

## Checks

```bash
cargo clippy --workspace --exclude roger-backend --all-targets -- -D warnings
cargo build -p roger-backend --bins  # the sandbox tests start the real program
cargo test --workspace
scripts/lint-comments.py
scripts/lint-boundaries.py
```

- **No new code comments.** `scripts/lint-comments.py` fails on Rust comments, doc comments included, added since `main`. Only safety notes, license headers and non-obvious reasons marked `why:` pass. The same rule applies to other languages, which the script does not check.
- After changing `crates/roger-backend/sandbox-client`, run `scripts/build-sandbox-client.sh` (needs `bun`) and commit the rebuilt `client.js`.

[README.md](README.md) describes the crates and how they fit together.
