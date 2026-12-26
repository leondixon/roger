# Agent Guidelines

## Product Validation Mode (Functionality First)
- **Prioritize end-to-end working functionality over implementation details right now.** The product idea is actively being validated, so focus on making features work reliably and visibly for the user rather than over-engineering abstractions, refactoring, or perfecting code structure.
- Keep changes pragmatic, minimal, and fast to verify.

## Never open a window
Work headless. **Never open a Roger window unless the user asks to see it.** It takes over their screen while they are doing something else. All of these open one:

- `roger-app --show`, or `roger-app` without `--headless`, `test ...` or `--bench` outside an agent session
- `scripts/dev.sh` without `--headless` outside an agent session
- `release/Roger.app`, or any installed `Roger.app`
- `cargo run -p roger-shell --example web_view`

## Never touch the user's data
The user's Roger keeps its data in `~/Library/Application Support/Clankers` and serves port `47821`. Do not read, write or connect to either. If you need a running backend, give it its own folder and a spare port, and stop it when you are done:

```bash
cargo build -p roger-backend
ROGER_DATA_DIR=<scratch folder> ROGER_PORT=<spare port> ROGER_DISABLE_PREWARM=1 target/debug/roger-backend
```

## Checking Roger's own UI
`roger-app test` draws one frame off screen from demo data, so no window opens and there is nothing to stop. Options go before `test`:

```bash
cargo run -p roger-app -- test tree                          # the accessibility tree
cargo run -p roger-app -- --size 1280x820 test shot out.png  # a screenshot
cargo run -p roger-app -- test script steps.json             # drive the UI, then check it
cargo run --release -p roger-app -- --demo --bench           # frame timings
```

Other options include `--dark`, `--light`, `--orbit`, `--quick-entry`, `--scale 1` and `--snapshot FILE`. Do not add `--live` or `--backend-url`.

Every call starts from fresh state, so put a whole interaction into one script:

```json
{
  "steps": [
    { "op": "click", "test_id": "open-settings-btn" },
    { "op": "dump_tree" },
    { "op": "shot", "path": "settings.png" }
  ]
}
```

The operations are `click`, `click_point`, `hover`, `type_text`, `press_key` (`enter`, `backspace`, `left`, `right`, `escape`, `tab`), `set_theme`, `set_accent`, `set_view_mode`, `set_time`, `record_frames`, `reload_tokens`, `assert_node`, `shot` and `dump_tree`. `TestStep` in `crates/roger-test/src/lib.rs` lists their fields.

- Target elements by the `id=` shown in the tree. Prefer the semantic tree over `x`/`y` pixel coordinates, here and when automating other apps.
- To check behaviour against a backend, run the whole app with `--headless --stdin-steps` and your own `ROGER_DATA_DIR` and `ROGER_PORT`. See "Without a window" in the README.
- The harness draws the views only. It does not run backend requests, window shortcuts, native menus or dialogs, or web pages and video. Cover those with Rust tests, and say what you could not check.

## Checks

```bash
cargo clippy --workspace --exclude roger-backend --all-targets -- -D warnings
cargo build -p roger-backend --bins  # the sandbox tests start the real program
cargo test --workspace
scripts/lint-comments.py
```

- **No new code comments.** `scripts/lint-comments.py` fails on Rust comments, doc comments included, added since `main`. Only safety notes, license headers and non-obvious reasons marked `why:` pass. The same rule applies to other languages, which the script does not check.
- After changing `crates/roger-backend/sandbox-client`, run `scripts/build-sandbox-client.sh` (needs `bun`) and commit the rebuilt `client.js`.

[README.md](README.md) describes the crates and how they fit together.
