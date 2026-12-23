import { readFileSync } from 'node:fs';
import { plugin } from 'bun';
import { describe, expect, spyOn, test } from 'bun:test';
import { compile, compileModule } from 'svelte/compiler';
import type { OrchArtifact, OrchDecision, OrchTask, StatusRefItem } from '../src/lib/types';

plugin({
  name: 'svelte-ssr',
  setup(build) {
    build.onLoad({ filter: /\.svelte$/ }, ({ path }) => ({
      contents: compile(readFileSync(path, 'utf8'), { filename: path, generate: 'server' }).js.code,
      loader: 'js'
    }));
    build.onLoad({ filter: /\.svelte\.ts$/ }, ({ path }) => {
      const js = new Bun.Transpiler({ loader: 'ts' }).transformSync(readFileSync(path, 'utf8'));
      return {
        contents: compileModule(js, { filename: path, generate: 'server' }).js.code,
        loader: 'js'
      };
    });
  }
});

const { api } = await import('../src/lib/api');
const { orchestratorStore } = await import('../src/lib/stores/orchestrator.svelte');
const { store } = await import('../src/lib/stores/app.svelte');
const { statusRefStore } = await import('../src/lib/stores/statusRefs.svelte');

const task = (id: string, title = 'Orbit mock') =>
  ({ id, title, status: 'running' }) as OrchTask;

const deleted = (id: string) =>
  ({ kind: 'task_deleted', task_id: id, title: 'Orbit mock', merged: false }) as const;

describe('task_deleted', () => {
  test('removes the thread and closes the inspector showing it', () => {
    orchestratorStore.tasks = [task('otask_gone'), task('otask_kept')];
    orchestratorStore.decisions = [{ id: 'd1', task_id: 'otask_gone', title: 'Pick' } as OrchDecision];
    orchestratorStore.artifacts = [{ id: 'a1', task_id: 'otask_gone' } as OrchArtifact];
    const target = { kind: 'artifact', artifactId: 'a1' } as const;
    orchestratorStore.selectedTaskId = 'otask_gone';
    orchestratorStore.selectedInspectorTarget = target;
    orchestratorStore.modalTarget = target;

    orchestratorStore.handleEvent(deleted('otask_gone'));
    orchestratorStore.handleEvent(deleted('otask_gone'));

    expect(orchestratorStore.tasks.map((t) => t.id)).toEqual(['otask_kept']);
    expect(orchestratorStore.decisions).toEqual([]);
    expect(orchestratorStore.artifacts).toEqual([]);
    expect(orchestratorStore.selectedTaskId).toBeNull();
    expect(orchestratorStore.selectedInspectorTarget).toBeNull();
    expect(orchestratorStore.modalTarget).toBeNull();
    orchestratorStore.tasks = [];
  });

  test('leaves an inspector on another thread alone', () => {
    orchestratorStore.tasks = [task('otask_gone'), task('otask_kept')];
    const target = { kind: 'activity', taskId: 'otask_kept' } as const;
    orchestratorStore.modalTarget = target;

    orchestratorStore.handleEvent(deleted('otask_gone'));

    expect(orchestratorStore.modalTarget).toEqual(target);
    orchestratorStore.modalTarget = null;
    orchestratorStore.tasks = [];
  });

  test('a second removal keeps the lookup that a chip started after the first', async () => {
    const answer = { ref: 'otask_twice', found: 'discarded' } as StatusRefItem;
    const get = spyOn(api, 'getStatusRefs').mockResolvedValue({ items: [answer] });
    orchestratorStore.tasks = [task('otask_twice')];

    orchestratorStore.handleEvent(deleted('otask_twice'));
    statusRefStore.lookupThread('otask_twice');
    orchestratorStore.handleEvent(deleted('otask_twice'));
    await Bun.sleep(0);

    expect(statusRefStore.items.otask_twice).toEqual(answer);
    get.mockRestore();
    statusRefStore.forgetThread('otask_twice');
  });
});

describe('titles from agents', () => {
  test('show only the name of a status link, in threads, blockers and decisions', () => {
    const link = '[Orbit mock](status:otask_orbit)';
    orchestratorStore.tasks = [
      {
        ...task('otask_t', `Review ${link}`),
        blocked_by: [{ task_id: 'otask_orbit', title: link, outcome: null }]
      } as OrchTask
    ];
    orchestratorStore.decisions = [{ id: 'd2', title: `Ship ${link}?` } as OrchDecision];

    expect(orchestratorStore.taskById.otask_t.title).toBe('Review Orbit mock');
    expect(orchestratorStore.tasks[0].blocked_by?.[0].title).toBe('Orbit mock');
    expect(orchestratorStore.decisions[0].title).toBe('Ship Orbit mock?');
    orchestratorStore.tasks = [];
    orchestratorStore.decisions = [];
  });
});

describe('toasts', () => {
  test('quote a status link as its name', () => {
    const id = store.showToast('Decision sent: Wait for [Orbit mock](status:otask_orbit)');

    expect(store.toasts.find((t) => t.id === id)?.message).toBe('Decision sent: Wait for Orbit mock');
    store.dismissToast(id);
  });
});
