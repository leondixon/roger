import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import type { OrchestratorInspectorTarget } from '../src/lib/stores/orchestrator.svelte';
import type { OrchArtifact } from '../src/lib/types';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'design-canvas-'));
let app: typeof import('./fixtures/designCanvas');

const mockupArtifact: OrchArtifact = {
  id: 'oart_mockup_1',
  task_id: 'task_1',
  decision_id: null,
  kind: 'mockup',
  title: 'Checkout mockup',
  path: null,
  content: '<div>Mockup</div>',
  created_at: '2026-12-24T09:00:00Z'
};

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/designCanvas.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  globalThis.fetch = (async () => Response.json({ error: 'offline' }, { status: 503 })) as any;
  app = await import(join(outdir, 'designCanvas.js'));
}, 60_000);

afterAll(async () => {
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

describe('DesignCanvas sandbox isolation', () => {
  test('renders mockup preview iframe with sandbox="allow-scripts" over HTTP src without srcdoc', async () => {
    const originalPreviewUrl = app.api.orchestratorArtifactPreviewUrl;
    const expectedUrl = `http://127.0.0.1:4173/api/orchestrator/artifacts/${mockupArtifact.id}/preview?token=stub`;
    app.api.orchestratorArtifactPreviewUrl = async () => expectedUrl;

    const view = app.mount(app.DesignCanvas, {
      target: document.body,
      props: {
        artifact: mockupArtifact,
        rawContent: '<div>Mockup</div>'
      }
    });

    try {
      await settle();
      const iframe = document.querySelector('iframe');
      expect(iframe).not.toBeNull();
      expect(iframe?.getAttribute('sandbox')).toBe('allow-scripts');
      expect(iframe?.getAttribute('sandbox')).not.toContain('allow-same-origin');
      expect(iframe?.getAttribute('src')).toBe(expectedUrl);
      expect(iframe?.hasAttribute('srcdoc')).toBe(false);
    } finally {
      await app.unmount(view);
      document.body.innerHTML = '';
      app.api.orchestratorArtifactPreviewUrl = originalPreviewUrl;
    }
  });

  test('InlineArtifactStage omits inline iframe and expands mockup pill full-screen', async () => {
    const expandCalls: OrchestratorInspectorTarget[] = [];
    const view = app.mount(app.InlineArtifactStage, {
      target: document.body,
      props: {
        task: null,
        artifacts: [mockupArtifact],
        onExpand: (target: OrchestratorInspectorTarget) => {
          expandCalls.push(target);
        }
      }
    });

    try {
      await settle();
      expect(document.querySelector('iframe')).toBeNull();
      const pill = document.querySelector('button.artifact-pill') as HTMLButtonElement | null;
      expect(pill).not.toBeNull();
      pill?.click();
      await settle();
      expect(expandCalls).toEqual([{ kind: 'artifact', artifactId: mockupArtifact.id }]);
    } finally {
      await app.unmount(view);
      document.body.innerHTML = '';
    }
  });
});
