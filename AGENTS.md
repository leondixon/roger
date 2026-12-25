# Agent Guidelines

## Product Validation Mode (Functionality First)
- **Prioritize end-to-end working functionality over implementation details right now.** The product idea is actively being validated, so focus on making features work reliably and visibly for the user rather than over-engineering abstractions, refactoring, or perfecting code structure.
- Keep changes pragmatic, minimal, and fast to verify.

## Automation & Verification
- When building or automating external UI apps, prefer semantic accessibility trees (ARIA roles/labels, macOS Accessibility API, or Playwright `getByRole`/`getByLabel`) over brittle raw `x`/`y` pixel coordinates.
- To check Roger's own UI, run `bun run dev --test` (hidden copy with demo data; plain `bun run dev` implies it in an agent session), then `bun run dev --test tree`, `run steps.mjs` (default export `async ({ page, context }) => {}`) or `shot [out.png]`, and `stop` when done. One per worktree; it stops itself after 30 idle minutes.
- To inspect a detached Svelte component against the live sandbox backend (zero mocks), run `bun run dev --test stories` to list `*.workbench.svelte` stories, `bun run dev --test mount <story> [variant] [--dark|--light] [--width 640] [--chrome]` (or start with `--workbench`), then `tree` / `shot` / `run steps.mjs` scoped cleanly to `#workbench-stage`.
- Never launch Electron or `Roger.app` directly. Add `--show` only when the user asks to watch.
- Run `bun run lint` to enforce Roger UI styling rules (`scripts/lint-ui.mjs`) and strict Svelte accessibility checks (`svelte-check --fail-on-warnings`).
- No new code comments (TS/JS/Svelte/Rust): `bun run lint` fails on comments added since `main`; only tool directives, safety notes, license headers and non-obvious reasons marked `why:` pass.
