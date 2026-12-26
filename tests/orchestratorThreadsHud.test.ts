import { describe, expect, test } from 'bun:test';
import {
  COMPLETED_THREAD_TTL_MS,
  DEFAULT_HUD_MAX_ROWS,
  FAILED_THREADS_WINDOW_MS,
  ORCH_STAGE_MIN_PADDING_X,
  THREAD_DOCK_SECTION_ORDER,
  parseCollapsedThreadSections,
  splitDockSections,
  threadStepsByTaskId,
  THREADS_DOCK_EDGE_INSET,
  THREADS_DOCK_EXPANDED_MAX_WIDTH,
  THREADS_DOCK_LAUNCHER_GAP,
  THREADS_DOCK_LAUNCHER_MAX_WIDTH,
  THREADS_DOCK_MAX_WIDTH,
  classifyThreadGroup,
  computeCardDeckStagePadding,
  computeSlackPanelLayout,
  computeThreadsDockLayout,
  computeThreadsDockMaxHeight,
  canCancelMerge,
  describeMergePill,
  formatThreadAge,
  hasSidePaneRoom,
  isComputePausedTask,
  selectRecentEndedThreads,
  selectThreadsHudState,
  shouldAnchorOrchestratorToast
} from '../src/lib/orchestratorThreadsHud';
import type { OrchDeckCard } from '../src/lib/stores/orchestrator.svelte';
import type { OrchTask, OrchTaskStatus } from '../src/lib/types';

const NOW = Date.parse('2026-12-19T22:40:00.000Z');

function isoOffset(msOffset: number): string {
  return new Date(NOW + msOffset).toISOString();
}

function makeTask(
  id: string,
  status: OrchTaskStatus,
  updatedOffsetMs = 0,
  overrides: Partial<OrchTask> = {}
): OrchTask {
  const ts = isoOffset(updatedOffsetMs);
  return {
    id,
    title: `Thread ${id}`,
    goal: `Goal ${id}`,
    status,
    project_id: null,
    branch: null,
    worktree_path: null,
    agent_id: 'claude',
    model: 'claude-sonnet',
    latest_summary: '',
    current_activity: null,
    error: null,
    created_at: ts,
    updated_at: ts,
    ...overrides
  };
}

