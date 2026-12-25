import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from 'bun:test';
import { buildOrbitWorld, selectOrbitTasks, signsByTask } from '../src/lib/orbit25/world';
import { deckCardTaskIds } from '../src/lib/orchestratorDeckCards';
import { selectThreadsHudState } from '../src/lib/orchestratorThreadsHud';
import type {
  OrchArtifact,
  OrchArtifactKind,
  OrchDecision,
  OrchTask,
  OrchTaskStatus
} from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'results-deck-'));
let fixture: typeof import('./fixtures/resultsDeck');

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/resultsDeck.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  fixture = await import(join(outdir, 'resultsDeck.js'));
}, 60_000);

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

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

const sub = (id: string, title: string, status: OrchTaskStatus) =>
  task(id, status, { title, parent_task_id: 'parent' });

function decision(id: string, taskId: string, kind: OrchDecision['kind']): OrchDecision {
  return {
    id,
    task_id: taskId,
    kind,
    title: id,
    question: '',
    summary: '',
    options: [],
    status: 'pending',
    answer: null,
    created_at: '2026-12-23T18:00:00Z',
    resolved_at: null
  };
}

function artifact(
  id: string,
  taskId: string,
  kind: OrchArtifactKind,
  title: string,
  minute: number
): OrchArtifact {
  return {
    id,
    task_id: taskId,
    decision_id: null,
    kind,
    title,
    path: null,
    content: '',
    metadata: {},
    created_at: `2026-12-23T18:${String(minute).padStart(2, '0')}:00Z`
  };
}

const button = (label: string) => {
  const found = [...document.querySelectorAll('button')].find((b) =>
    b.textContent?.replace(/\s+/g, ' ').trim().startsWith(label)
  );
  if (!found) throw new Error(`No “${label}” button`);
  return found;
};

