import { afterEach, describe, expect, test } from 'bun:test';
import {
  createErrorReporter,
  installErrorReporter,
  isIgnoredRuntimeError,
  isVisualProblem,
  redact,
  reportToast,
  type ReporterDeps
} from '../src/lib/errorReporter';
import type { DevErrorReport, DevErrorReportResponse, DevScreenshotRect } from '../src/lib/types';

const started: DevErrorReportResponse = { outcome: 'started', signature: 'sig', occurrences: 1, task_id: 't1' };

function harness(over: Partial<ReporterDeps> = {}, { enabled = true } = {}) {
  let now = 1_000_000;
  let timers: { at: number; fn: () => void }[] = [];
  const sent: DevErrorReport[] = [];
  const captures: (DevScreenshotRect | undefined)[] = [];
  const notices: string[] = [];
  const warnings: string[] = [];
  const reporter = createErrorReporter({
    now: () => now,
    schedule: (fn, ms) => timers.push({ at: now + ms, fn }),
    send: async (report) => {
      sent.push(report);
      return started;
    },
    capture: async (rect) => {
      captures.push(rect);
      return 'png';
    },
    backendLog: async () => ['GET /api/x?token=abc'],
    view: () => 'orchestrator',
    ambient: () => ({}),
    notify: (notice) => notices.push(notice),
    warn: (message) => warnings.push(message),
    ...over
  });
  if (enabled) reporter.enable();

  async function advance(ms: number) {
    now += ms;
    const due = timers.filter((t) => t.at <= now);
    timers = timers.filter((t) => t.at > now);
    for (const timer of due) timer.fn();
    await new Promise((resolve) => setTimeout(resolve, 0));
  }

  const call = (status: number | null, path: string, message: string | null = null, method = 'GET') =>
    reporter.recordApiCall({ method, path, status, durationMs: 5, message });

  return { reporter, sent, captures, notices, warnings, advance, call };
}

describe('folding', () => {
  test('one 500 shown as a toast and a banner is one report', async () => {
    const h = harness();
    h.call(500, '/api/chats?limit=5', 'database is locked');
    h.reporter.report({ source: 'toast', message: 'database is locked' });
    h.reporter.report({ source: 'alert', message: "Couldn't load chats" });
    await h.advance(1000);
    expect(h.sent).toHaveLength(1);
    expect(h.sent[0]).toMatchObject({
      source: 'api',
      message: 'database is locked',
      url: '/api/chats',
      status: 500,
      view: 'orchestrator',
      displayed_as: ['database is locked', "Couldn't load chats"]
    });
    expect(h.sent[0].backend_log).toEqual(['GET /api/x']);
  });

  test('toasts and alerts with the same text merge, and repeats are dropped for 30s', async () => {
    const h = harness();
    h.reporter.report({ source: 'toast', message: 'Failed to save artifact' });
    h.reporter.report({ source: 'alert', message: 'Failed to save artifact' });
    await h.advance(1000);
    expect(h.sent).toHaveLength(1);

    await h.advance(6000);
    h.reporter.report({ source: 'toast', message: 'Thread: Failed to save artifact' });
    await h.advance(1000);
    expect(h.sent).toHaveLength(1);

    await h.advance(30_000);
    h.reporter.report({ source: 'toast', message: 'Failed to save artifact' });
    await h.advance(1000);
    expect(h.sent).toHaveLength(2);
  });
});

describe('expected failures', () => {
  test('a plain 4xx, a Linear outage and a dropped connection never report', async () => {
    const h = harness();
    h.call(404, '/api/chats/c1', 'chat was not found');
    h.call(502, '/api/integrations/linear/issues', 'Linear is unavailable');
    h.call(null, '/api/projects', 'socket hang up');
    h.reporter.report({ source: 'toast', message: 'chat was not found' });
    h.reporter.report({ source: 'alert', message: "Couldn't load: Linear is unavailable" });
    h.reporter.report({ source: 'toast', message: 'socket hang up' });
    h.reporter.report({ source: 'toast', message: 'TypeError: Failed to fetch' });
    await h.advance(1000);
    expect(h.sent).toEqual([]);
  });

  test('a 4xx loading an artifact does report', async () => {
    const h = harness();
    h.call(404, '/api/orchestrator/artifacts/oart_1/content', 'artifact file missing');
    h.call(400, '/api/orchestrator/tasks/otask_1/file?path=a', 'outside the worktree');
    h.call(404, '/api/orchestrator/artifacts/oart_2/content', 'not saved', 'POST');
    await h.advance(1000);
    expect(h.sent.map((r) => [r.artifact_id, r.task_id])).toEqual([
      ['oart_1', null],
      [null, 'otask_1']
    ]);
  });
});

