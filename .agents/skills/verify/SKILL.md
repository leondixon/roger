---
name: verify
description: >-
  Prove that the current changes work end-to-end and return concrete,
  inspectable evidence (test results, lint/build output, runtime checks,
  and visual screenshots attached via the `browser_capture` MCP tool). Use when
  the user says "/verify", "prove it works", "verify this change", or asks for
  verification evidence before wrapping up.
argument-hint: "[what to verify or acceptance criteria]"
---

# Verify — Proof & Evidence Workflow

Prove that the change actually works end-to-end and return concrete, inspectable evidence. Never claim something works based on reading code alone, and never mark a change `VERIFIED` if a required check failed or was skipped.

`AGENTS.md` applies throughout: never open a Roger window unless the user asks to see it, and never touch the user's Roger data or port `47821`.

## 1. Identify What Changed & What Must Be Proven

1. Inspect the working tree:
   ```bash
   git status --short
   git diff --stat
   ```
2. List the concrete claims to prove (from the user's request, acceptance criteria, or diff):
   - **Bug fixes:** prove the previously broken reproduction case now succeeds and existing behavior did not regress.
   - **UI / interactive changes:** prove the semantic tree, visual appearance, keyboard behaviour and interaction flow work end-to-end.
   - **Backend / API / MCP changes:** prove the real endpoint/tool behaves as expected with realistic inputs and edge cases.

## 2. Run Automated Checks (Hard Gates)

Run every check that applies to the touched layers and record the exact command, exit code, and summary output:

- **Lint (when any Rust changed):**
  ```bash
  cargo clippy --workspace --exclude roger-backend --all-targets -- -D warnings
  scripts/lint-comments.py
  ```
- **Tests (when any Rust changed):**
  ```bash
  cargo build -p roger-backend --bins  # the sandbox tests start the real program
  cargo test --workspace
  ```
- **Sandbox client (when `crates/roger-backend/sandbox-client` changed; needs `bun`):**
  ```bash
  scripts/build-sandbox-client.sh
  ```
- **macOS bundle (when `packaging/` or `scripts/bundle-macos.sh` changed; empties `release/`):**
  ```bash
  scripts/bundle-macos.sh
  ```

> If a check cannot run (e.g. a missing tool), report it explicitly as an environment gap rather than silently skipping it.

## 3. Collect Live Runtime & Visual Evidence

Unit tests alone do not prove visual layout or live interaction. Whenever the change touches UI, rendering, or runtime behavior:

1. **Exercise the real behavior:**
   - For **UI changes**: draw the UI off screen from demo data. Options such as `--dark`, `--light`, `--size 1440x900`, `--orbit` and `--quick-entry` go before `test`.
     ```bash
     cargo run -p roger-app -- test tree               # inspect the accessibility tree
     cargo run -p roger-app -- test script steps.json  # click, type and assert
     cargo run -p roger-app -- test shot proof.png     # screenshot
     ```
     Cover the changed states (default, selected, edge cases). `AGENTS.md` shows the script format, and how to run the same steps through the whole app with `--headless --stdin-steps` when the change is in input handling. Neither way shows native menus or dialogs, or web pages and video: cover those with tests, or list them as gaps.
   - For **performance claims**: `cargo run --release -p roger-app -- --demo --bench`.
   - For **API / MCP / backend changes**: start a throwaway backend, invoke the real MCP tool or HTTP/WS endpoint and capture the actual response payload and status code.
     ```bash
     cargo build -p roger-backend
     ROGER_DATA_DIR=<scratch folder> ROGER_PORT=<spare port> ROGER_DISABLE_PREWARM=1 target/debug/roger-backend
     ```
2. **Capture visual proof into the Roger chat:**
   Call the `browser_capture` MCP tool from `roger-integrations` (see the `browser` skill) so screenshots render inline for the user. For Roger's own UI, set `source_path` to the absolute path of the PNG `test shot` wrote:
   ```json
   {
     "url": "roger-app://test",
     "title": "<what this screenshot proves>",
     "source_path": "/path/to/proof.png"
   }
   ```
   A failed capture returns an error and attaches nothing.
3. **Clean up**: stop any backend or other process you started, and remove scratch scripts and fixtures before finishing (keep temporary files in the scratch directory, never pollute the repo).

## 4. Return the Evidence Report

Always end with a concise, structured report in this exact format:

```markdown
## Verification Verdict: VERIFIED | FAILED | PARTIAL

### Claims Proven
- [x] <Claim 1> — <exact proof: test name, runtime check, or screenshot title>
- [x] <Claim 2> — <exact proof>

### Automated Checks
| Check | Command | Result | Summary |
|---|---|---|---|
| Clippy | `cargo clippy ...` | PASS / FAIL | <exact summary> |
| Comment lint | `scripts/lint-comments.py` | PASS / FAIL | <exact summary> |
| Tests | `cargo test --workspace` | PASS / N/A | <exact summary> |

### Runtime & Visual Evidence
- **Live check:** <what was exercised and observed>
- **Screenshots:** <title(s) attached via `browser_capture`, or N/A for non-UI changes>

### Gaps / Caveats
- None (or list anything that could not be verified and why).
```