describe('classifyThreadGroup', () => {
  test('routes tasks with active cards or decision/approval statuses to attention', () => {
    const completedWithCard = makeTask('t1', 'completed');
    const needsDecision = makeTask('t2', 'needs_decision');
    const needsApproval = makeTask('t3', 'needs_approval');

    expect(classifyThreadGroup(completedWithCard, { t1: 'review:t1' })).toBe('attention');
    expect(classifyThreadGroup(completedWithCard, new Set(['t1']))).toBe('attention');
    expect(classifyThreadGroup(needsDecision)).toBe('attention');
    expect(classifyThreadGroup(needsApproval)).toBe('attention');
  });

  test('routes running, merge_queued, and merge_in_progress tasks to working, paused/queued to paused, completed to completed, failed/cancelled to ended', () => {
    expect(classifyThreadGroup(makeTask('r', 'running'))).toBe('working');
    expect(classifyThreadGroup(makeTask('p', 'paused'))).toBe('paused');
    expect(classifyThreadGroup(makeTask('q', 'queued'))).toBe('paused');
    expect(classifyThreadGroup(makeTask('mq', 'completed', 0, { merge_queued: true }))).toBe(
      'working'
    );
    expect(classifyThreadGroup(makeTask('mp', 'completed', 0, { merge_in_progress: true }))).toBe(
      'working'
    );
    expect(classifyThreadGroup(makeTask('c', 'completed'))).toBe('completed');
    expect(classifyThreadGroup(makeTask('f', 'failed'))).toBe('ended');
    expect(classifyThreadGroup(makeTask('x', 'cancelled'))).toBe('ended');
  });

  test('identifies and classifies compute-paused queued tasks into queued', () => {
    const computePaused = makeTask('cp1', 'queued', 0, {
      compute_paused_at: '2026-12-24T10:00:00Z',
      queue_reason: 'Paused for compute: RAM 91% >= 85% cap'
    });
    const computePausedNoReason = makeTask('cp2', 'queued', 0, {
      compute_paused_at: '2026-12-24T10:00:00Z'
    });
    const capQueued = makeTask('cq', 'queued', 0, {
      queue_reason: 'RAM 89% >= 85% cap'
    });
    const idleQueued = makeTask('iq', 'queued');
    const manuallyPaused = makeTask('mp', 'paused', 0, {
      compute_paused_at: '2026-12-24T10:00:00Z'
    });

    expect(isComputePausedTask(computePaused)).toBe(true);
    expect(isComputePausedTask(computePausedNoReason)).toBe(true);
    expect(isComputePausedTask(capQueued)).toBe(false);
    expect(isComputePausedTask(idleQueued)).toBe(false);
    expect(isComputePausedTask(manuallyPaused)).toBe(false);

    expect(classifyThreadGroup(computePaused)).toBe('queued');
    expect(classifyThreadGroup(computePausedNoReason)).toBe('queued');
    expect(classifyThreadGroup(capQueued)).toBe('queued');
    expect(classifyThreadGroup(idleQueued)).toBe('paused');
    expect(classifyThreadGroup(manuallyPaused)).toBe('paused');
  });

  test('keeps testing and shipping in working, even beside the early Review Card', () => {
    expect(classifyThreadGroup(makeTask('t', 'testing'))).toBe('working');
    expect(classifyThreadGroup(makeTask('t', 'testing'), { t: 'review:t' })).toBe('working');
    expect(classifyThreadGroup(makeTask('s', 'shipping'))).toBe('working');
    expect(classifyThreadGroup(makeTask('t', 'testing'), { t: 'permission:p1' })).toBe(
      'attention'
    );
  });

  test('keeps running tasks in working even with a stale pending decision or review card, unless blocked by a live gate', () => {
    const running = makeTask('r', 'running');
    expect(classifyThreadGroup(running, { r: 'decision:d1' })).toBe('working');
    expect(classifyThreadGroup(running, { r: 'review:r' })).toBe('working');
    expect(classifyThreadGroup(running, { r: 'permission:p1' })).toBe('attention');
    expect(classifyThreadGroup(running, { r: 'approval:a1' })).toBe('attention');
    expect(classifyThreadGroup(makeTask('t', 'testing'), { t: 'decision:d2' })).toBe('working');
    expect(classifyThreadGroup(makeTask('s', 'shipping'), { s: 'decision:d3' })).toBe('working');
  });

  test('keeps ready_to_ship in attention with or without a card, and never in history', () => {
    const ready = makeTask('r', 'ready_to_ship', -COMPLETED_THREAD_TTL_MS * 2);
    expect(classifyThreadGroup(ready)).toBe('attention');
    expect(classifyThreadGroup(ready, { r: 'review:r' })).toBe('attention');
    expect(classifyThreadGroup({ ...ready, merge_queued: true })).toBe('working');

    const state = selectThreadsHudState([ready], { nowMs: NOW, maxVisibleRows: 0 });
    expect(state.visible.attention).toEqual([ready]);
    expect(state.totalHistoryCount).toBe(0);
  });

  test('words the merge pill for how far the thread has got', () => {
    const label = (status: OrchTaskStatus, extra: Partial<OrchTask> = {}) =>
      describeMergePill(makeTask('m', status, 0, extra))?.label ?? null;

    expect(label('testing')).toBeNull();
    expect(label('testing', { merge_queued: true })).toBe('Ships after testing');
    expect(label('shipping')).toBe('Shipping');
    expect(label('shipping', { merge_queued: true })).toBe('Shipping');
    expect(label('shipping', { merge_in_progress: true })).toBe('Merging…');
    expect(label('running', { merge_queued: true })).toBe('Merge queued');
    expect(label('completed')).toBeNull();
  });

  test('a merge after resolving conflicts shows and can be called off until it starts', () => {
    const resolving = (mode: 'merge' | 'review', extra: Partial<OrchTask> = {}) =>
      makeTask('m', 'running', 0, {
        conflict_resolution: {
          mode,
          base_branch: 'main',
          files: [],
          attempts: 1,
          handed_over: false,
          original_summary: ''
        },
        ...extra
      });
    expect(describeMergePill(resolving('merge'))?.label).toBe('Merges after');
    expect(describeMergePill(resolving('review'))).toBeNull();
    expect(canCancelMerge(resolving('merge'))).toBe(true);
    expect(canCancelMerge(resolving('review'))).toBe(false);
    expect(canCancelMerge(resolving('merge', { merge_in_progress: true }))).toBe(false);
    expect(canCancelMerge(makeTask('q', 'running', 0, { merge_queued: true }))).toBe(true);
  });
});

