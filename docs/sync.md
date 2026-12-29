# How several Macs stay in step

Each Mac runs a full Roger with its own database, and its window only ever talks to that. One Mac that is always on is the hub. The others connect to it in Settings, Workers, and exchange changes in the background. Without a hub nothing changes, and nothing extra is stored.

## Rules

- **A thread runs where it started.** Sub-threads follow their parent. Other Macs show a copy with the home Mac's name.
- **Writing to a thread that lives elsewhere** (a message, an answer, a plan edit) is saved here first, then carried out at its home. If that is the hub and it can be reached, this happens at once. Otherwise it waits, and Settings shows how many changes are waiting.
- **Work that needs the thread's files** (diff, merge, terminal) goes through to the hub live, or is refused with the name of the Mac to use.
- **A change is carried out once.** If a Mac stops halfway, or the change waited over 30 days, a card asks instead of trying again.
- **Clashes are chosen by a person.** Edits to different lines are combined. Anything else becomes a card with both versions. An agent may recommend one, but agents and Turbo cannot pick.
- **Workspaces and `workspace_repos` are shared.** Each workspace's repositories (`workspace_repos`) sync across Macs while each Mac keeps its own local `path` (cloned under its local `projects_root` when needed). Two Macs that add the same single-repo GitHub workspace join on `github_repo` into one workspace.

## What stays on each Mac

Settings, keys, agent sessions, workers, caches, side chats outside threads, and Slack links.

## Where the code is

| Part | Place |
| --- | --- |
| What changed, and merging it | `crates/roger-sync` |
| Connection, hub routes, waiting changes, clash cards | `crates/roger-backend/src/sync` |
| Which Mac a thread runs on | `coordination/orchestrator/home.rs` |
| Settings and status line | `crates/roger-app/src/gui/hub.rs`, `roger-state/src/features/settings/hub.rs` |

Both Rogers must be the same version. If their tables differ, syncing stops and says which Macs to update.

## Setting up a hub

```bash
roger-backend hub init --data-dir <folder>   # makes the settings and a token
roger-backend hub install                    # keeps it running with launchd
roger-backend hub serve-https                # publishes it over HTTPS on your tailnet (phone app)
roger-backend hub status
```

Then enter its address and token in Settings, Workers, Hub.

`hub serve-https` runs `tailscale serve --bg --https=443 http://<bind-ip>:<port>` (add `--print` to only show it), reads the node's `DNSName` from `tailscale status --json`, prints `https://<name>/m/` and saves `public_url` in the hub config. It refuses to run while Tailscale Funnel is on for port 443. `Roger.app` ships the phone app, so the `roger-backend` inside it serves `/m/` as is. From a checkout, build it first with `scripts/build-web.sh`. `hub serve-https` warns when it finds no web client; it checks for the program you ran, so install the hub service with that same `roger-backend`, and note that the service does not get `ROGER_WEB_DIR` from your shell. Restart the hub afterwards: the phone app's origin check and pairing links use `public_url`. `ROGER_DEVICE_ORIGINS` (comma-separated origins) allows extra origins for paired phones.

Pair a phone by making a code (`POST /api/devices/pairings` with the hub token), opening `https://<name>/m/` on the phone and entering it. A code works once, for five minutes, and is burned after five wrong tries. The phone then holds a per-device cookie that can be revoked with `DELETE /api/devices/{id}`. Paired phones cannot use `/mcp/*`, the vault, project secrets, workers, sync, device management or integration-token routes, and they never see API keys in settings.
