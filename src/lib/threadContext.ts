import {
  CREW_BOT_DEFS,
  CREW_BOT_PALETTES,
  type CrewBotPalette,
  type CrewBotSpriteId,
  type CrewThreadIdentity
} from './orchestratorCrew';
import { isLiveTaskStatus } from './orchestratorActivity';
import { stripStatusRefs } from './markdownInline';
import { isThreadBlocked } from './threadBlocking';
import { describeThreadStatus } from './threadStatus';
import type {
  AttachedContextItem,
  ChatMessage,
  OrchTask,
  OrchTaskStatus,
  OrchWorkStage,
  ToolCallRecord
} from './types';

export type ThreadStatusTone = 'live' | 'warn' | 'done' | 'fail' | 'muted';

export interface ThreadContextMetadata {
  task_id: string;
  status: OrchTaskStatus;
  work_stage?: OrchWorkStage | null;
  branch?: string | null;
  base_branch?: string | null;
  project_id?: string | null;
  project_name?: string | null;
  bot_id?: CrewBotSpriteId | null;
  bot_name?: string | null;
  palette_id?: string | null;
  accent?: string | null;
  pending_decisions?: number;
  artifact_count?: number;
  latest_summary?: string | null;
  current_activity?: string | null;
  error?: string | null;
  goal?: string | null;
  merge_queued?: boolean;
  updated_at?: string | null;
}

export interface ThreadPreviewData {
  taskId: string;
  title: string;
  status: OrchTaskStatus;
  statusLabel: string;
  statusTone: ThreadStatusTone;
  accent: string;
  botId: CrewBotSpriteId | null;
  botName: string | null;
  palette: CrewBotPalette | null;
  projectName: string | null;
  branch: string | null;
  baseBranch: string | null;
  liveActivity: string | null;
  latestSummary: string | null;
  error: string | null;
  goal: string | null;
  pendingDecisions: number;
  artifactCount: number;
  mergeQueued: boolean;
  updatedAt: string | null;
  existsLive: boolean;
}

export interface BuildThreadContextOptions {
  projectName?: string | null;
  crewIdentity?: CrewThreadIdentity | null;
  pendingDecisions?: number;
  artifactCount?: number;
  liveActivity?: string | null;
}

export interface ResolveThreadPreviewOptions extends BuildThreadContextOptions {
  task?: OrchTask | null;
}

const VALID_STATUSES = new Set<OrchTaskStatus>([
  'queued',
  'running',
  'paused',
  'needs_decision',
  'needs_approval',
  'testing',
  'ready_to_ship',
  'shipping',
  'completed',
  'failed',
  'cancelled'
]);

const WORK_STAGE_LABELS: Record<OrchWorkStage, string> = {
  research: 'Research',
  planning: 'Planning',
  building: 'Building'
};

const DEFAULT_TONE_ACCENTS: Record<ThreadStatusTone, string> = {
  live: '#3fb950',
  warn: '#f59e0b',
  done: '#3fb950',
  fail: '#f87171',
  muted: '#94a3b8'
};

function asRecord(val: unknown): Record<string, unknown> | null {
  return val && typeof val === 'object' && !Array.isArray(val)
    ? (val as Record<string, unknown>)
    : null;
}

