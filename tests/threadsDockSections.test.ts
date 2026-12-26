import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import type { OrchDecision, OrchTask, OrchTaskStatus } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'dock-sections-'));
let app: typeof import('./fixtures/orchestratorView');
let view: Record<string, any>;

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/orchestratorView.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  globalThis.fetch = (async () => Response.json({ error: 'offline' }, { status: 503 })) as any;
  app = await import(join(outdir, 'orchestratorView.js'));
}, 60_000);

afterAll(async () => {
  if (view) await app.unmount(view);
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

const at = '2026-12-23T10:00:00Z';

function task(
  id: string,
  title: string,
  status: OrchTaskStatus,
  overrides: Partial<OrchTask> = {}
): OrchTask {
  return {
    id,
    title,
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
    created_at: at,
    updated_at: at,
    ...overrides
  };
}

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

const section = (name: string) => document.querySelector(`section[aria-label="${name}"]`);
const toggle = (name: string) =>
  section(name)!.querySelector('h3 button') as HTMLButtonElement;
const rowTitles = (name: string) =>
  [...section(name)!.querySelectorAll('.dock-row-title')].map((el) =>
    el.textContent!.replace(/\s+/g, ' ').trim()
  );
const sectionNames = () =>
  [...document.querySelectorAll('section.dock-group')].map((el) => el.getAttribute('aria-label'));

describe('the Threads dock', () => {
  test('groups rows by step under collapsible headings, labelled by ticket ID', async () => {
    const { store, orchestratorStore, mount, OrchestratorView } = app;
    store.ready = true;
    orchestratorStore.loaded = true;
    // why: offline, the view retries this load in a tight loop that would starve the test's timers.
    orchestratorStore.routingFeedbackLoaded = true;
    orchestratorStore.tasks = [
      task('otask_run', 'Orbit assets', 'running', { ticket_number: 3 }),
      task('otask_plan', 'Plan CA-964: Tighten TLS', 'needs_decision', {
        work_key: 'CA-964',
        ticket_number: 158
      }),
      task('otask_ask', 'Pick a font', 'needs_decision', { ticket_number: 4 })
    ];
    orchestratorStore.pendingDecisions = [
      {
        id: 'd1',
        task_id: 'otask_plan',
        kind: 'plan',
        title: 'Plan',
        question: '',
        summary: '',
        options: [],
        status: 'pending',
        answer: null,
        created_at: at,
        resolved_at: null
      } as OrchDecision
    ];
    view = mount(OrchestratorView, {
      target: document.body,
      props: { anchorToasts: () => {} } as any
    });
    orchestratorStore.threadsDockCollapsed = false;
    await settle();

    expect(sectionNames()).toEqual(['Plan', 'Decision', 'Working']);
    expect(rowTitles('Plan')).toEqual(['CA-964: Tighten TLS']);
    expect(rowTitles('Decision')).toEqual(['R-4: Pick a font']);
    expect(section('Plan')!.querySelector('.dock-row-main')!.getAttribute('title')).toStartWith(
      'CA-964: Tighten TLS · R-158 — '
    );
    expect(Boolean(section('Plan')!.querySelector('.dock-step-dot'))).toBe(true);
    expect(Boolean(section('Working')!.querySelector('.dock-step-dot'))).toBe(false);

    expect(toggle('Plan').getAttribute('aria-expanded')).toBe('true');
    expect(Boolean(document.getElementById(toggle('Plan').getAttribute('aria-controls')!))).toBe(
      true
    );
    toggle('Plan').click();
    await settle();
    expect(toggle('Plan').getAttribute('aria-expanded')).toBe('false');
    expect(toggle('Plan').textContent).toContain('1');
    expect(localStorage.getItem('roger.orchestrator.collapsedThreadSections')).toBe('["plan"]');
    await new Promise((resolve) => setTimeout(resolve, 250));
    await settle();
    expect(rowTitles('Plan')).toEqual([]);
  });

  test('marks the row whose card is open in the deck', async () => {
    const { orchestratorStore } = app;
    const current = () =>
      [...document.querySelectorAll('.dock-row.card-open [aria-current="true"] .dock-row-title')].map(
        (el) => el.textContent!.replace(/\s+/g, ' ').trim()
      );
    const openCard = async (taskId: string) => {
      orchestratorStore.activeCardKey = orchestratorStore.deckCards.find(
        (c) => c.task?.id === taskId
      )!.key;
      await settle();
    };
    toggle('Plan').click();
    orchestratorStore.pendingDecisions = [
      ...orchestratorStore.pendingDecisions,
      { ...orchestratorStore.pendingDecisions[0], id: 'd2', task_id: 'otask_ask', kind: 'decision' }
    ];
    await settle();

    await openCard('otask_plan');
    expect(current()).toEqual(['CA-964: Tighten TLS']);

    await openCard('otask_ask');
    expect(current()).toEqual(['R-4: Pick a font']);
    // why: Lets the row transitions end, or the next test's teardown aborts them.
    await new Promise((resolve) => setTimeout(resolve, 250));
    await settle();
  });

  test('a permission request that arrives before its thread still finds it', () => {
    const { orchestratorStore } = app;
    orchestratorStore.tasks = [];
    orchestratorStore.upsertPermission({ id: 'p1', chat_id: 'otask_late' } as any);
    orchestratorStore.tasks = [
      task('otask_late', 'Run the tests', 'needs_approval', { ticket_number: 9 })
    ];
    const card = orchestratorStore.deckCards.find((c) => c.kind === 'permission');
    expect(card?.task?.id).toBe('otask_late');
    orchestratorStore.removePermission('p1');
  });

  test('updates dock ticket labels dynamically when a project ticket prefix changes', async () => {
    const { store, orchestratorStore } = app;
    store.projects = [
      {
        id: 'proj-aoe',
        name: 'aoe-stats',
        ticket_prefix: 'AOES',
        description: '',
        path: '/tmp/aoe-stats',
        color: '#1884fc',
        default_branch: 'main',
        default_use_worktree: true,
        created_at: at,
        updated_at: at
      }
    ];
    orchestratorStore.tasks = [
      task('otask_prefixed', 'AOES-12: Update charts', 'running', {
        project_id: 'proj-aoe',
        ticket_number: 12
      })
    ];
    await settle();
    expect(rowTitles('Working')).toEqual(['AOES-12: Update charts']);

    store.projects = [{ ...store.projects[0], ticket_prefix: 'STATS' }];
    await settle();
    expect(rowTitles('Working')).toEqual(['STATS-12: AOES-12: Update charts']);
  });

  test('keeps a running thread in Working and out of deckCards even if a stale pending plan or decision exists', async () => {
    const { orchestratorStore } = app;
    orchestratorStore.tasks = [
      task('otask_split_plan', 'Split-brain plan', 'running', { ticket_number: 21 }),
      task('otask_split_dec', 'Split-brain decision', 'running', { ticket_number: 22 }),
      task('otask_real_plan', 'Real waiting plan', 'needs_decision', { ticket_number: 23 })
    ];
    orchestratorStore.decisions = [
      {
        id: 'd_stale_plan',
        task_id: 'otask_split_plan',
        kind: 'plan',
        title: 'Stale plan',
        question: '',
        summary: '',
        options: [],
        status: 'pending',
        answer: null,
        created_at: at,
        resolved_at: null
      } as OrchDecision,
      {
        id: 'd_stale_dec',
        task_id: 'otask_split_dec',
        kind: 'decision',
        title: 'Stale decision',
        question: 'Pick one',
        summary: '',
        options: [],
        status: 'pending',
        answer: null,
        created_at: at,
        resolved_at: null
      } as OrchDecision,
      {
        id: 'd_real_plan',
        task_id: 'otask_real_plan',
        kind: 'plan',
        title: 'Waiting plan',
        question: '',
        summary: '',
        options: [],
        status: 'pending',
        answer: null,
        created_at: at,
        resolved_at: null
      } as OrchDecision
    ];
    await new Promise((resolve) => setTimeout(resolve, 250));
    await settle();

    expect(orchestratorStore.deckCards.map((c) => c.task?.id)).toEqual(['otask_real_plan']);
    expect(orchestratorStore.needsAttentionTasks.map((t) => t.id)).toEqual(['otask_real_plan']);
    expect(sectionNames()).toEqual(['Plan', 'Working']);
    expect(rowTitles('Plan')).toEqual(['R-23: Real waiting plan']);
    expect(rowTitles('Working')).toEqual([
      'R-21: Split-brain plan',
      'R-22: Split-brain decision'
    ]);
  });
});
