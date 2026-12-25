import { describe, expect, test } from 'bun:test';
import {
  buildTaskRunCacheKey,
  formatRunStatus,
  formatRunUrlLabel,
  formatShortRunCwd,
  isTaskRunEligible,
  needsRunConfirmation,
  pickPrimaryRunTarget,
  runTargetConfirmHeading,
  runTargetSourceBadge,
  safeRunHttpUrl,
  shouldShowRunStripBelowBar
} from '../src/lib/taskRunHelpers';
import type { ResolvedRunTarget } from '../src/lib/types';

function makeTarget(overrides: Partial<ResolvedRunTarget> = {}): ResolvedRunTarget {
  return {
    id: 'dev',
    label: 'Dev server',
    command: 'bun run dev',
    cwd_rel: null,
    url: null,
    source: 'project',
    trusted: true,
    ...overrides
  };
}

describe('isTaskRunEligible', () => {
  test('allows standard repo review cards', () => {
    expect(
      isTaskRunEligible({
        hasRepo: true,
        isPushFailedCard: false,
        isUntrackedCard: false,
        isReadOnlyCard: false,
        runTargetCount: 0
      })
    ).toBe(true);
  });

  test('blocks push-failed, untracked, and non-repo cards', () => {
    expect(
      isTaskRunEligible({
        hasRepo: false,
        isPushFailedCard: false,
        isUntrackedCard: false,
        isReadOnlyCard: false,
        runTargetCount: 1
      })
    ).toBe(false);
    expect(
      isTaskRunEligible({
        hasRepo: true,
        isPushFailedCard: true,
        isUntrackedCard: false,
        isReadOnlyCard: false,
        runTargetCount: 1
      })
    ).toBe(false);
    expect(
      isTaskRunEligible({
        hasRepo: true,
        isPushFailedCard: false,
        isUntrackedCard: true,
        isReadOnlyCard: false,
        runTargetCount: 1
      })
    ).toBe(false);
  });

  test('allows read-only cards only when explicit run targets exist', () => {
    expect(
      isTaskRunEligible({
        hasRepo: true,
        isPushFailedCard: false,
        isUntrackedCard: false,
        isReadOnlyCard: true,
        runTargetCount: 0
      })
    ).toBe(false);
    expect(
      isTaskRunEligible({
        hasRepo: true,
        isPushFailedCard: false,
        isUntrackedCard: false,
        isReadOnlyCard: true,
        runTargetCount: 2
      })
    ).toBe(true);
  });
});

describe('confirmation and labels', () => {
  test('only untrusted targets require confirmation', () => {
    expect(needsRunConfirmation({ trusted: true })).toBe(false);
    expect(needsRunConfirmation({ trusted: false })).toBe(true);
  });

  test('picks first target as primary', () => {
    const first = makeTarget({ id: 'first' });
    const second = makeTarget({ id: 'second' });
    expect(pickPrimaryRunTarget([])).toBeNull();
    expect(pickPrimaryRunTarget([first, second])).toBe(first);
  });

  test('maps source badges and headings', () => {
    expect(runTargetSourceBadge('worker')).toBe('Thread');
    expect(runTargetSourceBadge('project')).toBe('Repo');
    expect(runTargetSourceBadge('detected')).toBe('Detected');
    expect(runTargetConfirmHeading('worker')).toBe('Suggested by thread');
    expect(runTargetConfirmHeading('detected')).toBe('Auto-detected from repo');
  });
});

describe('URL and status formatting', () => {
  test('validates http/https URLs and formats host:port', () => {
    expect(safeRunHttpUrl('http://localhost:5173/app')).toBe('http://localhost:5173/app');
    expect(safeRunHttpUrl('https://127.0.0.1:8443')).toBe('https://127.0.0.1:8443/');
    expect(safeRunHttpUrl('javascript:alert(1)')).toBeNull();
    expect(safeRunHttpUrl('not a url')).toBeNull();
    expect(formatRunUrlLabel('http://localhost:5173/dashboard')).toBe('localhost:5173');
    expect(formatRunUrlLabel('file:///tmp/index.html')).toBeNull();
  });

  test('formats run status states', () => {
    expect(formatRunStatus(null, true)).toEqual({ tone: 'running', label: 'Starting…' });
    expect(formatRunStatus(null, false)).toEqual({ tone: 'idle', label: 'Idle' });
    expect(formatRunStatus({ status: 'running', exit_code: null }, false)).toEqual({
      tone: 'running',
      label: 'Running'
    });
    expect(formatRunStatus({ status: 'exited', exit_code: 0 }, false)).toEqual({
      tone: 'success',
      label: 'Exited 0'
    });
    expect(formatRunStatus({ status: 'exited', exit_code: 137 }, false)).toEqual({
      tone: 'error',
      label: 'Exited 137'
    });
    expect(formatRunStatus({ status: 'exited', exit_code: null }, false)).toEqual({
      tone: 'error',
      label: 'Stopped'
    });
  });

  test('formats short cwd and cache keys', () => {
    expect(formatShortRunCwd('/a/b/c/repo', 'apps/web')).toBe('apps/web');
    expect(formatShortRunCwd('/Users/dev/worktrees/roger', null)).toBe('worktrees/roger');
    expect(
      buildTaskRunCacheKey(
        { id: 't1', updated_at: '2026-01-01', worktree_path: '/wt/1' },
        '2026-01-02'
      )
    ).toBe('t1|2026-01-01|/wt/1|2026-01-02');
  });
});

describe('shouldShowRunStripBelowBar', () => {
  test('shows when confirming, active, starting, error, or standalone with no other pills', () => {
    const base = {
      confirming: false,
      starting: false,
      hasActiveRun: false,
      hasStartError: false,
      hasOtherPills: true,
      hasTargets: true
    };
    expect(shouldShowRunStripBelowBar(base)).toBe(false);
    expect(shouldShowRunStripBelowBar({ ...base, confirming: true })).toBe(true);
    expect(shouldShowRunStripBelowBar({ ...base, starting: true })).toBe(true);
    expect(shouldShowRunStripBelowBar({ ...base, hasActiveRun: true })).toBe(true);
    expect(shouldShowRunStripBelowBar({ ...base, hasStartError: true })).toBe(true);
    expect(shouldShowRunStripBelowBar({ ...base, hasOtherPills: false })).toBe(true);
    expect(shouldShowRunStripBelowBar({ ...base, hasOtherPills: false, hasTargets: false })).toBe(
      false
    );
  });
});
