# Git Worktrees, Merge & Diffs — Sub-Domain

Part of [Workspace & Persistence](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-workspace/src/{git_diff,affected_tests,run_targets,attachments,file_range,skills}.rs`, `crates/roger-workspace/src/cargo_seed/`

## Core Types

`CreatedWorktree`, `MergeStrategy`, `MergeWorktreeOptions`, `MergeWorktreeResult`, `MergeWorktreeError`, `MergeBlockerCode`, `MergeBlockerInfo`, `ScopedGitDiff`, `GateRules`, `CrateGraph`, `ResolvedRunTarget`, `SkillsResponse`

## Removing a Worktree

`remove_git_worktree` renames the folder into `worktrees/.trash/<uuid>`, prunes git's record, deletes the thread branch, then deletes the files in the background. The rename is atomic, so an interrupted removal never leaves a half-deleted worktree. Leftover trash is emptied at startup and on every sweep.

## Events

No events of its own.
