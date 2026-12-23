import { describe, expect, test } from 'bun:test';
import { ApiError, extractMergeBlocker } from '../src/lib/api';
import {
  claimMergeSuccessToastWindow,
  describeMergeBlocker,
  formatMergeBlockedToast,
  formatMergeSuccessToast
} from '../src/lib/mergeRecovery';
import type { MergeBlockerInfo, OrchTask, OrchTaskMergeResponse } from '../src/lib/types';

const dummyTask: OrchTask = {
  id: 'otask_1',
  title: 'Fix merge flow',
  goal: 'Make merge errors actionable',
  status: 'completed',
  project_id: 'proj_1',
  branch: 'roger/fix-merge-123456',
  base_branch: 'main',
  worktree_path: '/tmp/wt',
  agent_id: 'mock',
  model: 'mock',
  current_activity: null,
  latest_summary: null,
  error: null,
  created_at: '2026-01-01T00:00:00Z',
  updated_at: '2026-01-01T00:00:00Z',
  completed_at: '2026-01-01T00:00:00Z'
};

describe('extractMergeBlocker', () => {
  test('extracts structured blocker from ApiError', () => {
    const blocker: MergeBlockerInfo = {
      code: 'dirty_primary',
      summary: 'Primary checkout has uncommitted changes.',
      primary_branch: 'main',
      base_branch: 'main',
      files: [{ path: 'src/app.ts', status: 'M' }],
      total_files: 1,
      suggested_strategies: ['stash_and_merge', 'commit_wip_and_merge']
    };
    const err = new ApiError(blocker.summary, 409, { error: blocker.summary, blocker });
    expect(extractMergeBlocker(err)).toEqual(blocker);
  });

  test('returns null for generic Error or ApiError without blocker', () => {
    expect(extractMergeBlocker(new Error('network error'))).toBeNull();
    expect(extractMergeBlocker(new ApiError('Bad request', 400, { error: 'Bad request' }))).toBeNull();
  });
});

describe('describeMergeBlocker', () => {
  test('describes dirty_primary with both recovery strategies', () => {
    const vm = describeMergeBlocker({
      code: 'dirty_primary',
      summary: 'Dirty primary',
      primary_branch: 'main',
      base_branch: 'main',
      files: [
        { path: 'README.md', status: 'M' },
        { path: 'notes.txt', status: '??' }
      ],
      total_files: 2,
      suggested_strategies: ['stash_and_merge', 'commit_wip_and_merge']
    });
    expect(vm.tone).toBe('warning');
    expect(vm.title).toContain('main');
    expect(vm.detail).toContain('2 uncommitted changes');
    expect(vm.canStashAndMerge).toBe(true);
    expect(vm.canCommitWipAndMerge).toBe(true);
    expect(vm.canResolveConflicts).toBe(false);
    expect(vm.canRetry).toBe(true);
  });

  test('describes detached HEAD dirty_primary without commit_wip_and_merge', () => {
    const vm = describeMergeBlocker({
      code: 'dirty_primary',
      summary: 'Dirty detached HEAD',
      primary_branch: null,
      base_branch: 'main',
      files: [{ path: 'a.rs', status: 'M' }],
      total_files: 1,
      suggested_strategies: ['stash_and_merge']
    });
    expect(vm.canStashAndMerge).toBe(true);
    expect(vm.canCommitWipAndMerge).toBe(false);
    expect(vm.detail).toContain('detached HEAD');
  });

  test('describes conflicts with the ways to resolve them', () => {
    const vm = describeMergeBlocker({
      code: 'merge_conflict',
      summary: 'Conflict in shared.txt',
      base_branch: 'main',
      files: [{ path: 'shared.txt', status: 'U' }],
      total_files: 1,
      suggested_strategies: ['rebase_in_thread']
    });
    expect(vm.tone).toBe('danger');
    expect(vm.title).toBe('Conflicts with main in 1 file');
    expect(vm.canResolveConflicts).toBe(true);
    expect(vm.canRetry).toBe(false);
    expect(vm.canDismiss).toBe(false);
    expect(vm.canStashAndMerge).toBe(false);
    expect(vm.canCommitWipAndMerge).toBe(false);
    expect(vm.files).toHaveLength(1);
  });

  test('counts every conflicting file, not only the listed ones', () => {
    const vm = describeMergeBlocker({
      code: 'merge_conflict',
      summary: '',
      base_branch: 'develop',
      files: [{ path: 'a.ts', status: 'U' }],
      total_files: 14
    });
    expect(vm.title).toBe('Conflicts with develop in 14 files');
  });

  test('says why a resolution stopped and offers to resolve again', () => {
    const vm = describeMergeBlocker({
      code: 'resolution_incomplete',
      summary: 'Conflict markers are still in a.ts.',
      base_branch: 'main'
    });
    expect(vm.title).toBe('Conflicts not fully resolved');
    expect(vm.detail).toBe('Conflict markers are still in a.ts.');
    expect(vm.canResolveConflicts).toBe(true);
    expect(vm.canDismiss).toBe(false);
  });

  test('a merge that failed without conflicts can be retried or dismissed', () => {
    const vm = describeMergeBlocker({
      code: 'merge_conflict',
      summary: 'Merge into main failed (hook declined).',
      base_branch: 'main'
    });
    expect(vm.title).toBe('Merge into main failed');
    expect(vm.detail).toContain('hook declined');
    expect(vm.canResolveConflicts).toBe(false);
    expect(vm.canRetry).toBe(true);
    expect(vm.canDismiss).toBe(true);
  });

  test('describes repo_in_progress with no destructive strategies', () => {
    const vm = describeMergeBlocker({
      code: 'repo_in_progress',
      summary: 'Active rebase',
      in_progress_op: 'rebase',
      suggested_strategies: []
    });
    expect(vm.tone).toBe('warning');
    expect(vm.title).toBe('Git rebase in progress');
    expect(vm.canStashAndMerge).toBe(false);
    expect(vm.canCommitWipAndMerge).toBe(false);
    expect(vm.canResolveConflicts).toBe(false);
    expect(vm.canRetry).toBe(true);
  });

  test('describes worktree_missing with dismiss option', () => {
    const vm = describeMergeBlocker({
      code: 'worktree_missing',
      summary: 'Worktree gone'
    });
    expect(vm.tone).toBe('danger');
    expect(vm.canApproveMissingWorktree).toBe(true);
    expect(vm.canRetry).toBe(false);
  });

  test('describes remote_diverged with warning, retry, and no force-push', () => {
    const vm = describeMergeBlocker({
      code: 'remote_diverged',
      summary: "Local 'main' (1 ahead) and 'origin/main' (1 ahead) have diverged.",
      base_branch: 'main',
      suggested_strategies: []
    });
    expect(vm.tone).toBe('warning');
    expect(vm.title).toBe('Local main diverged from origin/main');
    expect(vm.hint).toContain('never force-pushes');
    expect(vm.canStashAndMerge).toBe(false);
    expect(vm.canCommitWipAndMerge).toBe(false);
    expect(vm.canResolveConflicts).toBe(false);
    expect(vm.canRetry).toBe(true);
  });
});

