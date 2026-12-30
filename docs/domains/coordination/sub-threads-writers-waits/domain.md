# Sub-Threads, Writers & Waits — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`orchestrator/{waits,subthreads,machine_runs,build_teams,turbo,blockers,linear_blockers,ticket_graph,ticket_manager,handoff}.rs`

## Core Types

`WaitRule`, `Wait`, `AutofixClaim`, `SubthreadSpec`, `MachineRun`, `MachineRunTarget`, `Slice`, `ResolvedLinearBlockers`, `TicketReadiness`, `TicketWaveResponse`, `TicketBatchSpawnResponse`, `SourceThreadContext`

## Where a Turbo Lead Runs

On a Mac that is not a hub, the lead runs there. A lead held on the hub, or a thread already on a worker that is switched to Turbo, runs on a worker. The machine holding the thread keeps a checkout of the lead's branch, merges finished slices into it, and sends the merged commit with the lead's next turn, where the worker merges it into the lead's folder.

## Events

No events of its own.
