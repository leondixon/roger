# Agent Guidelines

## Product Validation Mode (Functionality First)
- **Prioritize end-to-end working functionality over implementation details right now.** Focus on making features work reliably and visibly for the user rather than over-engineering abstractions or perfecting code structure. Keep changes pragmatic, minimal, and fast to verify.

## Never open a window
Work headless. **Never open a Roger window unless the user asks to see it.**
- `roger-app` and `scripts/dev.sh` run headless inside an agent session. Pass `--headless` anyway, and never `--show` unless asked.
- These open a window regardless: `release/Roger.app` or an installed `Roger.app` opened with `open`, and `cargo run -p roger-shell --example web_view`.

## Never touch the user's data
The user's Roger keeps its data in `~/Library/Application Support/Clankers` and serves port `47821`. Do not read, write, or connect to either. Use the `headless-ui` skill to run a scratch backend or drive the UI off screen.

## Testing
- Focus on **integration tests** and **headless UI testing**; skip trivial unit tests for private helpers, getters, builders, formatters, or pure data mapping. Load the `testing` and `headless-ui` skills when adding or running tests.

## Checks

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo build -p roger-backend --bins  # the sandbox tests start the real program
cargo nextest run --workspace        # fast runner (or `cargo test --workspace`)
scripts/lint-comments.py
scripts/lint-boundaries.py
```

- **No new code comments.** `scripts/lint-comments.py` fails on Rust comments (doc comments included) added since `main`; only `// SAFETY:`, license headers, and `why:` pass. Apply the same rule to other languages.
- After changing `crates/roger-backend/sandbox-client`, run `scripts/build-sandbox-client.sh` (needs `bun`) and commit the rebuilt `client.js`.

## Pushing to main

Run `scripts/install-hooks.sh` once per clone (`scripts/dev.sh` does it too). The pre-push hook then tests the crates a push to `main` affects and blocks the push if they fail.

- **Agents must never use `git push --no-verify`**, set `ROGER_GATE_BIN`, or write files under `.git/roger/gate`. Fix the failure or ask the user.
- There is no CI, so the clippy and lint checks above only run when you run them.

[README.md](README.md) describes the crates and how they fit together. For agent-readable domain boundaries, sub-domain wiring, and event flows, see [docs/domain.md](docs/domain.md), [docs/event.md](docs/event.md), and `docs/domains/<domain>/domain.md`, which links down to `<sub-domain>/domain.md`. After editing them, run `scripts/domain-map.py --check`; `scripts/domain-map.py --out <file>` builds the drill-down map to publish as a `design` artifact.
