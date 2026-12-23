import type {
  ActiveStreamSnapshot,
  ChatMessage,
  ContextWindowUsage,
  PlanEntry,
  ToolCallRecord
} from './types';
import { stripMarkdownForPlainText } from './markdown';
import { isInternalSchedulerToolCall } from './toolSteps';

export type StreamSource = 'sse' | 'ws';

export interface ChatStreamState {
  chatId: string;
  content: string;
  thoughts: string[];
  toolCalls: ToolCallRecord[];
  plan: PlanEntry[];
  contextUsage?: ContextWindowUsage | null;
  source: StreamSource;
  startedAt: number;
}

export type ChatStreamMap = Record<string, ChatStreamState>;

export function startChatStream(
  streams: ChatStreamMap,
  chatId: string,
  source: StreamSource,
  now = Date.now()
): ChatStreamMap {
  return {
    ...streams,
    [chatId]: {
      chatId,
      content: '',
      thoughts: [],
      toolCalls: [],
      plan: [],
      source,
      startedAt: now
    }
  };
}

export function appendChatStreamDelta(
  streams: ChatStreamMap,
  chatId: string,
  text: string,
  createSource?: StreamSource,
  now = Date.now()
): ChatStreamMap {
  const existing = streams[chatId];
  if (!existing) {
    if (!createSource) return streams;
    return {
      ...streams,
      [chatId]: {
        chatId,
        content: text,
        thoughts: [],
        toolCalls: [],
        plan: [],
        source: createSource,
        startedAt: now
      }
    };
  }
  return {
    ...streams,
    [chatId]: {
      ...existing,
      content: existing.content + text
    }
  };
}

export function appendChatStreamThought(
  streams: ChatStreamMap,
  chatId: string,
  text: string,
  createSource?: StreamSource,
  now = Date.now()
): ChatStreamMap {
  if (!text) return streams;
  const existing = streams[chatId];
  if (!existing) {
    if (!createSource) return streams;
    return {
      ...streams,
      [chatId]: {
        chatId,
        content: '',
        thoughts: [text],
        toolCalls: [],
        plan: [],
        source: createSource,
        startedAt: now
      }
    };
  }
  return {
    ...streams,
    [chatId]: {
      ...existing,
      thoughts: [...existing.thoughts, text]
    }
  };
}

export function setChatStreamPlan(
  streams: ChatStreamMap,
  chatId: string,
  entries: PlanEntry[],
  createSource?: StreamSource,
  now = Date.now()
): ChatStreamMap {
  const existing = streams[chatId];
  if (!existing) {
    if (!createSource) return streams;
    return {
      ...streams,
      [chatId]: {
        chatId,
        content: '',
        thoughts: [],
        toolCalls: [],
        plan: entries,
        source: createSource,
        startedAt: now
      }
    };
  }
  return {
    ...streams,
    [chatId]: {
      ...existing,
      plan: entries
    }
  };
}

export function setChatStreamUsage(
  streams: ChatStreamMap,
  chatId: string,
  usage: ContextWindowUsage,
  createSource?: StreamSource,
  now = Date.now()
): ChatStreamMap {
  const existing = streams[chatId];
  if (!existing) {
    if (!createSource) return streams;
    return {
      ...streams,
      [chatId]: {
        chatId,
        content: '',
        thoughts: [],
        toolCalls: [],
        plan: [],
        contextUsage: usage,
        source: createSource,
        startedAt: now
      }
    };
  }
  return {
    ...streams,
    [chatId]: {
      ...existing,
      contextUsage: usage
    }
  };
}

export function upsertChatStreamToolCall(
  streams: ChatStreamMap,
  chatId: string,
  toolCall: ToolCallRecord,
  createSource?: StreamSource,
  now = Date.now()
): ChatStreamMap {
  const existing = streams[chatId];
  if (!existing) {
    if (!createSource) return streams;
    return {
      ...streams,
      [chatId]: {
        chatId,
        content: '',
        thoughts: [],
        toolCalls: [toolCall],
        plan: [],
        source: createSource,
        startedAt: now
      }
    };
  }

  const idx = existing.toolCalls.findIndex((tc) => tc.id === toolCall.id);
  let nextToolCalls: ToolCallRecord[];
  if (idx >= 0) {
    const prev = existing.toolCalls[idx];
    const merged: ToolCallRecord = {
      ...prev,
      ...toolCall,
      title: toolCall.title || prev.title,
      kind: toolCall.kind || prev.kind,
      status: toolCall.status || prev.status,
      input: toolCall.input !== undefined ? toolCall.input : prev.input,
      output: toolCall.output !== undefined ? toolCall.output : prev.output,
      diff: toolCall.diff !== undefined && toolCall.diff !== null ? toolCall.diff : prev.diff
    };
    nextToolCalls = [
      ...existing.toolCalls.slice(0, idx),
      merged,
      ...existing.toolCalls.slice(idx + 1)
    ];
  } else {
    nextToolCalls = [...existing.toolCalls, toolCall];
  }

  return {
    ...streams,
    [chatId]: {
      ...existing,
      toolCalls: nextToolCalls
    }
  };
}