describe('blocked threads', () => {
  const waiting = {
    blocked_by: [
      { task_id: 'mock', title: 'Mock', outcome: null, created_at: isoOffset(0), resolved_at: null }
    ]
  };

  test('wait in their own group whatever their status, unless a card still needs you', () => {
    for (const status of ['needs_decision', 'running', 'queued', 'paused', 'ready_to_ship'] as const) {
      expect(classifyThreadGroup(makeTask('t', status, 0, waiting))).toBe('blocked');
    }
    const approval = makeTask('t', 'needs_approval', 0, waiting);
    expect(classifyThreadGroup(approval, { t: 'approval:t' })).toBe('attention');
  });

  test('return to their usual group once every blocker has ended', () => {
    const done = { blocked_by: [{ ...waiting.blocked_by[0], outcome: 'merged' as const }] };
    expect(classifyThreadGroup(makeTask('t', 'needs_decision', 0, done))).toBe('attention');
  });

  test('stay in the compact dock', () => {
    const state = selectThreadsHudState([makeTask('t', 'needs_decision', -9e8, waiting)], {
      nowMs: NOW
    });
    expect(state.visible.blocked.map((t) => t.id)).toEqual(['t']);
  });
});

describe('selectThreadsHudState', () => {
  test('shows completed threads within the 5-minute TTL and ages out older ones into history', () => {
    const fresh = makeTask('c-fresh', 'completed', -60_000); // 1m ago
    const exactBoundary = makeTask('c-exact', 'completed', -COMPLETED_THREAD_TTL_MS); // exactly 5m ago
    const expired = makeTask('c-expired', 'completed', -(COMPLETED_THREAD_TTL_MS + 1)); // 5m + 1ms ago
    const old = makeTask('c-old', 'completed', -30 * 60_000); // 30m ago

    const res = selectThreadsHudState([old, expired, fresh, exactBoundary], {
      nowMs: NOW
    });

    expect(res.visible.completed.map((t) => t.id)).toEqual(['c-fresh', 'c-exact']);
    expect(res.hiddenHistoryTasks.map((t) => t.id)).toEqual(['c-expired', 'c-old']);
    expect(res.hiddenCount).toBe(2);
    expect(res.all.completed.map((t) => t.id)).toEqual(['c-fresh', 'c-exact', 'c-expired', 'c-old']);
    expect(res.nextExpiryMs).toBe(0);
  });

  test('active Needs card, Working, and Paused threads always take priority and never get culled', () => {
    const tasks: OrchTask[] = [
      makeTask('a1', 'needs_decision'),
      makeTask('a2', 'needs_approval'),
      makeTask('a3', 'completed'), // mapped to review card
      makeTask('w1', 'running'),
      makeTask('w2', 'running'),
      makeTask('p1', 'paused'),
      makeTask('q1', 'queued'),
      makeTask('w4', 'running'),
      makeTask('c1', 'completed', -10_000),
      makeTask('c2', 'completed', -20_000)
    ];

    // 8 active threads > default budget (7): all 8 active stay visible, completed yield completely.
    const res = selectThreadsHudState(tasks, {
      nowMs: NOW,
      cardTaskIds: { a3: 'review:a3' },
      maxVisibleRows: DEFAULT_HUD_MAX_ROWS
    });

    expect(res.visible.attention.map((t) => t.id)).toEqual(['a1', 'a2', 'a3']);
    expect(res.visible.working.map((t) => t.id)).toEqual(['w1', 'w2', 'w4']);
    expect(res.visible.paused.map((t) => t.id)).toEqual(['p1', 'q1']);
    expect(res.visible.completed).toEqual([]);
    expect(res.activeCount).toBe(8);
    expect(res.visibleCount).toBe(8);
    expect(res.hiddenHistoryTasks.map((t) => t.id)).toEqual(['c1', 'c2']);
    expect(res.hiddenCount).toBe(2);
    expect(res.nextExpiryMs).toBeNull();
  });

  test('completed threads yield newest-first as active threads consume the row budget', () => {
    const tasks: OrchTask[] = [
      makeTask('a1', 'needs_decision'),
      makeTask('w1', 'running'),
      makeTask('w2', 'running'),
      makeTask('c1', 'completed', -10_000),
      makeTask('c2', 'completed', -30_000),
      makeTask('c3', 'completed', -60_000),
      makeTask('c4', 'completed', -90_000),
      makeTask('c5', 'completed', -120_000)
    ];

    // maxVisibleRows = 6, active = 3 => 3 slots left for newest completed threads.
    const res = selectThreadsHudState(tasks, {
      nowMs: NOW,
      maxVisibleRows: 6
    });

    expect(res.visible.completed.map((t) => t.id)).toEqual(['c1', 'c2', 'c3']);
    expect(res.hiddenHistoryTasks.map((t) => t.id)).toEqual(['c4', 'c5']);
    expect(res.visibleCount).toBe(6);
    expect(res.hiddenCount).toBe(2);
    expect(res.nextExpiryMs).toBe(COMPLETED_THREAD_TTL_MS - 60_000);
  });

  test('completed threads drop smoothly as time advances past 5 minutes', () => {
    const tasks = [
      makeTask('w1', 'running'),
      makeTask('c1', 'completed', -4 * 60_000), // 4m ago
      makeTask('c2', 'completed', -2 * 60_000) // 2m ago
    ];

    const atNow = selectThreadsHudState(tasks, { nowMs: NOW });
    expect(atNow.visible.completed.map((t) => t.id)).toEqual(['c2', 'c1']);
    expect(atNow.hiddenCount).toBe(0);

    // 90 seconds later: c1 is 5.5m old (aged out), c2 is 3.5m old (still visible).
    const atPlus90s = selectThreadsHudState(tasks, { nowMs: NOW + 90_000 });
    expect(atPlus90s.visible.completed.map((t) => t.id)).toEqual(['c2']);
    expect(atPlus90s.hiddenHistoryTasks.map((t) => t.id)).toEqual(['c1']);
    expect(atPlus90s.hiddenCount).toBe(1);

    // 4 minutes later: both aged out, only working remains visible.
    const atPlus4m = selectThreadsHudState(tasks, { nowMs: NOW + 4 * 60_000 });
    expect(atPlus4m.visible.completed).toEqual([]);
    expect(atPlus4m.visible.working.map((t) => t.id)).toEqual(['w1']);
    expect(atPlus4m.hiddenCount).toBe(2);
  });

  test('handles future clock skew gracefully and sends invalid timestamps to history', () => {
    const slightlyFuture = makeTask('future', 'completed', 5_000);
    const brokenTs = makeTask('broken', 'completed', 0, {
      updated_at: 'not-a-date',
      created_at: ''
    });

    const res = selectThreadsHudState([slightlyFuture, brokenTs], { nowMs: NOW });
    expect(res.visible.completed.map((t) => t.id)).toEqual(['future']);
    expect(res.hiddenHistoryTasks.map((t) => t.id)).toEqual(['broken']);
  });

  test('shares recency and row budget cleanly with failed/cancelled threads', () => {
    const tasks = [
      makeTask('w1', 'running'),
      makeTask('f-recent', 'failed', -15_000),
      makeTask('c-mid', 'completed', -60_000),
      makeTask('c-older', 'completed', -180_000),
      makeTask('x-expired', 'cancelled', -10 * 60_000)
    ];

    // Budget 3 => 1 working + 2 newest fresh terminal (f-recent, c-mid).
    const res = selectThreadsHudState(tasks, { nowMs: NOW, maxVisibleRows: 3 });
    expect(res.visible.ended.map((t) => t.id)).toEqual(['f-recent']);
    expect(res.visible.completed.map((t) => t.id)).toEqual(['c-mid']);
    expect(res.hiddenHistoryTasks.map((t) => t.id)).toEqual(['c-older', 'x-expired']);
    expect(res.totalHistoryCount).toBe(4);
  });
});