describe('the deck for a parent thread', () => {
  let deck: ReturnType<typeof fixture.mount> | null = null;
  const show = () => {
    deck = fixture.mount(fixture.Deck, { target: document.body });
    fixture.flushSync();
  };

  beforeEach(() => {
    fixture.store.toasts = [];
    fixture.orchestratorStore.artifacts = [];
    fixture.orchestratorStore.decisions = [];
  });

  afterEach(() => {
    if (deck) fixture.unmount(deck);
    deck = null;
  });

  test('finished sub-threads make no card of their own', () => {
    const { orchestratorStore } = fixture;
    orchestratorStore.tasks = [
      task('parent', 'paused', { unfinished_subthreads: 1 }),
      sub('a', 'Mock A', 'completed'),
      sub('b', 'Mock B', 'running')
    ];
    expect(orchestratorStore.deckCards).toEqual([]);
    expect(orchestratorStore.liveTasks.map((t) => t.id)).toEqual(['parent']);
    expect(orchestratorStore.pausedTasks).toEqual([]);
  });

  test('questions from two sub-threads take one place, under the parent’s name', () => {
    const { orchestratorStore, api } = fixture;
    api.listOrchestratorDecisionChat = async (id) => ({ decision_id: id, messages: [] });
    orchestratorStore.tasks = [
      task('parent', 'paused', { title: 'Orbit view mocks', unfinished_subthreads: 2 }),
      sub('a', 'Mock A. Solar', 'needs_decision'),
      sub('b', 'Mock B. Station', 'needs_decision')
    ];
    orchestratorStore.decisions = [decision('q1', 'a', 'decision'), decision('q2', 'b', 'decision')];
    show();
    expect(orchestratorStore.deckCards).toHaveLength(1);
    expect(document.querySelector('.ask-from')?.textContent?.replace(/\s+/g, ' ').trim()).toBe(
      'Orbit view mocks A. Solar needs you · 1 of 2'
    );
  });

  test('lists every file under the thread that made it and opens the one clicked', () => {
    const { orchestratorStore } = fixture;
    orchestratorStore.tasks = [
      task('parent', 'needs_decision', { title: 'Stats mocks' }),
      sub('a', 'Mock A. Tabs', 'completed'),
      sub('b', 'Mock B. Duel', 'completed')
    ];
    orchestratorStore.decisions = [decision('results', 'parent', 'results')];
    orchestratorStore.artifacts = [
      artifact('demo', 'parent', 'mockup', 'Combined demo', 9),
      artifact('shot', 'a', 'image', 'Overview shot', 3),
      artifact('page-v1', 'a', 'mockup', 'Tabs page', 1),
      artifact('page-v2', 'a', 'mockup', 'Tabs page v2', 2),
      artifact('notes', 'b', 'doc', 'Duel notes', 4)
    ];
    const opened: string[] = [];
    deck = fixture.mount(fixture.Deck, {
      target: document.body,
      props: {
        onExpandArtifact: (target) => {
          if (target?.kind === 'artifact') opened.push(target.artifactId);
        }
      }
    });
    fixture.flushSync();

    const listed = (label: string) =>
      [...document.querySelectorAll(`[aria-label="${label}"] button`)].map((b) =>
        b.textContent?.trim()
      );
    expect(listed('Files from this thread')).toEqual(['Combined demo']);
    expect(listed('Files from A. Tabs')).toEqual(['Tabs page v2', 'Overview shot']);
    expect(listed('Files from B. Duel')).toEqual(['Duel notes']);

    button('Combined demo').click();
    button('Duel notes').click();
    expect(opened).toEqual(['demo', 'notes']);
  });

  test('continues with what is ticked and names the thread it closed, not the next card', async () => {
    const { orchestratorStore, store, api, flushSync } = fixture;
    const results = decision('results', 'parent', 'results');
    results.options = [
      { id: 'a', label: 'Mock A. Solar', description: 'Closer than [that](status:otask_other)', recommended: true },
      { id: 'b', label: 'Mock B. Station', description: null, recommended: false },
      { id: 'gone', label: 'Discarded', description: null, recommended: false }
    ];
    orchestratorStore.tasks = [
      task('parent', 'needs_decision', { title: 'Orbit view mocks' }),
      sub('a', 'Mock A. Solar', 'completed'),
      sub('b', 'Mock B. Station', 'completed'),
      sub('c', 'Mock C. Table', 'failed'),
      task('otask_other', 'completed', { title: 'Another thread' })
    ];
    orchestratorStore.decisions = [results];
    const sent: string[][] = [];
    api.continueWithResults = async (_, body) => {
      sent.push(body.picked_ids);
      throw new Error('The thread is still working. Try again when it stops.');
    };
    api.dismissOrchestratorDecision = async () => ({ ...results, status: 'dismissed' });
    show();

    expect(document.querySelectorAll('.grid .tile')).toHaveLength(3);
    expect(document.querySelector('.counts')?.textContent).toBe('2 ready, 1 failed');
    const verdict = document.querySelector('.grid .tile-detail');
    expect(verdict?.textContent).toBe('Closer than Another thread');
    expect(verdict?.querySelector('.status-chip')?.getAttribute('data-status')).toBe('Completed');
    const boxes = [...document.querySelectorAll<HTMLInputElement>('.grid input')];
    expect(boxes.map((box) => box.checked)).toEqual([true, false]);
    boxes[1].click();
    flushSync();
    button('Continue with A and B').click();
    await Bun.sleep(0);
    flushSync();
    expect(sent).toEqual([['a', 'b']]);
    expect(store.toasts.map((t) => t.message)).toEqual([
      'The thread is still working. Try again when it stops.'
    ]);

    store.toasts = [];
    button('Close').click();
    flushSync();
    button('Close, keep results').click();
    await Bun.sleep(0);
    flushSync();
    expect(store.toasts.map((t) => t.message)).toEqual([
      'Closed “Orbit view mocks”. Everything is kept in History.'
    ]);
  });

  test('sending feedback on a results card clears it and moves the thread to working', async () => {
    const { orchestratorStore, store, api, flushSync } = fixture;
    const parent = task('parent', 'needs_decision', {
      title: 'Roger robot mascot concepts',
      project_id: 'proj_1'
    });
    const results = decision('results', 'parent', 'results');
    results.options = [
      { id: 'v1', label: 'v1: Geometric Capsule', description: 'Clean', recommended: false },
      { id: 'v2', label: 'v2: Orbital Explorer', description: 'Lively', recommended: true }
    ];
    orchestratorStore.tasks = [
      parent,
      sub('v1', 'v1: Geometric Capsule', 'completed'),
      sub('v2', 'v2: Orbital Explorer', 'completed')
    ];
    orchestratorStore.decisions = [results];

    const sent: Array<{ id: string; content: string }> = [];
    api.sendOrchestratorTaskMessage = async (id, content) => {
      sent.push({ id, content });
      return {
        ...parent,
        status: 'running',
        current_activity: 'Starting…'
      };
    };

    const hudFor = () => {
      const cardKeys: Record<string, string> = {};
      for (const card of orchestratorStore.deckCards) {
        for (const tid of deckCardTaskIds(card)) cardKeys[tid] ??= card.key;
      }
      const hud = selectThreadsHudState(orchestratorStore.topLevelTasks, {
        nowMs: Date.parse('2026-12-23T18:01:00Z'),
        cardTaskIds: cardKeys
      });
      const orbitHud = selectThreadsHudState(
        selectOrbitTasks(orchestratorStore.tasks, orchestratorStore.taskById, cardKeys),
        { nowMs: Date.parse('2026-12-23T18:01:00Z'), cardTaskIds: cardKeys }
      );
      const world = buildOrbitWorld({
        repos: [{ id: 'proj_1', name: 'roger' }],
        groups: orbitHud.visible,
        signs: signsByTask(orchestratorStore.deckCards)
      });
      return { hud, world };
    };

    show();
    const before = hudFor();
    expect(orchestratorStore.deckCards.map((c) => c.kind)).toEqual(['results']);
    expect(before.hud.visible.attention.map((t) => t.id)).toEqual(['parent']);
    expect(before.hud.visible.working).toEqual([]);
    expect(before.world.bots.find((b) => b.taskId === 'parent')).toMatchObject({
      pose: 'stand',
      sign: 'review'
    });

    const textarea = document.querySelector<HTMLTextAreaElement>('textarea');
    if (!textarea) throw new Error('Expected feedback textarea on results card');
    textarea.value = 'These designs are not the style I expected';
    textarea.dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();

    const sendBtn = document.querySelector<HTMLButtonElement>('button[aria-label="Send note"]');
    if (!sendBtn) throw new Error('Expected Send note button');
    sendBtn.click();
    await Bun.sleep(0);
    flushSync();

    expect(sent).toEqual([
      { id: 'parent', content: 'These designs are not the style I expected' }
    ]);
    expect(orchestratorStore.taskById.parent?.status).toBe('running');
    expect(orchestratorStore.pendingDecisions).toEqual([]);
    expect(orchestratorStore.decisions[0]).toMatchObject({
      id: 'results',
      status: 'resolved',
      outcome: 'revise'
    });
    expect(orchestratorStore.deckCards).toEqual([]);
    expect(orchestratorStore.needsAttentionTasks).toEqual([]);
    expect(orchestratorStore.runningTasks.map((t) => t.id)).toEqual(['parent']);
    expect(orchestratorStore.liveTasks.map((t) => t.id)).toEqual(['parent']);

    const after = hudFor();
    expect(after.hud.visible.attention).toEqual([]);
    expect(after.hud.visible.working.map((t) => t.id)).toEqual(['parent']);
    expect(after.world.bots.find((b) => b.taskId === 'parent')).toMatchObject({
      pose: 'orbit',
      mood: 'awake',
      sign: null
    });
    expect(store.toasts.map((t) => t.message)).toEqual([
      'Sent feedback to “Roger robot mascot concepts” — working on changes'
    ]);

    orchestratorStore.tasks = [
      { ...parent, status: 'paused', unfinished_subthreads: 1, current_activity: 'Waiting for 1 sub-thread' },
      sub('v1', 'v1: Geometric Capsule', 'completed'),
      sub('v2', 'v2: Orbital Explorer', 'running')
    ];
    flushSync();

    const waiting = hudFor();
    expect(orchestratorStore.deckCards).toEqual([]);
    expect(orchestratorStore.liveTasks.map((t) => t.id)).toEqual(['parent']);
    expect(waiting.hud.visible.attention).toEqual([]);
    expect(waiting.hud.visible.working.map((t) => t.id)).toEqual(['parent']);
    expect(waiting.world.bots.find((b) => b.taskId === 'parent')).toMatchObject({
      pose: 'orbit',
      mood: 'awake',
      sign: null
    });
  });
});
