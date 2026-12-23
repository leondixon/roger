import { describe, expect, test } from 'bun:test';
import {
  blockCandidates,
  formatBlockerOutcomes,
  formatWaitingLabel,
  isThreadBlocked,
  isThreadUnblocked,
  suggestBlock
} from '../src/lib/threadBlocking';
import type { OrchBlockerOutcome, OrchTask, OrchTaskBlocker } from '../src/lib/types';

const NOW = Date.parse('2026-12-23T12:00:00Z');

function thread(id: string, title: string, patch: Partial<OrchTask> = {}): OrchTask {
  return {
    id,
    title,
    status: 'running',
    created_at: '2026-12-23T10:00:00Z',
    updated_at: '2026-12-23T11:00:00Z',
    ...patch
  } as OrchTask;
}

function blocker(id: string, outcome: OrchBlockerOutcome | null = null): OrchTaskBlocker {
  return { task_id: id, title: id, outcome, created_at: '2026-12-23T10:00:00Z', resolved_at: null };
}

const threads = [
  thread('A', 'Orbit mock A (Opus): 3D solar system'),
  thread('B', 'Orbit mock B (Opus): space station'),
  thread('C', 'Orbit mock C (Opus): holographic command table'),
  thread('D', 'Orbit mock D (Neon): galaxy map'),
  thread('E', 'Orbit mock E (Neon): floating islands'),
  thread('F', 'Orbit mock F (Neon): neon reactor core'),
  thread('readme', 'Plan: README refresh + Orchestrator demo video (orbit view)'),
  thread('chat', 'Plan: Remove the chat area, Orchestrator only'),
  thread('mcp', 'Plan: Dedicated card for adding MCP integrations')
];

const ids = (text: string) => suggestBlock(text, threads)?.matches.map((t) => t.id) ?? null;

describe('spotting a request to wait', () => {
  const mocks = ['A', 'B', 'C', 'D', 'E', 'F'];

  test.each([
    ["I've got orbit mock threads going now, so I want to wait for them", mocks],
    ['this depends on the orbit mocks', mocks],
    ['Depends on the orbit mocks', mocks],
    ['Hold this until the orbit mocks are done', mocks],
    ['Looks good, but it is blocked by the six orbit mocks.', mocks],
    ['once the orbit mocks are merged, update the plan', mocks],
    ['put this on hold until the orbit mocks finish', mocks],
    ['wait for the galaxy map mock', ['D']],
    ['wait for the galaxy map mock before you change anything', ['D']],
    ['blocked by the MCP integrations card', ['mcp']],
    ['wait for orbit mocks A and D', ['A', 'D']],
    ['wait for the galaxy map and the space station', ['B', 'D']],
    ["I'm waiting on the README refresh", ['readme']]
  ])('%s', (text, expected) => {
    expect(ids(text)).toEqual(expected);
  });

  test('matches an exact thread id', () => {
    const target = thread('otask_12-ab', 'Something');
    expect(suggestBlock('wait for otask_12-ab', [...threads, target])?.matches).toEqual([target]);
  });

  test('offers an empty pick when it names a thread that is not open', () => {
    expect(ids('wait for the billing thread')).toEqual([]);
  });

  test.each([
    'the button depends on the theme',
    'the toggle depends on the orbit view',
    'add a wait for the spinner',
    'add a wait for the orbit view',
    "don't wait for the orbit mocks",
    'this no longer depends on the orbit mocks',
    'This is not blocked by the MCP integrations card',
    'Use a bigger font',
    'Why does it say “this depends on the orbit mocks” here?',
    ''
  ])('ignores: %s', (text) => {
    expect(ids(text)).toBeNull();
  });
});

describe('threads you can wait for', () => {
  test('leaves out this thread, ended threads and anything that would loop', () => {
    const tasks = [
      thread('self', 'Self'),
      thread('open', 'Open'),
      thread('review', 'Review', { status: 'completed' }),
      thread('merged', 'Merged', { status: 'completed', merged_at: '2026-12-23T11:00:00Z' }),
      thread('closed', 'Closed', { status: 'completed', acknowledged_at: '2026-12-23T11:00:00Z' }),
      thread('hidden', 'Hidden', { status: 'completed' }),
      thread('cancelled', 'Cancelled', { status: 'cancelled' }),
      thread('failed', 'Failed', { status: 'failed' }),
      thread('old', 'Old', { status: 'failed', updated_at: '2026-12-01T00:00:00Z' }),
      thread('direct', 'Direct', { blocked_by: [blocker('self')] }),
      thread('indirect', 'Indirect', { blocked_by: [blocker('direct')] }),
      thread('was', 'Was', { blocked_by: [blocker('self', 'removed')] })
    ];
    expect(blockCandidates(tasks, 'self', ['hidden'], NOW).map((t) => t.id)).toEqual([
      'open',
      'review',
      'failed',
      'was'
    ]);
  });

  test('leaves out threads that are merging right now', () => {
    const tasks = [
      thread('self', 'Self'),
      thread('shipping', 'Shipping', { status: 'shipping' }),
      thread('merging', 'Merging', { status: 'ready_to_ship', merge_in_progress: true }),
      thread('ready', 'Ready', { status: 'ready_to_ship' })
    ];
    expect(blockCandidates(tasks, 'self', [], NOW).map((t) => t.id)).toEqual(['ready']);
  });

  test('leaves out threads it already waits for', () => {
    const tasks = [
      thread('self', 'Self', { blocked_by: [blocker('open'), blocker('done', 'removed')] }),
      thread('open', 'Open'),
      thread('done', 'Done')
    ];
    expect(blockCandidates(tasks, 'self', [], NOW).map((t) => t.id)).toEqual(['done']);
  });
});

describe('describing a block', () => {
  test('is blocked until every blocker has ended', () => {
    const part = { blocked_by: [blocker('a', 'merged'), blocker('b')] };
    const all = { blocked_by: [blocker('a', 'merged'), blocker('b', 'discarded')] };
    expect([isThreadBlocked(part), isThreadUnblocked(part)]).toEqual([true, false]);
    expect([isThreadBlocked(all), isThreadUnblocked(all)]).toEqual([false, true]);
    expect([isThreadBlocked({}), isThreadUnblocked({ blocked_by: [] })]).toEqual([false, false]);
  });

  test('counts what is left', () => {
    expect(formatWaitingLabel({ blocked_by: [blocker('Mock A')] })).toBe('Waiting for Mock A');
    expect(formatWaitingLabel({ blocked_by: [blocker('a'), blocker('b')] })).toBe(
      'Waiting for 2 threads'
    );
    expect(
      formatWaitingLabel({ blocked_by: [blocker('a'), blocker('b', 'merged'), blocker('c')] })
    ).toBe('Waiting for 2 of 3 threads');
    expect(formatWaitingLabel({ blocked_by: [blocker('Mock A'), blocker('b', 'removed')] })).toBe(
      'Waiting for Mock A'
    );
  });

  test('says how each blocker ended', () => {
    expect(
      formatBlockerOutcomes([
        blocker('A', 'merged'),
        blocker('B', 'discarded'),
        blocker('C', 'discarded'),
        blocker('D', 'discarded'),
        blocker('E', 'closed'),
        blocker('F', 'closed')
      ])
    ).toBe('“A” was merged. “E” and “F” were closed. 3 threads were deleted.');
  });
});
