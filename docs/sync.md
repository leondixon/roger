# How several Macs stay in step

Each Mac runs a full Roger with its own database, and its window only ever talks to that. One Mac that is always on is the hub. The others connect to it in Settings, Workers, and exchange changes in the background. Without a hub nothing changes, and nothing extra is stored.

## Rules

- **A thread runs where it started.** Sub-threads follow their parent. Other Macs show a copy with the home Mac's name.
- **Writing to a thread that lives elsewhere** (a message, an answer, a plan edit) is saved here first, then carried out at its home. If that is the hub and it can be reached, this happens at once. Otherwise it waits, and Settings shows how many changes are waiting.
- **Work that needs the thread's files** (diff, merge, terminal) goes through to the hub live, or is refused with the name of the Mac to use.
- **A change is carried out once.** If a Mac stops halfway, or the change waited over 30 days, a card asks instead of trying again.
- **Clashes are chosen by a person.** Edits to different lines are combined. Anything else becomes a card with both versions. An agent may recommend one, but agents and Turbo cannot pick.
- **Projects are shared.** Each Mac keeps its own folder for them. The same project added on two Macs becomes one.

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
roger-backend hub status
```

Then enter its address and token in Settings, Workers, Hub.
