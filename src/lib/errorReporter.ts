import { getApiBase, observeApiCalls, sendDevErrorReport, type ApiCall } from './api';
import type {
  DevBackendState,
  DevErrorApiCall,
  DevErrorConsoleLine,
  DevErrorReport,
  DevErrorReportResponse,
  DevErrorSource,
  DevScreenshotRect
} from './types';

const SETTLE_MS = 1000;
const MEMORY_MS = 30_000;
const THROTTLE_MS = 5000;
const RELOAD_GRACE_MS = 3000;
const HOT_UPDATE_GRACE_MS = 5000;
const ALERT_BATCH_MS = 200;
const PAINT_FALLBACK_MS = 250;
const API_CALL_RING = 20;
const CONSOLE_RING = 30;
const QUEUE_MAX = 50;
const MESSAGE_MAX = 2000;
const STACK_MAX = 6000;
const CONSOLE_LINE_MAX = 1000;
// Shorter texts ("Error", "Failed") must match exactly, or they would swallow unrelated messages.
const CONTAINMENT_MIN = 8;

const NETWORK_DROP = /failed to fetch|networkerror|\bload failed\b|\baborted\b|aborterror/i;
const CONTENT_RENDERER = /(FileContentView|Markdown\w*|Mermaid\w*|\w*Artifact\w*|Design\w*|\w*Document\w*)\.svelte$/;
const CONTENT_MESSAGE = /\bpars(e|ed|er|ing)\b|render|syntax|malformed|unexpected token|invalid json/i;

export interface ErrorContext {
  taskId?: string | null;
  artifactId?: string | null;
  artifactKind?: string | null;
  artifactPath?: string | null;
  rect?: DevScreenshotRect;
}

export interface ErrorSignal extends ErrorContext {
  source: DevErrorSource;
  message: string;
  stack?: string | null;
  component?: string | null;
  url?: string | null;
  status?: number | null;
}

export type ReporterNotice = 'gave_up' | 'no_project';

export interface ReporterDeps {
  now: () => number;
  schedule: (fn: () => void, ms: number) => void;
  send: (report: DevErrorReport) => Promise<DevErrorReportResponse>;
  capture: (rect?: DevScreenshotRect) => Promise<string | null>;
  backendLog: () => Promise<string[]>;
  view: () => string | null;
  /** Context for signals that carry none, such as API failures and toasts. */
  ambient: () => ErrorContext;
  notify: (notice: ReporterNotice, taskId: string | null) => void;
  warn: (message: string, err: unknown) => void;
}

interface PendingError {
  source: DevErrorSource;
  message: string;
  stack: string | null;
  component: string | null;
  view: string | null;
  url: string | null;
  status: number | null;
  taskId: string | null;
  artifactId: string | null;
  artifactKind: string | null;
  artifactPath: string | null;
  displayedAs: string[];
  screenshot: Promise<string | null> | null;
}