describe('formatMergeSuccessToast', () => {
  test('formats stash_and_merge restored toast', () => {
    const res: OrchTaskMergeResponse = {
      task: dummyTask,
      merge: {
        merged: true,
        noop: false,
        base_branch: 'main',
        source_branch: 'roger/fix',
        merge_commit: 'abc1234',
        auto_committed: false,
        cleaned_worktree: true,
        strategy_used: 'stash_and_merge',
        stashed_primary: true,
        stash_restored: true
      }
    };
    const notice = formatMergeSuccessToast('Fix merge flow', res);
    expect(notice.variant).toBe('success');
    expect(notice.message).toContain('restored stashed changes');
    expect(notice.message).toContain('abc1234');
  });

  test('formats stash pop conflict warning prominently', () => {
    const res: OrchTaskMergeResponse = {
      task: dummyTask,
      merge: {
        merged: true,
        noop: false,
        base_branch: 'main',
        source_branch: 'roger/fix',
        merge_commit: 'abc1234',
        auto_committed: false,
        cleaned_worktree: true,
        strategy_used: 'stash_and_merge',
        stashed_primary: true,
        stash_restored: false,
        stash_ref: 'stash@{0}',
        warning: 'Merged into main, stash preserved in stash@{0}'
      }
    };
    const notice = formatMergeSuccessToast('Fix merge flow', res);
    expect(notice.variant).toBe('error');
    expect(notice.durationMs).toBeGreaterThanOrEqual(8000);
    expect(notice.message).toContain('stash@{0}');
  });

  test('formats commit_wip_and_merge toast', () => {
    const res: OrchTaskMergeResponse = {
      task: dummyTask,
      merge: {
        merged: true,
        noop: false,
        base_branch: 'main',
        source_branch: 'roger/fix',
        merge_commit: 'def5678',
        auto_committed: false,
        cleaned_worktree: true,
        strategy_used: 'commit_wip_and_merge',
        wip_commit: '111aaaa'
      }
    };
    const notice = formatMergeSuccessToast('Fix merge flow', res);
    expect(notice.variant).toBe('success');
    expect(notice.message).toContain('Saved WIP (111aaaa)');
  });

  test('says what happens after the conflicts are resolved', () => {
    const toast = (mode: 'merge' | 'review') =>
      formatMergeSuccessToast(
        'Fix merge flow',
        {
          task: {
            ...dummyTask,
            status: 'running',
            conflict_resolution: {
              mode,
              base_branch: 'develop',
              files: ['a.ts'],
              attempts: 1,
              handed_over: false,
              original_summary: ''
            }
          },
          merge: null,
          rebased_in_thread: true
        },
        'develop'
      ).message;
    expect(toast('merge')).toBe('Resolving conflicts in “Fix merge flow”, then merging into develop');
    expect(toast('review')).toBe('Resolving conflicts in “Fix merge flow” for your review');
  });

  test('formats queued merge toast', () => {
    const res: OrchTaskMergeResponse = {
      task: { ...dummyTask, status: 'running', merge_queued: true },
      merge: null,
      queued: true
    };
    const notice = formatMergeSuccessToast('Fix merge flow', res, 'main');
    expect(notice.variant).toBe('success');
    expect(notice.message).toContain('Merge queued');
    expect(notice.message).toContain('main');
  });

  test('formats in-progress merging toast', () => {
    const res: OrchTaskMergeResponse = {
      task: { ...dummyTask, status: 'completed', merge_in_progress: true },
      merge: null,
      queued: true,
      merging: true
    };
    const notice = formatMergeSuccessToast('Fix merge flow', res, 'main');
    expect(notice.variant).toBe('success');
    expect(notice.message).toContain('Merging');
    expect(notice.message).toContain('main');
  });

  test('appends pushed to origin suffix when pushed_to_origin is true', () => {
    const res: OrchTaskMergeResponse = {
      task: dummyTask,
      merge: {
        merged: true,
        noop: false,
        base_branch: 'main',
        source_branch: 'roger/fix',
        merge_commit: 'abc1234',
        auto_committed: false,
        cleaned_worktree: true,
        pushed_to_origin: true,
        remote_name: 'origin'
      }
    };
    const notice = formatMergeSuccessToast('Fix merge flow', res);
    expect(notice.variant).toBe('success');
    expect(notice.message).toBe('Merged “Fix merge flow” into main (abc1234) & pushed to origin/main');
  });

  test('formats retry_push success toast cleanly', () => {
    const res: OrchTaskMergeResponse = {
      task: dummyTask,
      merge: {
        merged: true,
        noop: false,
        base_branch: 'main',
        source_branch: 'roger/fix',
        merge_commit: null,
        auto_committed: false,
        cleaned_worktree: true,
        strategy_used: 'retry_push',
        pushed_to_origin: true,
        remote_name: 'origin'
      }
    };
    const notice = formatMergeSuccessToast('Fix merge flow', res);
    expect(notice.variant).toBe('success');
    expect(notice.message).toBe('Pushed main to origin/main for “Fix merge flow”');
  });

  test('formats push_error as a prominent error toast', () => {
    const res: OrchTaskMergeResponse = {
      task: { ...dummyTask, merge_push_error: 'Merged locally, push rejected' },
      merge: {
        merged: true,
        noop: false,
        base_branch: 'main',
        source_branch: 'roger/fix',
        merge_commit: 'abc1234',
        auto_committed: false,
        cleaned_worktree: true,
        pushed_to_origin: false,
        remote_name: 'origin',
        push_error: 'Merged locally, push rejected'
      }
    };
    const notice = formatMergeSuccessToast('Fix merge flow', res);
    expect(notice.variant).toBe('error');
    expect(notice.durationMs).toBeGreaterThanOrEqual(8000);
    expect(notice.message).toContain('push rejected');
  });
});

