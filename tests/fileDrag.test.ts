import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'file-drag-'));
let app: typeof import('./fixtures/orchestratorView');
let view: Record<string, any>;

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures', 'orchestratorView.ts')],
    outdir,
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  globalThis.fetch = (async () => Response.json({ error: 'offline' }, { status: 503 })) as any;
  app = await import(join(outdir, 'orchestratorView.js'));
  app.store.ready = true;
  app.orchestratorStore.loaded = true;
  // why: offline, the view retries this load in a tight loop that would starve the test's timers.
  app.orchestratorStore.routingFeedbackLoaded = true;
  view = app.mount(app.OrchestratorView, {
    target: document.body,
    props: { anchorToasts: () => {} } as any
  });
  await settle();
}, 60_000);

afterAll(async () => {
  if (view) await app.unmount(view);
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  rmSync(outdir, { recursive: true, force: true });
});

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    app.flushSync();
  }
}

const canvas = () => document.querySelector('.orch-canvas')!;
const pill = () => document.querySelector('.launcher-pill')!;
const overlay = () => document.querySelector('.drop-overlay');

async function drag(
  type: string,
  target: Element,
  { types = ['Files'], files = [] as File[], relatedTarget = null as Element | null } = {}
) {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperties(event, {
    dataTransfer: { value: { types, files } },
    relatedTarget: { value: relatedTarget }
  });
  target.dispatchEvent(event);
  await settle();
}

async function showOverlay() {
  await drag('dragover', canvas());
  expect(Boolean(overlay())).toBe(true);
}

describe('the drop-files overlay', () => {
  test('stays while the drag moves between elements in the canvas', async () => {
    await showOverlay();
    await drag('dragleave', canvas(), { relatedTarget: pill() });
    expect(Boolean(overlay())).toBe(true);
  });

  test('stays when the drag moves into the hidden internals of a text field', async () => {
    const host = document.createElement('div');
    const internal = host.attachShadow({ mode: 'open' }).appendChild(document.createElement('div'));
    canvas().append(host);
    await showOverlay();
    await drag('dragleave', canvas(), { relatedTarget: internal });
    expect(Boolean(overlay())).toBe(true);
    host.remove();
  });

  test('goes when the drag leaves from a child, or is cancelled over one', async () => {
    await showOverlay();
    await drag('dragleave', pill());
    expect(Boolean(overlay())).toBe(false);
  });

  test('goes when a drag started in the app ends without a drop', async () => {
    await showOverlay();
    await drag('dragend', document.body);
    expect(Boolean(overlay())).toBe(false);
  });

  test('goes when a nested target takes the drop and stops it', async () => {
    const nested = document.createElement('div');
    nested.addEventListener('drop', (e) => e.stopPropagation());
    canvas().append(nested);
    await showOverlay();
    await drag('drop', nested);
    expect(Boolean(overlay())).toBe(false);
    nested.remove();
  });

  test('goes on the next pointer move when a cancel was never reported', async () => {
    await showOverlay();
    await drag('pointermove', document.body);
    expect(Boolean(overlay())).toBe(false);
  });

  test('ignores drags that carry no files', async () => {
    await drag('dragover', canvas(), { types: ['text/plain'] });
    expect(Boolean(overlay())).toBe(false);
  });

  test('closes on a click that reaches nothing underneath, only once', async () => {
    let clicks = 0;
    const button = document.createElement('button');
    button.addEventListener('click', () => clicks++);
    canvas().append(button);
    await showOverlay();

    button.click();
    await settle();
    expect(Boolean(overlay())).toBe(false);
    expect(clicks).toBe(0);

    button.click();
    expect(clicks).toBe(1);
    button.remove();
  });

  test('closes on Escape', async () => {
    await showOverlay();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await settle();
    expect(Boolean(overlay())).toBe(false);
  });

  test('attaches a file dropped on the launcher once', async () => {
    await showOverlay();
    await drag('drop', pill(), { files: [new File(['a'], 'a.txt', { type: 'text/plain' })] });
    expect(Boolean(overlay())).toBe(false);
    expect(document.body.textContent!.split('a.txt').length - 1).toBe(1);
  });

  test('attaches a file dropped on the canvas', async () => {
    await showOverlay();
    await drag('drop', canvas(), { files: [new File(['b'], 'b.txt', { type: 'text/plain' })] });
    expect(document.body.textContent).toContain('b.txt');
  });
});
