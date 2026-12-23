import { afterEach, beforeEach, describe, expect, jest, test } from 'bun:test';
import { ApiError } from '../src/lib/api';
import { createSandboxSession, type SandboxClient, type SandboxState } from '../src/lib/sandboxSession';
import type { Sandbox } from '../src/lib/types';

beforeEach(() => jest.useFakeTimers());
afterEach(() => jest.useRealTimers());

async function flush() {
  for (let i = 0; i < 20; i++) await Promise.resolve();
}

async function advance(ms: number) {
  jest.advanceTimersByTime(ms);
  await flush();
}

function sandbox(patch: Partial<Sandbox> = {}): Sandbox {
  return {
    id: 's1',
    artifact_id: 'art_1',
    status: 'ready',
    error: null,
    model_available: true,
    created_at: '2026-12-23T12:00:00Z',
    ...patch
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => (resolve = done));
  return { promise, resolve };
}

function setup(overrides: Partial<SandboxClient> = {}) {
  const calls: string[] = [];
  const client: SandboxClient = {
    listSandboxes: async () => ({ supported: true, unsupported_reason: null, sandboxes: [] }),
    createSandbox: async () => sandbox({ status: 'starting' }),
    getSandbox: async () => sandbox(),
    resetSandbox: async () => sandbox({ status: 'starting' }),
    heartbeatSandbox: async () => {},
    deleteSandbox: async () => {},
    ...overrides
  };
  const logged = Object.fromEntries(
    Object.entries(client).map(([name, fn]) => [
      name,
      (...args: string[]) => {
        calls.push([name, ...args].join(' '));
        return (fn as (...a: string[]) => unknown)(...args);
      }
    ])
  ) as SandboxClient;
  const states: SandboxState[] = [];
  const session = createSandboxSession({
    artifactId: 'art_1',
    client: logged,
    onChange: (state) => states.push(state)
  });
  const count = (name: string) => calls.filter((c) => c.startsWith(name)).length;
  return { session, calls, states, count };
}

const gone = () => Promise.reject(new ApiError('Sandbox not found', 404));

async function ready(overrides: Partial<SandboxClient> = {}) {
  const env = setup(overrides);
  await env.session.init();
  await env.session.start();
  await advance(500);
  expect(env.session.state.phase).toBe('ready');
  return env;
}

