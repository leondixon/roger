import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'plain-view-'));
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

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

async function open() {
  const view = app.mount(app.OrchestratorView, { target: document.body, props: {} });
  await settle();
  app.orchestratorStore.loaded = true;
  app.orchestratorStore.error = null;
  await settle();
  const canvas = document.querySelector('.orch-canvas')!;
  const toggle = Array.from(document.querySelectorAll('button')).find(
    (b) => b.textContent?.trim() === 'Plain'
  )!;
  return { view, canvas, toggle };
}

describe('Plain view toggle', () => {
  test('is off by default, switches both ways and survives a restart', async () => {
    app.api.listOrchestratorRoutingFeedback = async () => ({ items: [] });
    app.store.ready = true;
    localStorage.setItem('roger.repoNetworkViewMode', 'orbit');

    const first = await open();
    expect(first.canvas.hasAttribute('data-plain')).toBe(false);
    expect(first.canvas.querySelector('.orbit-stage')).not.toBeNull();
    expect(first.toggle.getAttribute('aria-pressed')).toBe('false');

    first.toggle.click();
    await settle();
    expect(first.canvas.hasAttribute('data-plain')).toBe(true);
    expect(first.toggle.getAttribute('aria-pressed')).toBe('true');
    expect(first.canvas.querySelector('.orbit-stage')).toBeNull();
    await app.unmount(first.view);

    const second = await open();
    expect(second.canvas.hasAttribute('data-plain')).toBe(true);
    second.toggle.click();
    await settle();
    expect(second.canvas.hasAttribute('data-plain')).toBe(false);
    expect(second.canvas.querySelector('.orbit-stage')).not.toBeNull();
    await app.unmount(second.view);

    const third = await open();
    expect(third.canvas.hasAttribute('data-plain')).toBe(false);
    await app.unmount(third.view);
  });
});
