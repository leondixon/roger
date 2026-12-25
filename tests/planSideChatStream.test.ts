import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, afterEach, beforeAll, describe, expect, test } from 'bun:test';
import type { OrchDecisionChatMessage, OrchPlanSideChat } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'plan-side-chat-stream-'));
let app: typeof import('./fixtures/planSideChatStream');
let instance: Record<string, any> | null = null;
let originalStreamFn: typeof import('../src/lib/api').api.streamOrchestratorPlanSideChat;

function makeSideChat(id: string, overrides: Partial<OrchPlanSideChat> = {}): OrchPlanSideChat {
  return {
    id,
    decision_id: 'odec_1',
    task_id: 'otask_1',
    title: id,
    highlight_text: 'worktree PTY',
    section_heading: 'Plan',
    status: 'open',
    model_override: null,
    draft_spec_markdown: null,
    draft_questions: null,
    edits: [],
    conflict_note: null,
    position: 0,
    created_at: '2026-12-25T10:00:00Z',
    updated_at: '2026-12-25T10:00:00Z',
    messages: [],
    ...overrides
  };
}

function makeMessage(
  id: string,
  role: 'user' | 'assistant',
  content: string,
  questionId = 'sc_1'
): OrchDecisionChatMessage {
  return {
    id,
    decision_id: 'odec_1',
    question_id: questionId,
    role,
    content,
    thoughts: [],
    tool_calls: [],
    created_at: '2026-12-25T10:01:00Z'
  };
}

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/planSideChatStream.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Side chat bundle failed');
  GlobalRegistrator.register();
  app = await import(join(outdir, 'planSideChatStream.js'));
  originalStreamFn = app.api.streamOrchestratorPlanSideChat;
}, 60_000);

afterEach(async () => {
  if (instance) {
    await app.unmount(instance);
    instance = null;
  }
  app.orchestratorStore.stopPlanSideChatStream('sc_1');
  app.orchestratorStore.stopPlanSideChatStream('sc_2');
  app.orchestratorStore.planSideChats = [];
  app.orchestratorStore.planSideChatStreams = {};
  app.orchestratorStore.planSideChatDrafts = {};
  app.orchestratorStore.activeSideChatByDecision = {};
  app.orchestratorStore.sideChatOpenByDecision = {};
  app.api.streamOrchestratorPlanSideChat = originalStreamFn;
  document.body.innerHTML = '';
});

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

