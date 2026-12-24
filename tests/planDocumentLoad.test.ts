import { afterEach, describe, expect, spyOn, test } from 'bun:test';
import { registerSvelteServer } from './fixtures/svelteServer';

registerSvelteServer();

const { api } = await import('../src/lib/api');
const { orchestratorStore } = await import('../src/lib/stores/orchestrator.svelte');

const file = (content: string) => ({ path: '/tmp/plan.md', display_path: '/tmp/plan.md', content });

describe('loading a plan that is a file', () => {
  afterEach(() => {
    orchestratorStore.loadedPlanText = {};
  });

  test('reads the published artifact, not the thread folder', async () => {
    const content = spyOn(api, 'getOrchestratorArtifactContent').mockResolvedValue(file('# Plan'));
    const taskFile = spyOn(api, 'readOrchestratorTaskFile');

    await orchestratorStore.loadPlanText('oart_1');

    expect(content).toHaveBeenCalledWith('oart_1');
    expect(taskFile).not.toHaveBeenCalled();
    expect(orchestratorStore.loadedPlanText.oart_1).toBe('# Plan');
    content.mockRestore();
    taskFile.mockRestore();
  });

  test('asks once while a read is running and never again once it is loaded', async () => {
    const content = spyOn(api, 'getOrchestratorArtifactContent').mockResolvedValue(file('# Plan'));

    await Promise.all([
      orchestratorStore.loadPlanText('oart_1'),
      orchestratorStore.loadPlanText('oart_1')
    ]);
    await orchestratorStore.loadPlanText('oart_1');

    expect(content).toHaveBeenCalledTimes(1);
    content.mockRestore();
  });

  test('a failed read can be tried again later', async () => {
    const warn = spyOn(console, 'warn').mockImplementation(() => {});
    const content = spyOn(api, 'getOrchestratorArtifactContent')
      .mockRejectedValueOnce(new Error('offline'))
      .mockResolvedValueOnce(file('# Plan'));

    await orchestratorStore.loadPlanText('oart_1');
    expect(orchestratorStore.loadedPlanText.oart_1).toBeUndefined();
    await orchestratorStore.loadPlanText('oart_1');

    expect(orchestratorStore.loadedPlanText.oart_1).toBe('# Plan');
    content.mockRestore();
    warn.mockRestore();
  });
});
