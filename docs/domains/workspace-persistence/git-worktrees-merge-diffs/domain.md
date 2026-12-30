# Git Worktrees, Merge & Diffs — Sub-Domain

Part of [Workspace & Persistence](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-workspace/src/{git_diff,affected_tests,test_plan,gate_receipts,push_gate,run_targets,attachments,file_range,skills}.rs`, `crates/roger-workspace/src/cargo_seed/`, `crates/roger-workspace/src/bin/roger-gate.rs`, `.githooks/`

## Core Types

`CreatedWorktree`, `MergeStrategy`, `MergeWorktreeOptions`, `MergeWorktreeResult`, `MergeWorktreeError`, `MergeBlockerCode`, `MergeBlockerInfo`, `ScopedGitDiff`, `GateRules`, `CrateGraph`, `Receipt`, `TestedMerge`, `ResolvedRunTarget`, `SkillsResponse`

## Push Gate

`.githooks/pre-push` starts `roger-gate` for pushes to `main` only. It shares its crate selection and test command with the app's merge gate.

- **Receipts:** `<git-common-dir>/roger/gate/<commit>.json` says the step `from` → `to` was tested, by the app or the hook. They are local, shared by all worktrees, and removed after 30 days.
- **Check:** `untested_since` follows first parents from the pushed commit back to the remote `main` and collects the steps without a receipt. Only the crates those steps affect are tested.
- **What is tested:** the pushed commit, in a temporary worktree unless the checkout is clean and already on it.
- **Blocked:** failing tests, a run over the time limit, or a check that cannot run.

## Removing a Worktree

`remove_git_worktree` renames the folder into `worktrees/.trash/<uuid>`, prunes git's record, deletes the thread branch, then deletes the files in the background. The rename is atomic, so an interrupted removal never leaves a half-deleted worktree. Leftover trash is emptied at startup and on every sweep.

## Events

No events of its own.
