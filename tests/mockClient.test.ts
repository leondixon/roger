import { describe, expect, test } from 'bun:test';
import { join } from 'node:path';
import vm from 'node:vm';
import { api, getApiBase, getAuthToken, setApiConnection } from '../src/lib/api';

// The same command the backend uses to build the injected script.
const bundle = Bun.spawnSync(
  [
    process.execPath,
    'build',
    join(import.meta.dir, '../src/lib/mockClient.ts'),
    '--format=iife',
    '--minify',
    '--target=browser'
  ],
  { stderr: 'pipe' }
);
const code = bundle.stdout.toString();

/** A classic script in an opaque-origin frame: touching storage or cookies throws. */
function runInFrame(globals: Record<string, unknown>) {
  const sockets: string[] = [];
  const requests: Array<{ url: string; headers: Record<string, string> }> = [];
  class FakeSocket {
    static OPEN = 1;
    static CONNECTING = 0;
    readyState = 0;
    constructor(url: string) {
      sockets.push(url);
    }
  }
  const context: Record<string, any> = {
    WebSocket: FakeSocket,
    fetch: async (url: string, init: { headers: Record<string, string> }) => {
      requests.push({ url, headers: init.headers });
      return new Response('{"projects":[]}', { status: 200 });
    },
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    performance,
    URL,
    URLSearchParams,
    Headers,
    TextEncoder,
    ...globals
  };
  context.window = context;
  const forbidden = () => {
    throw new Error('SecurityError');
  };
  for (const name of ['localStorage', 'sessionStorage']) {
    Object.defineProperty(context, name, { get: forbidden });
  }
  context.document = Object.defineProperty({}, 'cookie', { get: forbidden, set: forbidden });
  vm.runInNewContext(code, context);
  return { context, sockets, requests };
}

describe('mock client bundle', () => {
  test('builds as a small classic script without the app', () => {
    expect(bundle.exitCode).toBe(0);
    expect(code).not.toContain('import.meta');
    expect(code).not.toContain('</script');
    expect(code.length).toBeLessThan(40_000);
  });

  test('connects window.roger to the sandbox', async () => {
    const { context, sockets, requests } = runInFrame({
      __ROGER_SANDBOX__: { baseUrl: 'http://127.0.0.1:5555', token: 'sandbox token' }
    });
    await context.roger.ready;
    expect(sockets).toEqual(['ws://127.0.0.1:5555/api/ws?token=sandbox%20token']);
    await context.roger.api.listOrchestratorTasks();
    expect(requests[0].url.startsWith('http://127.0.0.1:5555/api/')).toBe(true);
    expect(requests[0].headers.Authorization).toBe('Bearer sandbox token');
    expect(typeof context.roger.ws.onEvent).toBe('function');
    expect(context.rogerDesktop).toBeUndefined();
  });

  test('does nothing without a sandbox', () => {
    const { context, sockets } = runInFrame({});
    expect(context.roger).toBeUndefined();
    expect(sockets).toEqual([]);
  });
});

describe('sandbox preview URL and requests', () => {
  async function withConnection(run: () => Promise<void>) {
    const previous = [getApiBase(), getAuthToken()] as const;
    const realFetch = globalThis.fetch;
    setApiConnection('http://127.0.0.1:47821', '');
    try {
      await run();
    } finally {
      globalThis.fetch = realFetch;
      setApiConnection(...previous);
    }
  }

  test('adds the sandbox to the preview URL only when connected', () =>
    withConnection(async () => {
      const connected = await api.orchestratorArtifactPreviewUrl('art 1', { sandbox: 's1' });
      expect(connected).toBe(
        'http://127.0.0.1:47821/api/orchestrator/artifacts/art%201/preview?sandbox=s1'
      );
      expect(await api.orchestratorArtifactPreviewUrl('art_1', { sandbox: null })).not.toContain(
        'sandbox'
      );
    }));

  test('accepts the empty replies from heartbeat and delete', () =>
    withConnection(async () => {
      const seen: string[] = [];
      globalThis.fetch = (async (url: string, init: RequestInit) => {
        seen.push(`${init.method} ${url.replace(getApiBase(), '')}`);
        return new Response(null, { status: 204 });
      }) as typeof fetch;
      await api.heartbeatSandbox('s1');
      await api.deleteSandbox('s1');
      expect(seen).toEqual(['POST /api/sandboxes/s1/heartbeat', 'DELETE /api/sandboxes/s1']);
    }));
});
