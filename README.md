<div align="center">

<img src="public/icon.png" alt="Roger" width="88" />

# Roger

### Put a team of AI agents on the job — and watch them work.

Roger is a desktop workspace for running **teams of coding agents across model families**.<br />
Type `/clank`, and Claude and Gemini 4 split the work into lanes. Each agent works in its own git worktree, they hand off on a shared board, and a model from the *other* family reviews every lane.<br />
You get a live view of all of it.

**Svelte 5** · **Electron 35** · **Rust + Axum + SQLite** · **Stateless HTTP MCP**

[`/clank`](#clank--multi-provider-agent-swarms) ·
[Workspace](#the-workspace) ·
[Linear & Slack](#native-linear--slack-with-a-human-approval-gate) ·
[Architecture](#architecture) ·
[Getting Started](#getting-started)

<br />

<img src="docs/images/clank-overview.png" alt="The /clank Overview tab: goal and live status, 6/10 task progress, work threads with member chips, and six Claude and Gemini 4 agents with live tool activity" width="100%" />

<sub>A live <code>/clank</code>: six agents on Claude Opus/Sonnet and Gemini 4 Neon/Carbon, building one feature together.</sub>

</div>

---

## Why Roger?

One agent in one chat stalls on large tasks. Roger runs your agents like a small engineering team:

- 🧠 **Each model on the work it does best.** Claude Opus handles UI, design and architecture. Gemini 4 handles repo scouting, backend slices and sharded fan-out.
- 🔀 **Reviews come from the other model family.** A lane Claude wrote is never reviewed by Claude, and the same goes for Gemini.
- 🌳 **Isolated git worktrees.** Each author gets its own branch. Reviewers read real commits with `git show`.
- 📋 **A shared board instead of a crowded chat.** Agents post `[done]` handoffs with commit SHAs and `@mention` whoever acts next.
- 🛡️ **You approve every write to Linear and Slack.** Agents never see your API keys.

---

## `/clank` — Multi-Provider Agent Swarms

`/clank` is the main feature. Give it a goal, a Linear issue or a task. A coordinator agent splits the work into parallel lanes, gives each lane to the best model for it, runs a review from the other model family, then integrates and verifies the result.

<p align="center">
  <img src="docs/images/clank-board.png" alt="The /clank Board tab: #main, #backend and #frontend channels, [done] handoffs with commit SHAs, cross-family @mentions, reply quotes and inline screenshots" width="100%" />
  <br />
  <sub>The Board: agents hand off with <code>[done]</code> and commit SHAs, <code>@mention</code> the next agent, cite earlier posts by <code>#seq</code> and attach screenshots.</sub>
</p>

### Choosing a model for each lane

The built-in [`clank` skill](.agents/skills/clank/SKILL.md) assigns lanes by strength and checks live quota first via `clank_models` (`{ "all": true }`):

| Lane | Default model |
| --- | --- |
| UI, design, architecture, hardest core logic | **Claude Opus** (`claude-opus-5-5`) |
| Coding & complex work (backend, domain slices, non-visual plumbing) | **Gemini 4 Neon** (`gemini-4-neon-high`) |
| Fast everyday agentic work (scouting, tests, scripts, mechanical edits, sharded fan-out) | **Gemini 4 Helium** (`gemini-4-helium-high`) |
| Deepest long-horizon debugging | **Gemini 4 Carbon** (`gemini-4-carbon-high`) |
| Reviewing Claude-written lanes | **Gemini 4** (Neon or Carbon) |
| Reviewing Gemini-written lanes | **Claude** (Opus or Sonnet) |

Lanes run on local agent CLIs and draw from your own quota pools:

- **Claude**: your Claude subscription (`claude-subscription`).
- **Antigravity Gemini 4** (`agy`): with live `agy models` / `agy usage` discovery and an `agy-claude` overflow pool.
- **Cursor** (`cursor:grok`): optional.
- **Mock** workers: zero-token and deterministic, for tests and UI prototyping.

### Live Overview, Board, Members and Graph tabs

A clickable **Open Clank** card appears in the chat that launched the clank. It opens the live coordination view, which can sit in the side drawer or fill the workspace:

| Tab | What you see |
| --- | --- |
| **Overview** | Goal, live status and progress bar; work threads grouped by outcome with per-task member chips; the roster with each agent's current tool call; a screenshot gallery parsed from `Screenshot: <path> \| <caption>` posts |
| **Board** | Multi-channel message board (`#main` plus custom channels) with `@member` wakeups, `#seq` cross-references, `[done]` / `[stall]` / `[quota]` tags. You can post as the coordinator. |
| **Members** | Live roster filtered by working / waiting / needs attention; token and cost usage; stall and quota alerts; model switching; stop and kill controls |
| **Graph** | Live topology of the coordinator and workers, with spawn and mention edges |

All four tabs update live over the app's existing `/api/ws` socket, or over per-clank SSE. See [`SWARM_API.md`](SWARM_API.md) for the full event contract.

### Isolated git worktrees

| `workspace` | What each worker gets | Use it for |
| --- | --- | --- |
| `share` | Its own `git worktree` on branch `swarm/<id>/<name>`, sharing `.git` objects with the main checkout | Authors working in parallel |
| `inherit` | The main working tree | Scouts, reviewers, verifiers, a lone author |
| `branch` | A separate `git clone --local` | Fully isolated work |

Authors working in parallel never touch each other's files. Reviewers can still read any commit with `git show <sha>`. For sharded work, `n` or `tasks: [...]` on `clank_add` creates `name-1..k`, and `fork: "<member>"` starts a worker with another member's context (or the coordinator's).

### Switching models when quota runs out

When an agent's quota pool runs dry, the board shows a `[quota]` alert. The coordinator switches that agent to another model without killing it using `clank_model`:

```json
{
  "name": "realtime",
  "model": "claude-sonnet-5-5",
  "backend": "claude",
  "effort": "high",
  "reason": "agy-gemini pool exhausted"
}
```

### Built-in Stateless HTTP MCP Endpoints

Every ACP session and Clank worker talks directly to `roger-backend` over **Stateless Streamable HTTP MCP** (scoped automatically via Bearer session tokens — no external CLI wrapper required):

| Endpoint | Injected Profile | Tools |
| --- | --- | --- |
| `POST /mcp/integrations` | All chats & workers (`roger-integrations`) | `linear_list`, `linear_get`, `linear_comment`, `linear_update`, `slack_channels`, `slack_history`, `slack_post`, `browser_capture` |
| `POST /mcp/clank?role=coordinator` | Chats running `/clank` or owning a linked swarm (`roger-clank`) | `clank_init`, `clank_models`, `clank_add`, `clank_status`, `clank_status_set`, `clank_title`, `clank_plan`, `clank_post`, `clank_read`, `clank_wait`, `clank_model`, `clank_kill`, `clank_channel` |
| `POST /mcp/clank?role=worker&swarm_id=...&member=...` | Clank workers (`roger-clank`, server-pinned to swarm + member) | `clank_post`, `clank_read`, `clank_status`, `clank_wait` |
| `POST /mcp/orchestrator?role=orchestrator` | Orchestrator chat (`roger-orchestrator`) | `projects_list`, `chats_list`, `chats_get`, `chats_create`, `chats_send`, `chats_stop`, `chats_diff`, `work_list`, `work_get`, `work_track`, `work_upsert`, `work_done`, `work_delete`, `work_task_list`, `work_task_add`, `work_task_resolve`, `work_task_cancel` |
| `POST /mcp/orchestrator?role=task-worker` | Stream chats executing a dispatched task (`roger-task-worker`) | `work_task_complete`, `work_task_escalate` |

---

## The Workspace

<p align="center">
  <img src="docs/images/workspace-chat.png" alt="Chat workspace: a /clank prompt with a Linear issue context chip, a lane/agent/model table, the Open Clank card, the model picker and the Linear drawer" width="100%" />
  <br />
  <sub>A <code>/clank</code> launched from a chat with a Linear issue attached. Lanes are split across model families, and the Open Clank card is one click away.</sub>
</p>

Chats run on **Claude Code (ACP)** and **Antigravity ACP** out of the box. You can add your own ACP or CLI agents in Settings. Each chat can get its own git branch and worktree.

### The context drawer

A resizable drawer next to every chat has eight tabs:

| Tab | What it does |
| --- | --- |
| 💬 **Side Chat** | A scratch conversation linked to the current chat |
| ⌨️ **Terminal** | Embedded terminal (xterm.js) |
| 📄 **Docs** | Browse the workspace's markdown and leave inline review comments that go back to the agent |
| 🌐 **Browser** | Capture URLs or local PNGs inline (`browser_capture` MCP tool) |
| 🎫 **Linear** | Search, filter and attach issues as chat context |
| \# **Slack** | Browse channels, DMs, group DMs and threads; attach messages, threads or whole conversations |
| 🔀 **Changes** | Unified git diffs plus an AI-written **Change Guide**: the change split into chapters, each with a risk and reversibility tier and a checkbox to mark it reviewed |
| 🤖 **Clank** | The four-tab view described above |

### More features

- **Unified MCP registry.** Configure, discover or import MCP servers (stdio / HTTP / SSE) once. They are passed to Claude, Antigravity, Clank workers and custom ACP agents.
- **Quick Entry.** Press <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>Space</kbd> in any app to open a floating prompt that sends to the current chat or a new one. The shortcut can be changed in Settings.
- **Built-in slash skills.** [`clank`](.agents/skills/clank/SKILL.md), [`verify`](.agents/skills/verify), [`browser`](.agents/skills/browser), [`linear`](.agents/skills/linear) and [`slack`](.agents/skills/slack).
- **Chat tools.** Session handoff, message queueing, context-window and provider-usage popovers, global search, transcript detail levels (<kbd>Ctrl</kbd> <kbd>O</kbd>), and per-project approval rules.

---

## Native Linear & Slack, with a human approval gate

- **Linear.** Browse and attach issues from the drawer, `@`-mention issues in the composer with hover previews, and give agents `linear_list`, `linear_get`, `linear_comment`, and `linear_update` over `/mcp/integrations`.
- **Slack.** Uses your own user token (`xoxp-…`), so Roger reads and posts as you. Bring channels, DMs, group DMs, threads and single messages into context, and give agents `slack_channels`, `slack_history`, and `slack_post` over `/mcp/integrations`. Agents address conversations by ID or `#name` (not a person's name), and see authors and mentions as names.
- **🛡️ Approval gate.** Every write (`linear_comment`, `linear_update`, `slack_post`) pauses for you in the UI. You can **Approve**, **Edit** or **Reject** it before it runs. A Slack post's destination can't be changed on the card. Reading DMs and group DMs also asks, once per chat.
- **🔐 Agents never see your secrets.** `LINEAR_API_KEY`, `SLACK_USER_TOKEN`, `SLACK_BOT_TOKEN` and `ANTHROPIC_API_KEY` are removed from agent and worker processes. Agents talk to Roger's stateless HTTP MCP endpoints with least-privilege Bearer session tokens injected automatically into `mcpServers[]`.

---

## Architecture

```text
┌──────────────────────── Electron 35 shell ────────────────────────┐
│  Svelte 5 + TypeScript + Vite 6 UI · Quick Entry · Notifications  │
└─────────────────────────────────┬─────────────────────────────────┘
                                  │ REST · WebSocket /api/ws · SSE
┌─────────────────────────────────▼─────────────────────────────────┐
│ roger-backend  (Rust · Axum 0.8 · Tokio · SQLite WAL)             │
│                                                                   │
│  http/          Thin REST/SSE adapters + /api/ws event hub        │
│  runtime/       Shared ACP transport, sessions, registry,         │
│                 updates, and provider CLI/model/usage modules     │
│  mcp/           Stateless HTTP MCP (/mcp/{integrations,clank,     │
│                 orchestrator}), MCP registry, and OAuth sign-in   │
│  coordination/  Clank swarms, work streams/tasks, orchestrator    │
│  workspace/     Git diffs, change guides, files, PTY, skills      │
│  integrations/  Linear, Slack, Playwright capture, approval gate  │
│  sessions/      Chat title evaluation & routing helpers           │
└──────┬──────────────────────┬──────────────────────────┬──────────┘
       │ spawns (ACP)         │ git worktree / clone     │ Bearer tokens
┌──────▼────────────┐ ┌───────▼────────────┐ ┌───────────▼──────────┐
│ claude · agy ·    │ │ swarm/<id>/<name>  │ │ Stateless HTTP MCP   │
│ agent (Cursor)    │ │ per-worker trees   │ │ /mcp/{integrations,  │
│                   │ │                    │ │  clank,orchestrator} │
└───────────────────┘ └────────────────────┘ └──────────────────────┘
```

### Backend module layout (`backend/src/`)

| Module | Responsibility |
| --- | --- |
| **`http/`** | Thin Axum route adapters split by domain (`chats.rs`, `projects.rs`, `workspace.rs`, `integrations.rs`, `settings.rs`), WebSocket hub (`ws.rs`), and `AppState` / router assembly (`mod.rs`). |
| **`runtime/`** | Deep ACP runtime seam: shared JSON-RPC transport & session open/resume/load/fork (`acp_transport.rs`), interactive session manager (`acp_manager.rs`), agent registry (`agent_registry.rs`), CLI updater (`agent_updates.rs`), and `providers/` (`cli.rs`, `claude.rs`, `antigravity.rs`, `models.rs`, `usage.rs`). |
| **`mcp/`** | Built-in stateless HTTP MCP endpoints under `server/` (`/mcp/integrations`, `/mcp/clank`, `/mcp/orchestrator`), workspace-trusted MCP server registry (`registry.rs`), and sign-in flow tracking (`sign_in.rs`). |
| **`coordination/`** | Multi-agent coordination: Clank swarms (`swarm/`), work streams & task DAGs (`work.rs`), and orchestrator dispatcher (`orchestrator.rs`). |
| **`workspace/`** | Local repo & editor features: git status/branches/diffs (`git_diff.rs`), AI Change Guides (`change_guide.rs`), workspace file/doc reader (`markdown_files.rs`), interactive PTY terminals (`terminal.rs`), and skills (`skills.rs`). |
| **`integrations/`** | External service adapters (`external.rs` for Linear, Slack, Playwright browser capture) and the human-in-the-loop write approval queue (`approval_gate.rs`). |
| **`sessions/`** | Chat session helpers such as background title evaluation and routing suggestions (`chat_title.rs`). |
| **Root** | `main.rs` (auth middleware & server bootstrap), `db.rs` (SQLite WAL persistence, backwards-compatible with legacy DBs), `models.rs`, `llm.rs`, and `setup.rs`. |

| Layer | Stack |
| --- | --- |
| **UI** | Svelte 5, TypeScript, Vite 6, `lucide-svelte`, `highlight.js`, `@xterm/xterm`. Entry points: `index.html` (app) and `quick-entry.html` (Quick Entry). Legacy Team Personas and Grok Bot views have been removed in favor of `/clank` and native ACP sessions. |
| **Desktop** | Electron 35 ([`electron/main.cjs`](electron/main.cjs)) runs `roger-backend` and restarts it if it crashes, remembers window bounds and registers the global Quick Entry shortcut. Packaged with `electron-builder`. |
| **Backend** | Rust 2021 ([`backend/`](backend)): `axum` (REST, WebSocket, multipart), `tokio`, `rusqlite` (bundled SQLite in WAL mode), `reqwest` (rustls). |
| **Binaries** | `roger-backend` (server + built-in stateless HTTP MCP endpoints) and `roger-mock-acp` (mock agent for tests). There is no CLI wrapper binary; agents invoke `/mcp/{integrations,clank,orchestrator}` directly. |
| **Storage** | `ROGER_DATA_DIR` (defaults to `<app data>/Clankers`; the folder keeps its earlier name so existing data stays in place). Each clank has its own database at `swarms/<id>/swarm.db`. |

The clank HTTP and WebSocket contract is documented in [`SWARM_API.md`](SWARM_API.md).

---

## Getting Started

### Prerequisites

- [Bun](https://bun.sh) and Node.js (dev and lint scripts run through `node`)
- Rust toolchain (`cargo`)
- Git
- The agent CLIs you plan to use:
  - **Claude Code**: the `claude` CLI, signed in with your subscription
  - **Antigravity**: the `agy` CLI (for Gemini 4 lanes)
  - **Cursor**: the `agent` CLI (optional, for `cursor:grok`)

### Develop

```bash
bun install
bun run dev        # incremental cargo build → Vite on :4000 → Electron
```

| Command | What it does |
| --- | --- |
| `bun run dev` | Builds the Rust backend (incremental), starts Vite at `http://127.0.0.1:4000`, launches Electron |
| `bun run dev:vite` | Starts only the Vite dev server. `/api` is proxied to `http://127.0.0.1:47821`. |
| `bun run start` | Launches Electron |

### Build & package

| Command | What it does |
| --- | --- |
| `bun run build:web` | Builds the production UI into `dist/` |
| `bun run build:rust` | `cargo build --release` for the Rust backend |
| `bun run build` | Runs both builds |
| `bun run package:mac` | Builds a macOS arm64 `.dmg` and `.zip` into `release/` |

### Test & lint

| Command | What it does |
| --- | --- |
| `bun run test` | Rust tests (`cargo test`), then `bun run check` |
| `bun run lint` | UI style linter ([`scripts/lint-ui.mjs`](scripts/lint-ui.mjs)) and `svelte-check --fail-on-warnings` |
| `bun test` | Frontend unit tests in [`tests/`](tests) |

### Key environment variables

| Variable | Purpose |
| --- | --- |
| `ROGER_PORT` | Backend port (default `47821`) |
| `ROGER_BIND` | Bind address (default `127.0.0.1`). The backend won't start on a non-loopback address unless `ROGER_AUTH_TOKEN` is set. |
| `ROGER_AUTH_TOKEN` | Bearer token for remote access to the backend |
| `ROGER_DATA_DIR` | Where chats, agents, MCP config and clank databases are stored |
| `ROGER_CORS_ORIGINS` / `ROGER_ALLOW_REMOTE_ORIGINS` | Extra allowed origins |
| `LINEAR_API_KEY` / `SLACK_USER_TOKEN` | Integration credentials (can also be set in Settings; stripped from agent subprocesses). `SLACK_BOT_TOKEN` still works when there is no user token. |

---

<div align="center">
<sub>Built for people who would rather run a team of agents than babysit one.</sub>
</div>