function asNonEmptyString(val: unknown): string | null {
  if (typeof val !== 'string') return null;
  const trimmed = val.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function asNumber(val: unknown, fallback = 0): number {
  return typeof val === 'number' && Number.isFinite(val) && val >= 0 ? Math.floor(val) : fallback;
}

function parseStatus(val: unknown): OrchTaskStatus {
  if (typeof val === 'string' && VALID_STATUSES.has(val as OrchTaskStatus)) {
    return val as OrchTaskStatus;
  }
  return 'queued';
}

function parseWorkStage(val: unknown): OrchWorkStage | undefined {
  return typeof val === 'string' && Object.prototype.hasOwnProperty.call(WORK_STAGE_LABELS, val)
    ? (val as OrchWorkStage)
    : undefined;
}

function parseBotId(val: unknown): CrewBotSpriteId | null {
  if (typeof val === 'string' && Object.prototype.hasOwnProperty.call(CREW_BOT_DEFS, val)) {
    return val as CrewBotSpriteId;
  }
  return null;
}

function findPaletteByIdOrAccent(
  paletteId: string | null | undefined,
  accent: string | null | undefined
): CrewBotPalette | null {
  if (paletteId) {
    const byId = CREW_BOT_PALETTES.find((p) => p.id === paletteId);
    if (byId) return byId;
  }
  if (accent) {
    const lower = accent.toLowerCase();
    const byAccent = CREW_BOT_PALETTES.find((p) => p.accent.toLowerCase() === lower);
    if (byAccent) return byAccent;
  }
  return null;
}

function clipText(text: string | null | undefined, maxChars: number): string | null {
  const cleaned = text?.replace(/\s+/g, ' ').trim();
  if (!cleaned) return null;
  if (cleaned.length <= maxChars) return cleaned;
  return `${cleaned.slice(0, Math.max(1, maxChars - 1)).trimEnd()}…`;
}

/** For display, so status links are reduced to the name before anything is cut. */
function compactText(text: string | null | undefined, maxChars: number): string | null {
  return clipText(stripStatusRefs(text ?? ''), maxChars);
}

export function formatThreadStatusLabel(
  status: OrchTaskStatus,
  mergeQueued = false,
  workStage?: OrchWorkStage,
  resolvingConflicts = false
): string {
  if (resolvingConflicts && status === 'running') return 'Resolving conflicts';
  if (mergeQueued && status !== 'testing' && status !== 'shipping') return 'Merge queued';
  switch (status) {
    case 'running':
      return WORK_STAGE_LABELS[workStage ?? 'building'];
    case 'testing':
      return 'Testing';
    case 'ready_to_ship':
      return 'Ready to ship';
    case 'shipping':
      return 'Shipping';
    case 'paused':
      return 'Paused';
    case 'queued':
      return 'Queued';
    case 'needs_decision':
      return 'Needs decision';
    case 'needs_approval':
      return 'Needs approval';
    case 'completed':
      return 'Completed';
    case 'failed':
      return 'Failed';
    case 'cancelled':
      return 'Cancelled';
  }
}

export function resolveThreadStatusTone(
  status: OrchTaskStatus,
  pendingDecisions = 0,
  mergeQueued = false
): ThreadStatusTone {
  if (
    pendingDecisions > 0 ||
    status === 'needs_decision' ||
    status === 'needs_approval' ||
    status === 'paused' ||
    status === 'ready_to_ship'
  ) {
    return 'warn';
  }
  if (mergeQueued || isLiveTaskStatus(status)) {
    return 'live';
  }
  if (status === 'completed') return 'done';
  if (status === 'failed') return 'fail';
  return 'muted';
}

export function resolveThreadAccent(
  status: OrchTaskStatus,
  crewAccent?: string | null,
  pendingDecisions = 0,
  mergeQueued = false
): string {
  const tone = resolveThreadStatusTone(status, pendingDecisions, mergeQueued);
  if (tone === 'live' && crewAccent?.trim()) {
    return crewAccent.trim();
  }
  if (mergeQueued && tone === 'live') {
    return '#8c95ee';
  }
  if (crewAccent?.trim() && status === 'running') {
    return crewAccent.trim();
  }
  return DEFAULT_TONE_ACCENTS[tone];
}

export function buildThreadContextItem(
  task: OrchTask,
  opts: BuildThreadContextOptions = {}
): AttachedContextItem {
  const pendingDecisions = Math.max(0, opts.pendingDecisions ?? 0);
  const artifactCount = Math.max(0, opts.artifactCount ?? 0);
  const liveActivity = compactText(opts.liveActivity || task.current_activity, 180);
  const latestSummary = compactText(task.latest_summary, 280);
  const errorText = compactText(task.error, 240);
  const goalPreview = compactText(task.goal, 220);
  const statusLabel = describeThreadStatus(task).label;
  const accent = resolveThreadAccent(
    task.status,
    opts.crewIdentity?.accent ?? null,
    pendingDecisions,
    Boolean(task.merge_queued)
  );

  const subtitleParts = [statusLabel];
  if (opts.projectName?.trim()) subtitleParts.push(opts.projectName.trim());
  if (task.branch?.trim()) subtitleParts.push(task.branch.trim());

  const snippetParts = [subtitleParts.join(' · ')];
  const showsActivity =
    isLiveTaskStatus(task.status) || task.status === 'paused' || task.status === 'ready_to_ship';
  if (liveActivity && showsActivity) {
    snippetParts.push(liveActivity);
  } else if (errorText && task.status === 'failed') {
    snippetParts.push(`Error: ${errorText}`);
  } else if (latestSummary) {
    snippetParts.push(latestSummary);
  } else if (goalPreview) {
    snippetParts.push(goalPreview);
  }

  const metadata: ThreadContextMetadata = {
    task_id: task.id,
    status: task.status,
    work_stage: task.work_stage ?? null,
    branch: task.branch ?? null,
    base_branch: task.base_branch ?? null,
    project_id: task.project_id ?? null,
    project_name: opts.projectName?.trim() || null,
    bot_id: opts.crewIdentity?.botId ?? null,
    bot_name: opts.crewIdentity?.botName ?? null,
    palette_id: opts.crewIdentity?.palette.id ?? null,
    accent,
    pending_decisions: pendingDecisions,
    artifact_count: artifactCount,
    latest_summary: latestSummary,
    current_activity: liveActivity,
    error: errorText,
    goal: goalPreview,
    merge_queued: Boolean(task.merge_queued),
    updated_at: task.updated_at || task.created_at || null
  };

  return {
    id: `thread:${task.id}`,
    kind: 'thread',
    ref_id: task.id,
    title: task.title,
    subtitle: subtitleParts.join(' · '),
    snippet: snippetParts.join(' — '),
    metadata
  };
}

export function extractThreadPreviewFromContextItem(
  item: AttachedContextItem,
  live: ResolveThreadPreviewOptions = {}
): ThreadPreviewData {
  const meta = asRecord(item.metadata);
  const liveTask = live.task ?? null;
  const taskId = liveTask?.id ?? asNonEmptyString(meta?.task_id) ?? item.ref_id;
  const status = liveTask ? liveTask.status : parseStatus(meta?.status);
  const mergeQueued = liveTask ? Boolean(liveTask.merge_queued) : Boolean(meta?.merge_queued);
  const workStage = liveTask ? liveTask.work_stage : parseWorkStage(meta?.work_stage);
  const pendingDecisions =
    live.pendingDecisions !== undefined
      ? Math.max(0, live.pendingDecisions)
      : asNumber(meta?.pending_decisions, 0);
  const artifactCount =
    live.artifactCount !== undefined
      ? Math.max(0, live.artifactCount)
      : asNumber(meta?.artifact_count, 0);

  const botId = live.crewIdentity?.botId ?? parseBotId(meta?.bot_id);
  const botName =
    live.crewIdentity?.botName ??
    asNonEmptyString(meta?.bot_name) ??
    (botId ? CREW_BOT_DEFS[botId].name : null);
  const metaAccent = asNonEmptyString(meta?.accent);
  const crewAccent = live.crewIdentity?.accent ?? (botId ? metaAccent : null);
  const palette =
    live.crewIdentity?.palette ??
    (botId ? findPaletteByIdOrAccent(asNonEmptyString(meta?.palette_id), crewAccent) : null);

  const described = liveTask ? describeThreadStatus(liveTask) : null;
  let statusTone = described?.tone ?? resolveThreadStatusTone(status, pendingDecisions, mergeQueued);
  // A blocked thread's decisions cannot be answered yet, so they ask for nothing.
  if (described && pendingDecisions > 0 && !isThreadBlocked(liveTask)) statusTone = 'warn';
  const statusLabel = described?.label ?? formatThreadStatusLabel(status, mergeQueued, workStage);
  const accent = resolveThreadAccent(
    status,
    live.crewIdentity?.accent ?? metaAccent,
    pendingDecisions,
    mergeQueued
  );

  const liveActivity = compactText(
    live.liveActivity ??
      liveTask?.current_activity ??
      asNonEmptyString(meta?.current_activity),
    220
  );
  const latestSummary = compactText(
    liveTask?.latest_summary || asNonEmptyString(meta?.latest_summary),
    360
  );
  const error = compactText(liveTask?.error ?? asNonEmptyString(meta?.error), 280);
  const goal = compactText(liveTask?.goal ?? asNonEmptyString(meta?.goal), 260);
  const projectName =
    asNonEmptyString(live.projectName) ?? asNonEmptyString(meta?.project_name);
  const branch = liveTask
    ? asNonEmptyString(liveTask.branch)
    : asNonEmptyString(meta?.branch);
  const baseBranch = liveTask
    ? asNonEmptyString(liveTask.base_branch)
    : asNonEmptyString(meta?.base_branch);

  return {
    taskId,
    title: liveTask?.title || item.title,
    status,
    statusLabel,
    statusTone,
    accent,
    botId: status === 'running' ? botId : null,
    botName: status === 'running' ? botName : null,
    palette: status === 'running' ? palette : null,
    projectName,
    branch,
    baseBranch,
    liveActivity,
    latestSummary,
    error,
    goal,
    pendingDecisions,
    artifactCount,
    mergeQueued,
    updatedAt: liveTask?.updated_at ?? liveTask?.created_at ?? asNonEmptyString(meta?.updated_at),
    existsLive: Boolean(liveTask)
  };
}

export interface LauncherReplyTurn {
  submittedAtMs: number;
  promptText: string;
  attachedThreads: AttachedContextItem[];
  baselineAssistantMessageId: string | null;
  baselineTaskIds: readonly string[];
  dismissed: boolean;
}

export interface OrchestratorReplyView {
  visible: boolean;
  streaming: boolean;
  messageId: string | null;
  content: string;
  liveStatus: string | null;
  attachedThreads: AttachedContextItem[];
  promptText: string;
}

/**
 * Find the newest non-hidden assistant message created after `baselineAssistantMessageId`,
 * ignoring replies that belong to internal hidden wakeup turns.
 */
export function findLatestVisibleTurnReply(
  messages: readonly ChatMessage[],
  baselineAssistantMessageId: string | null
): ChatMessage | null {
  let startIdx = 0;
  if (baselineAssistantMessageId) {
    const foundIdx = messages.findIndex((m) => m.id === baselineAssistantMessageId);
    if (foundIdx >= 0) startIdx = foundIdx + 1;
  }

  let lastUserHidden = false;
  let candidate: ChatMessage | null = null;
  for (let i = startIdx; i < messages.length; i++) {
    const msg = messages[i];
    if (msg.role === 'user') {
      lastUserHidden = Boolean(msg.hidden);
      continue;
    }
    if (msg.role === 'assistant' && !msg.hidden && !lastUserHidden && msg.content.trim()) {
      candidate = msg;
    }
  }
  return candidate;
}

/**
 * Decide whether the compact reply popover above the Orchestrator launcher pill should
 * display for the current user-initiated launcher turn.
 */
export function resolveOrchestratorReplyView(params: {
  turn: LauncherReplyTurn | null;
  messages: readonly ChatMessage[];
  currentTaskIds: readonly string[];
  streaming: boolean;
  streamContent: string;
  liveStatus: string | null;
}): OrchestratorReplyView {
  const { turn, messages, currentTaskIds, streaming, streamContent, liveStatus } = params;
  const hidden: OrchestratorReplyView = {
    visible: false,
    streaming: false,
    messageId: null,
    content: '',
    liveStatus: null,
    attachedThreads: [],
    promptText: ''
  };

  if (!turn || turn.dismissed) return hidden;

  const hasAttachedThreads = turn.attachedThreads.length > 0;
  const baselineSet = new Set(turn.baselineTaskIds);
  const spawnedNewTask = currentTaskIds.some((id) => !baselineSet.has(id));

  if (streaming) {
    if (!hasAttachedThreads) return hidden;
    return {
      visible: true,
      streaming: true,
      messageId: null,
      content: streamContent.trim(),
      liveStatus: liveStatus || 'Checking attached thread…',
      attachedThreads: turn.attachedThreads,
      promptText: turn.promptText
    };
  }

  const reply = findLatestVisibleTurnReply(messages, turn.baselineAssistantMessageId);
  if (!reply) return hidden;

  const content = reply.content.trim();
  if (!content) return hidden;

  const isMultiLine = content.includes('\n');
  const isLongAnswer = content.length > 100;
  const looksLikeQuestion = /\?\s*$/.test(turn.promptText.trim());

  const shouldShow =
    hasAttachedThreads || (!spawnedNewTask && (isMultiLine || isLongAnswer || looksLikeQuestion));

  if (!shouldShow) return hidden;

  return {
    visible: true,
    streaming: false,
    messageId: reply.id,
    content,
    liveStatus: null,
    attachedThreads: turn.attachedThreads,
    promptText: turn.promptText
  };
}

// ============================================================================
// Interactive Roger Reply Cards (Card Deck vs. 1-line Pill Echo)
// ============================================================================

export interface OrchReplyTurnEntry {
  id: string;
  promptText: string;
  replyContent: string;
  model: string | null;
  createdAt: string | null;
  attachedThreads: AttachedContextItem[];
  /** Absent on cards saved before replies could carry artifacts. */
  artifactIds?: string[];
}

export interface OrchReplyCard {
  id: string;
  turns: OrchReplyTurnEntry[];
  attachedThreads: AttachedContextItem[];
  latestMessageId: string | null;
  model: string | null;
  createdAt: string;
}

export interface PendingLauncherReplyTurn {
  /** Non-null when the user replied inside an existing Reply Card; null for a fresh launcher prompt. */
  targetReplyCardId: string | null;
  submittedAtMs: number;
  promptText: string;
  attachedThreads: AttachedContextItem[];
  baselineAssistantMessageId: string | null;
  baselineTaskIds: string[];
  /** Task IDs already running/queued before this turn started, so unrelated progress events don't look like task_send. */
  baselineRunningTaskIds: string[];
  /** Task IDs created or newly transitioned into running/queued during this turn. */
  dispatchedTaskIds: string[];
  /** Artifacts Roger published or revised during this turn. */
  publishedArtifactIds: string[];
}

export type ReconcilePendingReplyOutcome =
  | { kind: 'waiting' }
  | { kind: 'auto_clear_card'; cardId: string; replyMessageId: string | null }
  | { kind: 'append_turn'; cardId: string; entry: OrchReplyTurnEntry }
  | { kind: 'create_card'; card: OrchReplyCard }
  | { kind: 'keep_echo' };

const SUBSTANTIVE_REPLY_CHAR_THRESHOLD = 120;

export function hasDispatchToolCall(toolCalls: readonly ToolCallRecord[] | undefined): boolean {
  if (!toolCalls || toolCalls.length === 0) return false;
  return toolCalls.some((tc) => {
    const hay = `${tc.title ?? ''} ${tc.kind ?? ''}`.toLowerCase();
    return /\b(task_spawn|task_send)\b/.test(hay);
  });
}

/**
 * Decide whether a finished Roger reply should open as an interactive Reply Card
 * in the Card Deck instead of staying a lightweight 1-line echo above the launcher pill.
 *
 * - Routine dispatch confirmations (where a thread was spawned or messaged) stay 1-line echoes.
 * - Substantive direct answers (attached-thread answers, multi-line/bulleted replies,
 *   >120 chars, or answers to user questions) promote to an interactive Deck Card.
 */
export function shouldPromoteReplyToDeckCard(params: {
  promptText: string;
  replyContent: string;
  attachedThreads: readonly AttachedContextItem[];
  spawnedOrMessagedTask: boolean;
  publishedArtifact?: boolean;
}): boolean {
  const content = params.replyContent.trim();
  if (!content) return false;
  if (params.spawnedOrMessagedTask) return false;

  if (params.publishedArtifact) return true;
  if (params.attachedThreads.length > 0) return true;
  if (content.includes('\n')) return true;
  if (content.length > SUBSTANTIVE_REPLY_CHAR_THRESHOLD) return true;
  if (/^\s*(?:[-*•]|\d+[.)])\s+/m.test(content)) return true;
  if (/\?\s*$/.test(params.promptText.trim())) return true;
  return false;
}