describe('selectRecentEndedThreads', () => {
  const listedIds = (
    tasks: OrchTask[],
    dismissals: Record<string, number> = {},
    cardTaskIds: Record<string, string> = {}
  ) => {
    const { all } = selectThreadsHudState(tasks, { nowMs: NOW, cardTaskIds });
    return selectRecentEndedThreads(all.ended, NOW, dismissals).map((t) => t.id);
  };

  test('includes failed and cancelled threads up to and including exactly 7 days old', () => {
    expect(FAILED_THREADS_WINDOW_MS).toBe(7 * 86_400_000);
    const tasks = [
      makeTask('expired', 'failed', -(FAILED_THREADS_WINDOW_MS + 1)),
      makeTask('boundary', 'cancelled', -FAILED_THREADS_WINDOW_MS),
      makeTask('done', 'completed', -1_000),
      makeTask('live', 'running')
    ];

    expect(listedIds(tasks)).toEqual(['boundary']);
  });

  test('lists newest first across both statuses, including threads still in the compact dock', () => {
    const tasks = [
      makeTask('old', 'failed', -3 * 86_400_000),
      makeTask('fresh', 'failed', -10_000),
      makeTask('mid', 'cancelled', -3600_000)
    ];

    expect(listedIds(tasks)).toEqual(['fresh', 'mid', 'old']);
  });

  test('leaves out threads that still have a card waiting', () => {
    const tasks = [makeTask('carded', 'failed'), makeTask('plain', 'failed')];

    expect(listedIds(tasks, {}, { carded: 'decision:d1' })).toEqual(['plain']);
  });

  test('excludes threads whose timestamps cannot be parsed', () => {
    const broken = makeTask('broken', 'failed', 0, { updated_at: 'not-a-date', created_at: '' });

    expect(listedIds([broken])).toEqual([]);
  });

  test('hides a dismissed thread from the list but not from History', () => {
    const tasks = [makeTask('a', 'failed', -60_000), makeTask('b', 'cancelled', -120_000)];

    expect(listedIds(tasks, { a: NOW })).toEqual(['b']);
    expect(listedIds(tasks, { a: NOW - 60_000 })).toEqual(['b']);
    expect(selectThreadsHudState(tasks, { nowMs: NOW }).all.ended.map((t) => t.id)).toEqual([
      'a',
      'b'
    ]);
  });

  test('lists a dismissed thread again once it fails after the dismissal', () => {
    const failedAgain = makeTask('a', 'failed', -10_000);

    expect(listedIds([failedAgain], { a: NOW - 60_000 })).toEqual(['a']);
  });
});

