# Decisions made on 27 December 2026

Made without asking, so each can be checked and undone. Undo with `git revert <commit>` unless the entry says otherwise. Nothing here has touched real data.

## What you see

| Decision | Why | Commit | To undo |
| --- | --- | --- | --- |
| The Hub section in Settings now says "Keeps this Mac's threads in step with a Roger that is always on. Each thread still runs on the Mac it was started on." | It said syncing was not available | `274b42a` | Revert |
| The status line shows how many changes wait, when it last synced, and how many threads need a choice | You need to know whether your work has reached the hub | `76ea954` | Revert with `274b42a` |
| The existing machine badge also shows the home Mac of a synced thread | Uses what is there, so no new element | `b277bda` | Remove the `sync_machines` line from `TASK_COLS` |
| Clashes use the normal decision card, labelled "Two Macs", without the note box or Discuss | One choice, with no way to add a note that would be ignored | `0d0e5e4` | Revert only the `decision.rs` part. Without the rest, these cards are never shown |
| These cards show even while the thread works | A clash often arrives just as a message starts the thread | `0d0e5e4` | As above |
| "Recommended" shows only if an agent compared the versions. The first option is still preselected | Otherwise it looks like advice nobody gave | `a359a48` | Revert |
| The project button under the message box shows even with no projects | It is where you add the first one | `b4f5c69` | Revert |
| The thread inspector's header starts 88 px in | It sat under the window buttons. The old Roger does the same | `717b6fb` | Revert |
| Orbit's strip of waiting cards moves left in smaller windows | It ran under the thread list and Slack | `996b787` | Revert |
| The Hub section says "Refused" with the reason when the hub token is missing or this Roger is itself a hub | It said "Connected" though nothing could sync | `0ea18e9` | Revert |
| The Hub status keeps updating after a failed reconnect | It froze on the last message | `4267cc3` | Revert |
| Disconnecting or switching hubs forgets the old hub's threads and address first | Requests for the old hub's threads could go to the new one | `832bc17` | Revert |
| Macs use the name from System Settings | Both could otherwise be called "Mac" | `da88998` | Revert |

## How syncing behaves

All in `1a3dd3b`, `b277bda` and `b0716d9`. Turn it off by not connecting to a hub.

| Decision | Why | Other choice |
| --- | --- | --- |
| Every Mac keeps a full Roger. The window never depends on the hub | Work goes on without internet or the mini | The Mac only shows the hub's window |
| A thread has one home Mac and does not move | Two agents on one thread would undo each other | Move threads between Macs. Can be added later |
| A message to a thread elsewhere waits if its Mac is off | Better than refusing it | Refuse until it is back |
| Edits to different lines combine without asking | No information is lost | Always ask |
| Only a person picks between versions, also for Turbo | You said both agents show you the options | Let Turbo pick |
| Dismissing a clash keeps what the thread already has | It changes nothing | Ask again |
| Deleted there but changed here: kept here, with a card | Deleting work is the harder mistake to undo | Delete everywhere |
| The same project (name and code) on two Macs becomes one. A different project with the same code gets a new code | Otherwise every project appears twice | Keep both |
| If a ticket number is taken, the hub keeps it and the other thread gets the next one | Numbers must be unique | Prefix numbers with the Mac |
| Changes older than 30 days ask before they run | The record of an earlier try may be gone | Run them |
| Different versions of Roger do not sync | Tables may not match, and data could be lost | Try anyway |
| Both sides start over if the hub is restored from a backup | The hub has forgotten changes it had confirmed | Lose what came after the backup |
| Settings, keys and Slack links do not sync | They belong to one Mac | Sync settings too |
| An agent compares clashing versions, which uses a small amount of your model allowance | You asked for agents to help resolve them | Set `ROGER_SYNC_COMPARE=0` on the hub |

## Structure

No behaviour was meant to change. The same tests ran before and after, and 17 pictures of the app were identical byte for byte.

| Decision | Commits |
| --- | --- |
| Backend: shared state, access, startup and events moved out of the web layer | `7e04960`, `06b8ce4`, `def58ca`, `fda1cf4`, `6724987` |
| Backend: one database file became a folder by subject | `3f408b7` to `7bf6a0c` |
| Threads: routes and storage split by subject | `29979d0`, `4c57663`, `a253c83`, `fc2e8aa` |
| App: cards, orbit and window frame became features. Drawing, layout and window code split | `fddeee1`, `265e2b6`, `725cdcc`, `620542f`, `0852275`, `2860a9e` |
| A check stops modules depending on each other the wrong way: `scripts/lint-boundaries.py` | `6d87a8b` |

Later work builds on these moves, so undoing one now means fixing conflicts. Known exceptions are listed at the top of the check.
