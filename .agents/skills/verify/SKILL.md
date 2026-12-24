---
name: verify
description: >-
  Prove that the current changes work end-to-end and return concrete,
  inspectable evidence (test results, typecheck/build output, runtime checks,
  and visual screenshots attached via the `browser_capture` MCP tool). Use when
  the user says "/verify", "prove it works", "verify this change", or asks for
  verification evidence before wrapping up.
argument-hint: "[what to verify or acceptance criteria]"
---

# Verify — Proof & Evidence Workflow

Prove that the change actually works end-to-end and return concrete, inspectable evidence. Never claim something works based on reading code alone, and never mark a change `VERIFIED` if a required check failed or was skipped.

## 1. Identify What Changed & What Must Be Proven

1. Inspect the working tree:
   ```bash
   git status --short
   git diff --stat
   ```
2. List the concrete claims to prove (from the user's request, acceptance criteria, or diff):
   - **Bug fixes:** prove the previously broken reproduction case now succeeds and existing behavior did not regress.
   - **UI / interactive changes:** prove the rendered DOM, visual appearance, keyboard/ARIA accessibility, and user interaction flow work end-to-end.
   - **Backend / API / MCP changes:** prove the real endpoint/tool behaves as expected with realistic inputs and edge cases.

## 2. Run Automated Checks (Hard Gates)

Run every check that applies to the touched layers and record the exact command, exit code, and summary output:

- **Frontend unit tests (always when `src/` or `tests/` changed):**
  ```bash
  bun test
  ```
- **Typecheck / Svelte diagnostics (when `src/` changed):**
  ```bash
  bun run check
  ```
- **Frontend production build (when `src/` or build config changed):**
  ```bash
  bun run build:web
  ```
- **Rust tests (when `backend/` changed):**
  ```bash
  cargo test --manifest-path backend/Cargo.toml
  ```

> If a check cannot run because a worktree has not installed dependencies (e.g. missing `node_modules`), report it explicitly as an environment gap rather than silently skipping it—or install/link dependencies if appropriate.

## 3. Collect Live Runtime & Visual Evidence

Unit tests alone do not prove visual layout or live interaction. Whenever the change touches UI, rendering, or runtime behavior:

1. **Exercise the real behavior:**
   - For **Roger's own UI**: use Roger Test, a hidden separate copy of Roger with demo data. Never open Electron or `Roger.app` directly, and add `--show` only when the user asks to watch.
     ```bash
     bun run dev --test                # start; returns when ready
     bun run dev --test tree           # inspect the accessibility tree
     bun run dev --test run steps.mjs  # default export: async ({ page, context }) => {}
     bun run dev --test shot proof.png # prints the PNG path
     ```
     Options at start are `--dark`, `--light`, `--size 1440x900` and `--app path/to/Roger.app`. Page state persists between commands. Native menus, file pickers, notifications and the Dock are not in screenshots, and `screencapture` cannot see the window.
   - For **other UI / Svelte / CSS changes**: render the affected view/component in a real browser (against the local Vite dev server or a minimal preview harness) with realistic data covering the changed states (e.g., default state, selected state, edge cases).
   - Verify interactive states and accessibility semantics (`role`, `aria-label`, `aria-checked`, keyboard navigation) via Playwright / browser DOM checks where available.
   - For **API / MCP / backend changes**: invoke the real MCP tool or HTTP/WS endpoint and capture the actual response payload and status code.
2. **Capture visual proof into the Roger chat:**
   Call the `browser_capture` MCP tool from `roger-integrations` (see the `browser` skill) so screenshots render inline for the user:
   ```json
   {
     "url": "<url>",
     "title": "<what this screenshot proves>"
   }
   ```
   Or ingest a local PNG by adding `"source_path": "/path/to/proof.png"`. For Roger's own UI, always set it to the path `shot` printed. A failed capture returns an error and attaches nothing.
3. **Clean up**: run `bun run dev --test stop` if you started Roger Test, and remove any temporary servers, scratch scripts, or fixture processes before finishing (keep temporary files in the scratch directory, never pollute the repo).

## 4. Return the Evidence Report

Always end with a concise, structured report in this exact format:

```markdown
## Verification Verdict: VERIFIED | FAILED | PARTIAL

### Claims Proven
- [x] <Claim 1> — <exact proof: test name, DOM/runtime check, or screenshot title>
- [x] <Claim 2> — <exact proof>

### Automated Checks
| Check | Command | Result | Summary |
|---|---|---|---|
| Unit tests | `bun test` | PASS | 108 pass, 0 fail (15 files) |
| Typecheck | `bun run check` | PASS / SKIPPED | <exact summary> |
| Backend tests | `cargo test ...` | PASS / N/A | <exact summary> |

### Runtime & Visual Evidence
- **Live check:** <what was exercised and observed>
- **Screenshots:** <title(s) attached via `browser_capture`, or N/A for non-UI changes>

### Gaps / Caveats
- None (or list anything that could not be verified and why).
```