describe('PlanSideChatPane and orchestratorStore streaming lifecycle', () => {
  test('switching tabs or unmounting PlanSideChatPane does not cancel an in-flight stream', async () => {
    const sc1 = makeSideChat('sc_1', { position: 0 });
    const sc2 = makeSideChat('sc_2', { position: 1 });
    app.orchestratorStore.planSideChats = [sc1, sc2];

    let capturedSignal: AbortSignal | undefined;
    let capturedHandlers: Parameters<typeof app.api.streamOrchestratorPlanSideChat>[3] | undefined;
    let finishStream!: () => void;
    const streamGate = new Promise<void>((resolve) => {
      finishStream = resolve;
    });

    app.api.streamOrchestratorPlanSideChat = async (
      _decisionId,
      _chatId,
      _body,
      handlers,
      signal
    ) => {
      capturedHandlers = handlers;
      capturedSignal = signal;
      handlers.onUserMessage?.(makeMessage('m_u1', 'user', 'Could we replace pty with rex?'));
      await streamGate;
      if (signal?.aborted) {
        const err = new Error('Aborted');
        err.name = 'AbortError';
        throw err;
      }
      const reply = makeMessage('m_a1', 'assistant', 'Yes, with a trade-off on raw TTY control.');
      handlers.onDelta?.(reply.content);
      handlers.onDone?.(reply, {
        ...sc1,
        messages: [makeMessage('m_u1', 'user', 'Could we replace pty with rex?'), reply]
      });
    };

    instance = app.mount(app.PlanSideChatPane, {
      target: document.body,
      props: {
        tabs: [sc1, sc2],
        sideChat: sc1,
        onSelectTab: () => {},
        onClose: () => {},
        onJumpToHighlight: () => {}
      }
    });
    app.flushSync();

    const sendPromise = app.orchestratorStore.sendPlanSideChatMessage('odec_1', 'sc_1', {
      content: 'Could we replace pty with rex?',
      attachments: []
    });
    app.flushSync();

    expect(app.orchestratorStore.isPlanSideChatStreaming('sc_1')).toBe(true);
    expect(capturedSignal?.aborted).toBe(false);

    await app.unmount(instance);
    instance = null;
    app.orchestratorStore.selectPlanSideChat('odec_1', 'sc_2');
    app.orchestratorStore.closePlanSideChat('odec_1');
    app.flushSync();

    expect(capturedSignal?.aborted).toBe(false);
    expect(app.orchestratorStore.isPlanSideChatStreaming('sc_1')).toBe(true);
    expect(capturedHandlers).toBeDefined();

    finishStream();
    const res = await sendPromise;
    expect(res.ok).toBe(true);
    expect(app.orchestratorStore.isPlanSideChatStreaming('sc_1')).toBe(false);
    const updated = app.orchestratorStore.planSideChats.find((c) => c.id === 'sc_1');
    expect(updated?.messages.map((m) => m.role)).toEqual(['user', 'assistant']);
    expect(updated?.messages[1]?.content).toContain('trade-off');
  });

  test('explicit stop cancels the active side chat stream', async () => {
    const sc1 = makeSideChat('sc_1');
    app.orchestratorStore.planSideChats = [sc1];

    let capturedSignal: AbortSignal | undefined;
    app.api.streamOrchestratorPlanSideChat = async (_decisionId, _chatId, _body, _handlers, signal) => {
      capturedSignal = signal;
      await new Promise<void>((_resolve, reject) => {
        signal?.addEventListener('abort', () => {
          const err = new Error('Aborted');
          err.name = 'AbortError';
          reject(err);
        });
      });
    };

    const sendPromise = app.orchestratorStore.sendPlanSideChatMessage('odec_1', 'sc_1', {
      content: 'Check this',
      attachments: []
    });

    expect(app.orchestratorStore.isPlanSideChatStreaming('sc_1')).toBe(true);
    app.orchestratorStore.stopPlanSideChatStream('sc_1');

    expect(capturedSignal?.aborted).toBe(true);
    expect(app.orchestratorStore.isPlanSideChatStreaming('sc_1')).toBe(false);
    const res = await sendPromise;
    expect(res.ok).toBe(false);
  });

  test('surfaces an error when a stream closes without done, error, or content', async () => {
    const sc1 = makeSideChat('sc_1');
    app.orchestratorStore.planSideChats = [sc1];

    app.api.streamOrchestratorPlanSideChat = async (_decisionId, _chatId, _body, handlers) => {
      handlers.onUserMessage?.(makeMessage('m_u1', 'user', 'Could we replace pty with rex?'));
    };

    let toasted: string | null = null;
    const res = await app.orchestratorStore.sendPlanSideChatMessage(
      'odec_1',
      'sc_1',
      { content: 'Could we replace pty with rex?', attachments: [] },
      { onError: (msg) => (toasted = msg) }
    );

    expect(res.ok).toBe(false);
    expect(toasted).toContain('ended unexpectedly');
    expect(app.orchestratorStore.planSideChatStreams['sc_1']?.error).toContain(
      'ended unexpectedly'
    );
  });

  test('does not render empty assistant message placeholders', () => {
    const sc1 = makeSideChat('sc_1', {
      messages: [
        makeMessage('m_u1', 'user', 'First'),
        makeMessage('m_a1', 'assistant', ''),
        makeMessage('m_u2', 'user', 'Second')
      ]
    });
    app.orchestratorStore.planSideChats = [sc1];

    instance = app.mount(app.PlanSideChatPane, {
      target: document.body,
      props: {
        tabs: [sc1],
        sideChat: sc1,
        onSelectTab: () => {},
        onClose: () => {},
        onJumpToHighlight: () => {}
      }
    });
    app.flushSync();

    expect(document.querySelectorAll('.msg-user').length).toBe(2);
    expect(document.querySelectorAll('.msg-assistant').length).toBe(0);
  });
});
