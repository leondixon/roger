import { afterEach, describe, expect, spyOn, test } from 'bun:test';
import type { Attachment, OrchQueuedMessage, OrchTask } from '../src/lib/types';
import { registerSvelteServer } from './fixtures/svelteServer';

registerSvelteServer();

const { api } = await import('../src/lib/api');
const { orchestratorStore } = await import('../src/lib/stores/orchestrator.svelte');
const {
  canSaveQueuedEdit,
  formatQueuedTrayHeader,
  isQueuedEditUnchanged,
  isQueuedTrayParked
} = await import('../src/lib/components/orchestrator/QueuedMessagesTray.svelte');

const makeQueued = (
  id: string,
  taskId: string,
  content: string,
  attachments: Attachment[] = []
): OrchQueuedMessage => ({
  id,
  task_id: taskId,
  content,
  attachments,
  created_at: '2026-12-24T09:00:00Z',
  updated_at: '2026-12-24T09:00:00Z'
});

const makeTask = (id: string, patch: Partial<OrchTask> = {}): OrchTask =>
  ({
    id,
    title: 'Thread title',
    goal: 'Do work',
    status: 'running',
    project_id: null,
    branch: null,
    worktree_path: null,
    agent_id: 'claude',
    model: 'sonnet',
    latest_summary: '',
    current_activity: null,
    error: null,
    created_at: '2026-12-24T09:00:00Z',
    updated_at: '2026-12-24T09:00:00Z',
    ...patch
  }) as OrchTask;

afterEach(() => {
  orchestratorStore.tasks = [];
  orchestratorStore.acknowledgedTaskIds = [];
});

describe('orchestrator queued messages store actions', () => {
  test('sendTaskFollowup stores queued_messages returned by backend', async () => {
    const initial = makeTask('otask_q1', { queued_messages: [] });
    const q1 = makeQueued('qm_1', 'otask_q1', 'Check edge cases');
    const updated = makeTask('otask_q1', { queued_messages: [q1] });
    orchestratorStore.tasks = [initial];

    const sendSpy = spyOn(api, 'sendOrchestratorTaskMessage').mockResolvedValue(updated);
    const res = await orchestratorStore.sendTaskFollowup('otask_q1', 'Check edge cases');

    expect(sendSpy).toHaveBeenCalledWith('otask_q1', 'Check edge cases', undefined);
    expect(res.queued_messages).toEqual([q1]);
    expect(orchestratorStore.taskById.otask_q1.queued_messages).toEqual([q1]);
    sendSpy.mockRestore();
  });

  test('updateQueuedMessage replaces the edited message via upsert', async () => {
    const q1 = makeQueued('qm_1', 'otask_q2', 'Old text');
    const q1Edited = makeQueued('qm_1', 'otask_q2', 'New text');
    orchestratorStore.tasks = [makeTask('otask_q2', { queued_messages: [q1] })];

    const spy = spyOn(api, 'updateOrchestratorQueuedMessage').mockResolvedValue(
      makeTask('otask_q2', { queued_messages: [q1Edited] })
    );
    const res = await orchestratorStore.updateQueuedMessage('otask_q2', 'qm_1', 'New text', []);

    expect(spy).toHaveBeenCalledWith('otask_q2', 'qm_1', 'New text', []);
    expect(res.queued_messages?.[0].content).toBe('New text');
    expect(orchestratorStore.taskById.otask_q2.queued_messages?.[0].content).toBe('New text');
    spy.mockRestore();
  });

  test('deleteQueuedMessage removes the cancelled message via upsert', async () => {
    const q1 = makeQueued('qm_1', 'otask_q3', 'Drop me');
    const q2 = makeQueued('qm_2', 'otask_q3', 'Keep me');
    orchestratorStore.tasks = [makeTask('otask_q3', { queued_messages: [q1, q2] })];

    const spy = spyOn(api, 'deleteOrchestratorQueuedMessage').mockResolvedValue(
      makeTask('otask_q3', { queued_messages: [q2] })
    );
    const res = await orchestratorStore.deleteQueuedMessage('otask_q3', 'qm_1');

    expect(spy).toHaveBeenCalledWith('otask_q3', 'qm_1');
    expect(res.queued_messages).toEqual([q2]);
    expect(orchestratorStore.taskById.otask_q3.queued_messages).toEqual([q2]);
    spy.mockRestore();
  });

  test('drainQueuedMessages clears queue and unacknowledges task', async () => {
    const q1 = makeQueued('qm_1', 'otask_q4', 'Resume with this');
    orchestratorStore.tasks = [
      makeTask('otask_q4', { status: 'paused', queued_messages: [q1] })
    ];
    orchestratorStore.acknowledgedTaskIds = ['otask_q4'];

    const spy = spyOn(api, 'drainOrchestratorQueuedMessages').mockResolvedValue(
      makeTask('otask_q4', { status: 'running', queued_messages: [] })
    );
    const res = await orchestratorStore.drainQueuedMessages('otask_q4');

    expect(spy).toHaveBeenCalledWith('otask_q4');
    expect(res.status).toBe('running');
    expect(orchestratorStore.taskById.otask_q4.queued_messages).toEqual([]);
    expect(orchestratorStore.acknowledgedTaskIds).not.toContain('otask_q4');
    spy.mockRestore();
  });

  test('task_updated event updates queued_messages on existing task', () => {
    const q1 = makeQueued('qm_1', 'otask_q5', 'Arrived over ws');
    orchestratorStore.tasks = [makeTask('otask_q5', { queued_messages: [] })];

    orchestratorStore.handleEvent({
      kind: 'task_updated',
      task: makeTask('otask_q5', { queued_messages: [q1] })
    });

    expect(orchestratorStore.taskById.otask_q5.queued_messages).toEqual([q1]);
  });
});

