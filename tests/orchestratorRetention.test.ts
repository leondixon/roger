import { rmSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, beforeEach, describe, expect, test } from 'bun:test';
import type {
  OrchTask,
  OrchTaskDetailResponse,
  Project,
  ProjectRepoIndex,
  ToolCallRecord
} from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'orchestrator-view-'));
let app: typeof import('./fixtures/orchestratorView');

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
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

const project = (id: string, path = `/repos/${id}`) => ({ id, name: id, path }) as Project;
const index = (projectId: string) =>
  ({
    project_id: projectId,
    project_name: projectId,
    repo_path: `/repos/${projectId}`,
    domains: [],
    bridges: [],
    edges: [],
    apps: [],
    total_files: 0
  }) as unknown as ProjectRepoIndex;

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

describe('loading repo indexes', () => {
  let view: Record<string, any>;
  afterAll(async () => {
    await app.unmount(view);
    app.orchestratorStore.closeModal();
  });
  let requests: PromiseWithResolvers<{ indexes: ProjectRepoIndex[] }>[] = [];
  const answer = async (n: number, ...ids: string[]) => {
    requests[n].resolve({ indexes: ids.map(index) });
    await settle();
  };

  test('asks once even though projects with missing folders get no index', async () => {
    const { api, store, mount, OrchestratorView } = app;
    api.listProjectRepoIndexes = () => {
      const request = Promise.withResolvers<{ indexes: ProjectRepoIndex[] }>();
      requests.push(request);
      return request.promise;
    };
    store.projects = ['a', 'b', 'c', 'gone', 'empty'].map((id) => project(id));
    store.ready = true;
    view = mount(OrchestratorView, {
      target: document.body,
      props: { anchorToasts: () => {} } as any
    });
    await settle();
    await answer(0, 'a', 'b', 'c');

    expect(requests).toHaveLength(1);
    expect(store.projects).toHaveLength(5);
  });

  test('asks once more for each change to the set of projects', async () => {
    const { store } = app;
    store.projects = [...store.projects].reverse();
    await settle();
    expect(requests).toHaveLength(1);

    store.projects = [...store.projects, project('d')];
    await settle();
    await answer(1, 'a', 'b', 'c', 'd');
    expect(requests).toHaveLength(2);

    store.projects = store.projects.map((p) => (p.id === 'd' ? project('d', '/moved') : p));
    await settle();
    await answer(2, 'a', 'b', 'c');
    expect(requests).toHaveLength(3);

    store.projects = store.projects.filter((p) => p.id !== 'd');
    await settle();
    await answer(3, 'a', 'b', 'c');
    expect(requests).toHaveLength(4);
  });

  test('asks again when projects change while a request is in flight', async () => {
    const { store, orchestratorStore } = app;
    store.projects = [...store.projects, project('e')];
    await settle();
    store.projects = [...store.projects, project('f')];
    await settle();
    store.projects = [...store.projects, project('g')];
    await settle();
    expect(requests).toHaveLength(5);

    await answer(4, 'a', 'e');
    expect(requests).toHaveLength(6);
    await answer(5, 'a', 'e', 'f', 'g');

    expect(requests).toHaveLength(6);
    expect(orchestratorStore.repoIndexes.map((i) => i.project_id)).toEqual(['a', 'e', 'f', 'g']);
  });

  test('does not retry by itself after a failure, even with the impact view open', async () => {
    const { api, store, orchestratorStore } = app;
    let calls = 0;
    api.listProjectRepoIndexes = async () => {
      calls++;
      throw new Error('nope');
    };
    orchestratorStore.repoIndexesLoaded = false;
    orchestratorStore.tasks = [
      { id: 't1', title: 'Thread', status: 'paused', goal: '' } as OrchTask
    ];
    store.projects = [...store.projects, project('h')];
    await settle();
    expect(calls).toBe(1);

    orchestratorStore.openTaskInspector('t1', 'impact');
    await settle();
    await settle();
    expect(calls).toBe(2);
    expect(orchestratorStore.repoIndexesError).toBe('nope');
    orchestratorStore.closeModal();
    orchestratorStore.selectedInspectorTarget = null;
  });

  test('tries a failed load again, once, when the view is reopened', async () => {
    const { api, mount, unmount, OrchestratorView } = app;
    let calls = 0;
    api.listProjectRepoIndexes = async () => {
      calls++;
      throw new Error('still nope');
    };
    await unmount(view);
    view = mount(OrchestratorView, {
      target: document.body,
      props: { anchorToasts: () => {} } as any
    });
    await settle();
    await settle();

    expect(calls).toBe(1);
  });
});