describe('formatThreadAge', () => {
  test('formats relative thread ages concisely', () => {
    expect(formatThreadAge(makeTask('a', 'completed', -10_000), NOW)).toBe('now');
    expect(formatThreadAge(makeTask('b', 'completed', -3 * 60_000), NOW)).toBe('3m');
    expect(formatThreadAge(makeTask('c', 'completed', -2 * 3600_000), NOW)).toBe('2h');
    expect(formatThreadAge(makeTask('d', 'completed', -3 * 86_400_000), NOW)).toBe('3d');
    expect(
      formatThreadAge(makeTask('e', 'completed', 0, { updated_at: '', created_at: '' }), NOW)
    ).toBe('');
  });
});

describe('computeThreadsDockMaxHeight', () => {
  const height = (canvasHeight: number, lifted = false, slack: 'none' | 'pill' | 'panel' = 'none') =>
    computeThreadsDockMaxHeight({ canvasHeight, lifted, slack });

  test('grows with the canvas instead of stopping at a fixed height', () => {
    expect(height(900)).toBe(804);
    expect(height(1400)).toBe(1304);
    expect(height(900, true)).toBe(732);
  });

  test('keeps the top of the canvas clear on short windows', () => {
    expect(height(420)).toBe(324);
    expect(height(420, true)).toBe(252);
    expect(height(80, true)).toBe(0);
  });

  test('leaves room for the Slack pill and panel above the dock', () => {
    expect(height(900, false, 'pill')).toBe(792);
    expect(height(900, false, 'panel')).toBe(540);
  });

  test('takes the space back when the Slack panel could not fit beside a usable dock', () => {
    expect(height(700, false, 'panel')).toBe(height(700, false, 'pill'));
    expect(height(400, false, 'panel')).toBe(292);
    expect(height(80, true, 'panel')).toBe(0);
  });
});

