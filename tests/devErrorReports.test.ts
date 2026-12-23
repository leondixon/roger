import { describe, expect, test } from 'bun:test';
import { EventEmitter } from 'node:events';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const {
  redactSecrets,
  createLineRing,
  createLineSplitter,
  captureProcessOutput,
  extractRustPanic,
  clampCaptureRect,
  buildBackendCrashReport,
  buildWindowCrashReport,
  postErrorReport,
  createCrashReportQueue
} = require('../electron/devErrorReports.cjs');

function collect() {
  const lines: string[] = [];
  return { lines, splitter: createLineSplitter((line: string) => lines.push(line)) };
}

function fakeProc() {
  return { stdout: new EventEmitter(), stderr: new EventEmitter() };
}

describe('backend log ring', () => {
  test('joins lines split across chunks, including inside a multibyte character', () => {
    const { lines, splitter } = collect();
    const bytes = Buffer.from('héllo wor');
    splitter.write(bytes.subarray(0, 2));
    splitter.write(bytes.subarray(2));
    splitter.write('ld\r\nsecond\nthi');
    expect(lines).toEqual(['héllo world', 'second']);
    splitter.end();
    expect(lines).toEqual(['héllo world', 'second', 'thi']);
  });

  test('bounds a line that never ends', () => {
    const { lines, splitter } = collect();
    for (let i = 0; i < 100; i++) splitter.write('x'.repeat(1000));
    splitter.write('\nnext\n');
    expect(lines[0].length).toBeLessThanOrEqual(8000);
    expect(lines[1]).toBe('next');
  });

  test('keeps the last 100 lines, without ANSI codes, capped in length', () => {
    const ring = createLineRing();
    for (let i = 0; i < 150; i++) ring.push(`line ${i}`);
    expect(ring.lines()).toHaveLength(100);
    expect(ring.lines()[0]).toBe('line 50');

    ring.push('\x1b[2m2026\x1b[0m \x1b[31mERROR\x1b[0m boom');
    expect(ring.lines().at(-1)).toBe('2026 ERROR boom');

    ring.push('y'.repeat(5000));
    expect(ring.lines().at(-1)).toHaveLength(2000);
  });

  test('redacts a secret before truncating the line', () => {
    const ring = createLineRing({ secrets: ['s3cretvalue'] });
    ring.push(`${'a'.repeat(1995)}s3cretvalue`);
    expect(ring.lines()[0]).not.toContain('s3cr');
  });
});

describe('crash log attribution', () => {
  const crash = (snapshot: { backendLog: string[]; processLines: string[] }) =>
    buildBackendCrashReport({ code: 1, signal: null, ...snapshot });

  test('ignores a panic from an earlier process but keeps it in the log', () => {
    const ring = createLineRing();
    const first = fakeProc();
    captureProcessOutput(first, ring);
    first.stderr.emit('data', "thread 'main' panicked at src/old.rs:1:1:\nold boom\n");

    const second = fakeProc();
    const snapshot = captureProcessOutput(second, ring);
    second.stderr.emit('data', 'exiting\n');

    const report = crash(snapshot());
    expect(report.stack).toBeNull();
    expect(report.message).not.toContain('panicked');
    expect(report.backend_log).toContain('old boom');
    expect(report.backend_log).toContain('exiting');
  });

  test('ignores output logged by the restarted process after the snapshot', () => {
    const ring = createLineRing();
    const crashed = fakeProc();
    const snapshot = captureProcessOutput(crashed, ring);
    crashed.stderr.emit('data', "thread 'main' panicked at src/real.rs:2:2:\nreal boom");
    crashed.stderr.emit('end');
    snapshot();

    const restarted = fakeProc();
    captureProcessOutput(restarted, ring);
    restarted.stderr.emit('data', "thread 'main' panicked at src/new.rs:3:3:\nnew boom\n");

    const report = crash(snapshot());
    expect(report.stack).toBe('src/real.rs:2:2');
    expect(report.message).toEndWith('panicked at src/real.rs:2:2: real boom');
    expect(report.backend_log).toEqual(["thread 'main' panicked at src/real.rs:2:2:", 'real boom']);
  });

  test('ignores a panic logged long before the exit', () => {
    const proc = fakeProc();
    const snapshot = captureProcessOutput(proc, createLineRing());
    proc.stderr.emit('data', "thread 'w' panicked at src/task.rs:4:4:\ntask boom\n");
    for (let i = 0; i < 25; i++) proc.stdout.emit('data', `served ${i}\n`);
    expect(crash(snapshot()).stack).toBeNull();
  });
});

describe('rust panic extraction', () => {
  test('reads the two-line format', () => {
    expect(
      extractRustPanic([
        'starting',
        "thread 'tokio-runtime-worker' (4242) panicked at src/http/routes.rs:10:5:",
        'index out of bounds',
        'note: run with `RUST_BACKTRACE=1`'
      ])
    ).toEqual({
      text: 'panicked at src/http/routes.rs:10:5: index out of bounds',
      location: 'src/http/routes.rs:10:5'
    });
  });

  test('reads the old one-line format', () => {
    expect(extractRustPanic(["thread 'main' panicked at 'boom, really', src/main.rs:2:9"])).toEqual({
      text: "panicked at 'boom, really', src/main.rs:2:9",
      location: 'src/main.rs:2:9'
    });
  });

  test('takes the latest panic and returns null without one', () => {
    expect(
      extractRustPanic([
        "thread 'a' panicked at src/a.rs:1:1:",
        'first',
        "thread 'b' panicked at src/b.rs:2:2:",
        'second'
      ]).location
    ).toBe('src/b.rs:2:2');
    expect(extractRustPanic(['all good'])).toBeNull();
  });
});

