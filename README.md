# roger-rust

Roger is a macOS app for running many coding agents at once without losing track of them. You ask for something in plain words. Roger picks the repo and the model, starts an agent in its own git worktree, and comes back to you when there is something to decide. It uses the agents you already have, **Claude Code** and **Antigravity** (Gemini), signed in with your own subscriptions.

This is Roger as a native Rust app: a Metal GPU UI (`crates/roger-app`) and the backend it runs (`crates/roger-backend`).

## What you get

The orbit shows your whole workload on one screen. Every planet is a repo and every robot is an agent. A robot that needs you holds up a sign:

| Sign | What it means |
| --- | --- |
| Page | A plan is ready to read |
| Question mark | It needs a decision |
| Padlock | It wants permission to run something |
| Flag with a tick | The work is done and ready to review |

- **One card for each thing that needs you.** Click a robot or a thread to read the plan, answer the question, allow the command or review the work.
- **A branch for each change.** Agents work in their own worktrees. Read the diff, then merge from the card. None of Roger's agent tools merges.
- **Linear and Slack.** See your issues and conversations beside the orbit. Agents read and write them through Roger, and a write waits for your approval.
- **Quick entry.** <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>Space</kbd> opens a prompt from any app.
- **Credentials stay with Roger.** Linear, Slack and Anthropic keys are removed from the environment agents run in.

## Requirements