describe('computeThreadsDockLayout', () => {
  test('keeps dock compact bottom-right on wide viewports and avoids launcher collision as width shrinks', () => {
    expect(computeThreadsDockLayout(1920)).toEqual({
      narrow: false,
      liftDockAboveLauncher: false,
      liftExpandedDockAboveLauncher: false,
      liftPillAboveLauncher: false,
      dockWidth: THREADS_DOCK_MAX_WIDTH,
      expandedDockWidth: THREADS_DOCK_EXPANDED_MAX_WIDTH
    });
    expect(computeThreadsDockLayout(1728)).toEqual({
      narrow: false,
      liftDockAboveLauncher: false,
      liftExpandedDockAboveLauncher: false,
      liftPillAboveLauncher: false,
      dockWidth: 264,
      expandedDockWidth: 308
    });
    expect(computeThreadsDockLayout(1440)).toEqual({
      narrow: false,
      liftDockAboveLauncher: false,
      liftExpandedDockAboveLauncher: false,
      liftPillAboveLauncher: false,
      dockWidth: 264,
      expandedDockWidth: 308
    });
    expect(computeThreadsDockLayout(1360)).toEqual({
      narrow: false,
      liftDockAboveLauncher: false,
      liftExpandedDockAboveLauncher: false,
      liftPillAboveLauncher: false,
      dockWidth: 264,
      expandedDockWidth: 308
    });
    expect(computeThreadsDockLayout(1320)).toEqual({
      narrow: false,
      liftDockAboveLauncher: false,
      liftExpandedDockAboveLauncher: true,
      liftPillAboveLauncher: false,
      dockWidth: 264,
      expandedDockWidth: 308
    });
    expect(computeThreadsDockLayout(1272)).toEqual({
      narrow: false,
      liftDockAboveLauncher: false,
      liftExpandedDockAboveLauncher: true,
      liftPillAboveLauncher: false,
      dockWidth: 264,
      expandedDockWidth: 308
    });
    expect(computeThreadsDockLayout(1180)).toEqual({
      narrow: false,
      liftDockAboveLauncher: true,
      liftExpandedDockAboveLauncher: true,
      liftPillAboveLauncher: false,
      dockWidth: 264,
      expandedDockWidth: 308
    });
    expect(computeThreadsDockLayout(1000)).toEqual({
      narrow: false,
      liftDockAboveLauncher: true,
      liftExpandedDockAboveLauncher: true,
      liftPillAboveLauncher: true,
      dockWidth: 264,
      expandedDockWidth: 308
    });
    expect(computeThreadsDockLayout(820)).toEqual({
      narrow: true,
      liftDockAboveLauncher: true,
      liftExpandedDockAboveLauncher: true,
      liftPillAboveLauncher: true,
      dockWidth: 264,
      expandedDockWidth: 308
    });
    expect(computeThreadsDockLayout(280)).toEqual({
      narrow: true,
      liftDockAboveLauncher: true,
      liftExpandedDockAboveLauncher: true,
      liftPillAboveLauncher: true,
      dockWidth: 264,
      expandedDockWidth: 264
    });
    expect(computeThreadsDockLayout(0)).toEqual({
      narrow: false,
      liftDockAboveLauncher: false,
      liftExpandedDockAboveLauncher: false,
      liftPillAboveLauncher: false,
      dockWidth: THREADS_DOCK_MAX_WIDTH,
      expandedDockWidth: THREADS_DOCK_EXPANDED_MAX_WIDTH
    });
    expect(computeThreadsDockLayout(Number.NaN)).toEqual({
      narrow: false,
      liftDockAboveLauncher: false,
      liftExpandedDockAboveLauncher: false,
      liftPillAboveLauncher: false,
      dockWidth: THREADS_DOCK_MAX_WIDTH,
      expandedDockWidth: THREADS_DOCK_EXPANDED_MAX_WIDTH
    });
  });

  test('never collides horizontally with the centered launcher pill across viewport widths', () => {
    for (let w = 360; w <= 2560; w += 8) {
      const layout = computeThreadsDockLayout(w);
      const halfMargin = (w - THREADS_DOCK_LAUNCHER_MAX_WIDTH) / 2;
      if (!layout.liftDockAboveLauncher) {
        expect(layout.dockWidth + 32).toBeLessThanOrEqual(halfMargin);
      }
      if (!layout.liftExpandedDockAboveLauncher) {
        expect(layout.expandedDockWidth + 32).toBeLessThanOrEqual(halfMargin);
      }
    }
  });
});

describe('computeSlackPanelLayout', () => {
  const layout = (canvasWidth: number, canvasHeight = 850) =>
    computeSlackPanelLayout({ canvasWidth, canvasHeight, dockReach: 150, launcherReach: 100 });

  test('sits above the dock when there is room beside the card', () => {
    expect(layout(1440)).toEqual({ inline: true, bottom: 162 });
    expect(layout(1328)).toEqual({ inline: true, bottom: 162 });
  });

  test('clears a taller launcher only where it would sit over it', () => {
    const tall = (canvasWidth: number) =>
      computeSlackPanelLayout({
        canvasWidth,
        canvasHeight: 850,
        dockReach: 44,
        launcherReach: 100
      }).bottom;
    expect(tall(1300)).toBe(112);
    expect(tall(1440)).toBe(56);
  });

  test('becomes an overlay when the window is too narrow or too short', () => {
    expect(layout(1327).inline).toBe(false);
    expect(layout(1440, 493).inline).toBe(false);
    expect(layout(1440, 494).inline).toBe(true);
    expect(layout(0).inline).toBe(false);
  });
});