export function redact(text: string): string {
  return (
    text
      // Keeps the `:line:column` that follows a query string in stack frames.
      .replace(
        /((?:(?:https?|wss?|file):\/\/|\/api\/)[^\s?"'<>()]*)\?[^\s"'<>()]*?(?=(?::\d+){1,2}(?:[\s)]|$)|[\s"'<>()]|$)/g,
        '$1'
      )
      .replace(/\b(token|pt)=[^&\s"'<>()]+/g, '$1=[redacted]')
      .replace(/\bBearer\s+[^\s"',}]+/g, 'Bearer [redacted]')
  );
}

export function isVisualProblem(error: {
  source: DevErrorSource;
  component?: string | null;
  message: string;
}): boolean {
  if (error.source === 'mermaid' || error.source === 'media') return true;
  if (error.source !== 'alert' && error.source !== 'js') return false;
  return CONTENT_RENDERER.test(error.component ?? '') || CONTENT_MESSAGE.test(error.message);
}

export function isIgnoredRuntimeError(name: string, message: string): boolean {
  return name === 'AbortError' || /ResizeObserver loop/.test(message) || /^Script error\.?$/.test(message);
}

export function classifyApiFailure(method: string, path: string, status: number | null): 'report' | 'expected' {
  if (status === null || /^\/api\/integrations\/(linear|slack)(\/|$)/.test(path)) return 'expected';
  // 502 here means Slack itself failed, and the panel polls it in the background.
  if (status === 502 && path.startsWith('/api/orchestrator/slack-threads')) return 'expected';
  if (status >= 500) return 'report';
  const artifactLoad =
    method === 'GET' && /^\/api\/orchestrator\/(artifacts\/[^/]+\/|tasks\/[^/]+\/(file|image)(\/|$))/.test(path);
  return artifactLoad ? 'report' : 'expected';
}

export function idsFromUrl(url: string): { taskId: string | null; artifactId: string | null } {
  return {
    taskId: url.match(/\/api\/orchestrator\/tasks\/([^/?#]+)/)?.[1] ?? null,
    artifactId: url.match(/\/api\/orchestrator\/artifacts\/([^/?#]+)/)?.[1] ?? null
  };
}

function normalize(text: string): string {
  return text.replace(/\s+/g, ' ').trim();
}

function covers(text: string, part: string): boolean {
  return text === part || (part.length >= CONTAINMENT_MIN && text.includes(part));
}

function sameText(a: string, b: string): boolean {
  const left = normalize(a);
  const right = normalize(b);
  return covers(left, right) || covers(right, left);
}

function isDisplayed(source: DevErrorSource): boolean {
  return source === 'toast' || source === 'alert';
}

/** A rejection is often just an un-awaited request, so expected failures apply to it too. */
function isSuppressible(source: DevErrorSource): boolean {
  return isDisplayed(source) || source === 'promise';
}

function mergeInto(target: PendingError, other: PendingError) {
  target.stack ??= other.stack;
  target.component ??= other.component;
  target.url ??= other.url;
  target.status ??= other.status;
  target.taskId ??= other.taskId;
  target.artifactId ??= other.artifactId;
  target.artifactKind ??= other.artifactKind;
  target.artifactPath ??= other.artifactPath;
  target.screenshot ??= other.screenshot;
}

function addDisplayed(target: PendingError, text: string) {
  if (!target.displayedAs.includes(text)) target.displayedAs.push(text);
}

/** One failure usually surfaces several ways (500, then toast, then banner); collapse them. */
function foldErrors(errors: PendingError[]): PendingError[] {
  const causes: PendingError[] = [];
  // API last, so an unhandled ApiError keeps its stack and source.
  const byPriority = errors
    .filter((e) => !isDisplayed(e.source))
    .sort((a, b) => Number(a.source === 'api') - Number(b.source === 'api'));
  for (const error of byPriority) {
    const same = causes.find((c) => c.message === error.message);
    if (same) mergeInto(same, error);
    else causes.push(error);
  }

  const hasCause = causes.length > 0;
  for (const shown of errors.filter((e) => isDisplayed(e.source))) {
    const target = hasCause
      ? (causes.find((c) => sameText(c.message, shown.message)) ?? causes[0])
      : causes.find((c) => sameText(c.message, shown.message));
    if (!target) {
      causes.push(shown);
      continue;
    }
    mergeInto(target, shown);
    if (hasCause || shown.message !== target.message) addDisplayed(target, shown.message);
  }
  return causes;
}

export interface ErrorReporter {
  report: (signal: ErrorSignal) => void;
  recordApiCall: (call: ApiCall) => void;
  recordConsole: (level: 'error' | 'warn', message: string) => void;
  setBackendState: (state: DevBackendState) => void;
  noteHotUpdate: () => void;
  enable: () => void;
  disable: () => void;
}

export function createErrorReporter(deps: ReporterDeps): ErrorReporter {
  let phase: 'pending' | 'enabled' | 'disabled' = 'pending';
  let backendState: DevBackendState | null = null;
  let quietUntil = 0;
  let settling = false;
  let warned = false;
  let noProjectShown = false;
  let queue: PendingError[] = [];
  const expected = new Map<string, number>();
  const sent = new Map<string, number>();
  const lastSeen = new Map<string, number>();
  const gaveUp = new Set<string>();
  const apiCalls: DevErrorApiCall[] = [];
  const consoleLines: DevErrorConsoleLine[] = [];

  const clean = (text: string, max: number) => redact(text).slice(0, max).trim();

  function live(memory: Map<string, number>): string[] {
    const now = deps.now();
    for (const [text, expiry] of memory) if (expiry <= now) memory.delete(text);
    return [...memory.keys()];
  }

  function remember(memory: Map<string, number>, text: string) {
    memory.set(normalize(text), deps.now() + MEMORY_MS);
  }

  function isSuppressedText(message: string): boolean {
    const text = normalize(message);
    return (
      NETWORK_DROP.test(text) ||
      live(expected).some((e) => covers(text, e)) ||
      live(sent).some((s) => sameText(text, s))
    );
  }

  function isQuiet(): boolean {
    return backendState === 'reloading' || deps.now() < quietUntil;
  }

  function throttled(key: string): boolean {
    const now = deps.now();
    const previous = lastSeen.get(key);
    if (previous !== undefined && now - previous < THROTTLE_MS) return true;
    lastSeen.set(key, now);
    return false;
  }

  function report(signal: ErrorSignal) {
    if (phase === 'disabled' || isQuiet() || queue.length >= QUEUE_MAX) return;
    const message = clean(signal.message, MESSAGE_MAX);
    if (!message) return;
    if (isSuppressible(signal.source) && isSuppressedText(message)) return;
    if (throttled(`${signal.source}\0${message}`)) return;

    const stack = signal.stack ? clean(signal.stack, STACK_MAX) : null;
    const component = signal.component ?? stack?.match(/src\/[\w./-]+\.svelte/)?.[0] ?? null;
    const context = signal.taskId || signal.artifactId || signal.rect ? signal : deps.ambient();
    const rect = signal.rect ?? context.rect;

    queue.push({
      source: signal.source,
      message,
      stack,
      component,
      view: deps.view(),
      url: signal.url ? redact(signal.url.split('?')[0]) : null,
      status: signal.status ?? null,
      taskId: context.taskId ?? null,
      artifactId: context.artifactId ?? null,
      artifactKind: context.artifactKind ?? null,
      artifactPath: context.artifactPath ? redact(context.artifactPath) : null,
      displayedAs: [],
      // Captured now, before the settle window lets the screen move on.
      screenshot: isVisualProblem({ source: signal.source, component, message })
        ? deps.capture(rect).catch(() => null)
        : null
    });
    if (settling) return;
    settling = true;
    deps.schedule(() => {
      settling = false;
      flush();
    }, SETTLE_MS);
  }

  function flush() {
    if (phase !== 'enabled') return;
    const batch = queue.splice(0).filter((e) => !isSuppressible(e.source) || !isSuppressedText(e.message));
    for (const error of foldErrors(batch)) {
      for (const text of [error.message, ...error.displayedAs]) remember(sent, text);
      void deliver(error);
    }
  }

  async function deliver(error: PendingError) {
    const [screenshot, log] = await Promise.all([error.screenshot, deps.backendLog().catch(() => [])]);
    const payload: DevErrorReport = {
      source: error.source,
      message: error.message,
      stack: error.stack,
      component: error.component,
      view: error.view,
      url: error.url,
      status: error.status,
      task_id: error.taskId,
      artifact_id: error.artifactId,
      artifact_kind: error.artifactKind,
      artifact_path: error.artifactPath,
      displayed_as: error.displayedAs,
      api_calls: [...apiCalls],
      console: [...consoleLines],
      backend_log: log.slice(-100).map(redact),
      backend_stale: backendState === 'stale',
      screenshot_png_base64: screenshot
    };
    let response: DevErrorReportResponse;
    try {
      response = await deps.send(payload);
    } catch (err) {
      if (!warned) {
        warned = true;
        deps.warn('Auto-fix: could not send an error report', err);
      }
      return;
    }
    if (response.outcome === 'gave_up' && !gaveUp.has(response.signature)) {
      gaveUp.add(response.signature);
      deps.notify('gave_up', response.task_id);
    } else if (response.outcome === 'no_project' && !noProjectShown) {
      noProjectShown = true;
      deps.notify('no_project', null);
    }
  }

  return {
    report,

    recordApiCall(call: ApiCall) {
      const path = call.path.split('?')[0];
      if (phase === 'disabled' || path.startsWith('/api/dev/error-reports')) return;
      apiCalls.push({ method: call.method, path: redact(path), status: call.status, duration_ms: call.durationMs });
      if (apiCalls.length > API_CALL_RING) apiCalls.shift();
      if (call.status !== null && call.status < 400) return;
      const message = call.message ?? `${call.status} ${path}`;
      if (classifyApiFailure(call.method, path, call.status) === 'expected') {
        remember(expected, clean(message, MESSAGE_MAX));
        return;
      }
      const ids = idsFromUrl(path);
      report({ source: 'api', message, url: path, status: call.status, ...ids });
    },

    recordConsole(level: 'error' | 'warn', message: string) {
      consoleLines.push({ level, message: clean(message, CONSOLE_LINE_MAX) });
      if (consoleLines.length > CONSOLE_RING) consoleLines.shift();
    },

    setBackendState(state: DevBackendState) {
      if (backendState === 'reloading' && state !== 'reloading') {
        quietUntil = Math.max(quietUntil, deps.now() + RELOAD_GRACE_MS);
      }
      backendState = state;
    },

    noteHotUpdate() {
      quietUntil = Math.max(quietUntil, deps.now() + HOT_UPDATE_GRACE_MS);
    },

    enable() {
      if (phase !== 'pending') return;
      phase = 'enabled';
      if (!settling) flush();
    },

    disable() {
      phase = 'disabled';
      queue = [];
    }
  };
}

// --- DOM wiring ---------------------------------------------------------------

/** Registered by the app store, which this module cannot import without a cycle. */
export interface ReporterHost {
  view: () => string;
  notify: (message: string, taskId: string | null) => void;
}

const NOTICES: Record<ReporterNotice, string> = {
  gave_up: 'This error came back after two fixes',
  no_project: "Auto-fix is off: this checkout isn't a project in Roger"
};

let host: ReporterHost | null = null;
let active: ErrorReporter | null = null;

export function setErrorReporterHost(next: ReporterHost): void {
  host = next;
}

export function reportToast(message: string): void {
  active?.report({ source: 'toast', message });
}

export function reportMermaidError(el: Element | null | undefined, err: unknown): void {
  if (!active) return;
  active.report({
    source: 'mermaid',
    message: err instanceof Error ? err.message : String(err),
    stack: err instanceof Error ? (err.stack ?? null) : null,
    ...(el ? elementContext(el) : {})
  });
}

function isVisible(el: Element): boolean {
  return !el.closest('[hidden]') && el.getClientRects().length > 0;
}

function onlyVisible(selector: string): Element | null {
  const visible = Array.from(document.querySelectorAll(selector)).filter(isVisible);
  return visible.length === 1 ? visible[0] : null;
}

function rectOf(el: Element | null): DevScreenshotRect | undefined {
  if (!el) return undefined;
  const { x, y, width, height } = el.getBoundingClientRect();
  return width > 0 && height > 0 ? { x, y, width, height } : undefined;
}

function autofixContext(el: Element | null): ErrorContext {
  const find = (selector: string) => el?.closest(selector) ?? onlyVisible(selector);
  const task = find('[data-autofix-task]');
  const artifact = find('[data-autofix-artifact]');
  return {
    taskId: task?.getAttribute('data-autofix-task') ?? null,
    artifactId: artifact?.getAttribute('data-autofix-artifact') ?? null,
    artifactKind: artifact?.getAttribute('data-autofix-artifact-kind') ?? null,
    artifactPath: artifact?.getAttribute('data-autofix-artifact-path') ?? null,
    rect: rectOf(el ? (el.closest('[data-autofix-artifact]') ?? el) : artifact)
  };
}

function componentOf(el: Element): string | null {
  for (let node: Element | null = el; node; node = node.parentElement) {
    const file: string | undefined = (node as any).__svelte_meta?.loc?.file;
    if (file) return file.slice(Math.max(0, file.indexOf('src/')));
  }
  return null;
}

function elementContext(el: Element): ErrorContext & { component: string | null } {
  return { ...autofixContext(el), component: componentOf(el) };
}

function safeStringify(value: unknown): string {
  if (typeof value === 'string') return value;
  if (value instanceof Error) return value.stack || value.message;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return '[unserializable]';
  }
}

function handleErrorEvent(reporter: ErrorReporter, event: Event) {
  const target = event.target;
  if (target === window || !target) {
    const { error, message: eventMessage } = event as ErrorEvent;
    const message: string = error?.message || eventMessage || '';
    if (isIgnoredRuntimeError(error?.name ?? '', message)) return;
    reporter.report({ source: 'js', message, stack: error?.stack ?? null });
    return;
  }
  const el = target as HTMLImageElement | HTMLMediaElement | HTMLSourceElement;
  const tag = el.tagName === 'SOURCE' ? el.parentElement?.tagName : el.tagName;
  if (!['IMG', 'PICTURE', 'VIDEO', 'AUDIO'].includes(tag ?? '')) return;
  const src = (el as HTMLMediaElement).currentSrc || el.src;
  if (!src || !src.startsWith(`${getApiBase()}/`) || /favicon/i.test(src)) return;
  const path = src.slice(getApiBase().length).split('?')[0];
  const context = elementContext(el);
  const ids = idsFromUrl(path);
  reporter.report({
    source: 'media',
    message: `${tag === 'VIDEO' ? 'Video' : tag === 'AUDIO' ? 'Audio' : 'Image'} failed to load`,
    url: path,
    ...context,
    taskId: ids.taskId ?? context.taskId,
    artifactId: ids.artifactId ?? context.artifactId
  });
}

function watchAlerts(reporter: ErrorReporter): () => void {
  const seen = new WeakMap<Element, string>();
  const added = new Set<Node>();
  const touched = new Set<Node>();
  let timer: ReturnType<typeof setTimeout> | null = null;

  function process() {
    timer = null;
    const alerts = new Set<Element>();
    for (const node of added) {
      const el = node as Element;
      if (!el.isConnected) continue;
      if (el.matches('[role="alert"]')) alerts.add(el);
      for (const alert of el.querySelectorAll('[role="alert"]')) alerts.add(alert);
    }
    for (const node of touched) {
      const el = node.nodeType === 1 ? (node as Element) : node.parentElement;
      const alert = el?.closest('[role="alert"]');
      if (alert?.isConnected) alerts.add(alert);
    }
    added.clear();
    touched.clear();

    for (const alert of alerts) {
      if (alert.closest('[data-no-autofix], .toast-stack, [data-mermaid-error]') || !isVisible(alert)) continue;
      const message = normalize(alert.textContent ?? '');
      if (!message || seen.get(alert) === message) continue;
      seen.set(alert, message);
      reporter.report({ source: 'alert', message, ...elementContext(alert) });
    }
  }

  // Only collects nodes here: this runs on every streamed chat token.
  const observer = new MutationObserver((records) => {
    for (const record of records) {
      if (record.type === 'attributes') {
        added.add(record.target);
        continue;
      }
      touched.add(record.target);
      for (const node of record.addedNodes) if (node.nodeType === 1) added.add(node);
    }
    timer ??= setTimeout(process, ALERT_BATCH_MS);
  });
  observer.observe(document.documentElement, {
    subtree: true,
    childList: true,
    characterData: true,
    attributes: true,
    attributeFilter: ['hidden', 'role']
  });

  return () => {
    observer.disconnect();
    if (timer) clearTimeout(timer);
  };
}

/** Attaches straight away to catch boot errors, then detaches unless this is dev mode. */
export function installErrorReporter(): void {
  const bridge = typeof window === 'undefined' ? undefined : window.rogerDesktop;
  if (!bridge?.getDevBackendStatus || active) return;

  const reporter = createErrorReporter({
    now: () => Date.now(),
    schedule: (fn, ms) => void setTimeout(fn, ms),
    send: sendDevErrorReport,
    capture: (rect) => {
      const capture = bridge.captureDevScreenshot;
      if (!capture) return Promise.resolve(null);
      // Two frames so the broken state is on screen; the timeout covers hidden windows.
      return new Promise((resolve) => {
        let done = false;
        const run = () => {
          if (done) return;
          done = true;
          resolve(capture(rect));
        };
        requestAnimationFrame(() => requestAnimationFrame(run));
        setTimeout(run, PAINT_FALLBACK_MS);
      });
    },
    backendLog: async () => (await bridge.getDevBackendLog?.()) ?? [],
    view: () => host?.view() ?? null,
    ambient: () => autofixContext(null),
    notify: (notice, taskId) => host?.notify(NOTICES[notice], taskId),
    warn: (message, err) => console.warn(message, err)
  });

  const stops: (() => void)[] = [];

  const onError = (event: Event) => handleErrorEvent(reporter, event);
  const onRejection = (event: PromiseRejectionEvent) => {
    const reason = event.reason;
    const message: string = reason?.message ?? safeStringify(reason);
    if (isIgnoredRuntimeError(reason?.name ?? '', message)) return;
    reporter.report({ source: 'promise', message, stack: reason?.stack ?? null });
  };
  // Capture phase: failed images and videos do not bubble to window.
  window.addEventListener('error', onError, true);
  window.addEventListener('unhandledrejection', onRejection);
  stops.push(() => {
    window.removeEventListener('error', onError, true);
    window.removeEventListener('unhandledrejection', onRejection);
  });

  for (const level of ['error', 'warn'] as const) {
    const original = console[level];
    console[level] = (...args: unknown[]) => {
      reporter.recordConsole(level, args.map(safeStringify).join(' '));
      original.apply(console, args);
    };
    stops.push(() => {
      console[level] = original;
    });
  }

  stops.push(watchAlerts(reporter));

  observeApiCalls(reporter.recordApiCall);
  stops.push(() => observeApiCalls(null));

  const unsubscribe = bridge.onDevBackendStatus?.((status) => reporter.setBackendState(status.state));
  if (unsubscribe) stops.push(unsubscribe);

  (import.meta as any).hot?.on('vite:beforeUpdate', () => reporter.noteHotUpdate());

  active = reporter;
  const stop = () => {
    reporter.disable();
    for (const undo of stops) undo();
    active = null;
  };
  void bridge.getDevBackendStatus().then((status) => {
    if (!status.enabled) return stop();
    reporter.setBackendState(status.state);
    reporter.enable();
  }, stop);
}
