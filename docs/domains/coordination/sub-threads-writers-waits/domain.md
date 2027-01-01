# Sub-Threads, Writers & Waits — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`orchestrator/{waits,subthreads,machine_runs,build_teams,turbo,blockers,linear_blockers,ticket_graph,ticket_manager,handoff}.rs`, `orchestrator/clank/{plan,ledger,schedule,prompts}.rs`

## Core Types

`WaitRule`, `Wait`, `AutofixClaim`, `SubthreadSpec`, `MachineRun`, `MachineRunTarget`, `Slice`, `ResolvedLinearBlockers`, `TicketReadiness`, `TicketWaveResponse`, `TicketBatchSpawnResponse`, `SourceThreadContext`, `ClankSliceSpec`, `ClankSlice`, `ClankSliceState`, `ClankMode`, `ClankProgress`, `SplitRefusal`

## Clank

A lead's `task_run_writers` call with keyed items is a Clank plan. `clank::plan::validate` checks it (disjoint `owns`, no lead-owned files, acyclic `depends_on`, at least 2 start at once, easy or medium slots only). The plan is stored in `orch_clank_slices`. `clank::schedule` starts ready slices, merges each as it finishes, reruns a conflicting slice once from the lead's HEAD, retries a failed slice on the same slot and then one slot up, hands it back after 3 attempts, and resumes the lead once when nothing more can run. `orch_tasks.clank_mode` (`auto`, `on` or `off`) gates it.

## Where a Turbo Lead Runs

On a Mac that is not a hub, the lead runs there. A lead held on the hub, or a thread already on a worker that is switched to Turbo, runs on a worker. The machine holding the thread keeps a checkout of the lead's branch, merges finished slices into it, and sends the merged commit with the lead's next turn, where the worker merges it into the lead's folder.

## Events

No events of its own.