- macOS 11 or later on Apple silicon
- [Rust](https://rustup.rs) (`cargo`), to build it
- Git
- At least one agent, installed and signed in: Claude Code (`claude`) or Antigravity (`agy`). Claude Code also needs `npx` (Node.js) or `bunx` (Bun)

A packaged `Roger.app` is signed ad hoc, not notarised, so macOS blocks a downloaded copy the first time. Allow it in **System Settings → Privacy & Security → Open Anyway**.

## Quick Start

```bash
# Build both programs, then run the app. It starts the backend itself and stops it on quit
cargo build --release
cargo run --release -p roger-app

# Demo data, without a backend
cargo run --release -p roger-app -- --demo

# Override animation refresh rate (default: active display Hz)
cargo run --release -p roger-app -- --demo --fps 120
```

| Flags | What the app shows |
| --- | --- |
| none | Your data, through its own backend |
| `--read-only` | The same, without changing anything from the UI |
| `--demo` | Demo data |
| `--snapshot FILE` | An exported snapshot |
| `--live`, `--backend-url URL` | A backend you run yourself. `--live` is read-only unless you add `--writable` |

`test`, `snapshot` and `--bench` never start a backend.

## Backend

The app looks for a backend on port 47821 (`--port` or `ROGER_PORT` to change it). If none answers, it starts one with a random token and restarts it up to three times if it crashes. A backend that is already running is used only if it accepts the app's token (`--token`, `--token-file` or `ROGER_AUTH_TOKEN`), and is left running on quit.

Data lives in `~/Library/Application Support/Clankers`, the same folder as the older Electron app, so do not run both at once. Set `ROGER_DATA_DIR` for separate data.

Inside a Roger thread (`ROGER_SESSION_TOKEN` is set) the app shows demo data unless `ROGER_DATA_DIR` is set, so agents cannot run unfinished code on your data.

`crates/roger-backend` was imported from `roger` at `3d69d5d4`, plus the then-uncommitted video explainer work.

While a thread is running, Roger keeps the Mac from going to sleep by itself, on the hub and on workers. Closing the lid still puts a laptop to sleep.

## Development

```bash
scripts/dev.sh
```

This one command builds and runs the app and its backend with `ROGER_DEV=1`. The app then watches the source and, after you save a file, does the following:

| What changed | What happens |
| --- | --- |
| `roger-views` | The views are rebuilt and swapped into the running app. |
| `tokens/default.toml` | The running app reads it again. |
| `roger-backend` | A "Backend update" button appears. It rebuilds and swaps the backend, which pauses running threads and then continues them. |
| Any other crate | The app is rebuilt, and then a "Restart app" button appears. The backend and its threads keep running during the restart. |
| `Cargo.toml` or `Cargo.lock` of the workspace | Both of the last two. |

Once another crate has changed, edits to views also need the restart, because new views may no longer fit the running app. A failed build shows the compiler error in the same button and leaves everything running. The watcher only runs when the app starts its own backend, so not with `--demo`, `--live` or `--backend-url`.

Dev mode also reports backend crashes and panics in the app to the backend's auto-fix, which starts a thread to fix them. Nothing is reported outside dev mode.

### Without a window

`--headless` (or `ROGER_HEADLESS=1`) runs the whole app, with its backend and hot reload, but shows no window, Dock icon, dialog or notification, never takes the focus, and leaves the clipboard alone. `scripts/dev.sh --headless` works too. Inside an agent session (`CLAUDECODE`, `ROGER_SESSION_TOKEN` and similar variables) this is the default, and `--show` opens a window anyway.

With `--stdin-steps` it reads test steps from stdin, one JSON object a line, and quits at the end of the input. A step waits up to a minute for what it names to appear:

```bash
printf '%s\n' \
  '{"op":"click","test_id":"open-settings-btn"}' \
  '{"op":"shot","path":"/tmp/settings.png"}' \
  '{"op":"dump_tree"}' | cargo run -p roger-app -- --demo --headless --stdin-steps
```

Sandboxes ("Try it live") inject `crates/roger-backend/src/coordination/sandbox/client.js`, which is committed. After changing `crates/roger-backend/sandbox-client`, rebuild it with `scripts/build-sandbox-client.sh` (needs [bun](https://bun.sh)).

## macOS app

```bash
scripts/bundle-macos.sh
```

This empties `release/` and builds into it, on an Apple silicon Mac:

| File | What it is |
| --- | --- |
| `Roger.app` | Both programs, the design tokens and the icon, signed ad hoc |
| `Roger-<version>-arm64.dmg` | The first install |
| `Roger-<version>-arm64-mac.zip` | What the updater downloads |
| `latest-mac.yml` | What the updater reads to find the zip and check it |

Nothing is uploaded. To release, attach the last three to a GitHub release tagged `v<version>` in the repository named in `packaging/app-update.yml`. The other bundle settings are in `packaging/Info.plist`.

## Verification & Benchmarks

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo build -p roger-backend --bins  # the sandbox tests start the real program
cargo nextest run --workspace        # fast runner (or `cargo test --workspace`)
cargo run --release -p roger-app -- --demo --bench
cargo run --release -p roger-app -- --demo --size 1280x820 --test shot /tmp/roger-rust.png
```

### Threads on another Mac

A second Apple silicon Mac can run threads as a worker. It needs Rust, `gh`, [Tailscale](https://tailscale.com) and a signed-in agent:

```bash
gh repo clone leondixon/roger-rust && cd roger-rust
cargo build --release -p roger-backend
mkdir -p ~/.local/bin && cp target/release/roger-backend ~/.local/bin/
~/.local/bin/roger-backend worker init --name "Mac Mini"
```

The last command installs a login service and prints a URL and a pairing token. Paste both into Settings → Workers. Pairing also copies your MCP servers and their keys to that Mac, unless you untick it.

After that Roger keeps the worker up to date: when this Mac runs a newer build, it sends that build over once no thread is running there, and the worker restarts with it. Turn off "Keep up to date" on the worker to do it by hand with "Update Roger".

## Environment variables

| Variable | Purpose |
| --- | --- |
| `ROGER_PORT` | Backend port. Default `47821` |
| `ROGER_AUTH_TOKEN` | Bearer token for the backend. The app makes a random one when it starts the backend and none is set |
| `ROGER_BIND` | Address the backend listens on. Default `127.0.0.1`. Any other address also needs `ROGER_AUTH_TOKEN` |
| `ROGER_BACKEND_URL` | A backend you run yourself, which the app then connects to |
| `ROGER_DATA_DIR` | Where Roger keeps its data. Default `~/Library/Application Support/Clankers` |
| `ROGER_CORS_ORIGINS` | Extra origins the backend accepts, separated by commas |
| `LINEAR_API_KEY` | Linear API key, used when none is saved |
| `SLACK_USER_TOKEN` | Slack user token, used when none is saved |

The Linear key and Slack token can also be saved in Settings.

## Architecture

```text
┌─ roger-app ───────────────────────────────────────────────────┐
│  native window, drawn on the GPU · menus · quick entry        │
└───────────────────────────────┬───────────────────────────────┘
                                │ REST · WebSocket
┌───────────────────────────────▼───────────────────────────────┐
│  roger-backend: its own process · Axum · Tokio · SQLite       │
│                                                               │
│  coordination/  threads, decisions, sub-threads, sandboxes    │
│  runtime/       agent processes over ACP, models, usage       │
│  mcp/           Roger's own MCP servers, registry, setup      │
│  workspace/     diffs, review ranking, repo index, terminals  │
│  integrations/  Linear, Slack, screenshots, approval gate     │
│  worker/        threads on other machines                     │
│  creator/       explainer videos                              │
│  sandbox_mode/  a made-up shop for trying changes to Roger    │
│  http/          routes and the live event socket              │
└──────────┬─────────────────────────────────────┬──────────────┘
           │ ACP                                 │ MCP over HTTP
┌──────────▼──────────┐               ┌──────────▼──────────────┐
│  claude · agy       │──────────────▶│  /mcp/orchestrator      │
│  one worktree each  │               │  /mcp/integrations      │
└─────────────────────┘               └─────────────────────────┘
```

Agents speak [ACP](https://agentclientprotocol.com) and talk back over MCP: `/mcp/orchestrator` is how they publish work, ask for decisions and start sub-threads, and `/mcp/integrations` gives them Linear, Slack and screenshots. Each agent gets its own token.

| Crate | What it holds |
| --- | --- |
| `roger-app` | The program: command line, windows, input, starting the backend |
| `roger-views` | The screens |
| `roger-kit` | Controls and surfaces the screens are built from |
| `roger-layout` | Layout |
| `roger-text` | Fonts, markdown and diffs |
| `roger-gpu` | The renderer, including the orbit |
| `roger-state` | App state and the backend client |
| `roger-shell` | macOS integration: menus, shortcuts, notifications, web views, updates |
| `roger-test` | The off-screen test harness |
| `roger-tokens` | Design tokens, read from `tokens/` |
| `roger-core` | Types the UI crates share |
| `roger-protocol` | Types the app receives from the backend |
| `roger-sync` | Keeps the databases of several Macs in step |
| `roger-backend` | The backend |

How several Macs work together is in [docs/sync.md](docs/sync.md).

Agent guidelines are in [AGENTS.md](AGENTS.md) and deferred ideas in [IDEAS.md](IDEAS.md). Roger is [MIT licensed](LICENSE).
