import { describe, expect, test } from 'bun:test';
import { render } from 'svelte/server';
import type { WorkerNodeView } from '../src/lib/types';
import { registerSvelteServer } from './fixtures/svelteServer';

registerSvelteServer();

const { store } = await import('../src/lib/stores/app.svelte');
const { default: ComputeStrip } = await import(
  '../src/lib/components/orchestrator/ComputeStrip.svelte'
);

function makeWorker(overrides: Partial<WorkerNodeView> = {}): WorkerNodeView {
  return {
    id: 'worker_1',
    name: 'Mac Mini',
    tailscale_url: 'http://100.64.0.2:47822',
    enabled: true,
    auto_sync_configs: true,
    routing_priority: 0,
    max_slots_override: null,
    status: 'online',
    capabilities: {
      agents: [],
      max_concurrent_tasks: 4,
      max_heavy_commands: 2,
      cached_project_ids: [],
      supports_browser_capture: false,
      worker_version: '0.1.0',
      hostname: 'mac-mini',
      os: 'macos',
      arch: 'aarch64'
    },
    telemetry: {
      cpu_pct: 24,
      gpu_pct: null,
      ram_pct: 42,
      ram_total_gb: 32,
      cpu_cores: 10,
      throttled_metrics: [],
      active_slots: 1,
      max_slots: 4,
      active_task_ids: []
    },
    synced_config_hash: 'abc123',
    synced_config_at: '2026-12-26T10:00:00Z',
    hub_config_hash: 'abc123',
    config_in_sync: true,
    last_seen_at: '2026-12-26T10:00:00Z',
    last_error: null,
    created_at: '2026-12-26T09:00:00Z',
    updated_at: '2026-12-26T10:00:00Z',
    ...overrides
  };
}

function renderComputeStrip(workers: WorkerNodeView[]) {
  return render(ComputeStrip, {
    props: {
      snapshot: null,
      styleMode: 'chips',
      autopilot: false,
      workers,
      onToggleQueuePaused: () => {},
      onToggleAutopilot: () => {},
      onChangeStyle: () => {},
      onOpenSettings: () => {}
    }
  });
}

describe('AppStore workers contract and ComputeStrip rendering', () => {
  test('refreshWorkers unwraps { workers } envelope and renders ComputeStrip cleanly', async () => {
    const originalFetch = globalThis.fetch;
    const worker = makeWorker();
    globalThis.fetch = (async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith('/api/workers')) {
        return Response.json({ workers: [worker] });
      }
      return Response.json({ error: 'unexpected' }, { status: 404 });
    }) as typeof fetch;

    try {
      store.workers = [];
      await store.refreshWorkers();
      expect(Array.isArray(store.workers)).toBe(true);
      expect(store.workers).toHaveLength(1);
      expect(store.workers[0]?.name).toBe('Mac Mini');

      const { body } = renderComputeStrip(store.workers);
      expect(body).toContain('1 online · 1/4 remote');
    } finally {
      globalThis.fetch = originalFetch;
      store.workers = [];
    }
  });

  test('refreshWorkers handles empty { workers: [] } envelope without breaking ComputeStrip', async () => {
    const originalFetch = globalThis.fetch;
    globalThis.fetch = (async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith('/api/workers')) {
        return Response.json({ workers: [] });
      }
      return Response.json({ error: 'unexpected' }, { status: 404 });
    }) as typeof fetch;

    try {
      store.workers = [makeWorker()];
      await store.refreshWorkers();
      expect(store.workers).toEqual([]);

      const { body } = renderComputeStrip(store.workers);
      expect(body).not.toContain('perf-workers-pill');
    } finally {
      globalThis.fetch = originalFetch;
      store.workers = [];
    }
  });

  test('syncWorkerConfig and syncAllWorkersConfig keep store.workers as a valid array', async () => {
    const originalFetch = globalThis.fetch;
    const syncedWorker = makeWorker({ synced_config_hash: 'def456', config_in_sync: true });
    const syncResult = {
      config_hash: 'def456',
      synced_at: '2026-12-26T10:05:00Z',
      mcp_server_count: 2,
      secret_count: 1,
      agent_count: 3
    };
    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (url.endsWith('/api/workers/worker_1/sync-config') && method === 'POST') {
        return Response.json({ node: syncedWorker, result: syncResult });
      }
      if (url.endsWith('/api/workers/sync-all') && method === 'POST') {
        return Response.json({
          results: [{ node_id: 'worker_1', ok: true, result: syncResult }],
          workers: [syncedWorker]
        });
      }
      return Response.json({ error: 'unexpected' }, { status: 404 });
    }) as typeof fetch;

    try {
      store.workers = [makeWorker({ synced_config_hash: 'old', config_in_sync: false })];
      const single = await store.syncWorkerConfig('worker_1', true);
      expect(single.node.synced_config_hash).toBe('def456');
      expect(store.workers[0]?.synced_config_hash).toBe('def456');

      const all = await store.syncAllWorkersConfig(true);
      expect(all.results).toHaveLength(1);
      expect(Array.isArray(store.workers)).toBe(true);
      expect(store.workers).toHaveLength(1);
    } finally {
      globalThis.fetch = originalFetch;
      store.workers = [];
    }
  });
});
