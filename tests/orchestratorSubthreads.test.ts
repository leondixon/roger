import { describe, expect, test } from 'bun:test';
import {
  continueLabel,
  describeGroupProgress,
  describeResultCounts,
  groupSubthreads,
  isWaitingOnSubthreads,
  isWriterThread,
  openSubthreads,
  pickResultArtifact,
  planLabel,
  shortSubthreadNames,
  subthreadStateLabel,
  summaryLine
} from '../src/lib/orchestratorSubthreads';
import { blockCandidates } from '../src/lib/threadBlocking';
import { classifyThreadGroup, selectThreadsHudState } from '../src/lib/orchestratorThreadsHud';
import type { OrchArtifact, OrchTask, OrchTaskStatus } from '../src/lib/types';

const NOW = Date.parse('2026-12-23T18:00:00Z');

function task(id: string, status: OrchTaskStatus, overrides: Partial<OrchTask> = {}): OrchTask {
  return {
    id,
    title: id,
    goal: '',
    status,
    project_id: null,
    branch: null,
    worktree_path: null,
    agent_id: 'claude',
    model: 'claude-opus',
    latest_summary: '',
    current_activity: null,
    error: null,
    created_at: '2026-12-23T17:59:00Z',
    updated_at: '2026-12-23T17:59:00Z',
    ...overrides
  };
}

const sub = (id: string, status: OrchTaskStatus, overrides: Partial<OrchTask> = {}) =>
  task(id, status, { parent_task_id: 'parent', ...overrides });

describe('grouping', () => {
  test('six sub-threads take one place in the list, in the order they were started', () => {
    const subs = ['F', 'E', 'D', 'C', 'B', 'A'].map((id) => sub(id, 'running'));
    const { topLevel, byParent } = groupSubthreads([
      ...subs,
      task('parent', 'paused', { unfinished_subthreads: 6 })
    ]);
    expect(topLevel.map((t) => t.id)).toEqual(['parent']);
    expect(byParent.parent.map((t) => t.id)).toEqual(['A', 'B', 'C', 'D', 'E', 'F']);
  });

  test('a sub-thread whose parent is gone is a normal thread', () => {
    expect(groupSubthreads([sub('A', 'completed')]).topLevel.map((t) => t.id)).toEqual(['A']);
  });

  test('closed and cancelled sub-threads are no longer open', () => {
    const subs = [
      sub('A', 'completed'),
      sub('B', 'completed', { acknowledged_at: '2026-12-23T17:59:30Z' }),
      sub('C', 'cancelled'),
      sub('D', 'failed')
    ];
    expect(openSubthreads(subs).map((t) => t.id)).toEqual(['A', 'D']);
  });
});

describe('a parent waiting for its sub-threads', () => {
  const waiting = task('parent', 'paused', { unfinished_subthreads: 2 });

  test('reads as Working and takes one row', () => {
    expect(isWaitingOnSubthreads(waiting)).toBe(true);
    expect(classifyThreadGroup(waiting)).toBe('working');
    const hud = selectThreadsHudState([waiting], { nowMs: NOW });
    expect(hud.visible.working).toHaveLength(1);
    expect(hud.visible.paused).toHaveLength(0);
  });

  test('reads as Paused once the user stops it', () => {
    const held = { ...waiting, waits_held: true };
    expect(isWaitingOnSubthreads(held)).toBe(false);
    expect(classifyThreadGroup(held)).toBe('paused');
  });

  test('says how many are ready, then that it is comparing', () => {
    expect(describeGroupProgress(waiting, [sub('A', 'completed'), sub('B', 'running')])).toBe(
      '1 of 2 ready'
    );
    expect(
      describeGroupProgress({ ...waiting, status: 'running' }, [
        sub('A', 'completed'),
        sub('B', 'failed')
      ])
    ).toBe('Comparing results');
  });

  test('says it is checking the work when the sub-threads are writers', () => {
    const writer = sub('A', 'completed');
    writer.task_class = 'writer';
    expect(isWriterThread(writer)).toBe(true);
    expect(isWriterThread(sub('B', 'completed'))).toBe(false);
    expect(describeGroupProgress({ ...waiting, status: 'running' }, [writer])).toBe(
      'Checking the work'
    );
  });
});