describe('retained thread details', () => {
  let pending: Record<string, () => void> = {};
  let held = new Set<string>();
  const fetched: string[] = [];
  const kept = () => Object.keys(app.orchestratorStore.taskDetails).sort();
  const open = (id: string) => app.orchestratorStore.loadTaskDetail(id);

  beforeEach(async () => {
    const { api, orchestratorStore } = app;
    orchestratorStore.closeModal();
    orchestratorStore.selectedInspectorTarget = null;
    pending = {};
    held = new Set();
    fetched.length = 0;
    api.getOrchestratorTask = (id) => {
      fetched.push(id);
      const detail = {
        task: { id, title: id, status: 'paused', goal: '' },
        messages: []
      } as unknown as OrchTaskDetailResponse;
      if (!held.has(id)) return Promise.resolve(detail);
      return new Promise((resolve) => (pending[id] = () => resolve(detail)));
    };
    for (const id of Object.keys(orchestratorStore.taskDetails)) {
      await orchestratorStore.deleteTask(id);
    }
  });

  beforeAll(() => {
    app.api.deleteOrchestratorTask = async (id: string) => ({ deleted_ids: [id] }) as any;
  });

  test('keeps the three most recently opened or refreshed', async () => {
    const { orchestratorStore } = app;
    for (const id of ['a', 'b', 'c', 'a', 'd']) await open(id);

    expect(kept()).toEqual(['a', 'c', 'd']);
    expect(Object.keys(orchestratorStore.taskDetailLoading).sort()).toEqual(['a', 'c', 'd']);
    expect(Object.keys(orchestratorStore.taskDetailErrors).sort()).toEqual(['a', 'c', 'd']);

    await open('b');
    expect(kept()).toEqual(['a', 'b', 'd']);
  });

  test('never evicts the thread in the inspector, however late the others answer', async () => {
    const { orchestratorStore } = app;
    held = new Set(['slow']);
    const slow = open('slow');
    orchestratorStore.openTaskInspector('shown', 'activity');
    await settle();
    const shown = orchestratorStore.taskDetails.shown;
    for (const id of ['b', 'c', 'd']) await open(id);
    pending.slow();
    await slow;
    await settle();

    expect(kept()).toEqual(['c', 'd', 'shown']);
    expect(orchestratorStore.taskDetails.shown).toBe(shown);
    expect(fetched.filter((id) => id === 'shown')).toHaveLength(1);
    expect(orchestratorStore.taskDetailLoading.slow).toBeUndefined();
  });

  test('loads an evicted thread again when it is reopened', async () => {
    const { orchestratorStore } = app;
    for (const id of ['a', 'b', 'c', 'd']) await open(id);
    orchestratorStore.openTaskInspector('a', 'activity');
    await settle();

    expect(kept()).toEqual(['a', 'c', 'd']);
    expect(fetched.filter((id) => id === 'a')).toHaveLength(2);
  });
});

describe('live tool calls', () => {
  const call = (id: string): ToolCallRecord => ({
    id,
    title: 'Screenshot',
    kind: 'read',
    status: 'completed',
    input: { path: 'a.ts' },
    output: 'base64'.repeat(1000),
    diff: null
  });
  const { output: _, ...stored } = call('one');

  test('are stored without their output, from events and snapshots', async () => {
    const { api, orchestratorStore } = app;
    const telemetry = { activity: 'Working', tool_calls: [call('one')] };

    orchestratorStore.liveActivity = {};
    orchestratorStore.handleEvent({
      kind: 'task_progress',
      task_id: 'event',
      activity: 'Working',
      tool_call: call('one'),
      delta_preview: null
    });
    expect(orchestratorStore.liveActivity.event.toolCalls).toEqual([stored]);

    orchestratorStore.liveActivity = {};
    api.getOrchestratorRepoActivity = async () => ({ task_activity: { poll: telemetry } }) as any;
    await orchestratorStore.refreshRepoActivity();
    expect(orchestratorStore.liveActivity.poll.toolCalls).toEqual([stored]);

    api.getOrchestrator = async () =>
      ({ tasks: [{ id: 'snap', title: 'Snap' }], live_task_activity: { snap: telemetry } }) as any;
    await orchestratorStore.refresh();
    expect(orchestratorStore.liveActivity.snap.toolCalls).toEqual([stored]);
  });
});
