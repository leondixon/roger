import { rmSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import type { OrchDecision, OrchTask } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'decision-deck-'));
let deck: typeof import('./fixtures/decisionDeck');

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/decisionDeck.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  deck = await import(join(outdir, 'decisionDeck.js'));
}, 60_000);

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

function decision(id: string, ...labels: string[]): OrchDecision {
  return {
    id,
    task_id: `task_${id}`,
    kind: 'decision',
    title: id,
    summary: '',
    question: 'Which way?',
    options: labels.map((label) => ({ id: label, label })),
    status: 'pending',
    created_at: '2026-12-23T12:00:00Z'
  } as OrchDecision;
}

describe('answering a Decision Card', () => {
  test.each([
    ['has no options', []],
    ['has its own options', ['Hold']]
  ])('confirms your answer when the next card %s', async (_, nextLabels) => {
    const { api, store, orchestratorStore, Harness, mount, unmount, flushSync } = deck;
    const first = decision('first', 'Ship it');
    orchestratorStore.decisions = [first, decision('second', ...nextLabels)];
    store.toasts = [];
    api.listOrchestratorDecisionChat = async () => ({ messages: [] });
    api.resolveOrchestratorDecision = async () => ({ ...first, status: 'resolved' });

    const harness = mount(Harness, { target: document.body });
    flushSync();
    await harness.confirm();

    expect(store.toasts.map((t) => t.message)).toEqual(['Decision sent: Ship it']);
    await unmount(harness);
  });

  test('a note to wait for a thread holds the card instead of sending the answer', async () => {
    const { api, store, orchestratorStore, Harness, mount, unmount, flushSync } = deck;
    const card = decision('readme', 'Ship it');
    const thread = (id: string, title: string) =>
      ({
        id,
        title,
        status: 'running',
        created_at: card.created_at,
        updated_at: card.created_at
      }) as OrchTask;
    orchestratorStore.tasks = [
      thread(card.task_id, 'README'),
      thread('orbit', 'Orbit mock'),
      thread('other', 'Billing export')
    ];
    orchestratorStore.decisions = [card];
    orchestratorStore.updatePlanDraft(card, { note: 'wait for the orbit mock' });
    store.toasts = [];
    const calls: unknown[] = [];
    api.listOrchestratorDecisionChat = async () => ({ messages: [] });
    api.resolveOrchestratorDecision = async () => {
      calls.push('answered');
      return { ...card, status: 'resolved' };
    };
    api.blockOrchestratorTask = async (...args) => {
      calls.push(args);
      return orchestratorStore.tasks[0];
    };

    const harness = mount(Harness, { target: document.body });
    flushSync();
    await harness.confirm();

    expect(calls).toEqual([[card.task_id, ['orbit'], 'wait for the orbit mock']]);
    expect(store.toasts.map((t) => t.message)).toEqual(['On hold until “Orbit mock” is done']);
    await unmount(harness);
  });
});
