import type { ToolCallRecord } from './types';

export type ToolStepKind =
  | 'web_search'
  | 'web_fetch'
  | 'read'
  | 'edit'
  | 'execute'
  | 'search'
  | 'think'
  | 'other';

export interface WebResult {
  title: string;
  url: string;
  domain: string;
}

export interface ToolStep {
  tc: ToolCallRecord;
  kind: ToolStepKind;
  /** Query for searches, URL for fetches, path for file tools, command for execute. */
  detail: string | null;
  url: string | null;
  domain: string | null;
  results: WebResult[];
  failed: boolean;
  pending: boolean;
}

export interface EditedFile {
  path: string;
  added: number | null;
  removed: number | null;
}

const FAILED_STATUSES = new Set(['failed', 'error']);
const PENDING_STATUSES = new Set(['pending', 'in_progress', 'running']);
const EDIT_KINDS = new Set(['edit', 'write', 'create', 'delete', 'move']);
const EXECUTE_KINDS = new Set(['execute', 'bash', 'shell', 'terminal']);
const PATH_KEYS = ['file_path', 'path', 'filePath', 'abs_path', 'target_file', 'notebook_path'];
const INTERNAL_SCHEDULER_TOOL_RE =
  /^(?:run\s+)?(?:schedule|manage_task|schedule_?wakeup|cron_?(?:create|list|delete)|task_?output)(?:\s*[:(].*)?$/i;

/** Internal agent scheduling / background-task polling tools that clutter work status. */
export function isInternalSchedulerToolCall(tc: ToolCallRecord): boolean {
  const kind = (tc.kind ?? '').toLowerCase().trim();
  if (kind && kind !== 'other') return false;
  const title = (tc.title ?? '').trim();
  return INTERNAL_SCHEDULER_TOOL_RE.test(title);
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function stringField(rec: Record<string, unknown> | null, keys: string[]): string | null {
  if (!rec) return null;
  for (const key of keys) {
    const val = rec[key];
    if (typeof val === 'string' && val.trim()) return val.trim();
  }
  return null;
}

export function isFailedStatus(status: string | null | undefined): boolean {
  return FAILED_STATUSES.has((status ?? '').toLowerCase());
}

export function urlDomain(raw: string): string | null {
  try {
    const url = new URL(raw);
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
    return url.hostname.replace(/^www\./i, '') || null;
  } catch {
    return null;
  }
}

export function toolFilePath(tc: ToolCallRecord): string | null {
  return stringField(asRecord(tc.input), PATH_KEYS);
}

function firstUrlIn(text: string): string | null {
  const m = text.match(/https?:\/\/[^\s<>"'()]+[^\s<>"'().,;:!?]/i);
  return m ? m[0] : null;
}

export function classifyToolCall(tc: ToolCallRecord): ToolStepKind {
  const kind = (tc.kind ?? '').toLowerCase();
  const title = (tc.title ?? '').toLowerCase();
  const input = asRecord(tc.input);
  const hasUrl = !!stringField(input, ['url', 'uri']);
  const hasQuery = !!stringField(input, ['query', 'q', 'search_query']);
  const webish = /\bweb\b|websearch|webfetch|web_search|web_fetch|browse/.test(title) || kind === 'fetch';

  if (hasUrl || (kind === 'fetch' && !hasQuery && firstUrlIn(tc.title ?? ''))) return 'web_fetch';
  if (hasQuery && (webish || kind === 'fetch')) return 'web_search';
  if (/web[\s_-]?search|searching the web/.test(title)) return 'web_search';
  if (kind === 'fetch') return hasQuery ? 'web_search' : 'web_fetch';
  if (EDIT_KINDS.has(kind) || tc.diff) return 'edit';
  if (EXECUTE_KINDS.has(kind)) return 'execute';
  if (kind === 'read') return 'read';
  if (kind === 'search') return 'search';
  if (kind === 'think') return 'think';
  return 'other';
}

function pushResult(out: WebResult[], seen: Set<string>, url: unknown, title: unknown) {
  if (typeof url !== 'string') return;
  const domain = urlDomain(url);
  if (!domain || seen.has(url)) return;
  seen.add(url);
  const label = typeof title === 'string' && title.trim() ? title.trim() : domain;
  out.push({ url, domain, title: label });
}

function collectFromArray(list: unknown[], out: WebResult[], seen: Set<string>) {
  for (const item of list) {
    const rec = asRecord(item);
    if (rec) {
      pushResult(out, seen, rec.url ?? rec.link ?? rec.href, rec.title ?? rec.name);
      for (const nested of ['content', 'results', 'links']) {
        if (Array.isArray(rec[nested])) collectFromArray(rec[nested] as unknown[], out, seen);
      }
    } else if (typeof item === 'string') {
      collectFromText(item, out, seen);
    }
  }
}

function collectFromText(text: string, out: WebResult[], seen: Set<string>) {
  // Claude's WebSearch output embeds `Links: [{"title":…,"url":…}]` before the prose summary.
  for (const m of text.matchAll(/Links:\s*(\[[\s\S]*?\])\s*(?:\n|$)/g)) {
    try {
      const parsed = JSON.parse(m[1]);
      if (Array.isArray(parsed)) collectFromArray(parsed, out, seen);
    } catch {
      // Not JSON after all; fall through to link scraping.
    }
  }
  for (const m of text.matchAll(/\[([^\]\n]+)\]\((https?:\/\/[^\s)]+)\)/g)) {
    pushResult(out, seen, m[2], m[1]);
  }
  for (const m of text.matchAll(/https?:\/\/[^\s<>"'()\]]+[^\s<>"'().,;:!?\]]/g)) {
    pushResult(out, seen, m[0], null);
  }
}

export function parseWebSearchResults(output: unknown): WebResult[] {
  const out: WebResult[] = [];
  const seen = new Set<string>();
  if (output == null) return out;
  if (typeof output === 'string') {
    collectFromText(output, out, seen);
  } else if (Array.isArray(output)) {
    collectFromArray(output, out, seen);
  } else {
    const rec = asRecord(output);
    if (rec) {
      for (const key of ['results', 'links', 'items', 'content', 'sources']) {
        if (Array.isArray(rec[key])) collectFromArray(rec[key] as unknown[], out, seen);
      }
      for (const key of ['text', 'output', 'result']) {
        if (typeof rec[key] === 'string') collectFromText(rec[key] as string, out, seen);
      }
    }
  }
  return out;
}

function stripQuotes(text: string): string {
  return text.replace(/^["'“”]+|["'“”]+$/g, '').trim();
}

function plural(n: number, one: string, many: string): string {
  return n === 1 ? one : many.replace('#', String(n));
}

function countLines(text: unknown): number {
  if (typeof text !== 'string' || text.length === 0) return 0;
  const trimmed = text.endsWith('\n') ? text.slice(0, -1) : text;
  return trimmed.split('\n').length;
}

function stripDiffPathPrefix(path: string): string {
  return path.replace(/\t.*$/, '').replace(/^[ab]\//, '').trim();
}

/** Per-file +/- counts from a unified diff; falls back to the ACP `--- path\nnewText` shape. */
export function diffLineStats(diff: string): EditedFile[] {
  const files: EditedFile[] = [];
  const unified = /^diff --git /m.test(diff) || /^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@/m.test(diff);
  if (!unified) {
    const m = diff.match(/^--- (.+)\n([\s\S]*)$/);
    if (!m) return files;
    files.push({ path: stripDiffPathPrefix(m[1]), added: countLines(m[2]), removed: null });
    return files;
  }
  let current: EditedFile | null = null;
  let oldPath: string | null = null;
  for (const line of diff.split('\n')) {
    if (line.startsWith('diff --git ')) {
      current = null;
      oldPath = null;
      const m = line.match(/^diff --git a\/(.+?) b\/(.+)$/);
      if (m) {
        current = { path: m[2], added: 0, removed: 0 };
        files.push(current);
      }
      continue;
    }
    if (line.startsWith('--- ')) {
      oldPath = stripDiffPathPrefix(line.slice(4));
      continue;
    }
    if (line.startsWith('+++ ')) {
      const newPath = stripDiffPathPrefix(line.slice(4));
      const path = newPath === '/dev/null' ? (oldPath ?? newPath) : newPath;
      if (!current) {
        current = { path, added: 0, removed: 0 };
        files.push(current);
      } else {
        current.path = path;
      }
      continue;
    }
    if (!current) {
      if (!line.startsWith('@@')) continue;
      current = { path: oldPath ?? '', added: 0, removed: 0 };
      files.push(current);
    }
    if (line.startsWith('+')) current.added = (current.added ?? 0) + 1;
    else if (line.startsWith('-')) current.removed = (current.removed ?? 0) + 1;
  }
  return files.filter((f) => f.path && f.path !== '/dev/null');
}

function statsFromInput(tc: ToolCallRecord, path: string): EditedFile | null {
  const input = asRecord(tc.input);
  if (!input) return null;
  if (Array.isArray(input.edits)) {
    let added = 0;
    let removed = 0;
    for (const edit of input.edits) {
      const rec = asRecord(edit);
      added += countLines(rec?.new_string ?? rec?.newText);
      removed += countLines(rec?.old_string ?? rec?.oldText);
    }
    return { path, added, removed };
  }
  const oldText = input.old_string ?? input.oldText ?? input.old_str;
  const newText = input.new_string ?? input.newText ?? input.new_str;
  if (typeof oldText === 'string' || typeof newText === 'string') {
    return { path, added: countLines(newText), removed: countLines(oldText) };
  }
  if (typeof input.content === 'string') {
    return { path, added: countLines(input.content), removed: null };
  }
  return null;
}

function addCount(a: number | null, b: number | null): number | null {
  if (a === null) return b;
  if (b === null) return a;
  return a + b;
}