export function mergeAttachedThreads(
  existing: readonly AttachedContextItem[],
  incoming: readonly AttachedContextItem[]
): AttachedContextItem[] {
  const byKey = new Map<string, AttachedContextItem>();
  for (const item of existing) {
    byKey.set(item.ref_id || item.id, item);
  }
  for (const item of incoming) {
    byKey.set(item.ref_id || item.id, item);
  }
  return [...byKey.values()];
}

/**
 * Reconcile a finished Orchestrator launcher / in-card reply turn against the latest
 * orchestrator messages and task list.
 */
export function reconcilePendingReplyTurn(params: {
  pendingTurn: PendingLauncherReplyTurn | null;
  messages: readonly ChatMessage[];
  currentTaskIds: readonly string[];
  streaming: boolean;
}): ReconcilePendingReplyOutcome {
  const { pendingTurn, messages, currentTaskIds, streaming } = params;
  if (!pendingTurn || streaming) return { kind: 'waiting' };

  const reply = findLatestVisibleTurnReply(messages, pendingTurn.baselineAssistantMessageId);
  const baselineSet = new Set(pendingTurn.baselineTaskIds);
  const spawnedNewTask = currentTaskIds.some((id) => !baselineSet.has(id));
  const dispatchedDuringTurn =
    spawnedNewTask ||
    pendingTurn.dispatchedTaskIds.length > 0 ||
    hasDispatchToolCall(reply?.tool_calls);

  // If the user replied inside an open Reply Card and Roger dispatched/messaged a thread,
  // auto-clear the Reply Card so the deck stays clean.
  if (pendingTurn.targetReplyCardId && dispatchedDuringTurn) {
    return {
      kind: 'auto_clear_card',
      cardId: pendingTurn.targetReplyCardId,
      replyMessageId: reply?.id ?? null
    };
  }

  if (!reply) {
    // Turn finished without producing a visible assistant reply (e.g. stopped/failed/cancelled).
    return dispatchedDuringTurn ? { kind: 'keep_echo' } : { kind: 'waiting' };
  }

  const content = reply.content.trim();
  if (!content) return { kind: 'keep_echo' };

  const entry: OrchReplyTurnEntry = {
    id: reply.id,
    promptText: pendingTurn.promptText,
    replyContent: content,
    model: reply.model ?? null,
    createdAt: reply.created_at || new Date().toISOString(),
    attachedThreads: [...pendingTurn.attachedThreads],
    artifactIds: [...pendingTurn.publishedArtifactIds]
  };

  // Replying inside an existing Reply Card without spawning/messaging a thread appends in-place.
  if (pendingTurn.targetReplyCardId) {
    return {
      kind: 'append_turn',
      cardId: pendingTurn.targetReplyCardId,
      entry
    };
  }

  if (
    shouldPromoteReplyToDeckCard({
      promptText: pendingTurn.promptText,
      replyContent: content,
      attachedThreads: pendingTurn.attachedThreads,
      spawnedOrMessagedTask: dispatchedDuringTurn,
      publishedArtifact: pendingTurn.publishedArtifactIds.length > 0
    })
  ) {
    return {
      kind: 'create_card',
      card: {
        id: reply.id,
        turns: [entry],
        attachedThreads: [...pendingTurn.attachedThreads],
        latestMessageId: reply.id,
        model: reply.model ?? null,
        createdAt: entry.createdAt ?? new Date().toISOString()
      }
    };
  }

  return { kind: 'keep_echo' };
}

/**
 * Format a user follow-up submitted inside an interactive Roger Reply Card so Roger
 * retains exact context of what the user is responding to even if background wakeups occurred.
 */
export function buildReplyCardFollowupPrompt(card: OrchReplyCard, replyText: string): string {
  const trimmed = replyText.trim();
  const latest = card.turns[card.turns.length - 1];
  if (!latest) return trimmed;

  const prevPrompt = clipText(latest.promptText, 220);
  const prevReply = latest.replyContent.trim().slice(0, 1400);

  const lines = ['[Replying to your Roger Reply Card]'];
  if (prevPrompt) {
    lines.push(`Previous prompt: ${prevPrompt}`);
  }
  lines.push(`Your previous reply:\n${prevReply}`);
  lines.push('');
  lines.push(`User reply:\n${trimmed}`);
  lines.push('');
  lines.push(
    'If the user is asking you to take action or start/update work, call `task_spawn` (with the right `task_class` and `model_tier`) or `task_send` and confirm in 1 short sentence. Otherwise answer directly.'
  );
  return lines.join('\n');
}
