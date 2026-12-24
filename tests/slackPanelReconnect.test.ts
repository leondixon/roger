import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, expect, test } from 'bun:test';
import { svelteClient } from './fixtures/svelteClient';

const outdir = mkdtempSync(join(tmpdir(), 'slack-panel-'));
const realFetch = globalThis.fetch;
const realWebSocket = globalThis.WebSocket;
let fixture: typeof import('./fixtures/slackPanel');
let sockets: FakeSocket[] = [];
let hasSlackRoutes = false;

class FakeSocket {
  static OPEN = 1;
  static CONNECTING = 0;
  readyState = 0;
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor() {
    sockets.push(this);
  }
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
  send() {}
  close() {
    this.readyState = 3;
    this.onclose?.();
  }
}

beforeAll(async () => {
  const bundle = await Bun.build({
    entrypoints: [join(import.meta.dir, 'fixtures/slackPanel.ts')],
    outdir,
    target: 'browser',
    conditions: ['browser'],
    plugins: [svelteClient]
  });
  if (!bundle.success) throw new AggregateError(bundle.logs, 'Harness bundle failed');
  GlobalRegistrator.register();
  globalThis.WebSocket = FakeSocket as unknown as typeof WebSocket;
  globalThis.fetch = (async (input: string | URL | Request) =>
    String(input).endsWith('/api/orchestrator/slack-threads') && hasSlackRoutes
      ? new Response(JSON.stringify({ threads: [] }))
      : new Response(null, { status: 404, statusText: 'Not Found' })) as typeof fetch;
  fixture = await import(join(outdir, 'slackPanel.js'));
}, 60_000);

afterAll(async () => {
  fixture?.wsClient.disconnect();
  if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  globalThis.fetch = realFetch;
  globalThis.WebSocket = realWebSocket;
  rmSync(outdir, { recursive: true, force: true });
});

async function settle() {
  await new Promise((resolve) => setTimeout(resolve, 20));
  fixture.flushSync();
}

test('a failed Slack list recovers when the backend comes back', async () => {
  const { SlackPanel, mount, slackThreadsStore, store, unmount, wsClient } = fixture;
  store['bindWsListeners']();
  wsClient.connect();
  sockets.at(-1)?.open();

  slackThreadsStore.configure(true, 0);
  const stop = slackThreadsStore.start();
  slackThreadsStore.show();
  const panel = mount(SlackPanel, {
    target: document.body,
    props: { overlay: false, bottom: 0, nowMs: Date.now(), onOpenSettings: () => {} }
  });
  await settle();
  expect(document.querySelector('[role="alert"]')?.textContent).toContain('404 Not Found');

  hasSlackRoutes = true;
  sockets.at(-1)?.close();
  wsClient.connect();
  sockets.at(-1)?.open();
  await settle();

  expect(document.querySelector('[role="alert"]')).toBeNull();
  expect(document.querySelector('.slk-empty')?.textContent).toBe('No Slack threads yet');

  stop();
  await unmount(panel);
});