describe('QueuedMessagesTray helpers', () => {
  test('treats non-running, non-shipping statuses as parked', () => {
    expect(isQueuedTrayParked('running')).toBe(false);
    expect(isQueuedTrayParked('shipping')).toBe(false);
    expect(isQueuedTrayParked('paused')).toBe(true);
    expect(isQueuedTrayParked('needs_decision')).toBe(true);
    expect(isQueuedTrayParked('needs_approval')).toBe(true);
    expect(isQueuedTrayParked('failed')).toBe(true);
    expect(isQueuedTrayParked('cancelled')).toBe(true);
    expect(isQueuedTrayParked('ready_to_ship')).toBe(true);
  });

  test('formats header copy for running, shipping, and parked states', () => {
    expect(formatQueuedTrayHeader('running', 1)).toBe('Queued · sends when turn finishes');
    expect(formatQueuedTrayHeader('running', 2)).toBe(
      'Queued · sends together when turn finishes'
    );
    expect(formatQueuedTrayHeader('shipping', 1)).toBe('Queued · merging');
    expect(formatQueuedTrayHeader('needs_decision', 1)).toBe('Queued · waiting on decision');
    expect(formatQueuedTrayHeader('needs_approval', 2)).toBe('Queued · waiting on decision');
    expect(formatQueuedTrayHeader('paused', 1)).toBe('Queued · paused');
    expect(formatQueuedTrayHeader('failed', 1)).toBe('Queued · held after error');
    expect(formatQueuedTrayHeader('cancelled', 1)).toBe('Queued · held on cancelled thread');
    expect(formatQueuedTrayHeader('ready_to_ship', 1)).toBe('Queued');
  });

  test('disables saving empty edits unless attachments exist', () => {
    expect(canSaveQueuedEdit('', false)).toBe(false);
    expect(canSaveQueuedEdit('   \n  ', false)).toBe(false);
    expect(canSaveQueuedEdit('hello', false)).toBe(true);
    expect(canSaveQueuedEdit('', true)).toBe(true);
  });

  test('counts a file-only change as an edit', () => {
    const file = (id: string) => ({ id }) as Attachment;
    const message = makeQueued('qm_1', 'otask_q6', 'Same text', [file('a')]);

    expect(isQueuedEditUnchanged(message, ' Same text ', [file('a')])).toBe(true);
    expect(isQueuedEditUnchanged(message, 'New text', [file('a')])).toBe(false);
    expect(isQueuedEditUnchanged(message, 'Same text', [])).toBe(false);
    expect(isQueuedEditUnchanged(message, 'Same text', [file('b')])).toBe(false);
    expect(isQueuedEditUnchanged(message, 'Same text', [file('a'), file('b')])).toBe(false);
  });
});
