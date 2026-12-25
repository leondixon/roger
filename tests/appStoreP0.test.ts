import { describe, expect, test } from 'bun:test';
import type { AgentStatusView, UpsertAgentRequest } from '../src/lib/types';
import { registerSvelteServer } from './fixtures/svelteServer';

registerSvelteServer();

const { orchestratorStore } = await import('../src/lib/stores/orchestrator.svelte');
const { store } = await import('../src/lib/stores/app.svelte');

describe('P0 store seams', () => {
  test('refresh clears modalTarget when its task is absent from the snapshot', async () => {
    const originalFetch = globalThis.fetch;
    globalThis.fetch = (async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('/api/mcp/setups')) return Response.json([]);
      if (url.includes('/api/orchestrator')) {
        return Response.json({
          chat: null,
          tasks: [{ id: 'otask_kept', title: 'Kept', status: 'running' }],
          decisions: [],
          artifacts: [],
          plan_replies: [],
          plan_side_chats: [],
          pending_permissions: [],
          pending_approvals: [],
          live_task_activity: {}
        });
      }
      return Response.json({ error: 'unexpected' }, { status: 404 });
    }) as typeof fetch;

    try {
      orchestratorStore.modalTarget = { kind: 'activity', taskId: 'otask_gone' };
      await orchestratorStore.refresh();
      expect(orchestratorStore.modalTarget).toBeNull();
    } finally {
      globalThis.fetch = originalFetch;
      orchestratorStore.tasks = [];
      orchestratorStore.modalTarget = null;
    }
  });

  test('AppStore drops dead pending permission and approval mirrors', () => {
    expect('pendingPermissions' in store).toBe(false);
    expect('pendingApprovals' in store).toBe(false);
  });

  test('upsertAgent and deleteAgent do not emit duplicate store toasts', async () => {
    const originalFetch = globalThis.fetch;
    const savedAgent = {
      id: 'agent_test',
      name: 'Test Agent'
    } as AgentStatusView;
    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (url.includes('/api/agents/updates')) {
        return Response.json({ agents: [] });
      }
      if (url.includes('/api/agents') && method === 'POST') {
        return Response.json(savedAgent);
      }
      if (url.includes('/api/agents') && method === 'PATCH') {
        return Response.json(savedAgent);
      }
      if (url.includes('/api/agents') && method === 'DELETE') {
        return Response.json({ deleted: true });
      }
      if (url.includes('/api/agents') && method === 'GET') {
        return Response.json([savedAgent]);
      }
      return Response.json({ error: 'unexpected' }, { status: 404 });
    }) as typeof fetch;

    const initialToasts = store.toasts.length;
    try {
      await store.upsertAgent({
        id: 'agent_test',
        name: 'Test Agent',
        command: 'echo',
        args: []
      } as unknown as UpsertAgentRequest);
      await store.deleteAgent('agent_test');
      expect(store.toasts).toHaveLength(initialToasts);
    } finally {
      globalThis.fetch = originalFetch;
      store.agents = store.agents.filter((a) => a.id !== 'agent_test');
    }
  });
});
