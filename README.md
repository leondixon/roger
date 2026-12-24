<div align="center">

<img src="public/icon.png" alt="Roger, a small gold robot" width="96" />

# Roger

### Your coding agents, in orbit

Every planet is a repo. Every robot is an agent.<br />
When one needs you, it holds up a sign.

<a href="docs/media/roger.mp4"><img src="docs/media/roger-preview.webp" alt="Roger in 13 seconds: agents orbit their repos, a new one is sent out from a request, a plan is approved, three designs are compared, and finished work is merged" width="100%" /></a>

**[▶ Watch the 54-second video](docs/media/roger.mp4)**

[The orbit](#the-orbit) ·
[How it works](#how-it-works) ·
[What you get](#what-you-get) ·
[Get started](#get-started) ·
[Architecture](#architecture)

</div>

---

Roger is a desktop app for running many coding agents at once without losing track of them. You ask for something in plain words. Roger picks the repo and the model, starts an agent in its own git worktree, and comes back to you only when there is something to decide.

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

## Get started

Roger is an early alpha, built for macOS on Apple silicon. You need Git and at least one agent, installed and signed in: Claude Code (`claude`) or Antigravity (`agy`).

1. Download the `.dmg` from the [latest release](https://github.com/leondixon/roger/releases/latest) and drag Roger to Applications.
2. Open Roger. macOS blocks it the first time, because the alpha isn't notarised by Apple.
3. Go to **System Settings → Privacy & Security** and click **Open Anyway**.

### Run from source

You also need:

- [Bun](https://bun.sh) and Node.js
- [Rust](https://rustup.rs) (`cargo`)

```bash
git clone https://github.com/leondixon/roger.git
cd roger
bun install
bun run dev
```

The first run compiles the Rust backend, so it takes a few minutes. Roger then checks which agents you have. Choose **Add project…** in the launcher to add your first repo.

To build the app itself, run `bun run package:mac`. The `.dmg` and `.zip` land in `release/`.

### Commands

| Command | What it does |
| --- | --- |
| `bun run dev` | Builds the backend, starts Vite on port 4000 and opens the app |
| `bun run dev --test` | Starts Roger Test, a hidden copy with demo data, for agents to inspect and screenshot |
| `bun run dev --test --show` | The same, with its window visible |
| `bun run build` | Builds the UI and the release backend |
| `bun run package:mac` | Builds the macOS app |
| `bun run test` | Runs the Rust tests, then the type and style checks |
| `bun test tests` | Runs the frontend unit tests |
| `bun run lint` | Runs the style, comment and Svelte checks |

### Settings from the environment

Everything you need day to day is in **Settings**. These are for development and remote access:

| Variable | Purpose |
| --- | --- |
| `ROGER_PORT` | Backend port. Default `47821`. |
| `ROGER_BIND` | Address to listen on. Default `127.0.0.1`. Any other address also needs `ROGER_AUTH_TOKEN`. |
| `ROGER_AUTH_TOKEN` | Bearer token for the backend |
| `ROGER_DATA_DIR` | Where Roger keeps its data. Default `Clankers` in your app data folder: the earlier name, kept so existing data stays in place. |
| `ROGER_CORS_ORIGINS` | Extra origins the backend accepts |

## Architecture

```text
┌───────────────────────── Electron 35 ─────────────────────────┐
│  Svelte 5 + TypeScript UI · Quick Entry · notifications       │
└───────────────────────────────┬───────────────────────────────┘
                                │ REST · WebSocket
┌───────────────────────────────▼───────────────────────────────┐
│  roger-backend: Rust · Axum · Tokio · SQLite                  │
│                                                               │
│  coordination/  threads, decisions, sub-threads, sandboxes    │
│  runtime/       agent processes over ACP, models, usage       │
│  mcp/           Roger's own MCP servers, registry, setup      │
│  workspace/     diffs, review ranking, repo index, terminals  │
│  integrations/  Linear, Slack, screenshots, approval gate     │
│  sandbox_mode/  the made-up shop behind Try it live           │
│  http/          routes and the live event socket              │
└──────────┬─────────────────────────────────────┬──────────────┘
           │ ACP                                 │ MCP over HTTP
┌──────────▼──────────┐               ┌──────────▼──────────────┐
│  claude · agy       │──────────────▶│  /mcp/orchestrator      │
│  one worktree each  │               │  /mcp/integrations      │
└─────────────────────┘               └─────────────────────────┘
```

- **Agents speak [ACP](https://agentclientprotocol.com).** You can add your own ACP agent in Settings.
- **Agents talk back over MCP.** `/mcp/orchestrator` is how they publish work, ask for decisions and start sub-threads. `/mcp/integrations` gives them Linear, Slack and screenshots. Each agent gets its own token.
- **The orbit is a canvas.** The 2.5D scene is drawn in [`src/lib/orbit25`](src/lib/orbit25), with no 3D library.

---

<div align="center">
<sub>Everything in the video and pictures is made-up data from Roger's sandbox.</sub>
</div>
