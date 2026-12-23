const http = require('http');
const { StringDecoder } = require('string_decoder');

const MAX_LOG_LINES = 100;
const MAX_LINE_CHARS = 2000;
// Panics in request tasks leave the backend running, so only one this close to the exit can have caused it.
const PANIC_SEARCH_LINES = 20;
// Looser than the line cap because ANSI codes and secrets are removed before the line is truncated.
const MAX_PARTIAL_CHARS = MAX_LINE_CHARS * 4;
const ANSI_PATTERN = /\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-_])/g;

function redactSecrets(text, secrets = []) {
  let out = String(text ?? '');
  for (const secret of secrets) {
    if (secret) out = out.split(secret).join('[redacted]');
  }
  return out
    .replace(/(https?:\/\/[^\s"'?]+)\?[^\s"']*/g, '$1')
    .replace(/\b([\w-]*token|pt)=[^&\s"',;)]+/gi, '$1=[redacted]')
    .replace(/\bBearer\s+[\w.~+/=-]+/gi, 'Bearer [redacted]');
}

function createLineRing({ secrets = [], maxLines = MAX_LOG_LINES } = {}) {
  const lines = [];
  return {
    push(line) {
      lines.push(redactSecrets(line.replace(ANSI_PATTERN, ''), secrets).slice(0, MAX_LINE_CHARS));
      if (lines.length > maxLines) lines.shift();
    },
    lines: () => [...lines]
  };
}

function createLineSplitter(onLine) {
  const decoder = new StringDecoder('utf8');
  let partial = '';
  return {
    write(chunk) {
      const text = typeof chunk === 'string' ? chunk : decoder.write(chunk);
      const parts = (partial + text).split('\n');
      partial = parts.pop().slice(0, MAX_PARTIAL_CHARS);
      for (const part of parts) onLine(part.replace(/\r$/, ''));
    },
    end() {
      const rest = partial + decoder.end();
      partial = '';
      if (rest) onLine(rest.replace(/\r$/, ''));
    }
  };
}

/**
 * Feeds a backend process's output into the shared ring. The returned function freezes, on first call,
 * the ring and this process's final lines, so a restarted backend cannot shift or pollute either.
 */
function captureProcessOutput(proc, sharedRing, secrets = []) {
  const ownRing = createLineRing({ secrets, maxLines: PANIC_SEARCH_LINES });
  for (const stream of [proc.stdout, proc.stderr]) {
    const splitter = createLineSplitter((line) => {
      sharedRing.push(line);
      ownRing.push(line);
    });
    stream.on('data', splitter.write);
    stream.on('end', splitter.end);
  }
  let snapshot = null;
  return () => (snapshot ??= { backendLog: sharedRing.lines(), processLines: ownRing.lines() });
}

function extractRustPanic(lines) {
  for (let i = lines.length - 1; i >= 0; i--) {
    const start = lines[i].indexOf('panicked at ');
    if (start === -1) continue;
    const line = lines[i].slice(start).trim();

    const oneLine = line.match(/^panicked at '.*', (.+:\d+:\d+)$/);
    if (oneLine) return { text: line, location: oneLine[1] };

    const twoLine = line.match(/^panicked at (.+:\d+:\d+):$/);
    const next = (lines[i + 1] || '').trim();
    const message = twoLine && !next.startsWith('note:') ? next : '';
    return { text: message ? `${line} ${message}` : line, location: twoLine ? twoLine[1] : null };
  }
  return null;
}

/** `rect` is in CSS px; the result is in window DIPs, which is what capturePage expects. */
function clampCaptureRect(rect, contentSize, zoomFactor = 1) {
  if (!rect || typeof rect !== 'object') return null;
  const { x, y, width, height } = rect;
  if (![x, y, width, height].every(Number.isFinite)) return null;
  const left = Math.max(0, Math.round(x * zoomFactor));
  const top = Math.max(0, Math.round(y * zoomFactor));
  const right = Math.min(contentSize.width, Math.round((x + width) * zoomFactor));
  const bottom = Math.min(contentSize.height, Math.round((y + height) * zoomFactor));
  if (right <= left || bottom <= top) return null;
  return { x: left, y: top, width: right - left, height: bottom - top };
}

function buildReport({ source, message, stack = null, view = null, backendLog, backendStale, secrets }) {
  const redact = (value) => redactSecrets(value, secrets);
  return {
    source,
    message: redact(message),
    stack: stack ? redact(stack) : null,
    component: null,
    view,
    url: null,
    status: null,
    task_id: null,
    artifact_id: null,
    artifact_kind: null,
    artifact_path: null,
    displayed_as: [],
    api_calls: [],
    console: [],
    backend_log: backendLog.map(redact),
    backend_stale: Boolean(backendStale),
    screenshot_png_base64: null
  };
}

function buildBackendCrashReport({ code, signal, backendLog, processLines, backendStale, secrets }) {
  const panic = extractRustPanic(processLines);
  const exit = `Backend exited unexpectedly (code=${code}, signal=${signal})`;
  return buildReport({
    source: 'backend_crash',
    message: panic ? `${exit}: ${panic.text}` : exit,
    stack: panic?.location,
    backendLog,
    backendStale,
    secrets
  });
}

function buildWindowCrashReport({ reason, exitCode, view, backendLog, backendStale, secrets }) {
  return buildReport({
    source: 'window_crash',
    message: `Window renderer process gone (reason=${reason}, exitCode=${exitCode})`,
    view,
    backendLog,
    backendStale,
    secrets
  });
}

function postErrorReport(report, { url, authToken, warn = console.warn, timeoutMs = 30000 }) {
  return new Promise((resolve) => {
    let settled = false;
    const finish = (problem) => {
      if (settled) return;
      settled = true;
      if (problem) warn(`[dev-errors] ${report.source} report not delivered: ${problem}`);
      resolve(!problem);
    };
    try {
      const body = Buffer.from(JSON.stringify(report));
      const req = http.request(
        url,
        {
          method: 'POST',
          headers: {
            Authorization: `Bearer ${authToken}`,
            'Content-Type': 'application/json',
            'Content-Length': body.length
          }
        },
        (res) => {
          res.resume();
          res.on('error', (err) => finish(err.message));
          res.on('end', () => finish(res.statusCode === 200 ? null : `HTTP ${res.statusCode}`));
        }
      );
      req.setTimeout(timeoutMs, () => {
        req.destroy();
        finish('timed out');
      });
      req.on('error', (err) => finish(err.message));
      req.end(body);
    } catch (err) {
      finish(err.message);
    }
  });
}

/** Reports are built on send, so output drained after the process 'exit' event is still included. */
function createCrashReportQueue(send) {
  const held = [];
  let down = false;
  const flush = () => {
    if (down) return;
    for (const build of held.splice(0)) send(build());
  };
  return {
    report(build) {
      held.push(build);
      flush();
    },
    backendDown() {
      down = true;
    },
    backendUp() {
      down = false;
      flush();
    },
    heldCount: () => held.length
  };
}

module.exports = {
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
};