describe('computeCardDeckStagePadding', () => {
  test('returns default symmetric padding when dock is hidden or dimensions are invalid', () => {
    expect(computeCardDeckStagePadding(1440, 264, false)).toEqual({
      left: ORCH_STAGE_MIN_PADDING_X,
      right: ORCH_STAGE_MIN_PADDING_X
    });
    expect(computeCardDeckStagePadding(0, 264, true)).toEqual({
      left: ORCH_STAGE_MIN_PADDING_X,
      right: ORCH_STAGE_MIN_PADDING_X
    });
    expect(computeCardDeckStagePadding(1440, 0, true)).toEqual({
      left: ORCH_STAGE_MIN_PADDING_X,
      right: ORCH_STAGE_MIN_PADDING_X
    });
  });

  test('keeps cards centered on wide/standard widths and shifts left only when needed to clear the dock', () => {
    // 1440px compact dock (264px + 32px clearance = 296px): full 820px card fits centered in 848px.
    expect(computeCardDeckStagePadding(1440, 264, true)).toEqual({ left: 296, right: 296 });
    // 1440px expanded dock (308px + 32px clearance = 340px): centered in 760px with zero overlap.
    expect(computeCardDeckStagePadding(1440, 308, true)).toEqual({ left: 340, right: 340 });
    // 1280px compact dock: centered in 688px (>= 680px launcher width).
    expect(computeCardDeckStagePadding(1280, 264, true)).toEqual({ left: 296, right: 296 });
    // 1180px compact dock: shifts left just enough to keep a 680px card readable.
    expect(computeCardDeckStagePadding(1180, 264, true)).toEqual({ left: 204, right: 296 });
    // 940px compact dock: respects minimum 20px left padding while keeping full dock clearance.
    expect(computeCardDeckStagePadding(940, 264, true)).toEqual({ left: 20, right: 296 });
  });

  test('prevents any card deck width from overlapping an open non-overlay dock across desktop widths', () => {
    for (let w = 940; w <= 2560; w += 8) {
      const layout = computeThreadsDockLayout(w);
      for (const dockWidth of [layout.dockWidth, layout.expandedDockWidth]) {
        const pad = computeCardDeckStagePadding(w, dockWidth, true);
        const stageRightEdge = w - pad.right;
        const dockLeftEdge = w - THREADS_DOCK_EDGE_INSET - dockWidth;
        expect(dockLeftEdge - stageRightEdge).toBeGreaterThanOrEqual(THREADS_DOCK_LAUNCHER_GAP);

        const contentWidth = w - pad.left - pad.right;
        const minExpectedWidth = Math.min(
          THREADS_DOCK_LAUNCHER_MAX_WIDTH,
          w - ORCH_STAGE_MIN_PADDING_X - pad.right
        );
        expect(contentWidth).toBeGreaterThanOrEqual(minExpectedWidth);
      }
    }
  });
});

describe('computeCardDeckStagePadding with a left pane', () => {
  test('mirrors the pane so cards stay centred on the launcher when Threads is closed', () => {
    expect(computeCardDeckStagePadding(1440, 264, false, 264)).toEqual({ left: 296, right: 296 });
    expect(computeCardDeckStagePadding(1272, 264, false, 264)).toEqual({ left: 296, right: 296 });
  });

  test('leaves padding unchanged when Threads is already open at the same width', () => {
    for (const width of [1272, 1440]) {
      expect(computeCardDeckStagePadding(width, 264, true, 264)).toEqual(
        computeCardDeckStagePadding(width, 264, true)
      );
    }
  });

  test('never gives up pane clearance when expanded history needs more room on the right', () => {
    expect(computeCardDeckStagePadding(1272, 308, true, 264)).toEqual({ left: 296, right: 340 });
    expect(computeCardDeckStagePadding(1440, 308, true, 264)).toEqual({ left: 340, right: 340 });
  });

  test('reserves nothing on the left for a collapsed or overlay pane', () => {
    expect(computeCardDeckStagePadding(1180, 264, true, 0)).toEqual({ left: 204, right: 296 });
    expect(computeCardDeckStagePadding(1440, 264, false, 0)).toEqual({
      left: ORCH_STAGE_MIN_PADDING_X,
      right: ORCH_STAGE_MIN_PADDING_X
    });
  });
});