describe('promise rejections', () => {
  test('a rejected network drop is ignored', async () => {
    const h = harness();
    h.reporter.report({ source: 'promise', message: 'Failed to fetch' });
    await h.advance(1000);
    expect(h.sent).toEqual([]);
  });

  test('a rejected expected 4xx is ignored', async () => {
    const h = harness();
    h.call(409, '/api/orchestrator/tasks/t1/merge', 'merge is blocked', 'POST');
    h.reporter.report({ source: 'promise', message: 'merge is blocked' });
    await h.advance(1000);
    expect(h.sent).toEqual([]);
  });

  test('a rejection surfacing after its 500 was sent does not report again', async () => {
    const h = harness();
    h.call(500, '/api/chats', 'database is locked');
    await h.advance(1000);
    await h.advance(6000);
    h.reporter.report({ source: 'promise', message: 'database is locked' });
    await h.advance(1000);
    expect(h.sent).toHaveLength(1);
  });

  test('a 500 and its rejection in one window fold into one report', async () => {
    const h = harness();
    h.call(500, '/api/chats', 'database is locked');
    h.reporter.report({ source: 'promise', message: 'database is locked', stack: 'at load' });
    await h.advance(1000);
    expect(h.sent).toHaveLength(1);
    expect(h.sent[0]).toMatchObject({ source: 'promise', stack: 'at load', url: '/api/chats', status: 500 });
  });
});

describe('noise control', () => {
  test('drops everything while the backend reloads and just after', async () => {
    const h = harness();
    h.reporter.setBackendState('reloading');
    h.reporter.report({ source: 'js', message: 'during reload' });
    h.reporter.setBackendState('clean');
    await h.advance(2000);
    h.reporter.report({ source: 'js', message: 'just after reload' });
    await h.advance(1500);
    h.reporter.report({ source: 'js', message: 'later' });
    await h.advance(1000);
    expect(h.sent.map((r) => r.message)).toEqual(['later']);
  });

  test('drops everything for 5s after a hot update', async () => {
    const h = harness();
    h.reporter.noteHotUpdate();
    await h.advance(4000);
    h.reporter.report({ source: 'js', message: 'during update' });
    await h.advance(2000);
    h.reporter.report({ source: 'js', message: 'after update' });
    await h.advance(1000);
    expect(h.sent.map((r) => r.message)).toEqual(['after update']);
  });

  test('sends the same error at most once every 5s', async () => {
    const h = harness();
    h.reporter.report({ source: 'js', message: 'boom' });
    await h.advance(1000);
    h.reporter.report({ source: 'js', message: 'boom' });
    await h.advance(1000);
    expect(h.sent).toHaveLength(1);
    await h.advance(4000);
    h.reporter.report({ source: 'js', message: 'boom' });
    await h.advance(1000);
    expect(h.sent).toHaveLength(2);
  });

  test('ignores aborts, ResizeObserver loops and cross-origin script errors', () => {
    expect(isIgnoredRuntimeError('AbortError', 'stopped')).toBe(true);
    expect(isIgnoredRuntimeError('Error', 'ResizeObserver loop limit exceeded')).toBe(true);
    expect(isIgnoredRuntimeError('', 'Script error.')).toBe(true);
    expect(isIgnoredRuntimeError('TypeError', 'x is not a function')).toBe(false);
  });
});

describe('screenshots', () => {
  test('only visual problems qualify', () => {
    const file = 'src/lib/components/FileContentView.svelte';
    expect(isVisualProblem({ source: 'mermaid', message: 'x' })).toBe(true);
    expect(isVisualProblem({ source: 'media', message: 'x' })).toBe(true);
    expect(isVisualProblem({ source: 'alert', component: file, message: 'x' })).toBe(true);
    expect(isVisualProblem({ source: 'js', message: 'Unexpected token < in JSON' })).toBe(true);
    expect(isVisualProblem({ source: 'alert', message: 'Malformed table' })).toBe(true);
    expect(isVisualProblem({ source: 'js', message: 'x is not a function' })).toBe(false);
    expect(isVisualProblem({ source: 'api', component: file, message: 'failed to parse' })).toBe(false);
    expect(isVisualProblem({ source: 'toast', message: 'failed to render' })).toBe(false);
  });

  test('captures at detection time, and only for visual problems', async () => {
    const h = harness();
    const rect = { x: 1, y: 2, width: 3, height: 4 };
    h.reporter.report({ source: 'mermaid', message: 'Parse error on line 2', rect });
    h.reporter.report({ source: 'js', message: 'x is not a function' });
    expect(h.captures).toEqual([rect]);
    await h.advance(1000);
    expect(h.sent.map((r) => r.screenshot_png_base64)).toEqual(['png', null]);
  });
});

