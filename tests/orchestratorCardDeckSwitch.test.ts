import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, afterEach, beforeAll, describe, expect, test } from 'bun:test';
import type { OrchArtifact, OrchDecision, OrchTask } from '../src/lib/types';
import type { OrchReplyCard } from '../src/lib/threadContext';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'card-deck-switch-'));
let app: typeof import('./fixtures/cardDeckSwitch');
let instance: Record<string, any> | null = null;

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/cardDeckSwitch.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  app = await import(join(outdir, 'cardDeckSwitch.js'));
}, 60_000);

afterEach(async () => {
  if (instance) {
    await app.unmount(instance);
    instance = null;
  }
  document.body.innerHTML = '';
});

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

function makeTask(id: string, title: string): OrchTask {
  return {
    id,
    title,
    status: 'needs_decision',
    created_at: '2026-12-25T10:00:00Z',
    updated_at: '2026-12-25T10:00:00Z'
  } as OrchTask;
}

function makePlanDecision(id: string, taskId: string, title: string): OrchDecision {
  return {
    id,
    task_id: taskId,
    kind: 'plan',
    title,
    summary: 'Plan summary',
    question: 'Approve this plan?',
    options: [],
    questions: [
      {
        id: `${id}_q1`,
        prompt: 'Pick an approach',
        section_heading: 'Design',
        options: [{ id: 'a', label: 'Keep it simple', recommended: true }]
      }
    ],
    status: 'pending',
    created_at: '2026-12-25T10:00:00Z'
  } as OrchDecision;
}

function makeSpecArtifact(id: string, taskId: string, decisionId: string, content: string): OrchArtifact {
  return {
    id,
    task_id: taskId,
    decision_id: decisionId,
    kind: 'spec',
    title: 'Plan Spec',
    version: 1,
    content,
    created_at: '2026-12-25T10:00:00Z'
  } as OrchArtifact;
}

function makeReplyCard(id: string): OrchReplyCard {
  return {
    id,
    createdAt: '2026-12-25T10:05:00Z',
    attachedThreads: [],
    latestMessageId: `${id}_msg`,
    turns: [
      {
        id: `${id}_msg`,
        promptText: 'Status?',
        replyText: 'All set.',
        attachedThreads: [],
        createdAt: '2026-12-25T10:05:00Z'
      }
    ]
  };
}

function seedPlanAndReply() {
  const { api, orchestratorStore } = app;
  api.listOrchestratorDecisionChat = async () => ({ messages: [] });
  api.listOrchestratorPlanSideChats = async () => ({ side_chats: [] });

  const task = makeTask('otask_plan_1', 'Plan: Redesign status icons');
  const decision = makePlanDecision('odec_1', task.id, 'Redesign status icons');
  const artifact = makeSpecArtifact(
    'oart_1',
    task.id,
    decision.id,
    '## Overview\nOverview text.\n\n## Design\nDesign text.\n\n## Verification\nVerify text.'
  );
  const reply = makeReplyCard('reply_1');

  orchestratorStore.tasks = [task];
  orchestratorStore.decisions = [decision];
  orchestratorStore.artifacts = [artifact];
  orchestratorStore.loadedPlanText = {};
  orchestratorStore.sideChatOpenByDecision = {};
  orchestratorStore.replyCards = [reply];
  orchestratorStore.activeCardKey = `decision:${decision.id}`;
}

describe('OrchestratorCardDeck switching away from a Plan Decision Card', () => {
  test('does not throw when plan text updates in the same flush that switches to a reply card', () => {
    seedPlanAndReply();
    instance = app.mount(app.CardDeckSwitchHarness, { target: document.body });
    app.flushSync();

    expect(document.querySelector('.plan-doc-root')).not.toBeNull();

    expect(() => {
      instance!.trigger('loadedTextToReply', { artifactId: 'oart_1', decisionId: 'odec_1' });
      app.flushSync();
    }).not.toThrow();

    expect(document.querySelector('.plan-doc-root')).toBeNull();
    expect(document.querySelector('.reply-card')).not.toBeNull();
  });

  test('does not throw when side-chat state changes in the same flush that switches to a reply card', () => {
    seedPlanAndReply();
    instance = app.mount(app.CardDeckSwitchHarness, { target: document.body });
    app.flushSync();

    expect(document.querySelector('.plan-doc-root')).not.toBeNull();

    expect(() => {
      instance!.trigger('sideChatToReply', { artifactId: 'oart_1', decisionId: 'odec_1' });
      app.flushSync();
    }).not.toThrow();

    expect(document.querySelector('.plan-doc-root')).toBeNull();
    expect(document.querySelector('.reply-card')).not.toBeNull();
  });

  test('does not throw when plan text updates in the same flush that empties the deck', () => {
    seedPlanAndReply();
    instance = app.mount(app.CardDeckSwitchHarness, { target: document.body });
    app.flushSync();

    expect(document.querySelector('.plan-doc-root')).not.toBeNull();

    expect(() => {
      instance!.trigger('loadedTextToEmpty', { artifactId: 'oart_1', decisionId: 'odec_1' });
      app.flushSync();
    }).not.toThrow();

    expect(document.querySelector('.deck-shell')).toBeNull();
  });

  test('updates cleanly when switching directly between two plan decisions', () => {
    seedPlanAndReply();
    const task2 = makeTask('otask_plan_2', 'Plan: Add dark tokens');
    const decision2 = makePlanDecision('odec_2', task2.id, 'Add dark tokens');
    const artifact2 = makeSpecArtifact(
      'oart_2',
      task2.id,
      decision2.id,
      '## Overview\nSecond plan overview.\n\n## Design\nSecond plan design.'
    );
    app.orchestratorStore.tasks = [...app.orchestratorStore.tasks, task2];
    app.orchestratorStore.decisions = [...app.orchestratorStore.decisions, decision2];
    app.orchestratorStore.artifacts = [...app.orchestratorStore.artifacts, artifact2];

    instance = app.mount(app.CardDeckSwitchHarness, { target: document.body });
    app.flushSync();

    expect(document.querySelector('.card-title')?.textContent).toContain('Redesign status icons');

    app.orchestratorStore.activeCardKey = `decision:${decision2.id}`;
    app.flushSync();

    expect(document.querySelector('.card-title')?.textContent).toContain('Add dark tokens');
    expect(document.querySelector('.plan-doc-root')?.textContent).toContain('Second plan overview.');
  });
});
