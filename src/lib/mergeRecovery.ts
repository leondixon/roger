import type {
  MergeBlockerFile,
  MergeBlockerInfo,
  MergeStrategy,
  OrchTask,
  OrchTaskMergeResponse
} from './types';

export interface MergeBlockerViewModel {
  tone: 'warning' | 'danger';
  title: string;
  detail: string;
  hint: string | null;
  files: MergeBlockerFile[];
  totalFiles: number;
  canStashAndMerge: boolean;
  canCommitWipAndMerge: boolean;
  /** Offers the ways to resolve conflicts instead of retrying or dismissing. */
  canResolveConflicts: boolean;
  canRetry: boolean;
  canDismiss: boolean;
  canApproveMissingWorktree: boolean;
}

export interface MergeToastNotice {
  message: string;
  variant: 'success' | 'error';
  durationMs?: number;
}

export function hasSuggestedStrategy(
  blocker: MergeBlockerInfo,
  strategy: MergeStrategy
): boolean {
  return Boolean(blocker.suggested_strategies?.includes(strategy));
}

export function describeMergeBlocker(
  blocker: MergeBlockerInfo,
  fallbackBaseBranch = 'main'
): MergeBlockerViewModel {
  const base = blocker.base_branch?.trim() || fallbackBaseBranch;
  const primary = blocker.primary_branch?.trim() || null;
  const files = blocker.files ?? [];
  const totalFiles = blocker.total_files ?? files.length;

  switch (blocker.code) {
    case 'dirty_primary': {
      const branchLabel = primary ? `'${primary}'` : 'detached HEAD';
      const countLabel =
        totalFiles > 0
          ? `${totalFiles} uncommitted ${totalFiles === 1 ? 'change' : 'changes'}`
          : 'uncommitted changes';
      const canStash = hasSuggestedStrategy(blocker, 'stash_and_merge');
      const canCommit = hasSuggestedStrategy(blocker, 'commit_wip_and_merge');
      return {
        tone: 'warning',
        title: primary ? `Uncommitted changes on ${primary}` : 'Uncommitted changes on primary checkout',
        detail: `Primary checkout on ${branchLabel} has ${countLabel}. Choose how to handle them before merging into '${base}':`,
        hint: 'Your local edits are never discarded — if restoring a stash hits a conflict, the stash stays intact in git.',
        files,
        totalFiles,
        canStashAndMerge: canStash,
        canCommitWipAndMerge: canCommit,
        canResolveConflicts: false,
        canRetry: true,
        canDismiss: true,
        canApproveMissingWorktree: false
      };
    }

    case 'merge_conflict':
    case 'resolution_incomplete': {
      const incomplete = blocker.code === 'resolution_incomplete';
      const canResolveConflicts = incomplete || totalFiles > 0;
      return {
        tone: 'danger',
        title: incomplete
          ? 'Conflicts not fully resolved'
          : canResolveConflicts
            ? `Conflicts with ${base} in ${totalFiles} ${totalFiles === 1 ? 'file' : 'files'}`
            : `Merge into ${base} failed`,
        detail: incomplete || !canResolveConflicts ? blocker.summary : 'Nothing was merged.',
        hint: canResolveConflicts
          ? 'Resolve & merge has the agent fix the conflicts and run the checks. The card only comes back if checks fail or it is unsure.'
          : null,
        files,
        totalFiles,
        canStashAndMerge: false,
        canCommitWipAndMerge: false,
        canResolveConflicts,
        canRetry: !canResolveConflicts,
        canDismiss: !canResolveConflicts,
        canApproveMissingWorktree: false
      };
    }

    case 'repo_in_progress': {
      const op = blocker.in_progress_op?.trim() || 'operation';
      return {
        tone: 'warning',
        title: `Git ${op} in progress`,
        detail: blocker.summary,
        hint: 'Finish or abort the active git operation in your primary checkout, then click Retry.',
        files,
        totalFiles,
        canStashAndMerge: false,
        canCommitWipAndMerge: false,
        canResolveConflicts: false,
        canRetry: true,
        canDismiss: true,
        canApproveMissingWorktree: false
      };
    }

    case 'checkout_failed': {
      return {
        tone: 'warning',
        title: `Could not switch primary checkout to ${base}`,
        detail: blocker.summary,
        hint: null,
        files,
        totalFiles,
        canStashAndMerge: false,
        canCommitWipAndMerge: false,
        canResolveConflicts: false,
        canRetry: true,
        canDismiss: true,
        canApproveMissingWorktree: false
      };
    }

    case 'worktree_missing': {
      return {
        tone: 'danger',
        title: 'Worktree directory is missing',
        detail: blocker.summary,
        hint: 'You can dismiss this card if the changes were already merged manually, or close the thread.',
        files,
        totalFiles,
        canStashAndMerge: false,
        canCommitWipAndMerge: false,
        canResolveConflicts: false,
        canRetry: false,
        canDismiss: true,
        canApproveMissingWorktree: true
      };
    }

    case 'task_running': {
      return {
        tone: 'warning',
        title: 'Thread is still running',
        detail: blocker.summary,
        hint: null,
        files,
        totalFiles,
        canStashAndMerge: false,
        canCommitWipAndMerge: false,
        canResolveConflicts: false,
        canRetry: true,
        canDismiss: true,
        canApproveMissingWorktree: false
      };
    }

    case 'remote_diverged': {
      return {
        tone: 'warning',
        title: `Local ${base} diverged from origin/${base}`,
        detail: blocker.summary,
        hint: `Reconcile local '${base}' with 'origin/${base}' (for example, git pull --rebase origin ${base}), then click Retry. Roger never force-pushes.`,
        files,
        totalFiles,
        canStashAndMerge: false,
        canCommitWipAndMerge: false,
        canResolveConflicts: false,
        canRetry: true,
        canDismiss: true,
        canApproveMissingWorktree: false
      };
    }

    default: {
      return {
        tone: 'warning',
        title: 'Merge paused',
        detail: blocker.summary,
        hint: null,
        files,
        totalFiles,
        canStashAndMerge: false,
        canCommitWipAndMerge: false,
        canResolveConflicts: false,
        canRetry: true,
        canDismiss: true,
        canApproveMissingWorktree: false
      };
    }
  }
}

