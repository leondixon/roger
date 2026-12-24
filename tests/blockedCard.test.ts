import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import type { OrchTask, OrchTaskBlocker } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'blocked-card-'));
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

function task(id: string, title: string, overrides: Partial<OrchTask> = {}): OrchTask {
  return {
    id,
    title,
    goal: '',
    status: 'running',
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

function blocker(
  id: string,
  title: string,
  outcome: OrchTaskBlocker['outcome'] = null
): OrchTaskBlocker {
  return { task_id: id, title, outcome, created_at: at, resolved_at: outcome ? at : null };
}

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

const buttons = () => [...document.querySelectorAll('button')];
const button = (name: string) =>
  buttons().find(
    (b) => (b.getAttribute('aria-label') ?? b.textContent?.trim() ?? '') === name
  ) as HTMLButtonElement | undefined;
const card = () => document.querySelector('.blocked-card');

describe('a blocked thread', () => {
  test('offers why it is blocked, and no way to unblock it', async () => {
    const { store, orchestratorStore, mount, OrchestratorView } = app;
    store.ready = true;
    orchestratorStore.loaded = true;
    // why: offline, the view retries this load in a tight loop that would starve the test's timers.
    orchestratorStore.routingFeedbackLoaded = true;
    orchestratorStore.tasks = [
      task('otask_art', 'Orbit assets'),
      task('otask_old', 'Old mock', { status: 'completed', merged_at: at }),
      task('otask_held', 'Orbit mocks', {
        status: 'paused',
        goal: 'Draw three flyby mocks.',
        blocked_by: [blocker('otask_art', 'Orbit assets'), blocker('otask_old', 'Old mock', 'merged')],
        block_note: 'Use the final art.'
      })
    ];
    view = mount(OrchestratorView, {
      target: document.body,
      props: { anchorToasts: () => {} } as any
    });
    orchestratorStore.threadsDockCollapsed = false;
    await settle();

    expect(Boolean(button('Why is Orbit mocks blocked?'))).toBe(true);
    expect(document.body.textContent).not.toMatch(/unblock/i);
    expect(Boolean(card())).toBe(false);
  });

  test('opens a read-only card that leaves the thread under Blocked', async () => {
    button('Why is Orbit mocks blocked?')!.click();
    await settle();

    const text = card()!.textContent!.replace(/\s+/g, ' ');
    expect(text).toContain('Draw three flyby mocks.');
    expect(text).toContain('Orbit assets');
    expect(text).toContain('Must be merged, closed, cancelled or discarded.');
    expect(text).toContain('Merged. Nothing left to do.');
    expect(text).toContain('Use the final art.');
    expect(text).not.toMatch(/unblock/i);
    expect(document.querySelector('section[aria-label="Blocked"]')?.textContent).toContain(
      'Orbit mocks'
    );
    for (const step of ['Plan', 'Decision', 'Approval', 'Review']) {
      expect(Boolean(document.querySelector(`section[aria-label="${step}"]`))).toBe(false);
    }
  });

  test('closes the card on Dismiss and stays blocked', async () => {
    const dismiss = [...card()!.querySelectorAll('button')].find((b) =>
      b.textContent?.includes('Dismiss')
    )!;
    dismiss.click();
    await settle();

    expect(Boolean(card())).toBe(false);
    expect(app.orchestratorStore.taskById.otask_held.blocked_by).toHaveLength(2);
    expect(Boolean(button('Why is Orbit mocks blocked?'))).toBe(true);
  });

  test('takes the card away once nothing is left to wait for', async () => {
    const { orchestratorStore } = app;
    button('Why is Orbit mocks blocked?')!.click();
    await settle();
    expect(Boolean(card())).toBe(true);

    orchestratorStore.tasks = orchestratorStore.tasks.map((t) =>
      t.id === 'otask_held'
        ? { ...t, blocked_by: [blocker('otask_art', 'Orbit assets', 'merged')] }
        : t
    );
    await settle();
    expect(Boolean(card())).toBe(false);
  });
});