export function endChatStream(streams: ChatStreamMap, chatId: string): ChatStreamMap {
  if (!(chatId in streams)) return streams;
  const next = { ...streams };
  delete next[chatId];
  return next;
}

export function clearStreamsBySource(
  streams: ChatStreamMap,
  source: StreamSource
): ChatStreamMap {
  let changed = false;
  const next: ChatStreamMap = {};
  for (const [chatId, entry] of Object.entries(streams)) {
    if (entry.source === source) {
      changed = true;
    } else {
      next[chatId] = entry;
    }
  }
  return changed ? next : streams;
}

export function isToolCallActive(toolCall: ToolCallRecord): boolean {
  const s = (toolCall.status || '').toLowerCase();
  return (
    s !== 'completed' &&
    s !== 'done' &&
    s !== 'ok' &&
    s !== 'failed' &&
    s !== 'error' &&
    s !== 'cancelled'
  );
}

export function extractStatusHeadline(text: string, maxLen = 96): string | null {
  const lines = text.split(/\r?\n/);
  for (const raw of lines) {
    const withoutBlockMarker = raw
      .trim()
      .replace(/^#{1,6}\s+/, '')
      .replace(/^[-*•]\s+/, '');
    const cleaned = stripMarkdownForPlainText(withoutBlockMarker)
      .replace(/\s+/g, ' ')
      .trim();
    if (!cleaned) continue;
    if (cleaned.length <= maxLen) return cleaned;
    return `${cleaned.slice(0, maxLen - 1).trimEnd()}…`;
  }
  return null;
}

function splitShellSegments(command: string): string[] {
  const segments: string[] = [];
  let current = '';
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < command.length; i++) {
    const ch = command[i];
    if (quote) {
      current += ch;
      if (ch === '\\' && quote === '"' && i + 1 < command.length) {
        current += command[++i];
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      current += ch;
      continue;
    }
    if (ch === ';' || ch === '\n') {
      if (current.trim()) segments.push(current.trim());
      current = '';
      continue;
    }
    if ((ch === '&' && command[i + 1] === '&') || (ch === '|' && command[i + 1] === '|')) {
      if (current.trim()) segments.push(current.trim());
      current = '';
      i += 1;
      continue;
    }
    current += ch;
  }
  if (current.trim()) segments.push(current.trim());
  return segments;
}

function summarizeShellSegment(segment: string): string | null {
  // Strip leading env assignments like FOO=bar or PATH="..."
  let cmd = segment.trim();
  while (/^[A-Za-z_][A-Za-z0-9_]*=(?:"[^"]*"|'[^']*'|[^\s]+)\s+/.test(cmd)) {
    cmd = cmd.replace(/^[A-Za-z_][A-Za-z0-9_]*=(?:"[^"]*"|'[^']*'|[^\s]+)\s+/, '');
  }
  cmd = cmd.replace(/^(?:env|sudo|command|time)\s+/, '').trim();
  if (!cmd) return null;

  // Ignore shell setup / noise commands
  if (/^(?:export|unset|cd|pushd|popd|set|source|\.|true|false|echo|printf)\b/.test(cmd)) {
    return null;
  }

  // If piped, inspect the primary left-hand command
  const primary = cmd.split(/\s*\|\s*/)[0].trim();

  if (/^git\b/.test(primary)) {
    const sub = primary.replace(/^git(?:\s+-[A-Za-z]\s+\S+)*\s+/, '').split(/\s+/)[0] || '';
    switch (sub) {
      case 'commit':
        return 'Committing changes';
      case 'status':
        return 'Checking git status';
      case 'diff':
        return 'Inspecting git diff';
      case 'log':
      case 'show':
        return 'Checking git history';
      case 'push':
        return 'Pushing changes';
      case 'pull':
      case 'fetch':
        return 'Syncing with remote';
      case 'checkout':
      case 'switch':
        return 'Switching branch';
      case 'branch':
        return 'Checking branches';
      case 'add':
        return 'Staging changes';
      case 'merge':
      case 'rebase':
        return 'Updating branch';
      case 'stash':
        return 'Stashing changes';
      case 'worktree':
        return 'Managing worktrees';
      default:
        return 'Running git command';
    }
  }

  if (
    /^(?:bun|npm|pnpm|yarn|cargo)\s+(?:run\s+)?test\b/.test(primary) ||
    /^(?:pytest|vitest|jest|mocha|playwright)\b/.test(primary)
  ) {
    return 'Running tests';
  }

  if (
    /^(?:bun|npm|pnpm|yarn)\s+(?:run\s+)?(?:check|typecheck|lint|format)\b/.test(primary) ||
    /^(?:svelte-check|tsc|eslint|prettier|biome|ruff|mypy|flake8)\b/.test(primary) ||
    /^cargo\s+(?:check|clippy|fmt)\b/.test(primary)
  ) {
    return 'Running checks';
  }

  if (
    /^(?:bun|npm|pnpm|yarn)\s+(?:run\s+)?(?:build|package|compile)\b/.test(primary) ||
    /^(?:vite\s+build|cargo\s+build|rustc|go\s+build|make|cmake)\b/.test(primary)
  ) {
    return 'Building project';
  }

  if (/^(?:bun|npm|pnpm|yarn)\s+(?:install|i|ci|add|remove|update)\b/.test(primary)) {
    return 'Updating dependencies';
  }

  if (/^(?:bun|npm|pnpm|yarn)\s+(?:run\s+)?dev\b|^vite\b/.test(primary)) {
    return 'Starting dev server';
  }

  if (/^(?:rg|grep|egrep|fgrep|ag|ack|find|fd)\b/.test(primary)) {
    return 'Searching codebase';
  }

  if (/^(?:ls|exa|eza|tree|pwd|stat|wc)\b/.test(primary)) {
    return 'Inspecting files';
  }

  if (/^(?:cat|head|tail|less|bat|sed|awk|nl)\b/.test(primary)) {
    return 'Reading files';
  }

  if (/^(?:rm|mv|cp|mkdir|touch|chmod|ln)\b/.test(primary)) {
    return 'Updating files';
  }

  if (/^(?:curl|wget|http|xh)\b/.test(primary)) {
    return 'Fetching data';
  }

  // why: the removed clankers CLI still appears in old transcripts.
  if (/^clankers\b/.test(primary)) {
    return 'Running Roger CLI';
  }

  return null;
}

function looksLikeShellCommand(text: string): boolean {
  if (/&&|\|\||;\s*\S|\|\s*\S/.test(text)) return true;
  if (/(?:^|\s)(?:export|cd)\s+\S/.test(text)) return true;
  if (
    /^(?:git|bun|npm|pnpm|yarn|cargo|rg|grep|find|fd|ls|cat|head|tail|sed|awk|rm|mv|cp|mkdir|curl|wget|pytest|vitest|jest|tsc|svelte-check|vite|node|python|python3|sh|bash|zsh|clankers)\b/.test(
      text
    )
  ) {
    return true;
  }
  return false;
}

function extractFileBasename(text: string): string | null {
  const pathMatch = text.match(/(?:^|[\s`"'(:])((?:\/|~\/|\.\.?\/|[A-Za-z0-9_.-]+\/)[^\s`"'):]+)/);
  if (!pathMatch) return null;
  const rawPath = pathMatch[1].replace(/[:#].*$/, '');
  const parts = rawPath.split('/').filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : null;
}

function truncateStatus(text: string, maxLen = 72): string {
  const clean = text.replace(/\s+/g, ' ').trim();
  if (clean.length <= maxLen) return clean;
  return `${clean.slice(0, maxLen - 1).trimEnd()}…`;
}

export function summarizeToolCall(toolCall: ToolCallRecord): string {
  const rawTitle = (toolCall.title || '').replace(/\s+/g, ' ').trim();
  const kind = (toolCall.kind || '').toLowerCase().trim();

  if (
    kind === 'execute' ||
    kind === 'shell' ||
    kind === 'bash' ||
    kind === 'terminal' ||
    (rawTitle && looksLikeShellCommand(rawTitle))
  ) {
    if (rawTitle && !looksLikeShellCommand(rawTitle) && rawTitle.length <= 64) {
      return rawTitle;
    }
    const segments = splitShellSegments(rawTitle);
    const summaries: string[] = [];
    for (const seg of segments) {
      const summary = summarizeShellSegment(seg);
      if (summary && !summaries.includes(summary)) {
        summaries.push(summary);
      }
    }
    if (summaries.length === 1) return summaries[0];
    if (summaries.length >= 2) {
      const second = summaries[1][0].toLowerCase() + summaries[1].slice(1);
      return `${summaries[0]} & ${second}`;
    }
    return 'Running command';
  }

  const basename = rawTitle ? extractFileBasename(rawTitle) : null;
  if (kind === 'read') {
    if (basename) return `Reading ${basename}`;
    if (rawTitle && rawTitle.length <= 64) return rawTitle;
    return 'Reading files';
  }
  if (kind === 'edit' || kind === 'write') {
    if (basename) return `Editing ${basename}`;
    if (rawTitle && rawTitle.length <= 64) return rawTitle;
    return 'Editing files';
  }
  if (kind === 'delete') {
    if (basename) return `Removing ${basename}`;
    return 'Removing files';
  }
  if (kind === 'search') {
    return 'Searching codebase';
  }
  if (kind === 'fetch') {
    return 'Fetching data';
  }

  if (rawTitle) {
    return truncateStatus(rawTitle);
  }
  return 'Working';
}

export function deriveLiveStatusLabel(
  stream: Pick<ChatStreamState, 'toolCalls' | 'plan' | 'thoughts' | 'content'>
): string {
  for (let i = stream.toolCalls.length - 1; i >= 0; i--) {
    const tc = stream.toolCalls[i];
    if (isInternalSchedulerToolCall(tc)) continue;
    if (isToolCallActive(tc)) {
      const label = summarizeToolCall(tc);
      if (label) return label;
    }
  }

  const activePlan = stream.plan.find(
    (entry) => (entry.status || '').toLowerCase() === 'in_progress'
  );
  if (activePlan?.content?.trim()) {
    return truncateStatus(activePlan.content.trim());
  }

  for (let i = stream.thoughts.length - 1; i >= 0; i--) {
    const headline = extractStatusHeadline(stream.thoughts[i]);
    if (headline) return headline;
  }

  for (let i = stream.toolCalls.length - 1; i >= 0; i--) {
    const tc = stream.toolCalls[i];
    if (isInternalSchedulerToolCall(tc)) continue;
    const label = summarizeToolCall(tc);
    if (label) return label;
  }

  return stream.content.trim() ? 'Responding' : 'Thinking';
}

export function hydrateChatStreamSnapshot(
  streams: ChatStreamMap,
  snapshot: ActiveStreamSnapshot,
  now = Date.now()
): ChatStreamMap {
  const startedAt =
    typeof snapshot.started_at_ms === 'number' &&
    Number.isFinite(snapshot.started_at_ms) &&
    snapshot.started_at_ms > 0
      ? snapshot.started_at_ms
      : now;
  return {
    ...streams,
    [snapshot.chat_id]: {
      chatId: snapshot.chat_id,
      content: snapshot.content ?? '',
      thoughts: Array.isArray(snapshot.thoughts) ? [...snapshot.thoughts] : [],
      toolCalls: Array.isArray(snapshot.tool_calls) ? [...snapshot.tool_calls] : [],
      plan: Array.isArray(snapshot.plan) ? [...snapshot.plan] : [],
      ...(snapshot.context_usage ? { contextUsage: snapshot.context_usage } : {}),
      source: 'ws',
      startedAt
    }
  };
}

export function mergeLoadedMessages(
  loaded: ChatMessage[],
  current: ChatMessage[],
  chatId: string
): ChatMessage[] {
  const seen = new Set(loaded.map((m) => m.id));
  const extra = current.filter((m) => m.chat_id === chatId && !seen.has(m.id) && !m.pending);
  if (extra.length === 0) return loaded;
  return [...loaded, ...extra];
}

/**
 * Replaces an optimistic pending user message in-place once the backend confirms
 * the persisted message, or appends it if the pending message is no longer present.
 */
export function reconcileOptimisticUserMessage(
  messages: ChatMessage[],
  pendingId: string | null,
  confirmed: ChatMessage
): ChatMessage[] {
  const alreadyHasConfirmed = messages.some((m) => m.id === confirmed.id);
  if (alreadyHasConfirmed) {
    return pendingId ? messages.filter((m) => m.id !== pendingId) : messages;
  }
  if (pendingId) {
    const pendingIdx = messages.findIndex((m) => m.id === pendingId);
    if (pendingIdx >= 0) {
      return [
        ...messages.slice(0, pendingIdx),
        confirmed,
        ...messages.slice(pendingIdx + 1)
      ];
    }
  }
  return [...messages, confirmed];
}
