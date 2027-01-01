# How several Macs stay in step

Each Mac runs a full Roger with its own database, and its window only ever talks to that. One Mac that is always on is the hub. The others connect to it in Settings, Workers, and exchange changes in the background. Without a hub nothing changes, and nothing extra is stored.

## Rules

- **A thread runs where it started.** Sub-threads follow their parent. Other Macs show a copy with the home Mac's name.
- **Only a hub owns workers.** A machine must be set up as a hub (either inside the Roger app via **Set up as hub** or as a `hub serve` service) before it can register or drive workers. A connected member Mac displays the hub's workers underneath the hub and proxies all worker changes through the hub; a worker machine cannot register child workers. Workers previously paired on a member Mac are held until their running threads finish, then automatically moved to the hub without duplicates (`worker_id` then URL check).
- **A new thread on Auto is held by the hub when it can be reached**, so it keeps running while this Mac sleeps. The hub gives it to one of its workers and never runs it itself; if they are all busy, it waits. If the hub is away, Auto refuses to start silently and offers **Start on this Mac**; choose This Mac directly to keep it here.
- **The hub runs a thread only when you pick it by name.** The pick covers one thread, then the launcher goes back to Auto. If the hub is away or set to no project work, nothing starts and you are told why. A hub set to no project work is not offered at all.
- Follow-ups from a card, grouped sub-threads and tickets started in a batch still start here.
- **Writing to a thread that lives elsewhere** (a message, an answer, a plan edit) is saved here first, then carried out at its home. If that is the hub and it can be reached, this happens at once. Otherwise it waits, and Settings shows how many changes are waiting.
- **Cancelling, stopping or deleting a thread, or cancelling its merge**, works from any connected Mac, wherever the thread runs, even when the hub runs another version. If its home is away, the request waits and Roger says so. Stop and cancel-merge give up after 10 minutes and a card tells you. The orchestrator chat can cancel, stop and delete too; an agent working on a thread cannot.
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
| Transferring the hub to a worker's Mac | `crates/roger-backend/src/hub/transfer` |

Both Rogers must be the same version. If their tables differ, syncing stops and says which Macs to update.

## Setting up a hub

A Mac can become a hub directly inside the Roger app via **Settings > Workers > Set up as hub** (`POST /api/hub/setup`, reversible via `DELETE /api/hub/setup`), which takes effect without restarting, listens on Tailscale when available, and lets other Macs join with per-device pairing codes. For an always-on headless hub service:

```bash
roger-backend hub init --data-dir <folder>   # makes the settings and a token
roger-backend hub install                    # keeps it running with launchd
roger-backend hub serve-https                # publishes it over HTTPS on your tailnet (phone app)
roger-backend hub status
```

`hub init` also installs any missing tools; `--skip-tools` turns that off. Then enter its address and token in Settings, Workers, Hub.

### One credential per Mac

A Mac can join with a pairing code instead of the hub token. On a Mac that is already connected (or a window on the hub), press **Settings, Workers, Hub, Devices, Pair a Mac**. On the new Mac, enter the hub's address and type the code in the token field. Its backend redeems the code at the hub (`POST /m/join` with its sync machine id) and gets its own `rgd_` token, which the window keeps in `hub_token` in its data folder (plain text, `0600`), like the hub token. The hub stores it in `devices` with scope `member` and that `machine_id`; joining again from the same Mac revokes its earlier token.

A member token acts like the hub token, except that it cannot change `/api/sync/hub` or move the hub (`/api/hub/transfer*`), and sync refuses it when the caller says it is another Mac. The **Devices** list shows the hub's phones and member Macs, each with **Revoke**; from a member Mac it is fetched from the hub (`/api/hub/devices*`). A revoked Mac's next sync shows "The hub did not accept the token." Macs connected with the hub token keep working and are not listed; to cut them off, run `hub init` again to replace the token.

`hub serve-https` runs `tailscale serve --bg --https=443 http://<bind-ip>:<port>` (add `--print` to only show it), reads the node's `DNSName` from `tailscale status --json`, prints `https://<name>/m/` and saves `public_url` in the hub config. It refuses to run while Tailscale Funnel is on for port 443. `Roger.app` ships the phone app, so the `roger-backend` inside it serves `/m/` as is. From a checkout, build it first with `scripts/build-web.sh`. `hub serve-https` warns when it finds no web client; it checks for the program you ran, so install the hub service with that same `roger-backend`, and note that the service does not get `ROGER_WEB_DIR` from your shell. Restart the hub afterwards: the phone app's origin check and pairing links use `public_url`. `ROGER_DEVICE_ORIGINS` (comma-separated origins) allows extra origins for paired phones.