describe('sandbox session', () => {
  test('stays hidden when sandboxes are unsupported or missing from the backend', async () => {
    for (const listSandboxes of [
      async () => ({ supported: false, unsupported_reason: 'no', sandboxes: [] }),
      () => Promise.reject(new ApiError('Not found', 404))
    ]) {
      const { session } = setup({ listSandboxes });
      await session.init();
      expect(session.state.phase).toBe('hidden');
    }
  });

  test('polls every 500 ms until ready, then heartbeats every minute', async () => {
    let status: Sandbox['status'] = 'starting';
    const { session, count } = setup({
      getSandbox: async () => sandbox({ status, model_available: false })
    });
    await session.init();
    await session.start();
    expect(session.state).toMatchObject({ phase: 'starting', connection: null });

    await advance(500);
    await advance(500);
    expect(count('getSandbox')).toBe(2);
    status = 'ready';
    await advance(500);
    expect(session.state).toMatchObject({
      phase: 'ready',
      connection: { id: 's1', load: 1 },
      modelAvailable: false
    });

    await advance(59_000);
    expect(count('heartbeatSandbox')).toBe(0);
    await advance(1000);
    await advance(60_000);
    expect(count('heartbeatSandbox')).toBe(2);
    expect(session.state.connection).toEqual({ id: 's1', load: 1 });
  });

  test('reconnects to this artifact’s sandbox and ignores others', async () => {
    const { session, calls } = setup({
      listSandboxes: async () => ({
        supported: true,
        unsupported_reason: null,
        sandboxes: [sandbox({ id: 'other', artifact_id: 'art_2' }), sandbox({ id: 'mine' })]
      })
    });
    await session.init();
    expect(session.state).toMatchObject({ phase: 'ready', connection: { id: 'mine' } });
    expect(calls).toContain('heartbeatSandbox mine');
    expect(calls.some((c) => c.startsWith('createSandbox'))).toBe(false);
  });

  test('shows a start error, and Try again replaces the failed sandbox', async () => {
    let status: Sandbox['status'] = 'failed';
    const { session, calls } = setup({
      createSandbox: async () => sandbox({ status, error: 'Git is missing' })
    });
    await session.init();
    await session.start();
    expect(session.state).toMatchObject({ phase: 'failed', error: 'Git is missing' });

    status = 'ready';
    await session.start();
    expect(calls).toContain('deleteSandbox s1');
    expect(session.state.phase).toBe('ready');
  });

  test('a refused start shows the backend’s reason and can be dismissed', async () => {
    const { session, count } = setup({
      createSandbox: () => Promise.reject(new ApiError('Too many sandboxes', 409))
    });
    await session.init();
    await session.start();
    expect(session.state).toMatchObject({ phase: 'failed', error: 'Too many sandboxes' });
    session.dismiss();
    expect(session.state).toMatchObject({ phase: 'idle', error: null });
    expect(count('deleteSandbox')).toBe(0);
  });

  test('disconnects with a message when a heartbeat finds the sandbox gone', async () => {
    let alive = true;
    const { session } = await ready({
      heartbeatSandbox: async () => (alive ? undefined : gone())
    });
    alive = false;
    await advance(60_000);
    expect(session.state).toMatchObject({ phase: 'idle', connection: null });
    expect(session.state.notice).toContain('stopped');
    expect(jest.getTimerCount()).toBe(0);
  });

  test('keeps the connection through a failed heartbeat', async () => {
    let online = false;
    const { session, count } = await ready({
      heartbeatSandbox: async () => {
        if (!online) throw new TypeError('Failed to fetch');
      }
    });
    await advance(60_000);
    expect(session.state.phase).toBe('ready');
    online = true;
    await advance(60_000);
    expect(count('heartbeatSandbox')).toBe(2);
  });

  test('gives up on a sandbox that cannot be checked', async () => {
    const { session } = setup({
      getSandbox: () => Promise.reject(new TypeError('Failed to fetch'))
    });
    await session.init();
    await session.start();
    for (let i = 0; i < 20; i++) await advance(500);
    expect(session.state).toMatchObject({ phase: 'failed', error: 'Failed to fetch' });
    expect(jest.getTimerCount()).toBe(0);
  });

  test('Reset keeps the preview until the sandbox is ready again, then reloads it', async () => {
    const { session, calls } = await ready();
    await session.reset();
    expect(calls).toContain('resetSandbox s1');
    expect(session.state).toMatchObject({ phase: 'starting', connection: { load: 1 } });
    await advance(500);
    expect(session.state).toMatchObject({ phase: 'ready', connection: { load: 2 } });
  });

  test('Stop ends the sandbox and ignores a heartbeat still in flight', async () => {
    const beat = deferred<void>();
    const { session, calls } = await ready({ heartbeatSandbox: () => beat.promise });
    await advance(60_000);
    await session.stop();
    expect(calls).toContain('deleteSandbox s1');
    beat.resolve();
    await flush();
    expect(session.state).toMatchObject({ phase: 'idle', connection: null, notice: null });
    expect(jest.getTimerCount()).toBe(0);
  });

  test('closing the canvas leaves the sandbox running and no timers behind', async () => {
    const { session, count, states } = await ready();
    session.dispose();
    const seen = states.length;
    expect(jest.getTimerCount()).toBe(0);
    await advance(120_000);
    expect(count('heartbeatSandbox')).toBe(0);
    expect(count('deleteSandbox')).toBe(0);
    expect(states.length).toBe(seen);
  });

  test('a response that arrives after the artifact changed is dropped', async () => {
    const create = deferred<Sandbox>();
    const { session, states } = setup({ createSandbox: () => create.promise });
    await session.init();
    const starting = session.start();
    session.dispose();
    const seen = states.length;
    create.resolve(sandbox());
    await starting;
    expect(states.length).toBe(seen);
    expect(jest.getTimerCount()).toBe(0);
  });
});