describe('capture rect clamping', () => {
  const size = { width: 800, height: 600 };

  test('rounds and clamps to the content bounds', () => {
    expect(clampCaptureRect({ x: -10.4, y: 20.6, width: 900, height: 100.2 }, size)).toEqual({
      x: 0,
      y: 21,
      width: 800,
      height: 100
    });
  });

  test('converts CSS px using the zoom factor', () => {
    expect(clampCaptureRect({ x: 10, y: 10, width: 100, height: 50 }, size, 2)).toEqual({
      x: 20,
      y: 20,
      width: 200,
      height: 100
    });
  });

  test('rejects invalid or off-screen rects', () => {
    for (const rect of [
      null,
      'full',
      {},
      { x: 0, y: 0, width: Number.NaN, height: 10 },
      { x: 0, y: 0, width: Number.POSITIVE_INFINITY, height: 10 },
      { x: '0', y: 0, width: 10, height: 10 },
      { x: 0, y: 0, width: 0, height: 10 },
      { x: 0, y: 0, width: -5, height: 10 },
      { x: 900, y: 0, width: 10, height: 10 }
    ]) {
      expect(clampCaptureRect(rect, size)).toBeNull();
    }
  });
});

describe('redaction', () => {
  test('removes tokens, bearer values, the auth token and URL query strings', () => {
    const out = redactSecrets(
      'token=abc123 ?auth_token=zzz&pt=p9&x=1 Authorization: Bearer ey.J-_x raw=deadbeef http://127.0.0.1:47821/api/x?secret=1 script=ok',
      ['deadbeef']
    );
    for (const secret of ['abc123', 'zzz', 'p9', 'ey.J', 'deadbeef', 'secret=1']) {
      expect(out).not.toContain(secret);
    }
    expect(out).toContain('http://127.0.0.1:47821/api/x');
    expect(out).toContain('script=ok');
  });
});

describe('crash report payloads', () => {
  const fullShape = [
    'api_calls',
    'artifact_id',
    'artifact_kind',
    'artifact_path',
    'backend_log',
    'backend_stale',
    'component',
    'console',
    'displayed_as',
    'message',
    'screenshot_png_base64',
    'source',
    'stack',
    'status',
    'task_id',
    'url',
    'view'
  ];

  test('backend_crash carries the exit status, panic and redacted log', () => {
    const lines = ['token=abc', "thread 'main' panicked at src/main.rs:441:17:", 'bad bind hunter2'];
    const report = buildBackendCrashReport({
      code: 101,
      signal: null,
      backendLog: lines,
      processLines: lines,
      backendStale: true,
      secrets: ['hunter2']
    });
    expect(Object.keys(report).sort()).toEqual(fullShape);
    expect(report.source).toBe('backend_crash');
    expect(report.message).toBe(
      'Backend exited unexpectedly (code=101, signal=null): panicked at src/main.rs:441:17: bad bind [redacted]'
    );
    expect(report.stack).toBe('src/main.rs:441:17');
    expect(report.backend_log).toEqual([
      'token=[redacted]',
      "thread 'main' panicked at src/main.rs:441:17:",
      'bad bind [redacted]'
    ]);
    expect(report.backend_stale).toBe(true);
    expect(report.screenshot_png_base64).toBeNull();
  });

  test('backend_crash without a panic and window_crash', () => {
    const killed = buildBackendCrashReport({
      code: null,
      signal: 'SIGSEGV',
      backendLog: [],
      processLines: []
    });
    expect(killed.message).toBe('Backend exited unexpectedly (code=null, signal=SIGSEGV)');
    expect(killed.stack).toBeNull();

    const window = buildWindowCrashReport({ reason: 'oom', exitCode: 9, backendLog: ['ok'] });
    expect(Object.keys(window).sort()).toEqual(fullShape);
    expect(window.source).toBe('window_crash');
    expect(window.message).toBe('Window renderer process gone (reason=oom, exitCode=9)');
    expect(window.backend_stale).toBe(false);
  });
});

describe('crash report delivery', () => {
  test('holds reports while the backend is down and builds them on send', () => {
    const sent: string[] = [];
    const queue = createCrashReportQueue((report: string) => sent.push(report));
    let message = 'early';
    queue.backendDown();
    queue.report(() => message);
    expect(sent).toEqual([]);
    expect(queue.heldCount()).toBe(1);
    message = 'late';
    queue.backendUp();
    expect(sent).toEqual(['late']);
    queue.report(() => 'now');
    expect(sent).toEqual(['late', 'now']);
  });

  test('posts once with the bearer token and only warns on failure', async () => {
    const seen: Array<{ auth?: string; path?: string; body: string }> = [];
    const server = createServer((req, res) => {
      let body = '';
      req.on('data', (chunk) => (body += chunk));
      req.on('end', () => {
        seen.push({ auth: req.headers.authorization, path: req.url, body });
        res.statusCode = seen.length === 1 ? 200 : 500;
        res.end('{}');
      });
    });
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', () => resolve()));
    const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/api/dev/error-reports`;
    const warnings: string[] = [];
    const options = { url, authToken: 'tok', warn: (line: string) => warnings.push(line) };

    expect(await postErrorReport({ source: 'window_crash', message: 'é' }, options)).toBe(true);
    expect(await postErrorReport({ source: 'window_crash', message: 'x' }, options)).toBe(false);
    server.close();

    expect(seen).toHaveLength(2);
    expect(seen[0].auth).toBe('Bearer tok');
    expect(seen[0].path).toBe('/api/dev/error-reports');
    expect(JSON.parse(seen[0].body).message).toBe('é');
    expect(warnings).toHaveLength(1);
  });
});
