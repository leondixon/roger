import { describe, expect, test } from 'bun:test';
import { createServer, type IncomingHttpHeaders } from 'node:http';
import type { AddressInfo } from 'node:net';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { requestPrepareDevReload } = require('../electron/devReload.cjs');

async function withServer(
  handler: (req: { method?: string; url?: string; headers: IncomingHttpHeaders }) => {
    status: number;
    body: string;
  },
  run: (backendUrl: string) => Promise<void>
) {
  const server = createServer((req, res) => {
    req.resume();
    req.on('end', () => {
      const reply = handler({ method: req.method, url: req.url, headers: req.headers });
      res.statusCode = reply.status;
      res.setHeader('Content-Type', 'application/json');
      res.end(reply.body);
    });
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', () => resolve()));
  const backendUrl = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  try {
    await run(backendUrl);
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
}

describe('requestPrepareDevReload', () => {
  test('posts with Bearer authorization, omits X-Roger-Auth, and counts paused tasks', async () => {
    let seen: { method?: string; url?: string; headers: IncomingHttpHeaders } | undefined;
    const warnings: string[] = [];

    await withServer(
      (req) => {
        seen = req;
        return {
          status: 200,
          body: JSON.stringify({ paused_orchestrator_tasks: ['otask_1', 'otask_2'] })
        };
      },
      async (backendUrl) => {
        const result = await requestPrepareDevReload({
          backendUrl,
          authToken: 'secret-tok',
          warn: (line: string) => warnings.push(line)
        });
        expect(result).toEqual({ pausedThreads: 2 });
      }
    );

    expect(seen?.method).toBe('POST');
    expect(seen?.url).toBe('/api/dev/prepare-reload');
    expect(seen?.headers.authorization).toBe('Bearer secret-tok');
    expect(seen?.headers['x-roger-auth']).toBeUndefined();
    expect(seen?.headers['content-type']).toBe('application/json');
    expect(warnings).toEqual([]);
  });

  test('omits Authorization header when authToken is empty', async () => {
    let seenAuth: string | undefined = 'unset';

    await withServer(
      (req) => {
        seenAuth = req.headers.authorization;
        return { status: 200, body: '{}' };
      },
      async (backendUrl) => {
        const result = await requestPrepareDevReload({
          backendUrl,
          authToken: ''
        });
        expect(result).toEqual({ pausedThreads: 0 });
      }
    );

    expect(seenAuth).toBeUndefined();
  });

  test.each([401, 500])('warns with status code and resolves zero on HTTP %i', async (status) => {
    const warnings: string[] = [];

    await withServer(
      () => ({
        status,
        body: JSON.stringify({ paused_orchestrator_tasks: ['otask_1'] })
      }),
      async (backendUrl) => {
        const result = await requestPrepareDevReload({
          backendUrl,
          authToken: 'tok',
          warn: (line: string) => warnings.push(line)
        });
        expect(result).toEqual({ pausedThreads: 0 });
      }
    );

    expect(warnings).toHaveLength(1);
    expect(warnings[0]).toContain(String(status));
  });

  test('resolves zero on malformed JSON', async () => {
    const warnings: string[] = [];

    await withServer(
      () => ({ status: 200, body: '{not-json' }),
      async (backendUrl) => {
        const result = await requestPrepareDevReload({
          backendUrl,
          authToken: 'tok',
          warn: (line: string) => warnings.push(line)
        });
        expect(result).toEqual({ pausedThreads: 0 });
      }
    );

    expect(warnings).toEqual([]);
  });

  test('resolves zero on connection failure', async () => {
    const server = createServer();
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', () => resolve()));
    const port = (server.address() as AddressInfo).port;
    await new Promise<void>((resolve) => server.close(() => resolve()));

    const warnings: string[] = [];
    const result = await requestPrepareDevReload({
      backendUrl: `http://127.0.0.1:${port}`,
      authToken: 'tok',
      warn: (line: string) => warnings.push(line)
    });
    expect(result).toEqual({ pausedThreads: 0 });
    expect(warnings).toEqual([]);
  });
});