describe('payload', () => {
  test('redacts tokens and query strings', () => {
    expect(redact('GET http://127.0.0.1:47821/api/ws?token=abc failed')).toBe(
      'GET http://127.0.0.1:47821/api/ws failed'
    );
    expect(redact('at load (http://localhost:4000/src/a.ts?t=171:12:5)')).toBe(
      'at load (http://localhost:4000/src/a.ts:12:5)'
    );
    expect(redact('token=abc&pt=def Authorization: Bearer ghi.jkl')).toBe(
      'token=[redacted]&pt=[redacted] Authorization: Bearer [redacted]'
    );
  });

  test('carries the last 20 API calls and 30 console lines, never the report route', async () => {
    const h = harness();
    for (let i = 0; i < 25; i++) h.call(200, `/api/chats/${i}?token=abc`);
    h.call(500, '/api/dev/error-reports', 'rejected', 'POST');
    for (let i = 0; i < 35; i++) h.reporter.recordConsole('warn', `line ${i} Bearer secret`);
    h.reporter.report({ source: 'js', message: 'boom' });
    await h.advance(1000);
    expect(h.sent).toHaveLength(1);
    expect(h.sent[0].api_calls).toHaveLength(20);
    expect(h.sent[0].api_calls.at(-1)?.path).toBe('/api/chats/24');
    expect(h.sent[0].console).toHaveLength(30);
    expect(h.sent[0].console[0].message).toBe('line 5 Bearer [redacted]');
  });
});

describe('outcomes', () => {
  test('says once per signature that two fixes did not work', async () => {
    const h = harness({ send: async () => ({ ...started, outcome: 'gave_up' }) });
    h.reporter.report({ source: 'js', message: 'one' });
    h.reporter.report({ source: 'js', message: 'two' });
    await h.advance(1000);
    expect(h.notices).toEqual(['gave_up']);
  });

  test('says once that the checkout is not a project', async () => {
    let n = 0;
    const h = harness({ send: async () => ({ ...started, outcome: 'no_project', signature: `s${n++}` }) });
    h.reporter.report({ source: 'js', message: 'one' });
    h.reporter.report({ source: 'js', message: 'two' });
    await h.advance(1000);
    expect(h.notices).toEqual(['no_project']);
  });

  test('warns once when reports cannot be sent', async () => {
    const h = harness({
      send: async () => {
        throw new Error('offline');
      }
    });
    h.reporter.report({ source: 'js', message: 'one' });
    h.reporter.report({ source: 'js', message: 'two' });
    await h.advance(1000);
    expect(h.warnings).toHaveLength(1);
  });
});

describe('dev mode gate', () => {
  const globals = globalThis as any;
  const saved = { window: globals.window, document: globals.document, MutationObserver: globals.MutationObserver };
  afterEach(() => Object.assign(globals, saved));

  test('holds reports until dev mode is confirmed, and drops them once disabled', async () => {
    const h = harness({}, { enabled: false });
    h.reporter.report({ source: 'js', message: 'boot error' });
    await h.advance(1000);
    expect(h.sent).toEqual([]);
    h.reporter.enable();
    await h.advance(0);
    expect(h.sent.map((r) => r.message)).toEqual(['boot error']);

    h.reporter.disable();
    h.reporter.report({ source: 'js', message: 'too late' });
    await h.advance(1000);
    expect(h.sent).toHaveLength(1);
  });

  test('attaches nothing without the desktop bridge', () => {
    let listeners = 0;
    globals.window = { addEventListener: () => listeners++ };
    installErrorReporter();
    reportToast('boom');
    expect(listeners).toBe(0);
  });

  test('tears everything down when dev mode is off', async () => {
    const listeners = new Set<unknown>();
    let observing = false;
    let subscribed = false;
    globals.window = {
      addEventListener: (_: string, fn: unknown) => listeners.add(fn),
      removeEventListener: (_: string, fn: unknown) => listeners.delete(fn),
      rogerDesktop: {
        getDevBackendStatus: async () => ({ enabled: false, state: 'clean' }),
        onDevBackendStatus: () => {
          subscribed = true;
          return () => (subscribed = false);
        }
      }
    };
    globals.document = { documentElement: {} };
    globals.MutationObserver = class {
      observe() {
        observing = true;
      }
      disconnect() {
        observing = false;
      }
    };
    const { error, warn } = console;

    installErrorReporter();
    expect(listeners.size).toBe(2);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(listeners.size).toBe(0);
    expect([observing, subscribed]).toEqual([false, false]);
    expect(console.error).toBe(error);
    expect(console.warn).toBe(warn);
  });
});