describe('hasSidePaneRoom', () => {
  test('matches the width at which the Threads dock stops lifting above the launcher', () => {
    expect(hasSidePaneRoom(1272)).toBe(true);
    expect(hasSidePaneRoom(1271)).toBe(false);
    expect(hasSidePaneRoom(0)).toBe(false);
    expect(hasSidePaneRoom(Number.NaN)).toBe(false);
  });
});

describe('shouldAnchorOrchestratorToast', () => {
  test('anchors toasts above the launcher pill unless a modal covers it', () => {
    expect(
      shouldAnchorOrchestratorToast({
        inspectorModalOpen: false,
        shellModalOpen: false
      })
    ).toBe(true);

    // Full-screen Artifact/Diff/Logs Inspector falls back to global ToastStack on top.
    expect(
      shouldAnchorOrchestratorToast({
        inspectorModalOpen: true,
        shellModalOpen: false
      })
    ).toBe(false);

    // Shell modals (Settings, Project, Search, etc.) fall back to global ToastStack on top.
    expect(
      shouldAnchorOrchestratorToast({
        inspectorModalOpen: false,
        shellModalOpen: true
      })
    ).toBe(false);
  });
});

describe('dock step sections', () => {
  const deckCard = (kind: string, taskId: string, over: Record<string, unknown> = {}) =>
    ({ key: `${kind}:${taskId}`, kind, task: { id: taskId }, ...over }) as unknown as OrchDeckCard;

  test("a thread takes its first card's step, and blocked cards give none", () => {
    const steps = threadStepsByTaskId([
      deckCard('blocked', 'blocked'),
      deckCard('decision', 'plan', { decision: { kind: 'plan' } }),
      deckCard('review', 'plan'),
      deckCard('decision', 'decision', { decision: { kind: 'decision' } }),
      deckCard('approval', 'approval'),
      deckCard('permission', 'permission'),
      deckCard('review', 'review'),
      deckCard('results', 'results'),
      deckCard('permission', 's1', { ask: { parent: { id: 'p' }, taskIds: ['s1', 's2'] } }),
      deckCard('reply', 'none', { task: null })
    ]);
    expect(steps).toEqual({
      plan: 'plan',
      decision: 'decision',
      approval: 'approval',
      permission: 'approval',
      review: 'review',
      results: 'review',
      s1: 'approval',
      s2: 'approval'
    });
  });

  test('splits attention by card, then status, keeping order and the other groups', () => {
    const running = makeTask('run', 'running');
    const { all } = selectThreadsHudState(
      [
        makeTask('carded', 'completed'),
        makeTask('asks', 'needs_decision'),
        makeTask('allows', 'needs_approval'),
        makeTask('ready', 'ready_to_ship'),
        makeTask('planned', 'needs_decision'),
        makeTask('also-asks', 'needs_decision'),
        running
      ],
      { nowMs: NOW, cardTaskIds: { carded: 'review:carded', planned: 'decision:d' } }
    );
    const sections = splitDockSections(all, { carded: 'review', planned: 'plan' });
    const ids = (tasks: OrchTask[]) => tasks.map((t) => t.id);

    expect(ids(sections.plan)).toEqual(['planned']);
    expect(ids(sections.decision)).toEqual(['asks', 'also-asks']);
    expect(ids(sections.approval)).toEqual(['allows']);
    expect(ids(sections.review)).toEqual(['carded', 'ready']);
    expect(sections.working).toEqual([running]);
    expect(THREAD_DOCK_SECTION_ORDER.slice(0, 5)).toEqual([
      'plan',
      'decision',
      'approval',
      'review',
      'working'
    ]);
  });

  test('a testing thread with an early review card stays under Working', () => {
    const { all } = selectThreadsHudState([makeTask('t', 'testing')], {
      nowMs: NOW,
      cardTaskIds: { t: 'review:t' }
    });
    const sections = splitDockSections(all, { t: 'review' });
    expect(sections.working.map((t) => t.id)).toEqual(['t']);
    expect(sections.review).toEqual([]);
  });

  test('collapsed sections survive missing or corrupt storage', () => {
    expect(parseCollapsedThreadSections(null)).toEqual([]);
    expect(parseCollapsedThreadSections('{nope')).toEqual([]);
    expect(parseCollapsedThreadSections('{"plan":true}')).toEqual([]);
    expect(parseCollapsedThreadSections('["working","nope",3,"plan"]')).toEqual([
      'plan',
      'working'
    ]);
  });
});