**Settings, Workers, Hub, Pair a phone** does all of this from any Mac on the hub: it sends the hub this Mac's copy of the phone app if the hub has none of its own (kept in `phone-app` in the hub's data folder), publishes it over HTTPS (on the port it already uses, else 8443), saves `public_url` without a restart, and shows the link with a code. Agents can do the same with the `phone_app_open` tool, except Turbo threads and threads on workers. After updating the hub, press it again to refresh a copy that a Mac sent. On Linux, `tailscale serve` needs `sudo tailscale set --operator=$USER` once.

To pair by hand, make a code (`POST /api/devices/pairings` with the hub token), opening `https://<name>/m/` on the phone and entering it. A code works once, for five minutes, and is burned after five wrong tries. The phone then holds a per-device cookie that can be revoked with `DELETE /api/devices/{id}`. Paired phones see the hub's workers (name, status and free slots only, from `GET /api/hub/workers`) and can start a thread on one, but cannot use `/mcp/*`, the vault, project secrets, worker management, sync, device management (including `/api/hub/devices*`) or integration-token routes, and they never see API keys in settings.

### A hub on Linux, such as a Raspberry Pi

The hub runs as a systemd user service. It keeps retrying every 5 seconds, because after a reboot its Tailscale address may not exist yet. Run these once on that machine:

```bash
sudo tailscale set --operator=$USER   # lets the hub publish itself over HTTPS
loginctl enable-linger $USER          # starts the hub at boot, before anyone logs in
```

A service installed by an older Roger does not have the retry. Run `roger-backend hub install --config <config.json>` again to get it. `systemctl --user cat roger-hub` shows which config it uses. Never run `hub init` on a hub that already exists.

Do not build the phone app there. Build it on a Mac connected to the hub, and send it:

1. Update the hub and that Mac to the same commit.
2. On the Mac, run `scripts/build-web.sh`, or use `Roger.app`, which includes it.
3. Press **Pair a phone**. This replaces the hub's copy, and paired phones stay paired. Ignore the code if you have no phone to add.

## Keeping the hub up to date

A hub installed as a service checks `origin/main` every minute. When a commit changes the backend, it:

1. Builds that commit in its own checkout and opens a copy of the database with the new build.
2. Stops new threads and merges from starting on the hub, and waits for the running ones to finish. Threads on workers carry on.
3. Backs up the database, swaps the program and restarts. Workers update once the new build has run for a minute.

A build that fails is not installed, and is not tried again until `main` moves or you press **Retry**. A new build that fails to start three times, or does not settle within ten minutes, is replaced by the previous one. An offline or sleeping worker updates when it reconnects.

Settings, Workers, Hub shows the state and has the **Follow main** switch. **Update now** does not wait for running threads, but still waits for merges. An update that changes the synced tables always waits for your OK, because Macs stop syncing until `Roger.app` is updated on them.

### The hub build

Hubs and workers build a lean `roger-backend`: `--no-default-features --features hub`, with incremental release builds kept in the checkout's `target/`, so a small change rebuilds in seconds rather than minutes. If a build fails, it is tried once more without the incremental cache. The lean build leaves out what only a desktop Mac uses: Try it live sandboxes, dev auto-fix, explainer videos, artifact and standalone side chats, and terminal, repo and vault cards. A phone or window attached to the hub does not offer them. Plan side chats (so plan notes) and worker pairing cards are in every build, because other Macs send them to the hub. `Roger.app` and `scripts/dev.sh` build the default `desktop` feature and keep everything. The wire protocol, sync and the database are the same in both builds.

The hub needs `git` and `cargo`. A hub started by hand, or a build with commits that are not on `main`, is not updated automatically.

## Transferring the hub to another machine

In Settings, Workers, Hub, press **Transfer hub to <worker>**. It moves this Roger to the machine of that paired worker (a Mac, or Linux with systemd such as a Raspberry Pi), which becomes the hub, and this Mac becomes a member. It is for a Mac that is not yet connected to a hub.

A hub can run project threads itself. On its first start it decides from its memory: a machine with less than 15 GB, such as a Raspberry Pi, only passes work on, and a larger one runs project threads too. Change it in Settings, Workers, Hub with **Machine actions only (no project work)**. While that is on, merge gates and checks run on workers too, the hub is not offered in the machine picker, and any pick of it is refused. Turbo threads held on the hub are led from a worker: the hub merges their slices and sends the result back before the lead's next turn. A worker from before this needs an update before it can lead one. A worker returns a report of what it ran, and one that was away catches up when it is back.

### Before

1. Install the same Roger on both. On a Mac, the worker must run from `Roger.app`, or it cannot serve the phone app: `/Applications/Roger.app/Contents/MacOS/roger-backend worker install`. On Linux the hub runs without the phone app unless it is built with `scripts/build-web.sh`.
2. On that machine sign in at least one of the agents signed in here, and turn off system sleep. On a Mac, also log in automatically.
3. Finish every thread whose files are on **its** worker. Unfinished threads on other workers are handed to the new hub.

