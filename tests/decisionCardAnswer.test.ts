import { rmSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import type { Attachment, OrchArtifact, OrchDecision, OrchTask } from '../src/lib/types';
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

describe('files on Plan Card decisions', () => {
  const file = (id: string) =>
    ({ id, filename: `${id}.png`, original_name: 'shot.png', is_image: false }) as Attachment;
  const pending = (id: string) => ({
    key: `att-${id}`,
    name: 'shot.png',
    isImage: false,
    uploading: false,
    attachment: file(id)
  });

  function mountPlan(id: string) {
    const { api, store, orchestratorStore, Harness, mount, flushSync } = deck;
    const options = [{ id: 'a', label: 'Keep', recommended: true }];
    const card = {
      ...decision(id),
      kind: 'plan',
      questions: [
        { id: 'q1', prompt: 'First?', options },
        { id: 'q2', prompt: 'Second?', options }
      ]
    } as OrchDecision;
    orchestratorStore.decisions = [card];
    orchestratorStore.updatePlanDraft(card, {
      answers: {
        q1: { optionId: '__other__', customText: '', note: '' },
        q2: { optionId: 'a', customText: '', note: '' }
      }
    });
    const sent: { answer: string; attachments?: Attachment[] }[] = [];
    api.listOrchestratorDecisionChat = async () => ({ messages: [] });
    api.resolveOrchestratorDecision = async (_, answer, options) => {
      sent.push({ answer, attachments: options?.attachments });
      return { ...card, status: options?.action === 'approve' ? 'resolved' : 'pending' };
    };
    store.addPendingAttachments(`orch-dec:${id}:q1`, [pending(`${id}-1`)]);
    store.addPendingAttachments(`orch-dec:${id}:q2`, [pending(`${id}-2`)]);
    const harness = mount(Harness, { target: document.body });
    flushSync();
    return { card, harness, sent };
  }

  function pressModEnter() {
    document
      .querySelector('textarea[id^="step-note-"]')
      ?.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, ctrlKey: true, bubbles: true })
      );
    deck.flushSync();
  }

  test('approving sends each file under its decision and clears them', async () => {
    const { store, unmount, flushSync } = deck;
    const { harness, sent } = mountPlan('approved');
    store.addPendingAttachments('orch-dec:approved:q2', [
      { ...pending('broken'), attachment: null, error: 'Upload failed' }
    ]);

    pressModEnter();
    pressModEnter();

    const rows = [...document.querySelectorAll('.settled-row')].map((row) =>
      row.textContent?.replace(/\s+/g, ' ')
    );
    expect(rows[0]).toContain('See attached files');
    expect(rows[0]).toContain('1 file');
    expect(rows[1]).toContain('1 file failed to upload');

    await harness.confirm();

    expect(sent).toHaveLength(1);
    expect(sent[0].attachments?.map((a) => a.id)).toEqual(['approved-1', 'approved-2']);
    expect(sent[0].answer).toContain(
      '1. First?\n   Answer: See attached files\n   Files: shot.png (approved-1.png)\n' +
        '2. Second?\n   Answer: Keep\n   Files: shot.png (approved-2.png)'
    );
    expect(store.getPendingAttachments('orch-dec:approved:q1')).toEqual([]);
    expect(store.getPendingAttachments('orch-dec:approved:q2')).toEqual([]);
    await unmount(harness);
  });

  test('revising keeps a custom answer file and spends an option note file', async () => {
    const { store, orchestratorStore, unmount, flushSync } = deck;
    const { card, harness, sent } = mountPlan('revised');
    await harness.confirm();
    flushSync();

    const revise = [...document.querySelectorAll('button')].find((button) =>
      button.textContent?.includes('Revise Plan (2 notes)')
    );
    revise?.click();
    await Bun.sleep(0);
    flushSync();

    expect(sent[0]?.attachments?.map((a) => a.id)).toEqual(['revised-1', 'revised-2']);
    expect(store.getPendingAttachments('orch-dec:revised:q1')).toHaveLength(1);
    expect(store.getPendingAttachments('orch-dec:revised:q2')).toEqual([]);
    expect(orchestratorStore.planDrafts[card.id].sentFiles.q1).toEqual(['revised-1']);
    expect(document.body.textContent).not.toContain('Revise Plan (');
    await unmount(harness);
  });

  test('an upload on any decision holds back approval but not the next step', async () => {
    const { store, unmount, flushSync } = deck;
    const { harness, sent } = mountPlan('uploading');
    store.addPendingAttachments('orch-dec:uploading:q1', [
      { ...pending('slow'), attachment: null, uploading: true }
    ]);

    pressModEnter();
    pressModEnter();
    await harness.confirm();

    expect(document.querySelector('.settled-row')).not.toBeNull();
    expect(sent).toEqual([]);
    await unmount(harness);
  });
});

