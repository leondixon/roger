# Sub-Threads, Writers & Waits — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`orchestrator/{waits,subthreads,machine_runs,build_teams,turbo,blockers,linear_blockers,ticket_graph,ticket_manager,handoff}.rs`, `orchestrator/clank/{plan,ledger,schedule,prompts}.rs`

## Core Types

`WaitRule`, `Wait`, `AutofixClaim`, `SubthreadSpec`, `MachineRun`, `MachineRunTarget`, `Slice`, `ResolvedLinearBlockers`, `TicketReadiness`, `TicketWaveResponse`, `TicketBatchSpawnResponse`, `SourceThreadContext`, `ClankSliceSpec`, `ClankSlice`, `ClankSliceState`, `ClankMode`, `ClankProgress`, `SplitRefusal`

## Clank

A lead's `task_run_writers` call with keyed items is a Clank plan. `clank::plan::validate` checks it (disjoint `owns`, no lead-owned files, acyclic `depends_on`, at least 2 start at once, easy or medium slots only). The plan is stored in `orch_clank_slices`. `clank::schedule` starts ready slices, merges each as it finishes, reruns a conflicting slice once from the lead's HEAD, retries a failed slice on the same slot and then one slot up, hands it back after 3 attempts, and resumes the lead once when nothing more can run. `orch_tasks.clank_mode` (`auto`, `on` or `off`) gates it.

## Events

No events of its own.