describe('claimMergeSuccessToastWindow', () => {
  test('deduplicates simultaneous HTTP and WebSocket merge completion toasts per task', () => {
    const seen = new Map<string, number>();
    expect(claimMergeSuccessToastWindow(seen, 'otask_1', 1000)).toBe(true);
    expect(claimMergeSuccessToastWindow(seen, 'otask_1', 1200)).toBe(false);
    expect(claimMergeSuccessToastWindow(seen, 'otask_2', 1200)).toBe(true);
    expect(claimMergeSuccessToastWindow(seen, 'otask_1', 12_000)).toBe(true);
  });
});

describe('formatMergeBlockedToast', () => {
  test('formats structured merge conflict blocker concisely', () => {
    const notice = formatMergeBlockedToast(
      'Fix merge flow',
      'Merge conflict in shared.txt',
      {
        code: 'merge_conflict',
        summary: 'Conflict in shared.txt',
        base_branch: 'main',
        files: [{ path: 'shared.txt', status: 'U' }],
        total_files: 1,
        suggested_strategies: ['rebase_in_thread']
      },
      'main'
    );
    expect(notice.variant).toBe('error');
    expect(notice.durationMs).toBeGreaterThanOrEqual(8000);
    expect(notice.message).toBe('Couldn’t merge “Fix merge flow”: Conflicts with main in 1 file');
  });

  test('falls back to raw error when no structured blocker is provided', () => {
    const notice = formatMergeBlockedToast('Fix merge flow', 'Repo folder unavailable', null);
    expect(notice.variant).toBe('error');
    expect(notice.message).toContain('Repo folder unavailable');
  });
});