describe('anchored Plan section context', () => {
  test('expands by default and collapses cleanly on first click per question', async () => {
    const { api, orchestratorStore, Harness, mount, unmount, flushSync } = deck;
    const planContent = [
      '## Overview',
      'Shared context for the first decision.',
      '',
      '## Storage',
      'Shared context for the second decision.'
    ].join('\n');
    const task = {
      id: 'task_anchored',
      title: 'Anchored plan',
      status: 'needs_decision',
      created_at: '2026-12-23T12:00:00Z',
      updated_at: '2026-12-23T12:00:00Z'
    } as OrchTask;
    const artifact = {
      id: 'spec-1',
      task_id: task.id,
      decision_id: 'anchored',
      kind: 'spec',
      title: 'Plan Spec',
      content: planContent,
      version: 1,
      created_at: '2026-12-23T12:00:00Z',
      updated_at: '2026-12-23T12:00:00Z'
    } as OrchArtifact;
    const card = {
      ...decision('anchored'),
      task_id: task.id,
      kind: 'plan',
      artifact_ids: [artifact.id],
      questions: [
        {
          id: 'q1',
          prompt: 'First question?',
          section_heading: 'Overview',
          options: [{ id: 'a', label: 'Yes', recommended: true }]
        },
        {
          id: 'q2',
          prompt: 'Second question?',
          section_heading: 'Storage',
          options: [{ id: 'b', label: 'Keep', recommended: true }]
        }
      ]
    } as OrchDecision;
    orchestratorStore.tasks = [task];
    orchestratorStore.artifacts = [artifact];
    orchestratorStore.loadedPlanText[artifact.id] = planContent;
    orchestratorStore.decisions = [card];
    api.listOrchestratorDecisionChat = async () => ({ messages: [] });

    const harness = mount(Harness, { target: document.body });
    flushSync();

    const step1 = [...document.querySelectorAll('button')].find((btn) =>
      btn.textContent?.includes('Decision 1')
    );
    step1?.click();
    flushSync();

    const toggle = () => document.querySelector<HTMLButtonElement>('.anchored-toggle');
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true');
    expect(document.querySelector('.anchored-body')?.textContent).toContain(
      'Shared context for the first decision.'
    );
    expect(document.querySelector('.anchored-preview')).toBeNull();

    toggle()?.click();
    flushSync();

    expect(toggle()?.getAttribute('aria-expanded')).toBe('false');
    expect(document.querySelector('.anchored-body')).toBeNull();
    expect(document.querySelector('.anchored-preview')?.textContent).toContain(
      'Shared context for the first decision.'
    );

    const step2 = [...document.querySelectorAll('button')].find((btn) =>
      btn.textContent?.includes('Decision 2')
    );
    step2?.click();
    flushSync();

    expect(toggle()?.getAttribute('aria-expanded')).toBe('true');
    expect(document.querySelector('.anchored-body')?.textContent).toContain(
      'Shared context for the second decision.'
    );

    const backToStep1 = [...document.querySelectorAll('button')].find((btn) =>
      btn.textContent?.includes('Decision 1')
    );
    backToStep1?.click();
    flushSync();

    expect(toggle()?.getAttribute('aria-expanded')).toBe('false');

    toggle()?.click();
    flushSync();

    expect(toggle()?.getAttribute('aria-expanded')).toBe('true');
    expect(document.querySelector('.anchored-body')?.textContent).toContain(
      'Shared context for the first decision.'
    );

    await unmount(harness);
  });
});