### Requirements

The same for every target:

| What | Needed |
| --- | --- |
| Memory | 4 GB in total (a "4 GB" board passes), 1 GB available |
| Free disk on the target | 32 GB, or twice the data size plus 2 GB if that is more |
| Free disk on this Mac, for the backup | Twice the data size plus 1 GB |
| Agents | At least one of this Mac's signed-in agents. The others are listed as a warning |

A switched-on worker that does not answer does not block the transfer. It is named in a warning and catches up when it is back. Its threads stay waiting for it and move to the new hub. A thread running on a worker that answers does block.

Each check result, from the check button or from the transfer itself, is added as one line to `hub-transfer-checks.jsonl` in this Mac's data folder: time, target, checks and warnings. Saved keys are removed from the lines, only this user can read the file, and the last 50 are kept.

### What it does

| Step | What happens |
| --- | --- |
| Check | Version, free disk, memory, agents, phone app, key storage, GitHub access, threads. Changes nothing, and names the fix |
| Pause | Autopilot and the queue stop |
| Back up | This Mac to `hub-transfer-backups/` in its data folder; the other to `roger-hub/transfer-backups/` |
| Switch off workers here | So nothing changes after the copy, and only one Mac ever drives a worker |
| Copy | Database, attachments, settings and keys |
| Start the hub | Clones the projects, installs the hub service, serves HTTPS on port **8443** (443 is left alone), then gives it the workers |
| Connect | This Mac syncs with the hub, autopilot is restored there only, and the worker service there is removed |

Progress shows in Settings. A failure, or Roger quitting midway, puts the old setup back. Old workers are switched on again only after the new hub confirms it has stopped; until then Settings shows that it is waiting. If this Mac cannot reach it, run `/Applications/Roger.app/Contents/MacOS/roger-backend hub uninstall` on it to stop the hub; the undo finishes once the two can talk again.

### Afterwards

- Pair phones again at the new address, `https://<name>.<tailnet>.ts.net:8443/m/`.
- Keep the workers on this Mac switched off.
- The hub follows `main` by itself (see [Keeping the hub up to date](#keeping-the-hub-up-to-date)). `Roger.app` on this Mac still has to be updated separately.
- The hub runs the program file the worker ran. Keep `Roger.app` where it is.
- The backups contain keys. Delete them when you no longer need them.

Worktrees, build caches and agent sessions are not copied or backed up. The exception is the sessions of handed threads, whose files are on a worker.

## Moving the workers to the hub

The manual way, for when the hub already exists. Do the first stage any time. The rest interrupts work on the workers.

### Before

1. On the hub Mac, run `roger-backend hub status`, `roger-backend worker status` and `tailscale serve status`. Stop if it has less than 100 GB free, is short of memory when idle, or does not serve `/m/` from its own hub.
2. Back up both Macs. Quit Roger and copy its data folder. On the hub Mac, copy the hub's data and settings folders.
3. Install the same Roger on both. On the hub Mac turn off system sleep and log in automatically, as the hub starts only after login. Do not open `Roger.app` there normally.
4. If the hub already exists, do not run `hub init` again, as it replaces the token.
5. Connect the other Mac in Settings, Workers, Hub, and wait for "up to date". On the hub, clone the projects, sign in the agents, enter the Linear and Slack keys and MCP servers, and set the load limits (start with 2 threads and 1 heavy command on a 16 GB Mac). Leave autopilot off. Use a window on the hub: `roger-app --backend-url <hub> --token-file <file>`.

### Switch

6. Finish every thread on a worker: merge it, close it, or let its turn end and set it to run on this Mac.
7. On the old Mac, turn autopilot off, then switch off every worker in Settings. This is the only thing that stops both Macs driving a worker, so never switch one back on while the hub drives it.
8. Pair each worker on the hub with its current token. The token is in the worker's token file (`roger-backend worker status` shows where).
9. If the hub Mac also ran a worker service, run `roger-backend worker uninstall` there. The hub runs agents itself.
10. On the hub, turn autopilot on. Auto there only ever uses workers.

### Rolling back

| Stopped after | Do this |
| --- | --- |
| Step 5 | Disconnect the hub in Settings |
| Step 7 | Switch the workers back on |
| Step 8 | Turn off autopilot and remove the worker on the hub, then switch it back on here |
| Step 9 | Also run `worker install` on the hub Mac |
| Step 10 | Also turn autopilot back on here |

Threads made on the hub stay there. Finish them before turning the hub off.

### Check

With the other Mac closed, start a thread from the phone on a worker, answer it and merge it. Then restart the hub Mac and check the hub, `/m/` and the workers come back on their own.