export function formatMergeSuccessToast(
  taskTitle: string,
  res: Pick<OrchTaskMergeResponse, 'merge' | 'rebased_in_thread' | 'queued' | 'merging'> & {
    task?: Pick<OrchTask, 'conflict_resolution'>;
  },
  fallbackBaseBranch = 'main'
): MergeToastNotice {
  if (res.merging) {
    return {
      message: `Merging “${taskTitle}” into ${fallbackBaseBranch}…`,
      variant: 'success'
    };
  }

  if (res.queued) {
    return {
      message: `Merge queued for “${taskTitle}” — will merge into ${fallbackBaseBranch} when ready`,
      variant: 'success'
    };
  }

  if (res.rebased_in_thread) {
    return {
      message:
        res.task?.conflict_resolution?.mode === 'merge'
          ? `Resolving conflicts in “${taskTitle}”, then merging into ${fallbackBaseBranch}`
          : `Resolving conflicts in “${taskTitle}” for your review`,
      variant: 'success'
    };
  }

  const merge = res.merge;
  if (!merge) {
    return {
      message: `Merged “${taskTitle}”`,
      variant: 'success'
    };
  }

  if (merge.push_error) {
    return {
      message: merge.push_error,
      variant: 'error',
      durationMs: 10000
    };
  }

  if (merge.warning) {
    return {
      message: merge.warning,
      variant: 'error',
      durationMs: 10000
    };
  }

  const remoteName = merge.remote_name || 'origin';
  if (merge.strategy_used === 'retry_push' && merge.pushed_to_origin) {
    return {
      message: `Pushed ${merge.base_branch} to ${remoteName}/${merge.base_branch} for “${taskTitle}”`,
      variant: 'success'
    };
  }

  const sha = merge.merge_commit ? ` (${merge.merge_commit})` : '';
  const pushSuffix = merge.pushed_to_origin
    ? ` & pushed to ${remoteName}/${merge.base_branch}`
    : '';

  if (merge.noop) {
    if (merge.stashed_primary && merge.stash_restored) {
      return {
        message: `No changes to merge — cleaned up worktree for “${taskTitle}” & restored stashed changes`,
        variant: 'success'
      };
    }
    return {
      message: `No changes to merge — cleaned up worktree for “${taskTitle}”`,
      variant: 'success'
    };
  }

  if (merge.stashed_primary && merge.stash_restored) {
    return {
      message: `Merged “${taskTitle}” into ${merge.base_branch}${sha}${pushSuffix} & restored stashed changes`,
      variant: 'success'
    };
  }

  if (merge.wip_commit) {
    return {
      message: `Saved WIP (${merge.wip_commit}) & merged “${taskTitle}” into ${merge.base_branch}${sha}${pushSuffix}`,
      variant: 'success'
    };
  }

  return {
    message: `Merged “${taskTitle}” into ${merge.base_branch}${sha}${pushSuffix}`,
    variant: 'success'
  };
}

export function formatMergeBlockedToast(
  taskTitle: string,
  error: string,
  blocker?: MergeBlockerInfo | null,
  fallbackBaseBranch = 'main'
): MergeToastNotice {
  if (blocker) {
    const vm = describeMergeBlocker(blocker, fallbackBaseBranch);
    return {
      message: `Couldn’t merge “${taskTitle}”: ${vm.title}`,
      variant: 'error',
      durationMs: 8000
    };
  }
  const detail = error.trim() || 'Merge could not complete automatically';
  return {
    message: `Couldn’t merge “${taskTitle}”: ${detail}`,
    variant: 'error',
    durationMs: 8000
  };
}

/**
 * Track recently shown merge-completion toast keys so simultaneous HTTP + WebSocket
 * delivery of the same completed merge never shows duplicate toasts while still allowing
 * post-reload WebSocket completions (or WS-disconnected HTTP responses) to surface once.
 */
export function claimMergeSuccessToastWindow(
  seen: Map<string, number>,
  taskId: string,
  nowMs: number,
  windowMs = 10_000
): boolean {
  for (const [key, ts] of seen.entries()) {
    if (nowMs - ts >= windowMs) {
      seen.delete(key);
    }
  }
  const prev = seen.get(taskId);
  if (prev !== undefined && nowMs - prev < windowMs) {
    return false;
  }
  seen.set(taskId, nowMs);
  return true;
}
