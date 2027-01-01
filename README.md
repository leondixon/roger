<div align="center">

<img src="public/icon.png" alt="Roger, a small gold robot" width="96" />

# Roger

### Your coding agents, in orbit

Every planet is a repo. Every robot is an agent.<br />
When one needs you, it holds up a sign.

<a href="https://iz5xnhoxmapi1pru.public.blob.vercel-storage.com/roger/demo-1080p.mp4"><img src="docs/media/roger-preview.webp" alt="Roger in 88 seconds: agents wake into orbit, a robot flies out to a repo, a plan is approved, three designs are compared side by side, and finished work is merged" width="100%" /></a>

**[▶ Watch the 88-second demo (1080p)](https://iz5xnhoxmapi1pru.public.blob.vercel-storage.com/roger/demo-1080p.mp4)**

[The orbit](#the-orbit) ·
[How it works](#how-it-works) ·
[What you get](#what-you-get) ·
[Get started](#get-started) ·
[Architecture](#architecture)

</div>

---

Roger is a native macOS app for running many coding agents at once without losing track of them. You ask for something in plain words. Roger picks the repo and the model, starts an agent in its own git worktree, and comes back to you only when there is something to decide.

It uses the agents you already have: **Claude Code** and **Antigravity** (Gemini), signed in with your own subscriptions.

## The orbit

The orbit is your whole workload on one screen. You don't open ten chats to find out who is stuck. You look for the sign.

<img src="docs/media/orbit.webp" alt="The 2.5D orbit: Roger in the centre, five repos as planets, and agents circling them. Four hold up signs." width="100%" />

| Sign | What it means |
| --- | --- |
| 📄 Page | A plan is ready to read |
| ❓ Question mark | It needs a decision |
| 🔒 Padlock | It wants permission to run something |
| ✅ Flag with a tick | The work is done and ready to review |

Click a robot to open its card. When you merge, the robot flies home.

**Pick your style.** The cog beside **Orbit** switches between Classic, 2.5D and 2.5D Light. Prefer something flatter? There is a Board and a Graph too.

<img src="docs/media/orbits.webp" alt="The three orbit styles side by side: Classic, 2.5D and 2.5D Light" width="100%" />

## How it works

1. **Ask.** Type what you want, or start from a Linear issue. <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>Space</kbd> opens a prompt from any app.
2. **Approve the plan.** For a real change, the agent writes a plan first and asks what it can't decide alone.
3. **Let it work.** Each agent has its own branch and worktree, so agents stay out of each other's way.
4. **Review and merge.** Read the diff, or let the review guide show you the parts that matter. Then merge from the card.

<table>
  <tr>
    <td width="50%"><img src="docs/media/plan.webp" alt="A Plan card with a flow diagram, open beside the orbit" /><br /><sub><b>Plan.</b> Read it, edit it, settle the open questions, approve.</sub></td>
    <td width="50%"><img src="docs/media/results.webp" alt="A Results card with three designs for a product card, two of them ticked" /><br /><sub><b>Results.</b> Several agents try the same job. Compare and pick.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/media/guide.webp" alt="The review guide, showing 2 of 4 changes that need review" /><br /><sub><b>Review guide.</b> Changes ranked by risk, each with a reason.</sub></td>
    <td width="50%"><img src="docs/media/models.webp" alt="The Models dialog, with a model and effort level for each kind of work" /><br /><sub><b>Models.</b> A model and effort level for each kind of work.</sub></td>
  </tr>
</table>

## What you get

**One card for each thing that needs you.** Plan, Decision, Permission, Review, Reply, Results and MCP setup. You answer on the card and the agent carries on.

**Work you can look at, not only read.** Agents hand in mockups, diagrams, documents, images and diffs. Leave comments on them and the agent makes a new version. On macOS, **Try it live** connects a mockup of Roger to a throwaway sandbox with made-up data.

**Usage in view.** What is left of your Claude and Antigravity limits sits above the thread list.

**Linear built in.** Browse issues beside the orbit and start an agent from one. Each issue shows when its agent needs you.

**Slack when you want it.** Bring a conversation in as context. Roger reads and posts as you, with your own token.

**MCP servers without the config files.** Tell Roger which tool to connect. It finds the server and asks before it adds it.

### You stay in charge

- Agents ask before they write to Linear or post to Slack. You can approve, edit or reject each one.
- Linear, Slack and Anthropic keys are removed from the environment agents run in. Agents reach Linear and Slack through Roger.
- Nothing reaches your main branch until you merge it.
- A Rust repo can also ask for its tests to pass first. Add `.agents/roger/merge-gate.toml`, and Roger runs the tests a change affects before it merges.

## Get started

Roger is an early alpha, built for macOS 11 or later on Apple silicon. You need Git and at least one agent, installed and signed in: Claude Code (`claude`) or Antigravity (`agy`). Claude Code also needs `npx` (Node.js) or `bunx` (Bun).

1. Download the `.dmg` from the [latest release](https://github.com/leondixon/roger/releases/latest) and drag Roger to Applications.
2. Open Roger. macOS blocks it the first time, because the alpha isn't notarised by Apple.
3. Go to **System Settings → Privacy & Security** and click **Open Anyway**.

### Run from source

You also need [Rust](https://rustup.rs) (`cargo`).

```bash
git clone https://github.com/leondixon/roger.git
cd roger
cargo build --release
cargo run --release -p roger-app
```

`roger-app` starts `roger-backend` automatically and stops it on quit. To try the UI with made-up data and no backend:

```bash
cargo run --release -p roger-app -- --demo
```

### Development

```bash
scripts/dev.sh
```

`scripts/dev.sh` builds and runs both the app and backend with `ROGER_DEV=1` and live reload: edits to `roger-views` hot-swap into the running window, `tokens/default.toml` reloads on save, and `roger-backend` / other crate changes offer an in-app reload or restart button while keeping running threads alive.

| Command | What it does |
| --- | --- |
| `scripts/dev.sh` | Runs the app and backend in dev mode with hot reload |
| `scripts/dev.sh --headless` | Runs without a window, Dock icon, or focus stealing (default in agent sessions) |
| `scripts/bundle-macos.sh` | Builds `Roger.app`, `.dmg`, `.zip`, and `latest-mac.yml` into `release/`. Needs what `scripts/build-web.sh --help` lists |
| `cargo clippy --workspace --all-targets -- -D warnings` | Runs workspace lints |
| `cargo nextest run --workspace` | Runs the test suite (build `roger-backend` bins first) |

#### Tests before a push to main

`scripts/install-hooks.sh` turns on the repo's git hooks, and `scripts/dev.sh` runs it for you. A push to `main` then runs the tests of every crate it affects and is blocked if they fail or take longer than `timeout_minutes` in `.agents/roger/merge-gate.toml`. Merges Roger already tested are not tested again. The hook needs [cargo-nextest](https://nexte.st).

Update Roger itself before you install the hook. Older versions cannot tell the hook what they have tested, so their pushes to `main` would time out.

In an emergency a person can skip the hook with `git push --no-verify`. Nothing tests those commits later.

Sandboxes ("Try it live") inject `crates/roger-coordination/src/sandbox/client.js`, which is committed. After changing `crates/roger-backend/sandbox-client`, rebuild it with `scripts/build-sandbox-client.sh` (needs [Bun](https://bun.sh)).

### Threads on another Mac

A second Apple silicon Mac can run threads as a worker. Building it needs Rust and `gh`, and pairing needs [Tailscale](https://tailscale.com):

```bash
gh repo clone leondixon/roger && cd roger
cargo build --release -p roger-backend
mkdir -p ~/.local/bin && cp target/release/roger-backend ~/.local/bin/
~/.local/bin/roger-backend worker init --name "Mac Mini"
```

The last command installs any missing tools (Git, Node.js, Claude Code, GitHub CLI, Rust and cargo nextest), lists the sign-ins left to do, installs a login service, and prints a URL and a pairing token. Add `--skip-tools` to leave the machine's tools alone. On a machine that is already set up, run `roger-backend tools install` once. Paste both into **Settings → Workers**.

Workspaces can group one or more GitHub repositories. Each Mac and worker keeps its own local `projects_root` (configured in **Settings** or worker config) where missing GitHub repositories are cloned automatically on demand.

### Environment variables

Everything you need day to day is in **Settings**. These are for development and remote access:

| Variable | Purpose |
| --- | --- |
| `ROGER_PORT` | Backend port. Default `47821`. |
| `ROGER_BIND` | Address to listen on. Default `127.0.0.1`. Any other address also needs `ROGER_AUTH_TOKEN`. |
| `ROGER_AUTH_TOKEN` | Bearer token for the backend |
| `ROGER_BACKEND_URL` | A backend you run yourself, which the app then connects to |
| `ROGER_DATA_DIR` | Where Roger keeps its data. Default `~/Library/Application Support/Clankers` |
| `ROGER_CORS_ORIGINS` | Extra origins the backend accepts, separated by commas |
| `LINEAR_API_KEY` | Linear API key, used when none is saved in Settings |
| `SLACK_USER_TOKEN` | Slack user token, used when none is saved in Settings |

## Architecture

```text
┌─ roger-app ───────────────────────────────────────────────────┐
│  native macOS window · Metal/wgpu GPU UI · menus · quick entry│
└───────────────────────────────┬───────────────────────────────┘
                                │ REST · WebSocket
┌───────────────────────────────▼───────────────────────────────┐
│  roger-backend: Rust · Axum · Tokio · SQLite                  │
│                                                               │
│  coordination   threads, decisions, sub-threads, sandboxes    │
│  runtime        agent processes over ACP, models, terminals   │
│  mcp            MCP registry, keys, sign-in and vault         │
│  workspace      git worktrees, diffs and the repo index       │
│  integrations   Linear, Slack, screenshots, approval gate     │
│  worker         threads on other machines                     │
│  creator        explainer videos                              │
│  backend        routes, live events, MCP servers, hub, sync   │
└──────────┬─────────────────────────────────────┬──────────────┘
           │ ACP                                 │ MCP over HTTP
┌──────────▼──────────┐               ┌──────────▼──────────────┐
│  claude · agy       │──────────────▶│  /mcp/orchestrator      │
│  one worktree each  │               │  /mcp/integrations      │
└─────────────────────┘               └─────────────────────────┘
```

- **Agents speak [ACP](https://agentclientprotocol.com).** You can add your own ACP agent in Settings.
- **Agents talk back over MCP.** `/mcp/orchestrator` is how they publish work, ask for decisions and start sub-threads. `/mcp/integrations` gives them Linear, Slack and screenshots. Each agent gets its own token.
- **Native GPU UI.** The orbit and interface are rendered directly in Rust via `wgpu` (`crates/roger-gpu`, `crates/roger-views`, `crates/roger-shell`).

| Crate | What it holds |
| --- | --- |
| `roger-app` | The program: command line, windows, input, starting the backend |
| `roger-views` | The screens |
| `roger-kit` | Controls and surfaces the screens are built from |
| `roger-layout` | Layout |
| `roger-text` | Fonts, markdown and diffs |
| `roger-gpu` | The renderer, including the orbit |
| `roger-state` | App state and the backend client |
| `roger-phone` | The phone app's sessions, run by the backend, and the messages it exchanges with the page |
| `roger-web` | The page on the phone: paints frames and sends touches |
| `roger-shell` | macOS integration: menus, shortcuts, notifications, web views, updates |
| `roger-test` | The off-screen test harness |
| `roger-tokens` | Design tokens, read from `tokens/` |
| `roger-core` | Types the UI crates share |
| `roger-protocol` | Types the app receives from the backend |
| `roger-sync` | Keeps the databases of several Macs in step |
| `roger-backend` | The backend program: HTTP, live events, MCP request handlers, hub and sign-in |
| `roger-coordination` | Threads, decisions, artifacts, auto-fix, sandboxes and server events |
| `roger-worker` | Running threads on another machine |
| `roger-mcp` | MCP server registry, keys, sign-in and the secrets vault |
| `roger-runtime` | Agent processes, model providers, terminals and build slots |
| `roger-integrations` | Linear, Slack, screenshots and the approval gate |
| `roger-db` | The SQLite database |
| `roger-workspace` | Git worktrees, diffs and the repo index |
| `roger-backend-models` | Types the backend crates share |
| `roger-creator` | Explainer videos |

How several Macs work together is in [docs/sync.md](docs/sync.md). Agent guidelines are in [AGENTS.md](AGENTS.md). Roger is [MIT licensed](LICENSE).

---

<div align="center">
<sub>Everything in the video and pictures is made-up data from Roger's sandbox.</sub>
</div>