test('result counts leave out what there is none of', () => {
  expect(
    describeResultCounts([
      sub('A', 'completed'),
      sub('B', 'ready_to_ship'),
      sub('C', 'running'),
      sub('D', 'failed')
    ])
  ).toBe('2 ready, 1 updating, 1 failed');
});

test('a running sub-thread with a card is waiting for approval', () => {
  expect(subthreadStateLabel(sub('A', 'running'), true)).toBe('Needs approval');
  expect(subthreadStateLabel(sub('A', 'running'))).toBe('Building');
  expect(subthreadStateLabel(sub('A', 'needs_decision'), true)).toBe('Has a question');
});

describe('names', () => {
  const named = (...titles: string[]) =>
    Object.values(
      shortSubthreadNames(titles.map((title, i) => sub(String(i), 'completed', { title })))
    );

  test('drop the words every title starts with', () => {
    expect(named('Orbit view mock A: 3D solar', 'Orbit view mock B: Station')).toEqual([
      'A: 3D solar',
      'B: Station'
    ]);
  });

  test('never cut inside a word or down to nothing', () => {
    expect(named('Station', 'Stationary')).toEqual(['Station', 'Stationary']);
    expect(named('Fix login', 'Fix login page')).toEqual(['login', 'login page']);
    expect(named('Same title', 'Same title')).toEqual(['title', 'title']);
    expect(named('Only one')).toEqual(['Only one']);
  });

  test('buttons use the letter when there is one', () => {
    expect(continueLabel([])).toBe('Pick one to continue');
    expect(continueLabel(['A. Solar'])).toBe('Continue with A');
    expect(continueLabel(['A. Solar', 'C. Table'])).toBe('Continue with A and C');
    expect(continueLabel(['A. x', 'B. x', 'C. x'])).toBe('Continue with 3 picked');
    expect(continueLabel(['Solar system'])).toBe('Continue with Solar system');

    expect(planLabel([])).toBe('Draft plan');
    expect(planLabel(['A. Solar'])).toBe('Plan with A');
    expect(planLabel(['A. Solar', 'C. Table'])).toBe('Plan with A and C');
    expect(planLabel(['A. x', 'B. x', 'C. x'])).toBe('Plan with 3 picked');
    expect(planLabel(['Solar system'])).toBe('Plan with Solar system');
  });
});

test('a result is shown by its mockup, even when a document is newer', () => {
  const art = (id: string, kind: OrchArtifact['kind']) => ({ id, kind }) as OrchArtifact;
  expect(pickResultArtifact([art('notes', 'doc'), art('page', 'mockup')])?.id).toBe('page');
  expect(pickResultArtifact([art('notes', 'doc')])?.id).toBe('notes');
  expect(pickResultArtifact([])).toBeNull();
});

test('a summary is shortened to its first line without markdown', () => {
  expect(summaryLine('\n## **Solar** looks good.\n\n- detail')).toBe('Solar looks good.');
});

describe('together with holds', () => {
  const hold = {
    task_id: 'other',
    title: 'other',
    outcome: null,
    created_at: '2026-12-23T17:59:00Z',
    resolved_at: null
  };

  test('a parent on hold reads as blocked, not as working', () => {
    const parent = task('parent', 'paused', { unfinished_subthreads: 2, blocked_by: [hold] });
    expect(isWaitingOnSubthreads(parent)).toBe(false);
    expect(classifyThreadGroup(parent)).toBe('blocked');
  });

  test('sub-threads can neither wait nor be waited for', () => {
    const tasks = [task('parent', 'paused'), sub('A', 'running'), task('other', 'running')];
    const candidates = (id: string) => blockCandidates(tasks, id, [], NOW).map((t) => t.id);
    expect(candidates('A')).toEqual([]);
    expect(candidates('parent')).toEqual(['other']);
  });
});
