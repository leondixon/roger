import { api, type CreateStandaloneChatBody } from '../api';
import { terminalStore } from './terminal.svelte';
import { isEditableElement } from '../clipboardPaste';
import { statusRefStore } from './statusRefs.svelte';
import { stripStatusRefs } from '../markdownInline';
import { isThreadBlocked } from '../threadBlocking';
import {
  groupArtifactVersions,
  pickPreferredArtifact,
  sortArtifactsNewestFirst,
  type ArtifactVersionGroup
} from '../orchestratorArtifacts';
import { isPlanDecision } from '../orchestratorPlanCard';
import type { OrchestratorFileTarget } from '../fileTarget';
import {
  appendQueuedFeedback,
  carryOverPlanDraft,
  planFileMoves,
  type PlanFileMove,
  createPlanDraft,
  decisionCardKey,
  findPreviousPlanDecision,
  mergePlanReply,
  mergePlanReplySnapshot,
  nextReplyAfter,
  type PlanDraft,
  type QueuedPlanFeedback
} from '../orchestratorPlanReplies';
import {
  nextSideChatAfterDiscard,
  sideChatsForDecision as filterSideChatsForDecision,
  upsertPlanSideChat as mergePlanSideChatIntoList
} from '../orchestratorPlanSideChats';
import {
  nextArtifactSideChatAfterDiscard,
  sideChatsForArtifact as filterSideChatsForArtifact,
  upsertArtifactSideChat as mergeArtifactSideChatIntoList
} from '../orchestratorArtifactSideChats';
import {
  archivedStandaloneChats as filterArchivedStandaloneChats,
  deriveStandaloneChatTitle,
  nextStandaloneChatAfterDiscard,
  openStandaloneChats as filterOpenStandaloneChats,
  upsertStandaloneChat as mergeStandaloneChatIntoList
} from '../orchestratorStandaloneChats';
import { isLiveTaskStatus } from '../orchestratorActivity';
import { keptTaskDetailIds, withoutToolOutput } from '../orchestratorRetention';
import { FAILED_THREADS_WINDOW_MS, type ThreadDismissals } from '../orchestratorThreadsHud';
import {
  hasPendingMergePushError,
  isTaskClosedOrMerging,
  shouldShowCompletedTaskInReviewDeck,
  type ReadOnlyFollowupSpawnPayload
} from '../orchestratorReviewMeta';
import { isAutoFixTask } from '../orchestratorAssignments';
import { groupSubthreads, isWaitingOnSubthreads, parentOf } from '../orchestratorSubthreads';
import {
  firstEchoLine,
  mergeAttachedThreads,
  reconcilePendingReplyTurn,
  type OrchReplyCard,
  type PendingLauncherReplyTurn
} from '../threadContext';
import type {
  ApprovalRequestRecord,
  AttachedContextItem,
  Attachment,
  Chat,
  ChatMessage,
  CreateOrchRoutingFeedbackRequest,
  CreateOrchRoutingFeedbackResponse,
  McpSetup,
  MergeBlockerInfo,
  MergeOrchestratorTaskRequest,
  AcceptOrchestratorTaskRequest,
  OrchActivitySummary,
  OrchArtifact,
  OrchArtifactSideChat,
  OrchArtifactSideChatAnchorKind,
  OrchArtifactSideChatEdit,
  OrchAutonomyMode,
  OrchDecision,
  OrchEvent,
  OrchLoopConfig,
  OrchPlanQuote,
  OrchPlanReply,
  OrchPlanSideChat,
  OrchPlanSideChatEdit,
  OrchResultsContinueMode,
  OrchRoutingFeedback,
  OrchSideChatQuote,
  OrchStandaloneChat,
  OrchTask,
  OrchTaskAcceptResponse,
  OrchTaskDetailResponse,
  OrchTaskMergeResponse,
  OrchestratorResetResponse,
  PermissionRequestEvent,
  PlanExplainerStatusState,
  ProjectRepoIndex,
  ResolvedRunTarget,
  SetTaskAutonomyResponse,
  StartTaskTestRunRequest,
  StartTaskTestRunResponse,
  TaskRunTargetsResponse,
  TaskTestRun,
  ToolCallRecord,
  UpdateOrchArtifactInput,
  UpdateOrchArtifactResponse
} from '../types';

export { pickPreferredArtifact };

export type OrchestratorDockView = 'recent' | 'history' | 'failed';

export interface PlanSideChatStreamState {
  streaming: boolean;
  content: string;
  thought: string;
  toolCalls: ToolCallRecord[];
  edits: OrchPlanSideChatEdit[];
  error: string | null;
}

export interface ArtifactSideChatStreamState {
  streaming: boolean;
  content: string;
  thought: string;
  toolCalls: ToolCallRecord[];
  edits: OrchArtifactSideChatEdit[];
  error: string | null;
}

export interface StandaloneChatStreamState {
  streaming: boolean;
  content: string;
  thought: string;
  toolCalls: ToolCallRecord[];
  error: string | null;
}

export type OrchestratorInspectorTarget =
  | { kind: 'artifact'; artifactId: string }
  | { kind: 'diff'; taskId: string; pathFilter?: string[] | null; filterLabel?: string | null }
  | { kind: 'guide'; taskId: string }
  | { kind: 'impact'; taskId: string }
  | { kind: 'activity'; taskId: string }
  | { kind: 'run'; taskId: string }
  | OrchestratorFileTarget
  | null;

export interface OrchestratorDiffFilter {
  taskId: string;
  paths: string[] | null;
  focusPath: string | null;
  label: string | null;
}

export interface SubthreadAsk {
  parent: OrchTask;
  taskIds: string[];
}

export type OrchDeckCard =
  | {
      key: string;
      kind: 'chat';
      task: null;
      chats: OrchStandaloneChat[];
      activeChat: OrchStandaloneChat | null;
    }
  | { key: string; kind: 'reply'; task: null; reply: OrchReplyCard }
  | { key: string; kind: 'results'; task: OrchTask; decision: OrchDecision }
  | {
      key: string;
      kind: 'decision';
      task: OrchTask | null;
      decision: OrchDecision;
      ask?: SubthreadAsk;
    }
  | {
      key: string;
      kind: 'permission';
      task: OrchTask | null;
      permission: PermissionRequestEvent;
      ask?: SubthreadAsk;
    }
  | {
      key: string;
      kind: 'approval';
      task: OrchTask | null;
      approval: ApprovalRequestRecord;
      ask?: SubthreadAsk;
    }
  | { key: string; kind: 'review'; task: OrchTask }
  | { key: string; kind: 'blocked'; task: OrchTask }
  | { key: string; kind: 'mcp_setup'; task: null; setup: McpSetup };

export const STANDALONE_CHAT_CARD_KEY = 'standalone_chat';

export function blockedCardKey(taskId: string): string {
  return `blocked:${taskId}`;
}

const ACK_STORAGE_KEY = 'roger.orchestrator.acknowledgedTaskIds';
const REPLY_CARDS_STORAGE_KEY = 'roger.orchestrator.replyCards.v1';
const DISMISSED_ENDED_STORAGE_KEY = 'roger.orchestrator.dismissedEndedTasks';
const TASK_DETAIL_LIMIT = 3;

interface PersistedReplyCardsPayload {
  chatId: string;
  cards: OrchReplyCard[];
}

function loadReplyCardsForChat(chatId: string | null): OrchReplyCard[] {
  if (!chatId) return [];
  try {
    const raw = localStorage.getItem(REPLY_CARDS_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as Partial<PersistedReplyCardsPayload> | null;
    if (!parsed || parsed.chatId !== chatId || !Array.isArray(parsed.cards)) return [];
    return parsed.cards.filter(
      (c): c is OrchReplyCard =>
        Boolean(c && typeof c.id === 'string' && Array.isArray(c.turns) && c.turns.length > 0)
    );
  } catch {
    return [];
  }
}

function saveReplyCardsForChat(chatId: string | null, cards: OrchReplyCard[]) {
  try {
    if (!chatId || cards.length === 0) {
      localStorage.removeItem(REPLY_CARDS_STORAGE_KEY);
      return;
    }
    const payload: PersistedReplyCardsPayload = {
      chatId,
      cards: cards.slice(0, 10)
    };
    localStorage.setItem(REPLY_CARDS_STORAGE_KEY, JSON.stringify(payload));
  } catch {
    // Ignore storage quota / private mode failures.
  }
}

function loadAcknowledgedTaskIds(): string[] {
  try {
    const raw = localStorage.getItem(ACK_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((v): v is string => typeof v === 'string') : [];
  } catch {
    return [];
  }
}

function saveAcknowledgedTaskIds(ids: string[]) {
  try {
    localStorage.setItem(ACK_STORAGE_KEY, JSON.stringify(ids.slice(-200)));
  } catch {
    // Ignore storage quota / private mode failures.
  }
}

function loadDismissedEndedTasks(): ThreadDismissals {
  try {
    const raw = localStorage.getItem(DISMISSED_ENDED_STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {};
    return Object.fromEntries(
      Object.entries(parsed).filter((entry): entry is [string, number] => Number.isFinite(entry[1]))
    );
  } catch {
    return {};
  }
}

function saveDismissedEndedTasks(dismissals: ThreadDismissals) {
  // A thread last updated before an older dismissal is outside the list's window anyway.
  const cutoff = Date.now() - FAILED_THREADS_WINDOW_MS;
  const recent = Object.entries(dismissals).filter(([, dismissedAt]) => dismissedAt >= cutoff);
  try {
    localStorage.setItem(DISMISSED_ENDED_STORAGE_KEY, JSON.stringify(Object.fromEntries(recent)));
  } catch {
    // Ignore storage quota / private mode failures.
  }
}

export interface OrchLiveActivity {
  activity: string;
  toolCalls: ToolCallRecord[];
  preview: string;
}

export function isOrchestratorTaskChatId(chatId: string | null | undefined): boolean {
  return Boolean(chatId && chatId.startsWith('otask_'));
}

function pickKeys<T>(record: Record<string, T>, keys: readonly string[]): Record<string, T> {
  return Object.fromEntries(Object.entries(record).filter(([key]) => keys.includes(key)));
}

function upsertById<T extends { id: string }>(list: T[], item: T, prepend = false): T[] {
  const idx = list.findIndex((entry) => entry.id === item.id);
  if (idx >= 0) {
    const next = list.slice();
    next[idx] = item;
    return next;
  }
  return prepend ? [item, ...list] : [...list, item];
}

/**
 * Titles are shown as plain text in too many places to strip at each, so status links are reduced
 * to their names on the way in.
 */
function withPlainTitle<T extends { title: string }>(item: T): T {
  const title = stripStatusRefs(item.title);
  return title === item.title ? item : { ...item, title };
}

function withPlainTitles(task: OrchTask): OrchTask {
  const plain = withPlainTitle(task);
  if (!plain.blocked_by?.some((b) => withPlainTitle(b) !== b)) return plain;
  return { ...plain, blocked_by: plain.blocked_by.map(withPlainTitle) };
}

/** A ready-to-ship thread's activity is a message for the user, so a finished turn keeps it. */
function finishedTurnActivity(task: OrchTask): string | null {
  return task.status === 'ready_to_ship' ? task.current_activity : null;
}

function upsertToolCall(list: ToolCallRecord[], tc: ToolCallRecord): ToolCallRecord[] {
  const idx = list.findIndex((entry) => entry.id === tc.id);
  if (idx >= 0) {
    const next = list.slice();
    next[idx] = tc;
    return next;
  }
  return [...list, tc];
}

/**
 * Isolated, event-driven Orchestrator state. Deliberately does not import `app.svelte.ts`
 * or `work.svelte.ts`: the Orchestrator manages its own tasks, decisions, and artifacts.
 */
class OrchestratorStore {
  chat = $state<Chat | null>(null);
  private taskList = $state<OrchTask[]>([]);
  private decisionList = $state<OrchDecision[]>([]);
  artifacts = $state<OrchArtifact[]>([]);
  pendingPermissions = $state<PermissionRequestEvent[]>([]);
  pendingApprovals = $state<ApprovalRequestRecord[]>([]);
  liveActivity = $state.raw<Record<string, OrchLiveActivity>>({});
  taskDetails = $state.raw<Record<string, OrchTaskDetailResponse>>({});
  taskDetailLoading = $state<Record<string, boolean>>({});
  taskDetailErrors = $state<Record<string, string | null>>({});
  activitySummaries = $state<Record<string, OrchActivitySummary>>({});
  activitySummaryLoading = $state<Record<string, boolean>>({});
  activitySummaryErrors = $state<Record<string, string | null>>({});
  decisionArtifactIds = $state<Record<string, string[]>>({});
  explainerStatusByDecision = $state<Record<string, PlanExplainerStatusState>>({});
  /** Counts merges seen by this window, so an open card can check again for conflicts. */
  completedMerges = $state(0);
  /** Plan documents read from workspace files, by artifact id. */
  loadedPlanText = $state<Record<string, string>>({});
  repoIndexes = $state.raw<ProjectRepoIndex[]>([]);
  repoIndexesLoaded = $state(false);
  repoIndexesLoading = $state(false);
  repoIndexesError = $state<string | null>(null);
  reindexingProjectIds = $state<Record<string, boolean>>({});
  refiningProjectIds = $state<Record<string, boolean>>({});
  taskModifiedFiles = $state<Record<string, string[]>>({});
  taskAddedFiles = $state<Record<string, string[]>>({});
  taskTestRuns = $state<Record<string, TaskTestRun>>({});
  taskRunTargets = $state<
    Record<string, { key: string; cwd: string | null; targets: ResolvedRunTarget[] }>
  >({});
  /** Ephemeral last exit code per `.sh` artifact ID so chips reflect clean runs back on cards. */
  artifactScriptExitCodes = $state<Record<string, number>>({});
  routingFeedback = $state<OrchRoutingFeedback[]>([]);
  routingFeedbackLoaded = $state(false);
  routingFeedbackLoading = $state(false);

  planReplies = $state<OrchPlanReply[]>([]);
  planSideChats = $state<OrchPlanSideChat[]>([]);
  activeSideChatByDecision = $state<Record<string, string | null>>({});
  sideChatOpenByDecision = $state<Record<string, boolean>>({});
  planSideChatStreams = $state<Record<string, PlanSideChatStreamState>>({});
  planSideChatDrafts = $state<Record<string, string>>({});
  artifactSideChats = $state<OrchArtifactSideChat[]>([]);
  activeSideChatByArtifact = $state<Record<string, string | null>>({});
  sideChatOpenByArtifact = $state<Record<string, boolean>>({});
  artifactSideChatStreams = $state<Record<string, ArtifactSideChatStreamState>>({});
  artifactSideChatDrafts = $state<Record<string, string>>({});
  standaloneChats = $state<OrchStandaloneChat[]>([]);
  activeStandaloneChatId = $state<string | null>(null);
  standaloneChatOpen = $state<boolean>(false);
  standaloneChatStreams = $state<Record<string, StandaloneChatStreamState>>({});
  standaloneChatDrafts = $state<Record<string, string>>({});
  planReplyProgress = $state<Record<string, { activity: string | null; preview: string }>>({});
  /** Unsent Plan and Decision Card input by decision id, so switching cards loses nothing. */
  planDrafts = $state<Record<string, PlanDraft>>({});
  movePendingFiles: ((moves: PlanFileMove[]) => void) | null = null;
  onErrorToast: ((message: string) => void) | null = null;
  planReplyDrafts = $state<Record<string, string>>({});
  /** Feedback sent while a reply was working, by reply id; goes out when that turn ends. */
  planReplyQueue = $state<Record<string, QueuedPlanFeedback>>({});
  /** Reply being read inside its Plan Card, by decision id; absent means the plan itself. */
  planReplyView = $state<Record<string, string>>({});
  planSorting = $state<Record<string, boolean>>({});
  planSectionJump = $state<{ decisionId: string; heading: string | null } | null>(null);

  loaded = $state(false);
  loading = $state(false);
  error = $state<string | null>(null);
  resetting = $state(false);
  autonomyBusyTaskIds = $state<Record<string, boolean>>({});
  loopBusyTaskIds = $state<Record<string, boolean>>({});

  threadsDrawerOpen = $state(false);
  threadsDockCollapsed = $state(false);
  threadsDockNarrow = $state(false);
  threadsDockView = $state<OrchestratorDockView>('recent');
  threadsDockHasRecent = $state(false);
  activeCardKey = $state<string | null>(null);
  blockedCardTaskId = $state<string | null>(null);
  selectedTaskId = $state<string | null>(null);
  modalTarget = $state<OrchestratorInspectorTarget>(null);
  diffFilter = $state<OrchestratorDiffFilter | null>(null);
  artifactsListOpen = $state(false);
  acknowledgedTaskIds = $state<string[]>(loadAcknowledgedTaskIds());
  dismissedEndedTasks = $state<ThreadDismissals>(loadDismissedEndedTasks());
  replyCards = $state<OrchReplyCard[]>([]);
  pendingReplyTurns = $state<PendingLauncherReplyTurn[]>([]);
  mcpSetups = $state<McpSetup[]>([]);
  lastLaunchEcho = $state<string | null>(null);
  dispatchSubmitting = $state(false);
  dispatchSeq = $state(0);

  private replyCardsChatId: string | null = null;
  private recentlySupersededResultsCard: { taskId: string; at: number } | null = null;
  /** Events seen per setup, so a slower request never overwrites newer state. */
  private mcpSetupEvents = new Map<string, number>();
  /** The launcher turn that opened a setup card: its reply must not take the card's place. */
  private mcpSetupTurnMs: number | null = null;
  private replyTurnSeq = 0;

  private lastInteractionAt = 0;
  private chatTaskMap = new Map<string, string>();
  private refreshPromise: Promise<Chat | null> | null = null;
  private repoIndexPromise: Promise<ProjectRepoIndex[]> | null = null;
  private repoIndexProjectSet: string | null = null;
  private recentDetailIds: string[] = [];
  private planTextRequests = new Set<string>();
  private runTargetsRequests = new Map<string, Promise<TaskRunTargetsResponse | null>>();
  private activitySummaryRequests = new Map<
    string,
    { token: symbol; promise: Promise<OrchActivitySummary | null> }
  >();
  private planSideChatAborts = new Map<string, AbortController>();
  private artifactSideChatAborts = new Map<string, AbortController>();
  private standaloneChatAborts = new Map<string, AbortController>();

  get tasks(): OrchTask[] {
    return this.taskList;
  }

  set tasks(list: OrchTask[]) {
    this.taskList = list.map(withPlainTitles);
  }

  get decisions(): OrchDecision[] {
    return this.decisionList;
  }

  set decisions(list: OrchDecision[]) {
    this.decisionList = list.map(withPlainTitle);
  }

  // --- Derived views -----------------------------------------------------------

  taskById = $derived.by((): Record<string, OrchTask> => {
    const map: Record<string, OrchTask> = {};
    for (const task of this.tasks) map[task.id] = task;
    return map;
  });

  flaggedTaskIds = $derived.by((): Set<string> => {
    const ids = new Set<string>();
    for (const item of this.routingFeedback) {
      if (item.task_id) ids.add(item.task_id);
    }
    return ids;
  });

  // Set only by a user pressing a Review guide control; generating a guide costs an AI call.
  reviewGuideRequest = $state<string | null>(null);
  reviewGuideRevision = $state(0);

  artifactById = $derived.by((): Record<string, OrchArtifact> => {
    const map: Record<string, OrchArtifact> = {};
    for (const artifact of this.artifacts) map[artifact.id] = artifact;
    return map;
  });

  pendingDecisions = $derived(this.decisions.filter((d) => d.status === 'pending'));

  private threadGroups = $derived(groupSubthreads(this.tasks));

  /** why: Threads as the user counts them: a parent and its sub-threads are one. */
  topLevelTasks = $derived(this.threadGroups.topLevel);

  subthreadsByParent = $derived(this.threadGroups.byParent);

  runningTasks = $derived(this.tasks.filter((t) => t.status === 'running'));

  liveTasks = $derived(
    this.topLevelTasks.filter((t) => isLiveTaskStatus(t.status) || isWaitingOnSubthreads(t))
  );

  pausedTasks = $derived(
    this.topLevelTasks.filter(
      (t) =>
        (t.status === 'paused' ||
          (t.status === 'queued' && !t.queue_reason && !t.compute_paused_at)) &&
        !isWaitingOnSubthreads(t) &&
        !isThreadBlocked(t)
    )
  );

  blockedTasks = $derived(this.tasks.filter(isThreadBlocked));

  mergeQueuedTasks = $derived(
    this.tasks.filter(
      (t) => Boolean(t.merge_queued) && t.status !== 'testing' && t.status !== 'shipping'
    )
  );

  needsAttentionTasks = $derived.by((): OrchTask[] => {
    const attentionIds = new Set<string>();
    for (const t of this.tasks) {
      if (t.status === 'needs_approval' || (t.status === 'needs_decision' && !isThreadBlocked(t))) {
        attentionIds.add(t.id);
      }
    }
    for (const d of this.pendingDecisions) {
      const task = this.taskById[d.task_id];
      if (!isThreadBlocked(task) && !(task && isLiveTaskStatus(task.status))) {
        attentionIds.add(d.task_id);
      }
    }
    for (const p of this.pendingPermissions) {
      const tid = this.taskIdForChatId(p.chat_id);
      if (tid) attentionIds.add(tid);
    }
    for (const a of this.pendingApprovals) {
      const tid = this.taskIdForChatId(a.chat_id);
      if (tid) attentionIds.add(tid);
    }
    return this.tasks.filter((t) => attentionIds.has(t.id));
  });

  completedTasks = $derived(this.tasks.filter((t) => t.status === 'completed'));

  unacknowledgedCompletedTasks = $derived.by((): OrchTask[] => {
    const ack = new Set(this.acknowledgedTaskIds);
    const blockedIds = new Set<string>();
    for (const d of this.pendingDecisions) {
      const task = this.taskById[d.task_id];
      if (!task || !isLiveTaskStatus(task.status)) blockedIds.add(d.task_id);
    }
    for (const p of this.pendingPermissions) {
      const tid = this.taskIdForChatId(p.chat_id);
      if (tid) blockedIds.add(tid);
    }
    for (const a of this.pendingApprovals) {
      const tid = this.taskIdForChatId(a.chat_id);
      if (tid) blockedIds.add(tid);
    }
    // why: A sub-thread's result is judged on its parent's card.
    return this.topLevelTasks.filter((t) =>
      shouldShowCompletedTaskInReviewDeck(t, ack, blockedIds)
    );
  });

  deckCards = $derived.by((): OrchDeckCard[] => {
    const cards: OrchDeckCard[] = [];
    const asks = new Map<string, SubthreadAsk>();
    const pushAsk = (card: Extract<OrchDeckCard, { ask?: SubthreadAsk }>) => {
      const parent = parentOf(card.task, this.taskById);
      if (!parent || !card.task) {
        cards.push(card);
        return;
      }
      const shown = asks.get(parent.id);
      if (shown) {
        shown.taskIds.push(card.task.id);
        return;
      }
      const ask: SubthreadAsk = { parent, taskIds: [card.task.id] };
      asks.set(parent.id, ask);
      cards.push({ ...card, ask });
    };
    if (this.standaloneChatOpen) {
      cards.push({
        key: STANDALONE_CHAT_CARD_KEY,
        kind: 'chat',
        task: null,
        chats: this.openStandaloneChats,
        activeChat: this.activeStandaloneChat
      });
    }
    for (const reply of this.replyCards) {
      cards.push({
        key: `reply:${reply.id}`,
        kind: 'reply',
        task: null,
        reply
      });
    }
    for (const setup of this.mcpSetups) {
      cards.push({ key: `mcp_setup:${setup.id}`, kind: 'mcp_setup', task: null, setup });
    }
    const tasksWithActiveNonResultsDecision = new Set(
      this.pendingDecisions
        .filter((d) => {
          if (d.kind === 'results') return false;
          const task = this.taskById[d.task_id];
          return !isThreadBlocked(task) && !(task && isLiveTaskStatus(task.status));
        })
        .map((d) => d.task_id)
    );
    for (const decision of this.pendingDecisions) {
      const task = this.taskById[decision.task_id] ?? null;
      if (isThreadBlocked(task) || (task && isLiveTaskStatus(task.status))) continue;
      const key = decisionCardKey(decision.id);
      if (decision.kind === 'results') {
        if (tasksWithActiveNonResultsDecision.has(decision.task_id)) continue;
        if (task) cards.push({ key, kind: 'results', task, decision });
      } else {
        pushAsk({ key, kind: 'decision', task, decision });
      }
    }
    for (const permission of this.pendingPermissions) {
      const tid = this.taskIdForChatId(permission.chat_id);
      pushAsk({
        key: `permission:${permission.id}`,
        kind: 'permission',
        task: tid ? (this.taskById[tid] ?? null) : null,
        permission
      });
    }
    for (const approval of this.pendingApprovals) {
      const tid = this.taskIdForChatId(approval.chat_id);
      pushAsk({
        key: `approval:${approval.id}`,
        kind: 'approval',
        task: tid ? (this.taskById[tid] ?? null) : null,
        approval
      });
    }
    for (const task of this.unacknowledgedCompletedTasks) {
      if (isThreadBlocked(task)) continue;
      cards.push({
        key: `review:${task.id}`,
        kind: 'review',
        task
      });
    }
    const held = this.blockedCardTaskId ? this.taskById[this.blockedCardTaskId] : undefined;
    if (held && isThreadBlocked(held)) {
      cards.push({ key: blockedCardKey(held.id), kind: 'blocked', task: held });
    }
    return cards;
  });

  failedTasks = $derived(
    this.tasks.filter((t) => t.status === 'failed' || t.status === 'cancelled')
  );

  attentionCount = $derived(this.deckCards.length);

  threadsDockExpanded = $derived(
    this.threadsDockNarrow
      ? this.threadsDrawerOpen
      : !this.threadsDockCollapsed &&
          (this.threadsDockHasRecent || this.threadsDockView !== 'recent')
  );

  toggleThreadsDock() {
    if (this.threadsDockNarrow) {
      this.threadsDrawerOpen = !this.threadsDrawerOpen;
      if (!this.threadsDrawerOpen) {
        this.threadsDockView = 'recent';
      } else if (!this.threadsDockHasRecent) {
        this.threadsDockView = 'history';
      }
      return;
    }
    if (this.threadsDockExpanded) {
      this.threadsDockCollapsed = true;
      this.threadsDockView = 'recent';
      this.threadsDrawerOpen = false;
      return;
    }
    this.threadsDockCollapsed = false;
    if (!this.threadsDockHasRecent) {
      this.threadsDockView = 'history';
    }
  }

  artifactsByTask = $derived.by((): Record<string, OrchArtifact[]> => {
    const grouped: Record<string, OrchArtifact[]> = {};
    for (const artifact of this.artifacts) {
      if (!grouped[artifact.task_id]) grouped[artifact.task_id] = [];
      grouped[artifact.task_id].push(artifact);
    }
    const map: Record<string, OrchArtifact[]> = {};
    for (const [taskId, list] of Object.entries(grouped)) {
      map[taskId] = sortArtifactsNewestFirst(list);
    }
    return map;
  });

  artifactGroupsByTask = $derived.by((): Record<string, ArtifactVersionGroup[]> =>
    Object.fromEntries(
      Object.entries(this.artifactsByTask).map(([taskId, list]) => [
        taskId,
        groupArtifactVersions(list)
      ])
    )
  );

  artifactsByDecision = $derived.by((): Record<string, OrchArtifact[]> => {
    const grouped: Record<string, OrchArtifact[]> = {};
    for (const artifact of this.artifacts) {
      if (!artifact.decision_id) continue;
      if (!grouped[artifact.decision_id]) grouped[artifact.decision_id] = [];
      grouped[artifact.decision_id].push(artifact);
    }
    for (const [decisionId, ids] of Object.entries(this.decisionArtifactIds)) {
      if (!grouped[decisionId]) grouped[decisionId] = [];
      for (const id of ids) {
        const art = this.artifactById[id];
        if (art) grouped[decisionId].push(art);
      }
    }
    const map: Record<string, OrchArtifact[]> = {};
    for (const [decisionId, list] of Object.entries(grouped)) {
      map[decisionId] = sortArtifactsNewestFirst(list);
    }
    return map;
  });

  // --- Helpers -----------------------------------------------------------------

  taskIdForChatId(chatId: string | null | undefined): string | null {
    if (!chatId) return null;
    if (this.taskById[chatId]) return chatId;
    const mapped = this.chatTaskMap.get(chatId);
    if (mapped) return mapped;
    if (chatId.startsWith('otask_')) {
      const stripped = chatId.slice('otask_'.length);
      if (this.taskById[stripped]) return stripped;
      return stripped || null;
    }
    return null;
  }

  private rememberTaskChat(chatId: string | null | undefined, taskId: string | null | undefined) {
    if (chatId && taskId) {
      this.chatTaskMap.set(chatId, taskId);
    }
  }

  markInteraction() {
    this.lastInteractionAt = Date.now();
  }

  beginDispatch() {
    this.dispatchSubmitting = true;
    this.dispatchSeq += 1;
  }

  endDispatchSubmit() {
    this.dispatchSubmitting = false;
  }

  // --- Loading & lifecycle -----------------------------------------------------

  async ensureLoaded(): Promise<Chat | null> {
    if (this.loaded && this.chat) {
      void this.refresh();
      return this.chat;
    }
    return this.refresh();
  }

  async refresh(): Promise<Chat | null> {
    if (this.refreshPromise) return this.refreshPromise;
    this.loading = !this.loaded;
    this.error = null;
    const promise = (async () => {
      try {
        const [snap] = await Promise.all([
          api.getOrchestrator(),
          // Setup cards are optional: the rest of the Orchestrator still loads without them.
          this.loadMcpSetups().catch((e: unknown) => console.warn('MCP setups not loaded', e))
        ]);
        this.chat = snap.chat;
        this.syncReplyCardsStorage(snap.chat?.id ?? null);
        this.tasks = snap.tasks ?? [];
        for (const task of this.tasks) {
          // A merge blocked while disconnected sends no event, and the earlier Merge click still hides the card.
          if (task.status === 'ready_to_ship' && !isTaskClosedOrMerging(task)) {
            this.unacknowledgeTask(task.id);
          }
        }
        this.decisions = snap.decisions ?? [];
        this.artifacts = snap.artifacts ?? [];
        this.planReplies = mergePlanReplySnapshot(this.planReplies, snap.plan_replies ?? []);
        this.planSideChats = (snap.plan_side_chats ?? []).reduce<OrchPlanSideChat[]>(
          (acc, chat) => mergePlanSideChatIntoList(acc, chat),
          []
        );
        if (snap.standalone_chats !== undefined) {
          let merged: OrchStandaloneChat[] = [];
          for (const chat of snap.standalone_chats) {
            if (chat.status !== 'discarded') {
              merged = mergeStandaloneChatIntoList(merged, chat);
            }
          }
          this.standaloneChats = merged;
          const open = this.openStandaloneChats;
          if (
            this.activeStandaloneChatId &&
            !open.some((c) => c.id === this.activeStandaloneChatId)
          ) {
            this.activeStandaloneChatId = open[open.length - 1]?.id ?? null;
          }
        }
        for (const reply of this.planReplies) {
          if (!reply.working) this.clearPlanReplyProgress(reply.id);
          void this.sendQueuedPlanReply(reply.id);
        }
        for (const decision of this.decisions) {
          if (decision.status === 'pending') this.carryPlanDraft(decision);
        }
        // The snapshot only speaks for threads; other requests arrive through the shared lists,
        // which also answer the ones a saved rule covers.
        this.pendingPermissions = [
          ...(snap.pending_permissions ?? []).filter((p) => isOrchestratorTaskChatId(p.chat_id)),
          ...this.pendingPermissions.filter((p) => !isOrchestratorTaskChatId(p.chat_id))
        ];
        this.pendingApprovals = [
          ...(snap.pending_approvals ?? []).filter(
            (a) => a.status === 'pending' && isOrchestratorTaskChatId(a.chat_id)
          ),
          ...this.pendingApprovals.filter((a) => !isOrchestratorTaskChatId(a.chat_id))
        ];

        const taskIds = new Set(this.tasks.map((t) => t.id));
        const nextLive: Record<string, OrchLiveActivity> = {};
        for (const [tid, entry] of Object.entries(this.liveActivity)) {
          if (taskIds.has(tid)) nextLive[tid] = entry;
        }
        const nextModified: Record<string, string[]> = {};
        const nextAdded: Record<string, string[]> = {};
        if (snap.live_task_activity) {
          for (const [tid, telemetry] of Object.entries(snap.live_task_activity)) {
            if (!taskIds.has(tid)) continue;
            const prev = nextLive[tid];
            const mergedTools =
              telemetry.tool_calls && telemetry.tool_calls.length > 0
                ? telemetry.tool_calls.map(withoutToolOutput)
                : (prev?.toolCalls ?? []);
            nextLive[tid] = {
              activity: telemetry.activity || prev?.activity || '',
              toolCalls: mergedTools,
              preview: prev?.preview ?? ''
            };
            if (telemetry.modified_files && telemetry.modified_files.length > 0) {
              nextModified[tid] = telemetry.modified_files;
            }
            if (telemetry.added_files && telemetry.added_files.length > 0) {
              nextAdded[tid] = telemetry.added_files;
            }
          }
        }
        this.liveActivity = nextLive;
        this.taskModifiedFiles = nextModified;
        this.taskAddedFiles = nextAdded;

        if (this.selectedTaskId && !taskIds.has(this.selectedTaskId)) {
          this.selectedTaskId = null;
        }
        if (this.modalTarget) {
          const target = this.modalTarget;
          if (target.kind === 'artifact') {
            const exists = this.artifacts.some((a) => a.id === target.artifactId);
            if (!exists) this.closeModal();
          } else if (target.taskId && !taskIds.has(target.taskId)) {
            this.closeModal();
          }
        }

        this.loaded = true;
        return snap.chat;
      } catch (e: unknown) {
        this.error = e instanceof Error ? e.message : 'Failed to load the Orchestrator';
        return null;
      } finally {
        this.loading = false;
        this.refreshPromise = null;
      }
    })();
    this.refreshPromise = promise;
    return promise;
  }

  private inspectedTaskIds(): Set<string> {
    const ids = new Set<string>();
    for (const target of [this.modalTarget]) {
      if (!target) continue;
      const taskId =
        target.kind === 'artifact'
          ? this.artifactById[target.artifactId]?.task_id
          : target.taskId;
      if (taskId) ids.add(taskId);
    }
    return ids;
  }

  private evictTaskDetails() {
    this.recentDetailIds = keptTaskDetailIds(
      this.recentDetailIds,
      this.inspectedTaskIds(),
      TASK_DETAIL_LIMIT
    );
    this.taskDetails = pickKeys(this.taskDetails, this.recentDetailIds);
    this.taskDetailLoading = pickKeys(this.taskDetailLoading, this.recentDetailIds);
    this.taskDetailErrors = pickKeys(this.taskDetailErrors, this.recentDetailIds);
  }

  async loadTaskDetail(taskId: string): Promise<OrchTaskDetailResponse | null> {
    this.recentDetailIds = [taskId, ...this.recentDetailIds.filter((id) => id !== taskId)];
    this.taskDetailLoading = { ...this.taskDetailLoading, [taskId]: true };
    this.taskDetailErrors = { ...this.taskDetailErrors, [taskId]: null };
    try {
      const detail = await api.getOrchestratorTask(taskId);
      this.taskDetails = { ...this.taskDetails, [taskId]: detail };
      this.tasks = upsertById(this.tasks, detail.task);
      for (const decision of detail.decisions ?? []) {
        this.decisions = upsertById(this.decisions, decision);
      }
      for (const artifact of detail.artifacts ?? []) {
        this.artifacts = upsertById(this.artifacts, artifact);
      }
      return detail;
    } catch (e: unknown) {
      this.taskDetailErrors = {
        ...this.taskDetailErrors,
        [taskId]: e instanceof Error ? e.message : 'Failed to load task activity'
      };
      return null;
    } finally {
      this.taskDetailLoading = { ...this.taskDetailLoading, [taskId]: false };
      this.evictTaskDetails();
    }
  }

  async loadTaskActivitySummary(
    taskId: string,
    opts?: { refresh?: boolean }
  ): Promise<OrchActivitySummary | null> {
    if (!opts?.refresh) {
      const existingReq = this.activitySummaryRequests.get(taskId);
      if (existingReq) return existingReq.promise;
    }
    this.activitySummaryLoading = { ...this.activitySummaryLoading, [taskId]: true };
    this.activitySummaryErrors = { ...this.activitySummaryErrors, [taskId]: null };
    const token = Symbol(taskId);
    const reqPromise = (async () => {
      try {
        const summary = await api.getOrchestratorTaskActivitySummary(taskId, opts);
        this.activitySummaries = { ...this.activitySummaries, [taskId]: summary };
        return summary;
      } catch (e: unknown) {
        this.activitySummaryErrors = {
          ...this.activitySummaryErrors,
          [taskId]: e instanceof Error ? e.message : 'Failed to summarize thread activity'
        };
        return null;
      } finally {
        if (this.activitySummaryRequests.get(taskId)?.token === token) {
          this.activitySummaryRequests.delete(taskId);
          this.activitySummaryLoading = { ...this.activitySummaryLoading, [taskId]: false };
        }
      }
    })();
    this.activitySummaryRequests.set(taskId, { token, promise: reqPromise });
    return reqPromise;
  }

  async resetSession(): Promise<OrchestratorResetResponse> {
    this.resetting = true;
    try {
      const res = await api.resetOrchestrator();
      this.chat = res.chat;
      this.replyCards = [];
      this.pendingReplyTurns = [];
      this.replyCardsChatId = res.chat?.id ?? null;
      saveReplyCardsForChat(this.replyCardsChatId, []);
      this.liveActivity = {};
      this.taskDetails = {};
      this.recentDetailIds = [];
      this.activitySummaries = {};
      this.activitySummaryLoading = {};
      this.activitySummaryErrors = {};
      this.activitySummaryRequests.clear();
      this.taskTestRuns = {};
      this.taskRunTargets = {};
      this.runTargetsRequests.clear();
      this.decisionArtifactIds = {};
      this.explainerStatusByDecision = {};
      this.loadedPlanText = {};
      this.planReplies = [];
      this.stopAllPlanSideChatStreams();
      this.stopAllArtifactSideChatStreams();
      this.stopAllStandaloneChatStreams();
      this.planSideChats = [];
      this.activeSideChatByDecision = {};
      this.sideChatOpenByDecision = {};
      this.planSideChatStreams = {};
      this.planSideChatDrafts = {};
      this.artifactSideChats = [];
      this.activeSideChatByArtifact = {};
      this.sideChatOpenByArtifact = {};
      this.artifactSideChatStreams = {};
      this.artifactSideChatDrafts = {};
      this.standaloneChatOpen = false;
      this.standaloneChatStreams = {};
      this.standaloneChatDrafts = {};
      this.planReplyProgress = {};
      this.planDrafts = {};
      this.planReplyDrafts = {};
      this.planReplyQueue = {};
      this.planReplyView = {};
      this.planSorting = {};
      this.planSectionJump = null;
      this.selectedTaskId = null;
      this.activeCardKey = null;
      this.recentlySupersededResultsCard = null;
      this.blockedCardTaskId = null;
      this.modalTarget = null;
      this.diffFilter = null;
      this.artifactsListOpen = false;
      this.dispatchSubmitting = false;
      void this.refresh();
      return res;
    } finally {
      this.resetting = false;
    }
  }

  syncChat(chat: Chat) {
    if (!chat.is_orchestrator || chat.archived) return;
    if (!this.chat || this.chat.id === chat.id) {
      this.chat = chat;
      this.syncReplyCardsStorage(chat.id);
    }
  }

  // --- Interactive Roger Reply Cards ------------------------------------------

  private syncReplyCardsStorage(chatId: string | null) {
    if (!chatId || this.replyCardsChatId === chatId) return;
    this.replyCardsChatId = chatId;
    this.replyCards = loadReplyCardsForChat(chatId);
  }

  /** why: questions are answered in the order sent, so the oldest pending one is being answered. */
  get answeringReplyTurn(): PendingLauncherReplyTurn | null {
    return this.pendingReplyTurns[0] ?? null;
  }

  beginLauncherTurn(params: {
    targetReplyCardId?: string | null;
    promptText: string;
    attachedThreads: AttachedContextItem[];
  }): string {
    const id = `turn-${Date.now()}-${++this.replyTurnSeq}`;
    this.pendingReplyTurns = [
      ...this.pendingReplyTurns,
      {
        id,
        userMessageId: null,
        targetReplyCardId: params.targetReplyCardId ?? null,
        submittedAtMs: Date.now(),
        promptText: params.promptText,
        attachedThreads: [...params.attachedThreads],
        publishedArtifactIds: []
      }
    ];
    return id;
  }

  bindReplyTurn(turnId: string, userMessageId: string) {
    this.pendingReplyTurns = this.pendingReplyTurns.map((t) =>
      t.id === turnId ? { ...t, userMessageId } : t
    );
  }

  cancelPendingReplyTurn(turnId: string | null = this.answeringReplyTurn?.id ?? null) {
    if (!this.pendingReplyTurns.some((t) => t.id === turnId)) return;
    this.pendingReplyTurns = this.pendingReplyTurns.filter((t) => t.id !== turnId);
  }

  /** why: its stream has ended for good, so a turn still waiting can never be answered. */
  finishReplyTurn(turnId: string, messages: readonly ChatMessage[]) {
    if (this.reconcilePendingReply(turnId, messages) === 'waiting') {
      this.cancelPendingReplyTurn(turnId);
    }
  }

  /** why: after a restart nothing is streaming, so a saved question without a reply never gets one. */
  finishAskedReplyTurns(messages: readonly ChatMessage[]) {
    for (const turn of this.pendingReplyTurns) {
      if (turn.userMessageId) this.finishReplyTurn(turn.id, messages);
    }
  }

  private attachArtifactToPendingReply(artifactId: string) {
    const turn = this.answeringReplyTurn;
    if (!turn || turn.publishedArtifactIds.includes(artifactId)) return;
    this.pendingReplyTurns = this.pendingReplyTurns.map((t) =>
      t.id === turn.id
        ? { ...t, publishedArtifactIds: [...t.publishedArtifactIds, artifactId] }
        : t
    );
  }

  openBlockedCard(taskId: string) {
    this.blockedCardTaskId = taskId;
    this.activeCardKey = blockedCardKey(taskId);
  }

  dismissBlockedCard() {
    this.blockedCardTaskId = null;
  }

  dismissReplyCard(cardId: string) {
    if (!this.replyCards.some((c) => c.id === cardId)) return;
    const next = this.replyCards.filter((c) => c.id !== cardId);
    this.replyCards = next;
    saveReplyCardsForChat(this.chat?.id ?? this.replyCardsChatId, next);
    if (this.pendingReplyTurns.some((t) => t.targetReplyCardId === cardId)) {
      this.pendingReplyTurns = this.pendingReplyTurns.filter((t) => t.targetReplyCardId !== cardId);
    }
  }

  reconcilePendingReplies(messages: readonly ChatMessage[]) {
    for (const turn of this.pendingReplyTurns) this.reconcilePendingReply(turn.id, messages);
  }

  reconcilePendingReply(
    turnId: string,
    messages: readonly ChatMessage[]
  ): 'waiting' | 'created' | 'appended' | 'auto_cleared' | 'echo' {
    const turn = this.pendingReplyTurns.find((t) => t.id === turnId);
    if (!turn) return 'waiting';

    const outcome = reconcilePendingReplyTurn({ pendingTurn: turn, messages });

    if (outcome.kind === 'waiting') return 'waiting';

    this.cancelPendingReplyTurn(turn.id);

    if (outcome.kind === 'auto_clear_card') {
      this.dismissReplyCard(outcome.cardId);
      return 'auto_cleared';
    }

    if (outcome.kind === 'append_turn') {
      const idx = this.replyCards.findIndex((c) => c.id === outcome.cardId);
      if (idx >= 0) {
        const prev = this.replyCards[idx];
        const alreadyHas = prev.turns.some((t) => t.id === outcome.entry.id);
        const updated: OrchReplyCard = {
          ...prev,
          turns: alreadyHas ? prev.turns : [...prev.turns, outcome.entry],
          attachedThreads: mergeAttachedThreads(prev.attachedThreads, outcome.entry.attachedThreads),
          latestMessageId: outcome.entry.id,
          model: outcome.entry.model ?? prev.model
        };
        const next = this.replyCards.slice();
        next[idx] = updated;
        this.replyCards = next;
        saveReplyCardsForChat(this.chat?.id ?? this.replyCardsChatId, next);
        this.focusReplyCard(updated.id, turn);
        return 'appended';
      }
      // Fallback if target card was dismissed mid-flight: create a fresh card with the answer
      const created: OrchReplyCard = {
        id: outcome.entry.id,
        turns: [outcome.entry],
        attachedThreads: [...outcome.entry.attachedThreads],
        latestMessageId: outcome.entry.id,
        model: outcome.entry.model,
        createdAt: outcome.entry.createdAt ?? new Date().toISOString()
      };
      const next = [created, ...this.replyCards.filter((c) => c.id !== created.id)].slice(0, 10);
      this.replyCards = next;
      saveReplyCardsForChat(this.chat?.id ?? this.replyCardsChatId, next);
      this.focusReplyCard(created.id, turn);
      return 'created';
    }

    if (outcome.kind === 'create_card') {
      void this.seedStandaloneChatFromReply(outcome.card, turn);
      return 'created';
    }

    return 'echo';
  }

  private focusReplyCard(cardId: string, turn: PendingLauncherReplyTurn) {
    if (this.mcpSetupTurnMs === turn.submittedAtMs) return;
    this.activeCardKey = `reply:${cardId}`;
  }

  // --- MCP Setup Cards ---------------------------------------------------------

  async loadMcpSetups() {
    const seen = new Map(this.mcpSetupEvents);
    const loaded = await api.listMcpSetups();
    const changed = (id: string) => this.mcpSetupEvents.get(id) !== seen.get(id);
    this.mcpSetups = [
      ...loaded.filter((s) => !changed(s.id)),
      ...this.mcpSetups.filter((s) => changed(s.id))
    ].sort((a, b) => a.created_at.localeCompare(b.created_at));
  }

  upsertMcpSetup(setup: McpSetup) {
    this.mcpSetups = upsertById(this.mcpSetups, setup);
  }

  removeMcpSetup(id: string) {
    this.mcpSetups = this.mcpSetups.filter((s) => s.id !== id);
  }

  /** Runs a card request and applies its answer, unless an event already brought a newer one. */
  async mcpAction(id: string, request: () => Promise<McpSetup>) {
    const seen = this.mcpSetupEvents.get(id);
    const setup = await request();
    if (this.mcpSetupEvents.get(id) === seen) this.upsertMcpSetup(setup);
  }

  async openMcpSetup(query: string) {
    const setup = await api.createMcpSetup({ query });
    if (!this.mcpSetupEvents.has(setup.id)) this.upsertMcpSetup(setup);
    this.activeCardKey = `mcp_setup:${setup.id}`;
  }

  /** The user just asked for a new card, so show it unless they are typing in another. */
  private focusNewMcpSetup(id: string) {
    this.mcpSetupTurnMs = this.answeringReplyTurn?.submittedAtMs ?? this.mcpSetupTurnMs;
    const focused = typeof document === 'undefined' ? null : document.activeElement;
    if (isEditableElement(focused) && focused?.closest('.deck-shell')) return;
    this.activeCardKey = `mcp_setup:${id}`;
  }

  // --- Repo Index & Telemetry --------------------------------------------------

  upsertRepoIndex(index: ProjectRepoIndex) {
    const idx = this.repoIndexes.findIndex((item) => item.project_id === index.project_id);
    if (idx >= 0) {
      const next = this.repoIndexes.slice();
      next[idx] = index;
      this.repoIndexes = next;
    } else {
      this.repoIndexes = [...this.repoIndexes, index];
    }
    this.repoIndexesLoaded = true;
  }

  syncRepoIndexes(projectSet: string) {
    if (projectSet === this.repoIndexProjectSet && !this.repoIndexesError) return;
    this.repoIndexProjectSet = projectSet;
    // why: a request already in flight may predate this change, so ask again once it settles.
    if (this.repoIndexPromise) void this.repoIndexPromise.then(() => this.loadRepoIndexes());
    else void this.loadRepoIndexes();
  }

  async loadRepoIndexes(force = false): Promise<ProjectRepoIndex[]> {
    if (!force && this.repoIndexPromise) return this.repoIndexPromise;
    this.repoIndexesLoading = true;
    this.repoIndexesError = null;
    const promise = (async () => {
      try {
        const res = await api.listProjectRepoIndexes();
        this.repoIndexes = res.indexes ?? [];
        this.repoIndexesLoaded = true;
        return this.repoIndexes;
      } catch (e: unknown) {
        this.repoIndexesError =
          e instanceof Error ? e.message : 'Failed to load repository indexes';
        return this.repoIndexes;
      } finally {
        this.repoIndexesLoading = false;
        this.repoIndexPromise = null;
      }
    })();
    this.repoIndexPromise = promise;
    return promise;
  }

  async reindexProject(projectId: string): Promise<ProjectRepoIndex | null> {
    this.reindexingProjectIds = { ...this.reindexingProjectIds, [projectId]: true };
    try {
      const fresh = await api.reindexProjectRepo(projectId);
      this.upsertRepoIndex(fresh);
      return fresh;
    } catch (e: unknown) {
      this.repoIndexesError =
        e instanceof Error ? e.message : 'Failed to re-index repository';
      return null;
    } finally {
      const { [projectId]: _done, ...rest } = this.reindexingProjectIds;
      this.reindexingProjectIds = rest;
    }
  }

  async refineProjectRepo(projectId: string): Promise<ProjectRepoIndex | null> {
    this.refiningProjectIds = { ...this.refiningProjectIds, [projectId]: true };
    this.repoIndexesError = null;
    try {
      const refined = await api.refineProjectRepo(projectId);
      this.upsertRepoIndex(refined);
      return refined;
    } catch (e: unknown) {
      this.repoIndexesError =
        e instanceof Error ? e.message : 'Failed to refine repository with AI';
      return null;
    } finally {
      const { [projectId]: _done, ...rest } = this.refiningProjectIds;
      this.refiningProjectIds = rest;
    }
  }

  async reindexAllProjects(): Promise<ProjectRepoIndex[]> {
    this.repoIndexesLoading = true;
    this.repoIndexesError = null;
    try {
      const res = await api.reindexAllProjectRepos();
      this.repoIndexes = res.indexes ?? [];
      this.repoIndexesLoaded = true;
      return this.repoIndexes;
    } catch (e: unknown) {
      this.repoIndexesError =
        e instanceof Error ? e.message : 'Failed to re-index repositories';
      return this.repoIndexes;
    } finally {
      this.repoIndexesLoading = false;
    }
  }

  async refreshRepoActivity(): Promise<void> {
    try {
      const res = await api.getOrchestratorRepoActivity();
      const map = res.task_activity ?? {};
      const nextModified: Record<string, string[]> = {};
      const nextAdded: Record<string, string[]> = {};
      let liveChanged = false;
      const nextLive = { ...this.liveActivity };
      for (const [tid, telemetry] of Object.entries(map)) {
        if (telemetry.modified_files && telemetry.modified_files.length > 0) {
          nextModified[tid] = telemetry.modified_files;
        }
        if (telemetry.added_files && telemetry.added_files.length > 0) {
          nextAdded[tid] = telemetry.added_files;
        }
        if (telemetry.tool_calls && telemetry.tool_calls.length > 0 && !nextLive[tid]?.toolCalls.length) {
          nextLive[tid] = {
            activity: telemetry.activity || nextLive[tid]?.activity || '',
            toolCalls: telemetry.tool_calls.map(withoutToolOutput),
            preview: nextLive[tid]?.preview ?? ''
          };
          liveChanged = true;
        }
      }
      this.taskModifiedFiles = nextModified;
      this.taskAddedFiles = nextAdded;
      if (liveChanged) {
        this.liveActivity = nextLive;
      }
    } catch {
      // Ignore background telemetry refresh failures
    }
  }

  // --- Permission / Approval sync from shared WS/REST channels -----------------

  upsertPermission(req: PermissionRequestEvent, taskId?: string) {
    this.rememberTaskChat(req.chat_id, taskId ?? this.taskIdForChatId(req.chat_id));
    this.pendingPermissions = upsertById(this.pendingPermissions, req);
  }

  removePermission(permissionId: string) {
    if (this.pendingPermissions.some((p) => p.id === permissionId)) {
      this.pendingPermissions = this.pendingPermissions.filter((p) => p.id !== permissionId);
    }
  }

  upsertApproval(req: ApprovalRequestRecord, taskId?: string) {
    this.rememberTaskChat(req.chat_id, taskId ?? this.taskIdForChatId(req.chat_id));
    if (req.status === 'pending') {
      this.pendingApprovals = upsertById(this.pendingApprovals, req);
    } else {
      this.removeApproval(req.id);
    }
  }

  removeApproval(approvalId: string) {
    if (this.pendingApprovals.some((a) => a.id === approvalId)) {
      this.pendingApprovals = this.pendingApprovals.filter((a) => a.id !== approvalId);
    }
  }

  syncPermissionsFromList(list: PermissionRequestEvent[]) {
    this.pendingPermissions = list;
  }

  syncApprovalsFromList(list: ApprovalRequestRecord[]) {
    this.pendingApprovals = list.filter((a) => a.status === 'pending');
  }

  // --- Actions -----------------------------------------------------------------

  isTaskAutonomyBusy(taskId: string): boolean {
    return Boolean(this.autonomyBusyTaskIds[taskId]);
  }

  async setTaskAutonomy(
    taskId: string,
    mode: OrchAutonomyMode
  ): Promise<SetTaskAutonomyResponse | null> {
    if (this.autonomyBusyTaskIds[taskId]) return null;
    this.autonomyBusyTaskIds = { ...this.autonomyBusyTaskIds, [taskId]: true };
    try {
      const res = await api.setOrchestratorTaskAutonomy(taskId, mode);
      this.tasks = upsertById(this.tasks, res.task);
      const resolvedIds = res.auto_resolved_decision_ids ?? [];
      if (resolvedIds.length > 0) {
        const resolvedSet = new Set(resolvedIds);
        const nowIso = new Date().toISOString();
        this.decisions = this.decisions.map((decision) =>
          resolvedSet.has(decision.id)
            ? {
                ...decision,
                status: 'resolved',
                resolved_at: decision.resolved_at ?? nowIso
              }
            : decision
        );
        for (const decisionId of resolvedIds) {
          this.stopPlanSideChatsForDecision(decisionId);
          const currentExplainer = this.explainerStatusByDecision[decisionId];
          if (
            currentExplainer &&
            (currentExplainer.status === 'queued' || currentExplainer.status === 'generating')
          ) {
            const { [decisionId]: _cleared, ...restExplainer } = this.explainerStatusByDecision;
            this.explainerStatusByDecision = restExplainer;
          }
        }
      }
      return res;
    } finally {
      const { [taskId]: _done, ...rest } = this.autonomyBusyTaskIds;
      this.autonomyBusyTaskIds = rest;
    }
  }

  isLoopBusy(taskId: string): boolean {
    return Boolean(this.loopBusyTaskIds[taskId]);
  }

  async setTaskLoop(taskId: string, config: OrchLoopConfig | null): Promise<boolean> {
    if (this.loopBusyTaskIds[taskId]) return false;
    this.loopBusyTaskIds = { ...this.loopBusyTaskIds, [taskId]: true };
    try {
      const res = await api.setOrchestratorTaskLoop(taskId, config);
      this.tasks = upsertById(this.tasks, res.task);
      return true;
    } catch (err: unknown) {
      this.onErrorToast?.(
        err instanceof Error ? err.message : 'Failed to update loop settings'
      );
      return false;
    } finally {
      const { [taskId]: _done, ...rest } = this.loopBusyTaskIds;
      this.loopBusyTaskIds = rest;
    }
  }

  async stopTaskLoop(taskId: string, graceful = false): Promise<boolean> {
    if (this.loopBusyTaskIds[taskId]) return false;
    this.loopBusyTaskIds = { ...this.loopBusyTaskIds, [taskId]: true };
    try {
      const res = await api.stopOrchestratorTaskLoop(taskId, graceful);
      this.tasks = upsertById(this.tasks, res.task);
      return true;
    } catch (err: unknown) {
      this.onErrorToast?.(err instanceof Error ? err.message : 'Failed to stop loop');
      return false;
    } finally {
      const { [taskId]: _done, ...rest } = this.loopBusyTaskIds;
      this.loopBusyTaskIds = rest;
    }
  }

  async resolveDecision(
    id: string,
    answer: string,
    optionId?: string,
    resume?: boolean,
    attachments?: Attachment[],
    action?: 'approve' | 'revise',
    model?: string,
    agentId?: string
  ): Promise<OrchDecision> {
    const options: {
      option_id?: string;
      action?: 'approve' | 'revise';
      resume?: boolean;
      attachments?: Attachment[];
      model?: string;
      agent_id?: string;
    } = {};
    if (optionId) options.option_id = optionId;
    if (action) options.action = action;
    if (resume !== undefined) options.resume = resume;
    if (attachments && attachments.length > 0) options.attachments = attachments;
    if (model && model.trim()) options.model = model.trim();
    if (agentId && agentId.trim()) options.agent_id = agentId.trim();
    const updated = await api.resolveOrchestratorDecision(
      id,
      answer,
      Object.keys(options).length > 0 ? options : undefined
    );
    this.stopPlanSideChatsForDecision(id);
    this.decisions = upsertById(this.decisions, updated);
    return updated;
  }

  async dismissDecision(id: string): Promise<OrchDecision> {
    const updated = await api.dismissOrchestratorDecision(id);
    this.stopPlanSideChatsForDecision(id);
    this.decisions = upsertById(this.decisions, updated);
    return updated;
  }

  async continueWithResults(
    id: string,
    pickedIds: string[],
    note: string,
    attachments: Attachment[] = [],
    mode: OrchResultsContinueMode = 'build'
  ): Promise<OrchDecision> {
    const updated = await api.continueWithResults(id, {
      picked_ids: pickedIds,
      note,
      attachments,
      ...(mode !== 'build' ? { mode } : {})
    });
    this.decisions = upsertById(this.decisions, updated);
    const task = this.taskById[updated.task_id];
    if (task?.status === 'needs_decision') {
      this.tasks = upsertById(this.tasks, {
        ...task,
        status: 'running',
        current_activity: 'Starting…'
      });
    }
    return updated;
  }

  async showResults(parentId: string): Promise<OrchTask> {
    const updated = await api.showOrchestratorResults(parentId);
    this.tasks = upsertById(this.tasks, updated);
    return updated;
  }

  async loadRoutingFeedback(force = false): Promise<OrchRoutingFeedback[]> {
    if (this.routingFeedbackLoading && !force) return this.routingFeedback;
    this.routingFeedbackLoading = true;
    try {
      const res = await api.listOrchestratorRoutingFeedback();
      this.routingFeedback = res.items ?? [];
      this.routingFeedbackLoaded = true;
      return this.routingFeedback;
    } finally {
      this.routingFeedbackLoading = false;
    }
  }

  async submitRoutingFeedback(
    taskId: string,
    body: CreateOrchRoutingFeedbackRequest
  ): Promise<CreateOrchRoutingFeedbackResponse> {
    const res = await api.submitOrchestratorRoutingFeedback(taskId, body);
    this.routingFeedback = upsertById(this.routingFeedback, res.feedback, true);
    this.routingFeedbackLoaded = true;
    if (res.task) {
      this.tasks = upsertById(this.tasks, res.task);
    }
    return res;
  }

  async deleteRoutingFeedback(id: string): Promise<void> {
    await api.deleteOrchestratorRoutingFeedback(id);
    this.routingFeedback = this.routingFeedback.filter((item) => item.id !== id);
  }

  async clearRoutingFeedback(): Promise<number> {
    const res = await api.clearOrchestratorRoutingFeedback();
    this.routingFeedback = [];
    this.routingFeedbackLoaded = true;
    return res.deleted ?? 0;
  }

  async cancelTask(id: string): Promise<OrchTask> {
    const updated = await api.cancelOrchestratorTask(id);
    this.tasks = upsertById(this.tasks, updated);
    const { [id]: _removed, ...rest } = this.liveActivity;
    this.liveActivity = rest;
    return updated;
  }

  async stopTask(id: string): Promise<OrchTask> {
    const updated = await api.stopOrchestratorTask(id);
    this.tasks = upsertById(this.tasks, updated);
    const { [id]: _removed, ...rest } = this.liveActivity;
    this.liveActivity = rest;
    return updated;
  }

  async resumeTask(id: string, prompt?: string): Promise<OrchTask> {
    const updated = await api.resumeOrchestratorTask(id, prompt);
    this.tasks = upsertById(this.tasks, updated);
    this.unacknowledgeTask(id);
    return updated;
  }

  async blockTask(id: string, blockerTaskIds: string[], note?: string): Promise<OrchTask> {
    const updated = await api.blockOrchestratorTask(id, blockerTaskIds, note);
    this.tasks = upsertById(this.tasks, updated);
    return updated;
  }

  async unblockTask(taskId: string, blockerIds?: string[]): Promise<OrchTask> {
    const updated = await api.unblockOrchestratorTask(taskId, blockerIds);
    this.tasks = upsertById(this.tasks, updated);
    if (this.blockedCardTaskId === taskId) {
      this.blockedCardTaskId = null;
    }
    return updated;
  }

  private wasViewingResultsForTask(taskId: string): boolean {
    if (
      this.activeCardKey !== null &&
      this.decisions.some(
        (d) =>
          d.task_id === taskId &&
          d.kind === 'results' &&
          decisionCardKey(d.id) === this.activeCardKey
      )
    ) {
      return true;
    }
    return (
      this.recentlySupersededResultsCard !== null &&
      this.recentlySupersededResultsCard.taskId === taskId &&
      Date.now() - this.recentlySupersededResultsCard.at < 5_000
    );
  }

  private resolvePendingResultsForTask(taskId: string, answer: string | null) {
    let changed = false;
    const nowIso = new Date().toISOString();
    const next = this.decisions.map((decision) => {
      if (
        decision.task_id === taskId &&
        decision.kind === 'results' &&
        decision.status === 'pending'
      ) {
        changed = true;
        this.stopPlanSideChatsForDecision(decision.id);
        return {
          ...decision,
          status: 'resolved' as const,
          outcome: 'revise' as const,
          answer: answer ?? decision.answer,
          resolved_at: decision.resolved_at ?? nowIso
        };
      }
      return decision;
    });
    if (changed) {
      this.decisions = next;
    }
  }

  private resolvePendingDecisionsForNewTurn(taskId: string, answer: string | null) {
    let changed = false;
    const nowIso = new Date().toISOString();
    const next = this.decisions.map((decision) => {
      if (decision.task_id === taskId && decision.status === 'pending') {
        changed = true;
        this.stopPlanSideChatsForDecision(decision.id);
        return {
          ...decision,
          status: 'resolved' as const,
          outcome:
            decision.kind === 'plan' || decision.kind === 'results'
              ? ('revise' as const)
              : decision.outcome,
          answer: answer ?? decision.answer,
          resolved_at: decision.resolved_at ?? nowIso
        };
      }
      return decision;
    });
    if (changed) {
      this.decisions = next;
    }
  }

  async sendTaskFollowup(
    id: string,
    content: string,
    attachments?: Attachment[]
  ): Promise<OrchTask> {
    const prevQueuedCount = this.taskById[id]?.queued_messages?.length ?? 0;
    const updated = await api.sendOrchestratorTaskMessage(id, content, attachments);
    this.tasks = upsertById(this.tasks, updated);
    const wasQueued = (updated.queued_messages?.length ?? 0) > prevQueuedCount;
    if (updated.status === 'running' && !wasQueued) {
      this.resolvePendingDecisionsForNewTurn(
        id,
        content.trim() || (attachments && attachments.length > 0 ? 'See attached files.' : null)
      );
    }
    this.unacknowledgeTask(id);
    return updated;
  }

  async updateQueuedMessage(
    taskId: string,
    messageId: string,
    content: string,
    attachments?: Attachment[]
  ): Promise<OrchTask> {
    const updated = await api.updateOrchestratorQueuedMessage(
      taskId,
      messageId,
      content,
      attachments
    );
    this.tasks = upsertById(this.tasks, updated);
    return updated;
  }

  async deleteQueuedMessage(taskId: string, messageId: string): Promise<OrchTask> {
    const updated = await api.deleteOrchestratorQueuedMessage(taskId, messageId);
    this.tasks = upsertById(this.tasks, updated);
    return updated;
  }

  async drainQueuedMessages(taskId: string): Promise<OrchTask> {
    const updated = await api.drainOrchestratorQueuedMessages(taskId);
    this.tasks = upsertById(this.tasks, updated);
    if (updated.status === 'running') {
      this.resolvePendingDecisionsForNewTurn(taskId, null);
    }
    this.unacknowledgeTask(taskId);
    return updated;
  }

  /**
   * Start one thread per payload, in order, because parallel `git worktree add` calls in one
   * repo contend for its locks. A failed item does not stop the rest.
   */
  async spawnFollowupTasks(
    sourceTaskId: string,
    payloads: readonly ReadOnlyFollowupSpawnPayload[]
  ): Promise<{
    started: OrchTask[];
    failed: { payload: ReadOnlyFollowupSpawnPayload; error: string }[];
  }> {
    const started: OrchTask[] = [];
    const failed: { payload: ReadOnlyFollowupSpawnPayload; error: string }[] = [];
    for (const payload of payloads) {
      try {
        const created = await api.spawnOrchestratorFollowupTask(sourceTaskId, payload);
        this.tasks = upsertById(this.tasks, created, true);
        this.unacknowledgeTask(created.id);
        started.push(created);
      } catch (e: unknown) {
        failed.push({
          payload,
          error: e instanceof Error ? e.message : 'Failed to start thread'
        });
      }
    }
    if (started.length > 0) {
      this.lastLaunchEcho =
        started.length === 1
          ? `Started thread: ${started[0].title}`
          : `Started ${started.length} threads`;
    }
    return { started, failed };
  }

  setMergeBlocker(taskId: string, blocker: MergeBlockerInfo | null) {
    const task = this.taskById[taskId];
    if (!task) return;
    this.tasks = upsertById(this.tasks, { ...task, merge_blocker: blocker });
  }

  async checkTaskMerge(id: string, recheck = false): Promise<OrchTask> {
    const { task } = await api.checkOrchestratorTaskMerge(id, recheck);
    // The thread may have moved on while git ran; a late answer must not undo that.
    if (this.taskById[id]?.updated_at === task.updated_at) {
      this.setMergeBlocker(id, task.merge_blocker ?? null);
    }
    return task;
  }

  async mergeTask(
    id: string,
    options?: MergeOrchestratorTaskRequest
  ): Promise<OrchTaskMergeResponse> {
    const res = await api.mergeOrchestratorTask(id, options);
    this.tasks = upsertById(this.tasks, res.task);
    const hasPushError = Boolean(
      res.task.merge_push_error?.trim() || res.merge?.push_error?.trim()
    );
    if (res.rebased_in_thread || hasPushError) {
      this.unacknowledgeTask(id);
    } else if (res.queued || res.merging) {
      this.acknowledgeTask(id);
    } else {
      const { [id]: _removed, ...rest } = this.liveActivity;
      this.liveActivity = rest;
      this.acknowledgeTask(id);
    }
    return res;
  }

  async cancelQueuedMerge(id: string): Promise<OrchTaskMergeResponse> {
    const res = await api.cancelQueuedOrchestratorTaskMerge(id);
    this.tasks = upsertById(this.tasks, res.task);
    this.unacknowledgeTask(id);
    return res;
  }

  async acceptTask(
    id: string,
    options?: AcceptOrchestratorTaskRequest
  ): Promise<OrchTaskAcceptResponse> {
    const res = await api.acceptOrchestratorTask(id, options);
    this.tasks = upsertById(this.tasks, res.task);
    const { [id]: _done, ...rest } = this.liveActivity;
    this.liveActivity = rest;
    this.acknowledgeTask(id);
    return res;
  }

  /** Hides a thread from the dock's Failed / Cancelled view only; History still lists it. */
  dismissEndedTask(id: string) {
    this.dismissedEndedTasks = { ...this.dismissedEndedTasks, [id]: Date.now() };
    saveDismissedEndedTasks(this.dismissedEndedTasks);
  }

  acknowledgeTask(id: string) {
    if (this.acknowledgedTaskIds.includes(id)) return;
    const next = [...this.acknowledgedTaskIds, id];
    this.acknowledgedTaskIds = next;
    saveAcknowledgedTaskIds(next);
  }

  unacknowledgeTask(id: string) {
    if (!this.acknowledgedTaskIds.includes(id)) return;
    const next = this.acknowledgedTaskIds.filter((tid) => tid !== id);
    this.acknowledgedTaskIds = next;
    saveAcknowledgedTaskIds(next);
  }

  openFile(file: Omit<OrchestratorFileTarget, 'kind'>) {
    const target: OrchestratorFileTarget = { kind: 'file', ...file };
    if (target.taskId) this.selectedTaskId = target.taskId;
    this.artifactsListOpen = false;
    this.modalTarget = target;
  }

  openModalTask(taskId: string, mode: 'diff' | 'guide' | 'impact' | 'activity' | 'run') {
    this.selectedTaskId = taskId;
    this.artifactsListOpen = false;
    this.modalTarget = { kind: mode, taskId };
    if (mode === 'activity') {
      void this.loadTaskActivitySummary(taskId);
      void this.loadTaskDetail(taskId);
    } else if (mode === 'run') {
      void this.loadTaskTestRun(taskId);
    } else if (mode === 'impact' && !this.repoIndexesLoaded && !this.repoIndexesLoading) {
      void this.loadRepoIndexes();
    }
  }

  openAllArtifacts(taskId: string, preferredArtifactId?: string | null) {
    const list = this.artifactsByTask[taskId] ?? [];
    const targetArt =
      (preferredArtifactId ? list.find((a) => a.id === preferredArtifactId) : null) ??
      list[0] ??
      null;
    this.selectedTaskId = taskId;
    this.artifactsListOpen = true;
    if (targetArt) {
      this.modalTarget = { kind: 'artifact', artifactId: targetArt.id };
    } else {
      this.modalTarget = { kind: 'activity', taskId };
      void this.loadTaskActivitySummary(taskId);
      void this.loadTaskDetail(taskId);
    }
  }

  closeModal() {
    this.modalTarget = null;
    this.diffFilter = null;
    this.artifactsListOpen = false;
  }

  recordArtifactScriptExit(artifactId: string, exitCode: number) {
    this.artifactScriptExitCodes = {
      ...this.artifactScriptExitCodes,
      [artifactId]: exitCode
    };
  }

  async deleteTask(id: string): Promise<void> {
    const { deleted_ids } = await api.deleteOrchestratorTask(id);
    for (const deletedId of deleted_ids) this.removeTask(deletedId);
  }

  /** Runs for both our own delete and the `task_deleted` event it causes, so must be repeatable. */
  private removeTask(id: string) {
    // Only the first run: by the second, a chip may already be asking how the thread ended.
    if (this.tasks.some((t) => t.id === id)) statusRefStore.forgetThread(id);
    this.tasks = this.tasks.filter((t) => t.id !== id);
    const removedDecisionIds = new Set(
      this.decisions.filter((d) => d.task_id === id).map((d) => d.id)
    );
    this.decisions = this.decisions.filter((d) => d.task_id !== id);
    this.planReplies = this.planReplies.filter((r) => r.task_id !== id);
    for (const chat of this.planSideChats) {
      if (chat.task_id === id) {
        this.stopPlanSideChatStream(chat.id);
        delete this.planSideChatStreams[chat.id];
        delete this.planSideChatDrafts[chat.id];
      }
    }
    this.planSideChats = this.planSideChats.filter((c) => c.task_id !== id);
    for (const chat of this.artifactSideChats) {
      if (chat.task_id === id) {
        this.stopArtifactSideChatStream(chat.id);
        delete this.artifactSideChatStreams[chat.id];
        delete this.artifactSideChatDrafts[chat.id];
      }
    }
    this.artifactSideChats = this.artifactSideChats.filter((c) => c.task_id !== id);
    const removedArtifactIds = new Set(
      this.artifacts.filter((a) => a.task_id === id).map((a) => a.id)
    );
    this.artifacts = this.artifacts.filter((a) => a.task_id !== id);
    this.pendingPermissions = this.pendingPermissions.filter(
      (p) => this.taskIdForChatId(p.chat_id) !== id
    );
    this.pendingApprovals = this.pendingApprovals.filter(
      (a) => this.taskIdForChatId(a.chat_id) !== id
    );

    const { [id]: _live, ...restLive } = this.liveActivity;
    this.liveActivity = restLive;
    const { [id]: _modified, ...restModified } = this.taskModifiedFiles;
    this.taskModifiedFiles = restModified;
    const { [id]: _added, ...restAdded } = this.taskAddedFiles;
    this.taskAddedFiles = restAdded;
    const { [id]: _detail, ...restDetail } = this.taskDetails;
    this.taskDetails = restDetail;
    const { [id]: _loading, ...restLoading } = this.taskDetailLoading;
    this.taskDetailLoading = restLoading;
    const { [id]: _err, ...restErr } = this.taskDetailErrors;
    this.taskDetailErrors = restErr;
    this.recentDetailIds = this.recentDetailIds.filter((taskId) => taskId !== id);
    const { [id]: _sum, ...restSum } = this.activitySummaries;
    this.activitySummaries = restSum;
    const { [id]: _sumLoading, ...restSumLoading } = this.activitySummaryLoading;
    this.activitySummaryLoading = restSumLoading;
    const { [id]: _sumErr, ...restSumErr } = this.activitySummaryErrors;
    this.activitySummaryErrors = restSumErr;
    this.activitySummaryRequests.delete(id);
    const { [id]: _run, ...restRuns } = this.taskTestRuns;
    this.taskTestRuns = restRuns;
    const { [id]: _targets, ...restTargets } = this.taskRunTargets;
    this.taskRunTargets = restTargets;

    if (removedDecisionIds.size > 0) {
      const nextMap: Record<string, string[]> = {};
      for (const [did, ids] of Object.entries(this.decisionArtifactIds)) {
        if (!removedDecisionIds.has(did)) nextMap[did] = ids;
      }
      this.decisionArtifactIds = nextMap;
      const nextExplainer: Record<string, PlanExplainerStatusState> = {};
      for (const [did, status] of Object.entries(this.explainerStatusByDecision)) {
        if (!removedDecisionIds.has(did)) nextExplainer[did] = status;
      }
      this.explainerStatusByDecision = nextExplainer;
    }

    if (this.selectedTaskId === id) {
      this.selectedTaskId = null;
    }
    const showsRemoved = (target: OrchestratorInspectorTarget) =>
      target?.kind === 'artifact'
        ? removedArtifactIds.has(target.artifactId)
        : target?.taskId === id;
    // Left open, the full-screen inspector would fall back to showing some other thread.
    if (showsRemoved(this.modalTarget)) this.closeModal();
  }

  openArtifact(artifact: OrchArtifact) {
    this.artifacts = upsertById(this.artifacts, artifact);
    this.selectedTaskId = artifact.task_id;
    this.modalTarget = { kind: 'artifact', artifactId: artifact.id };
  }

  async loadPlanText(artifactId: string): Promise<void> {
    if (this.loadedPlanText[artifactId] !== undefined || this.planTextRequests.has(artifactId)) return;
    this.planTextRequests.add(artifactId);
    try {
      const { content } = await api.getOrchestratorArtifactContent(artifactId);
      if (content !== null) this.loadedPlanText[artifactId] ??= content;
    } catch (err: unknown) {
      console.warn('Failed to read plan document', artifactId, err);
    } finally {
      this.planTextRequests.delete(artifactId);
    }
  }

  async updateArtifact(
    artifactId: string,
    input: UpdateOrchArtifactInput
  ): Promise<UpdateOrchArtifactResponse> {
    const res = await api.updateOrchestratorArtifact(artifactId, input);
    this.artifacts = upsertById(this.artifacts, res.artifact);
    return res;
  }

  async restoreArtifactRevision(artifactId: string, version: number): Promise<OrchArtifact> {
    const updated = await api.restoreOrchestratorArtifactRevision(artifactId, version);
    this.artifacts = upsertById(this.artifacts, updated);
    return updated;
  }

  async loadTaskRunTargets(
    taskId: string,
    cacheKey: string,
    force = false
  ): Promise<TaskRunTargetsResponse | null> {
    if (!force && this.taskRunTargets[taskId]?.key === cacheKey) {
      return {
        task_id: taskId,
        cwd: this.taskRunTargets[taskId].cwd,
        targets: this.taskRunTargets[taskId].targets,
        active_run: this.taskTestRuns[taskId] ?? null
      };
    }
    const reqKey = `${taskId}:${cacheKey}`;
    if (!force) {
      const existing = this.runTargetsRequests.get(reqKey);
      if (existing) return existing;
    }
    const req = (async (): Promise<TaskRunTargetsResponse | null> => {
      try {
        const res = await api.getOrchestratorTaskRunTargets(taskId);
        this.taskRunTargets = {
          ...this.taskRunTargets,
          [taskId]: {
            key: cacheKey,
            cwd: res.cwd,
            targets: res.targets ?? []
          }
        };
        if (res.active_run) {
          this.taskTestRuns = { ...this.taskTestRuns, [taskId]: res.active_run };
        } else if (taskId in this.taskTestRuns) {
          const { [taskId]: _removed, ...rest } = this.taskTestRuns;
          this.taskTestRuns = rest;
        }
        return res;
      } catch {
        return null;
      }
    })();
    this.runTargetsRequests.set(reqKey, req);
    void req.finally(() => {
      if (this.runTargetsRequests.get(reqKey) === req) {
        this.runTargetsRequests.delete(reqKey);
      }
    });
    return req;
  }

  async loadTaskTestRun(taskId: string): Promise<TaskTestRun | null> {
    try {
      const res = await api.getOrchestratorTaskTestRun(taskId);
      if (res.run) {
        this.taskTestRuns = { ...this.taskTestRuns, [taskId]: res.run };
      } else if (taskId in this.taskTestRuns) {
        const { [taskId]: _removed, ...rest } = this.taskTestRuns;
        this.taskTestRuns = rest;
      }
      return res.run;
    } catch {
      return null;
    }
  }

  async startTaskTestRun(
    taskId: string,
    body: StartTaskTestRunRequest
  ): Promise<StartTaskTestRunResponse> {
    const res = await api.startOrchestratorTaskTestRun(taskId, body);
    terminalStore.registerSession(res.session);
    this.taskTestRuns = { ...this.taskTestRuns, [taskId]: res.run };
    if (res.saved_project) {
      const { [taskId]: _old, ...restTargets } = this.taskRunTargets;
      this.taskRunTargets = restTargets;
      void this.loadTaskRunTargets(taskId, `saved:${res.saved_project.updated_at}`, true);
    }
    return res;
  }

  async stopTaskTestRun(taskId: string, runId?: string): Promise<void> {
    await api.stopOrchestratorTaskTestRun(taskId, runId);
    const { [taskId]: _removed, ...rest } = this.taskTestRuns;
    this.taskTestRuns = rest;
  }

  dismissTaskTestRun(taskId: string) {
    const existing = this.taskTestRuns[taskId];
    if (!existing) return;
    const { [taskId]: _removed, ...rest } = this.taskTestRuns;
    this.taskTestRuns = rest;
    void api.stopOrchestratorTaskTestRun(taskId, existing.id).catch(() => {});
  }

  openTaskInspector(taskId: string, mode: 'diff' | 'guide' | 'impact' | 'activity' | 'run') {
    this.selectedTaskId = taskId;
    this.modalTarget = { kind: mode, taskId };
    if (mode === 'activity') {
      void this.loadTaskActivitySummary(taskId);
      void this.loadTaskDetail(taskId);
    } else if (mode === 'run') {
      void this.loadTaskTestRun(taskId);
    } else if (mode === 'impact' && !this.repoIndexesLoaded && !this.repoIndexesLoading) {
      void this.loadRepoIndexes();
    }
  }

  openTaskDiff(
    taskId: string,
    opts?: { paths?: string[] | null; focusPath?: string | null; label?: string | null }
  ) {
    this.diffFilter =
      opts && ((opts.paths && opts.paths.length > 0) || opts.focusPath)
        ? {
            taskId,
            paths: opts.paths ?? null,
            focusPath: opts.focusPath ?? null,
            label: opts.label ?? null
          }
        : null;
    this.openTaskInspector(taskId, 'diff');
  }

  // --- Plan drafts and replies ---------------------------------------------------

  updatePlanDraft(decision: OrchDecision, patch: Partial<PlanDraft>) {
    this.planDrafts[decision.id] = {
      ...(this.planDrafts[decision.id] ?? createPlanDraft(decision)),
      ...patch
    };
  }

  clearPlanDraft(decisionId: string) {
    delete this.planDrafts[decisionId];
  }

  private carryPlanDraft(decision: OrchDecision) {
    if (!isPlanDecision(decision) || this.planDrafts[decision.id]) return;
    const previous = findPreviousPlanDecision(this.decisions, decision);
    // A plan still on screen keeps its own input.
    if (!previous || previous.status === 'pending') return;
    this.movePendingFiles?.(planFileMoves(previous, decision));
    const draft = this.planDrafts[previous.id];
    if (!draft) return;
    this.planDrafts[decision.id] = carryOverPlanDraft(previous, draft, decision);
    this.clearPlanDraft(previous.id);
  }

  upsertPlanReply(reply: OrchPlanReply) {
    const previous = this.planReplies.find((r) => r.id === reply.id);
    const next = mergePlanReply(this.planReplies, reply);
    if (next === this.planReplies) return;
    this.planReplies = next;
    if (!reply.working) this.clearPlanReplyProgress(reply.id);
    if (reply.status === 'open') {
      void this.sendQueuedPlanReply(reply.id);
      return;
    }
    delete this.planReplyDrafts[reply.id];
    delete this.planReplyQueue[reply.id];
    // Only the reply being read moves on, so one closing elsewhere never changes the view.
    if (previous?.status === 'open' && this.planReplyView[reply.decision_id] === reply.id) {
      const nextId = this.pendingDecisions.some((d) => d.id === reply.decision_id)
        ? nextReplyAfter(next, reply)
        : null;
      if (nextId) this.openPlanReply(reply.decision_id, nextId);
      else this.closePlanReply(reply.decision_id);
    }
  }

  private clearPlanReplyProgress(replyId: string) {
    if (replyId in this.planReplyProgress) delete this.planReplyProgress[replyId];
  }

  openPlanReply(decisionId: string, replyId: string) {
    this.planReplyView[decisionId] = replyId;
  }

  closePlanReply(decisionId: string) {
    delete this.planReplyView[decisionId];
  }

  viewInPlan(decisionId: string, heading: string | null) {
    this.closePlanReply(decisionId);
    this.planSectionJump = { decisionId, heading };
    this.activeCardKey = decisionCardKey(decisionId);
  }

  async sendPlanReplies(
    decision: OrchDecision,
    body: { content: string; quotes: OrchPlanQuote[]; attachments: Attachment[] }
  ): Promise<void> {
    this.planSorting[decision.id] = true;
    try {
      const res = await api.createOrchestratorPlanReplies(decision.id, body);
      for (const reply of res.replies) this.upsertPlanReply(reply);
      this.updatePlanDraft(decision, { note: '', quotes: [] });
    } finally {
      delete this.planSorting[decision.id];
    }
  }

  /** One reply under a given title, leaving whatever the user has typed on the plan alone. */
  async addTitledPlanReply(decisionId: string, title: string, content: string): Promise<void> {
    const res = await api.createOrchestratorPlanReplies(decisionId, {
      title,
      content,
      quotes: []
    });
    for (const reply of res.replies) this.upsertPlanReply(reply);
    const [created] = res.replies;
    this.activeCardKey = decisionCardKey(decisionId);
    if (created) this.openPlanReply(decisionId, created.id);
  }

  async addPlanNote(
    decision: OrchDecision,
    body: { content: string; attachments: Attachment[] }
  ): Promise<void> {
    const res = await api.addOrchestratorPlanNote(decision.id, body);
    this.upsertPlanReply(res.reply);
  }

  async sendPlanReplyMessage(
    replyId: string,
    body: { content: string; attachments: Attachment[] }
  ): Promise<void> {
    const res = await api.sendOrchestratorPlanReplyMessage(replyId, body);
    this.upsertPlanReply(res.reply);
    delete this.planReplyDrafts[replyId];
  }

  queuePlanReplyMessage(replyId: string, body: QueuedPlanFeedback) {
    this.planReplyQueue[replyId] = appendQueuedFeedback(this.planReplyQueue[replyId], body);
    delete this.planReplyDrafts[replyId];
    void this.sendQueuedPlanReply(replyId);
  }

  async sendQueuedPlanReply(replyId: string): Promise<void> {
    const queued = this.planReplyQueue[replyId];
    const reply = this.planReplies.find((r) => r.id === replyId);
    if (!queued || !reply || reply.working || reply.status !== 'open') return;
    delete this.planReplyQueue[replyId];
    try {
      const { content, attachments } = queued;
      const res = await api.sendOrchestratorPlanReplyMessage(replyId, { content, attachments });
      this.upsertPlanReply(res.reply);
    } catch (e: unknown) {
      const current = this.planReplies.find((r) => r.id === replyId);
      if (current?.status !== 'open') return;
      const later = this.planReplyQueue[replyId];
      this.planReplyQueue[replyId] = {
        ...(later ? appendQueuedFeedback(queued, later) : queued),
        error: e instanceof Error ? e.message : 'Failed to send your queued reply'
      };
    }
  }

  async retryPlanReply(replyId: string): Promise<void> {
    const res = await api.retryOrchestratorPlanReply(replyId);
    this.upsertPlanReply(res.reply);
  }

  /** Resolves to whether finishing this reply started the combined plan update. */
  async applyPlanReply(replyId: string): Promise<boolean> {
    const res = await api.applyOrchestratorPlanReply(replyId);
    this.upsertPlanReply(res.reply);
    return res.update_started;
  }

  async dismissPlanReply(replyId: string): Promise<boolean> {
    const res = await api.dismissOrchestratorPlanReply(replyId);
    this.upsertPlanReply(res.reply);
    return res.update_started;
  }

  sideChatsForDecision(decisionId: string): OrchPlanSideChat[] {
    return filterSideChatsForDecision(this.planSideChats, decisionId);
  }

  upsertPlanSideChat(sideChat: OrchPlanSideChat) {
    this.planSideChats = mergePlanSideChatIntoList(this.planSideChats, sideChat);
    if (sideChat.status !== 'open') {
      this.stopPlanSideChatStream(sideChat.id);
    }
    if (
      sideChat.status === 'discarded' &&
      this.activeSideChatByDecision[sideChat.decision_id] === sideChat.id
    ) {
      const nextId = nextSideChatAfterDiscard(
        this.planSideChats,
        sideChat.decision_id,
        sideChat.id
      );
      this.activeSideChatByDecision[sideChat.decision_id] = nextId;
      if (!nextId) {
        this.sideChatOpenByDecision[sideChat.decision_id] = false;
      }
    }
  }

  isPlanSideChatStreaming(chatId: string): boolean {
    return Boolean(this.planSideChatStreams[chatId]?.streaming);
  }

  hasStreamingPlanSideChat(decisionId: string): boolean {
    return this.sideChatsForDecision(decisionId).some((chat) =>
      this.isPlanSideChatStreaming(chat.id)
    );
  }

  stopPlanSideChatStream(chatId: string) {
    const controller = this.planSideChatAborts.get(chatId);
    if (controller) {
      this.planSideChatAborts.delete(chatId);
      controller.abort();
    }
    const existing = this.planSideChatStreams[chatId];
    if (existing?.streaming) {
      this.planSideChatStreams[chatId] = {
        ...existing,
        streaming: false,
        content: '',
        thought: '',
        toolCalls: [],
        edits: []
      };
    }
  }

  stopPlanSideChatsForDecision(decisionId: string) {
    for (const chat of this.planSideChats) {
      if (chat.decision_id === decisionId) {
        this.stopPlanSideChatStream(chat.id);
      }
    }
  }

  private stopAllPlanSideChatStreams() {
    for (const controller of this.planSideChatAborts.values()) {
      controller.abort();
    }
    this.planSideChatAborts.clear();
  }

  async sendPlanSideChatMessage(
    decisionId: string,
    chatId: string,
    body: { content: string; attachments: Attachment[]; model_override?: string | null },
    callbacks?: {
      onLiveEdit?: (edit: OrchPlanSideChatEdit, sideChat: OrchPlanSideChat) => void;
      onError?: (message: string) => void;
    }
  ): Promise<{ ok: boolean; sawUserEvent: boolean }> {
    if (this.planSideChatStreams[chatId]?.streaming) {
      return { ok: false, sawUserEvent: false };
    }
    const currentSnapshot = this.planSideChats.find((c) => c.id === chatId) ?? null;
    const controller = new AbortController();
    this.planSideChatAborts.set(chatId, controller);
    this.planSideChatStreams[chatId] = {
      streaming: true,
      content: '',
      thought: '',
      toolCalls: [],
      edits: [],
      error: null
    };

    let sawUserEvent = false;
    let sawDoneOrError = false;
    let hadError = false;

    const patchStream = (
      updater: (prev: PlanSideChatStreamState) => PlanSideChatStreamState
    ) => {
      if (this.planSideChatAborts.get(chatId) !== controller) return;
      const prev = this.planSideChatStreams[chatId];
      if (!prev) return;
      this.planSideChatStreams[chatId] = updater(prev);
    };

    try {
      await api.streamOrchestratorPlanSideChat(
        decisionId,
        chatId,
        body,
        {
          onUserMessage: (userMsg) => {
            sawUserEvent = true;
            const existing =
              this.planSideChats.find((c) => c.id === chatId) ?? currentSnapshot;
            if (existing && !existing.messages.some((m) => m.id === userMsg.id)) {
              this.upsertPlanSideChat({
                ...existing,
                messages: [...existing.messages, userMsg]
              });
            }
          },
          onDelta: (chunk) => {
            patchStream((prev) => ({ ...prev, content: prev.content + chunk }));
          },
          onThought: (thought) => {
            patchStream((prev) => ({ ...prev, thought }));
          },
          onToolCall: (tc) => {
            patchStream((prev) => {
              const idx = prev.toolCalls.findIndex((item) => item.id === tc.id);
              const nextToolCalls =
                idx >= 0
                  ? prev.toolCalls.map((item, i) => (i === idx ? { ...item, ...tc } : item))
                  : [...prev.toolCalls, tc];
              return { ...prev, toolCalls: nextToolCalls };
            });
          },
          onLiveEdit: (edit, updatedSideChat) => {
            this.upsertPlanSideChat(updatedSideChat);
            patchStream((prev) =>
              prev.edits.some((e) => e.id === edit.id)
                ? prev
                : { ...prev, edits: [...prev.edits, edit] }
            );
            callbacks?.onLiveEdit?.(edit, updatedSideChat);
          },
          onDone: (assistantMsg, updatedSideChat) => {
            sawDoneOrError = true;
            if (updatedSideChat) {
              this.upsertPlanSideChat(updatedSideChat);
            } else if (assistantMsg) {
              const existing =
                this.planSideChats.find((c) => c.id === chatId) ?? currentSnapshot;
              if (existing && !existing.messages.some((m) => m.id === assistantMsg.id)) {
                this.upsertPlanSideChat({
                  ...existing,
                  messages: [...existing.messages, assistantMsg]
                });
              }
            }
          },
          onError: (err) => {
            sawDoneOrError = true;
            hadError = true;
            patchStream((prev) => ({ ...prev, error: err }));
          }
        },
        controller.signal
      );

      if (!sawDoneOrError && !controller.signal.aborted) {
        const streamed = this.planSideChatStreams[chatId]?.content.trim() ?? '';
        if (streamed) {
          await this.loadPlanSideChats(decisionId).catch(() => null);
        } else {
          hadError = true;
          const msg = 'Side chat stream ended unexpectedly. Try again.';
          patchStream((prev) => ({ ...prev, error: msg }));
          callbacks?.onError?.(msg);
        }
      }
      return { ok: !hadError && !controller.signal.aborted, sawUserEvent };
    } catch (e: unknown) {
      if (e instanceof Error && e.name === 'AbortError') {
        return { ok: false, sawUserEvent };
      }
      const msg = e instanceof Error ? e.message : 'Side chat request failed';
      patchStream((prev) => ({ ...prev, error: msg }));
      callbacks?.onError?.(msg);
      return { ok: false, sawUserEvent };
    } finally {
      if (this.planSideChatAborts.get(chatId) === controller) {
        this.planSideChatAborts.delete(chatId);
        const existing = this.planSideChatStreams[chatId];
        if (existing) {
          this.planSideChatStreams[chatId] = {
            ...existing,
            streaming: false,
            content: '',
            thought: '',
            toolCalls: [],
            edits: []
          };
        }
      }
    }
  }

  async loadPlanSideChats(decisionId: string): Promise<OrchPlanSideChat[]> {
    const res = await api.listOrchestratorPlanSideChats(decisionId);
    const others = this.planSideChats.filter((chat) => chat.decision_id !== decisionId);
    let merged = others;
    for (const chat of res.side_chats ?? []) {
      merged = mergePlanSideChatIntoList(merged, chat);
    }
    this.planSideChats = merged;
    return this.sideChatsForDecision(decisionId);
  }

  async createPlanSideChat(
    decisionId: string,
    body: { highlight_text: string; section_heading?: string | null; title?: string | null }
  ): Promise<OrchPlanSideChat> {
    const res = await api.createOrchestratorPlanSideChat(decisionId, body);
    this.upsertPlanSideChat(res.side_chat);
    this.activeSideChatByDecision[decisionId] = res.side_chat.id;
    this.sideChatOpenByDecision[decisionId] = true;
    return res.side_chat;
  }

  selectPlanSideChat(decisionId: string, chatId: string | null) {
    this.activeSideChatByDecision[decisionId] = chatId;
    this.sideChatOpenByDecision[decisionId] = Boolean(chatId);
  }

  closePlanSideChat(decisionId: string) {
    this.sideChatOpenByDecision[decisionId] = false;
  }

  async updatePlanSideChatModel(
    decisionId: string,
    chatId: string,
    modelOverride: string | null
  ): Promise<OrchPlanSideChat> {
    this.stopPlanSideChatStream(chatId);
    const res = await api.updateOrchestratorPlanSideChat(decisionId, chatId, {
      model_override: modelOverride
    });
    this.upsertPlanSideChat(res.side_chat);
    return res.side_chat;
  }

  async undoPlanSideChatEdit(
    decisionId: string,
    chatId: string,
    editId: string,
    undone?: boolean
  ): Promise<OrchPlanSideChat> {
    const res = await api.undoOrchestratorPlanSideChatEdit(
      decisionId,
      chatId,
      editId,
      undone === undefined ? undefined : { undone }
    );
    this.upsertPlanSideChat(res.side_chat);
    return res.side_chat;
  }

  async mergePlanSideChat(decisionId: string, chatId: string): Promise<OrchPlanSideChat> {
    this.stopPlanSideChatStream(chatId);
    const res = await api.mergeOrchestratorPlanSideChat(decisionId, chatId);
    if (res.artifact) {
      this.artifacts = upsertById(this.artifacts, res.artifact);
      delete this.loadedPlanText[res.artifact.id];
    }
    if (res.decision) {
      this.decisions = upsertById(this.decisions, res.decision);
    }
    this.upsertPlanSideChat(res.side_chat);
    for (const rebased of res.rebased_side_chats ?? []) {
      this.upsertPlanSideChat(rebased);
    }
    return res.side_chat;
  }

  async discardPlanSideChat(decisionId: string, chatId: string): Promise<OrchPlanSideChat> {
    this.stopPlanSideChatStream(chatId);
    const res = await api.discardOrchestratorPlanSideChat(decisionId, chatId);
    delete this.planSideChatStreams[chatId];
    delete this.planSideChatDrafts[chatId];
    this.upsertPlanSideChat(res.side_chat);
    return res.side_chat;
  }

  sideChatsForArtifact(artifactId: string): OrchArtifactSideChat[] {
    return filterSideChatsForArtifact(this.artifactSideChats, artifactId);
  }

  isArtifactSideChatStreaming(chatId: string): boolean {
    return Boolean(this.artifactSideChatStreams[chatId]?.streaming);
  }

  stopArtifactSideChatStream(chatId: string) {
    const controller = this.artifactSideChatAborts.get(chatId);
    if (controller) {
      this.artifactSideChatAborts.delete(chatId);
      controller.abort();
    }
    const existing = this.artifactSideChatStreams[chatId];
    if (existing?.streaming) {
      this.artifactSideChatStreams[chatId] = {
        ...existing,
        streaming: false,
        content: '',
        thought: '',
        toolCalls: [],
        edits: []
      };
    }
  }

  private stopAllArtifactSideChatStreams() {
    for (const controller of this.artifactSideChatAborts.values()) {
      controller.abort();
    }
    this.artifactSideChatAborts.clear();
  }

  async sendArtifactSideChatMessage(
    artifactId: string,
    chatId: string,
    body: {
      content: string;
      attachments: Attachment[];
      quotes: OrchSideChatQuote[];
      model_override?: string | null;
    },
    callbacks?: {
      onLiveEdit?: (edit: OrchArtifactSideChatEdit, sideChat: OrchArtifactSideChat) => void;
      onError?: (message: string) => void;
    }
  ): Promise<{ ok: boolean; sawUserEvent: boolean }> {
    if (this.artifactSideChatStreams[chatId]?.streaming) {
      return { ok: false, sawUserEvent: false };
    }
    const currentSnapshot = this.artifactSideChats.find((c) => c.id === chatId) ?? null;
    const controller = new AbortController();
    this.artifactSideChatAborts.set(chatId, controller);
    this.artifactSideChatStreams[chatId] = {
      streaming: true,
      content: '',
      thought: '',
      toolCalls: [],
      edits: [],
      error: null
    };

    let sawUserEvent = false;
    let sawDoneOrError = false;
    let hadError = false;

    const patchStream = (
      updater: (prev: ArtifactSideChatStreamState) => ArtifactSideChatStreamState
    ) => {
      if (this.artifactSideChatAborts.get(chatId) !== controller) return;
      const prev = this.artifactSideChatStreams[chatId];
      if (!prev) return;
      this.artifactSideChatStreams[chatId] = updater(prev);
    };

    try {
      await api.streamOrchestratorArtifactSideChat(
        artifactId,
        chatId,
        body,
        {
          onUserMessage: (userMsg) => {
            sawUserEvent = true;
            const existing =
              this.artifactSideChats.find((c) => c.id === chatId) ?? currentSnapshot;
            if (existing && !existing.messages.some((m) => m.id === userMsg.id)) {
              this.upsertArtifactSideChat({
                ...existing,
                messages: [...existing.messages, userMsg]
              });
            }
          },
          onDelta: (chunk) => {
            patchStream((prev) => ({ ...prev, content: prev.content + chunk }));
          },
          onThought: (thought) => {
            patchStream((prev) => ({ ...prev, thought }));
          },
          onToolCall: (tc) => {
            patchStream((prev) => {
              const idx = prev.toolCalls.findIndex((item) => item.id === tc.id);
              const nextToolCalls =
                idx >= 0
                  ? prev.toolCalls.map((item, i) => (i === idx ? { ...item, ...tc } : item))
                  : [...prev.toolCalls, tc];
              return { ...prev, toolCalls: nextToolCalls };
            });
          },
          onLiveEdit: (edit, updatedSideChat) => {
            this.upsertArtifactSideChat(updatedSideChat);
            patchStream((prev) =>
              prev.edits.some((e) => e.id === edit.id)
                ? prev
                : { ...prev, edits: [...prev.edits, edit] }
            );
            callbacks?.onLiveEdit?.(edit, updatedSideChat);
          },
          onDone: (assistantMsg, updatedSideChat) => {
            sawDoneOrError = true;
            if (updatedSideChat) {
              this.upsertArtifactSideChat(updatedSideChat);
            } else if (assistantMsg) {
              const existing =
                this.artifactSideChats.find((c) => c.id === chatId) ?? currentSnapshot;
              if (existing && !existing.messages.some((m) => m.id === assistantMsg.id)) {
                this.upsertArtifactSideChat({
                  ...existing,
                  messages: [...existing.messages, assistantMsg]
                });
              }
            }
          },
          onError: (err) => {
            sawDoneOrError = true;
            hadError = true;
            patchStream((prev) => ({ ...prev, error: err }));
          }
        },
        controller.signal
      );

      if (!sawDoneOrError && !controller.signal.aborted) {
        const streamed = this.artifactSideChatStreams[chatId]?.content.trim() ?? '';
        if (streamed) {
          await this.loadArtifactSideChats(artifactId).catch(() => null);
        } else {
          hadError = true;
          const msg = 'Side chat stream ended unexpectedly. Try again.';
          patchStream((prev) => ({ ...prev, error: msg }));
          callbacks?.onError?.(msg);
        }
      }
      return { ok: !hadError && !controller.signal.aborted, sawUserEvent };
    } catch (e: unknown) {
      if (e instanceof Error && e.name === 'AbortError') {
        return { ok: false, sawUserEvent };
      }
      const msg = e instanceof Error ? e.message : 'Side chat request failed';
      patchStream((prev) => ({ ...prev, error: msg }));
      callbacks?.onError?.(msg);
      return { ok: false, sawUserEvent };
    } finally {
      if (this.artifactSideChatAborts.get(chatId) === controller) {
        this.artifactSideChatAborts.delete(chatId);
        const existing = this.artifactSideChatStreams[chatId];
        if (existing) {
          this.artifactSideChatStreams[chatId] = {
            ...existing,
            streaming: false,
            content: '',
            thought: '',
            toolCalls: [],
            edits: []
          };
        }
      }
    }
  }

  upsertArtifactSideChat(sideChat: OrchArtifactSideChat): void {
    this.artifactSideChats = mergeArtifactSideChatIntoList(this.artifactSideChats, sideChat);
    if (
      sideChat.status === 'discarded' &&
      this.activeSideChatByArtifact[sideChat.artifact_id] === sideChat.id
    ) {
      const nextId = nextArtifactSideChatAfterDiscard(
        this.artifactSideChats,
        sideChat.artifact_id,
        sideChat.id
      );
      this.activeSideChatByArtifact[sideChat.artifact_id] = nextId;
      if (!nextId) {
        this.sideChatOpenByArtifact[sideChat.artifact_id] = false;
      }
    }
  }

  async loadArtifactSideChats(artifactId: string): Promise<OrchArtifactSideChat[]> {
    const res = await api.listOrchestratorArtifactSideChats(artifactId);
    const others = this.artifactSideChats.filter((chat) => chat.artifact_id !== artifactId);
    let merged = others;
    for (const chat of res.side_chats ?? []) {
      merged = mergeArtifactSideChatIntoList(merged, chat);
    }
    this.artifactSideChats = merged;
    return this.sideChatsForArtifact(artifactId);
  }

  async createArtifactSideChat(
    artifactId: string,
    body?: {
      title?: string | null;
      anchor_kind?: OrchArtifactSideChatAnchorKind | null;
      anchor?: OrchSideChatQuote | null;
    }
  ): Promise<OrchArtifactSideChat> {
    const res = await api.createOrchestratorArtifactSideChat(artifactId, body);
    this.upsertArtifactSideChat(res.side_chat);
    this.activeSideChatByArtifact[artifactId] = res.side_chat.id;
    this.sideChatOpenByArtifact[artifactId] = true;
    return res.side_chat;
  }

  selectArtifactSideChat(artifactId: string, chatId: string): void {
    this.activeSideChatByArtifact[artifactId] = chatId;
    this.sideChatOpenByArtifact[artifactId] = true;
  }

  openArtifactSideChatPane(artifactId: string): void {
    this.sideChatOpenByArtifact[artifactId] = true;
  }

  closeArtifactSideChat(artifactId: string): void {
    this.sideChatOpenByArtifact[artifactId] = false;
  }

  async updateArtifactSideChatModel(
    artifactId: string,
    chatId: string,
    modelOverride: string | null
  ): Promise<OrchArtifactSideChat> {
    this.stopArtifactSideChatStream(chatId);
    const res = await api.updateOrchestratorArtifactSideChat(artifactId, chatId, {
      model_override: modelOverride
    });
    this.upsertArtifactSideChat(res.side_chat);
    return res.side_chat;
  }

  async undoArtifactSideChatEdit(
    artifactId: string,
    chatId: string,
    editId: string,
    undone?: boolean
  ): Promise<OrchArtifactSideChat> {
    const res = await api.undoOrchestratorArtifactSideChatEdit(
      artifactId,
      chatId,
      editId,
      undone === undefined ? undefined : { undone }
    );
    this.upsertArtifactSideChat(res.side_chat);
    return res.side_chat;
  }

  async applyArtifactSideChat(artifactId: string, chatId: string) {
    this.stopArtifactSideChatStream(chatId);
    const res = await api.applyOrchestratorArtifactSideChat(artifactId, chatId);
    this.artifacts = upsertById(this.artifacts, res.artifact);
    if (this.loadedPlanText[res.artifact.id] !== undefined) {
      delete this.loadedPlanText[res.artifact.id];
    }
    this.upsertArtifactSideChat(res.side_chat);
    for (const rebased of res.rebased_side_chats ?? []) {
      this.upsertArtifactSideChat(rebased);
    }
    return res;
  }

  async sendArtifactSideChatToThread(
    artifactId: string,
    chatId: string,
    note?: string | null
  ): Promise<OrchArtifactSideChat> {
    const res = await api.sendOrchestratorArtifactSideChatToThread(
      artifactId,
      chatId,
      note === undefined ? undefined : { note }
    );
    this.upsertArtifactSideChat(res.side_chat);
    await this.sendTaskFollowup(res.task_id, res.prompt);
    return res.side_chat;
  }

  async discardArtifactSideChat(
    artifactId: string,
    chatId: string
  ): Promise<OrchArtifactSideChat> {
    this.stopArtifactSideChatStream(chatId);
    const res = await api.discardOrchestratorArtifactSideChat(artifactId, chatId);
    delete this.artifactSideChatStreams[chatId];
    delete this.artifactSideChatDrafts[chatId];
    this.upsertArtifactSideChat(res.side_chat);
    return res.side_chat;
  }

  get openStandaloneChats(): OrchStandaloneChat[] {
    return filterOpenStandaloneChats(this.standaloneChats);
  }

  get archivedStandaloneChats(): OrchStandaloneChat[] {
    return filterArchivedStandaloneChats(this.standaloneChats);
  }

  get activeStandaloneChat(): OrchStandaloneChat | null {
    const open = this.openStandaloneChats;
    if (open.length === 0) return null;
    if (this.activeStandaloneChatId) {
      const found = open.find((chat) => chat.id === this.activeStandaloneChatId);
      if (found) return found;
    }
    return open[open.length - 1] ?? null;
  }

  get hasStreamingStandaloneChat(): boolean {
    return Object.values(this.standaloneChatStreams).some((s) => s.streaming);
  }

  isStandaloneChatStreaming(chatId: string): boolean {
    return Boolean(this.standaloneChatStreams[chatId]?.streaming);
  }

  stopStandaloneChatStream(chatId: string) {
    const controller = this.standaloneChatAborts.get(chatId);
    if (controller) {
      this.standaloneChatAborts.delete(chatId);
      controller.abort();
    }
    const existing = this.standaloneChatStreams[chatId];
    if (existing?.streaming) {
      this.standaloneChatStreams[chatId] = {
        ...existing,
        streaming: false,
        content: '',
        thought: '',
        toolCalls: []
      };
    }
  }

  stopAllStandaloneChatStreams() {
    for (const controller of this.standaloneChatAborts.values()) {
      controller.abort();
    }
    this.standaloneChatAborts.clear();
    for (const [chatId, state] of Object.entries(this.standaloneChatStreams)) {
      if (state.streaming) {
        this.standaloneChatStreams[chatId] = {
          ...state,
          streaming: false,
          content: '',
          thought: '',
          toolCalls: []
        };
      }
    }
  }

  upsertStandaloneChat(chat: OrchStandaloneChat): void {
    this.standaloneChats = mergeStandaloneChatIntoList(this.standaloneChats, chat);
    if (chat.status !== 'open') {
      this.stopStandaloneChatStream(chat.id);
    }
    if (chat.status !== 'open' && this.activeStandaloneChatId === chat.id) {
      const nextId = nextStandaloneChatAfterDiscard(this.standaloneChats, chat.id);
      this.activeStandaloneChatId = nextId;
      if (!nextId) {
        this.closeStandaloneChat();
      }
    }
  }

  async loadStandaloneChats(): Promise<OrchStandaloneChat[]> {
    const res = await api.listOrchestratorStandaloneChats();
    let merged: OrchStandaloneChat[] = [];
    for (const chat of res.side_chats ?? []) {
      merged = mergeStandaloneChatIntoList(merged, chat);
    }
    this.standaloneChats = merged;
    if (
      this.activeStandaloneChatId &&
      !this.openStandaloneChats.some((c) => c.id === this.activeStandaloneChatId)
    ) {
      this.activeStandaloneChatId =
        this.openStandaloneChats[this.openStandaloneChats.length - 1]?.id ?? null;
    }
    return this.openStandaloneChats;
  }

  openStandaloneChat(opts?: { createIfEmpty?: boolean; projectId?: string | null }): void {
    this.standaloneChatOpen = true;
    this.activeCardKey = STANDALONE_CHAT_CARD_KEY;
    const open = this.openStandaloneChats;
    if (open.length > 0) {
      if (!this.activeStandaloneChatId || !open.some((c) => c.id === this.activeStandaloneChatId)) {
        this.activeStandaloneChatId = open[open.length - 1].id;
      }
      return;
    }
    if (opts?.createIfEmpty !== false) {
      void this.createStandaloneChat({ project_id: opts?.projectId ?? null }).catch((e: unknown) => {
        this.onErrorToast?.(
          e instanceof Error ? e.message : 'Could not open standalone chat.'
        );
      });
    }
  }

  toggleStandaloneChat(opts?: { projectId?: string | null }): void {
    if (this.standaloneChatOpen && this.activeCardKey === STANDALONE_CHAT_CARD_KEY) {
      this.closeStandaloneChat();
    } else {
      this.openStandaloneChat({ createIfEmpty: true, projectId: opts?.projectId ?? null });
    }
  }

  async createStandaloneChat(body?: CreateStandaloneChatBody): Promise<OrchStandaloneChat> {
    const res = await api.createOrchestratorStandaloneChat(body);
    this.upsertStandaloneChat(res.side_chat);
    this.activeStandaloneChatId = res.side_chat.id;
    this.standaloneChatOpen = true;
    this.activeCardKey = STANDALONE_CHAT_CARD_KEY;
    return res.side_chat;
  }

  selectStandaloneChat(chatId: string): void {
    this.activeStandaloneChatId = chatId;
    this.standaloneChatOpen = true;
    this.activeCardKey = STANDALONE_CHAT_CARD_KEY;
  }

  closeStandaloneChat(): void {
    this.standaloneChatOpen = false;
    if (this.activeCardKey === STANDALONE_CHAT_CARD_KEY) {
      this.activeCardKey = null;
    }
  }

  async updateStandaloneChatModel(
    chatId: string,
    modelOverride: string | null
  ): Promise<OrchStandaloneChat> {
    this.stopStandaloneChatStream(chatId);
    const res = await api.updateOrchestratorStandaloneChat(chatId, {
      model_override: modelOverride
    });
    this.upsertStandaloneChat(res.side_chat);
    return res.side_chat;
  }

  async sendStandaloneChatMessage(
    chatId: string,
    body: {
      content: string;
      attachments?: Attachment[];
      model_override?: string | null;
    }
  ): Promise<{ ok: boolean; sawUserEvent: boolean }> {
    if (this.standaloneChatStreams[chatId]?.streaming) {
      this.stopStandaloneChatStream(chatId);
    }
    const currentSnapshot = this.standaloneChats.find((c) => c.id === chatId) ?? null;
    const controller = new AbortController();
    this.standaloneChatAborts.set(chatId, controller);
    this.standaloneChatStreams[chatId] = {
      streaming: true,
      content: '',
      thought: '',
      toolCalls: [],
      error: null
    };

    let sawUserEvent = false;
    let sawDoneOrError = false;
    let hadError = false;

    const patchStream = (
      updater: (prev: StandaloneChatStreamState) => StandaloneChatStreamState
    ) => {
      if (this.standaloneChatAborts.get(chatId) !== controller) return;
      const prev = this.standaloneChatStreams[chatId];
      if (!prev) return;
      this.standaloneChatStreams[chatId] = updater(prev);
    };

    try {
      await api.streamOrchestratorStandaloneChat(
        chatId,
        body,
        {
          onUserMessage: (userMsg) => {
            sawUserEvent = true;
            const existing = this.standaloneChats.find((c) => c.id === chatId) ?? currentSnapshot;
            if (existing && !existing.messages.some((m) => m.id === userMsg.id)) {
              this.upsertStandaloneChat({
                ...existing,
                messages: [...existing.messages, userMsg]
              });
            }
          },
          onDelta: (chunk) => {
            patchStream((prev) => ({ ...prev, content: prev.content + chunk }));
          },
          onThought: (thought) => {
            patchStream((prev) => ({ ...prev, thought }));
          },
          onToolCall: (tc) => {
            patchStream((prev) => {
              const idx = prev.toolCalls.findIndex((item) => item.id === tc.id);
              const nextToolCalls =
                idx >= 0
                  ? prev.toolCalls.map((item, i) => (i === idx ? { ...item, ...tc } : item))
                  : [...prev.toolCalls, tc];
              return { ...prev, toolCalls: nextToolCalls };
            });
          },
          onDone: ({ message: assistantMsg, side_chat: updatedSideChat }) => {
            sawDoneOrError = true;
            if (updatedSideChat) {
              this.upsertStandaloneChat(updatedSideChat);
            } else if (assistantMsg) {
              const existing =
                this.standaloneChats.find((c) => c.id === chatId) ?? currentSnapshot;
              if (existing && !existing.messages.some((m) => m.id === assistantMsg.id)) {
                this.upsertStandaloneChat({
                  ...existing,
                  messages: [...existing.messages, assistantMsg]
                });
              }
            }
          },
          onError: (err) => {
            sawDoneOrError = true;
            hadError = true;
            patchStream((prev) => ({ ...prev, error: err }));
          }
        },
        controller.signal
      );

      if (!sawDoneOrError && !controller.signal.aborted) {
        const streamed = this.standaloneChatStreams[chatId]?.content.trim() ?? '';
        if (streamed) {
          await this.loadStandaloneChats().catch(() => null);
        } else {
          hadError = true;
          patchStream((prev) => ({
            ...prev,
            error: 'Chat stream ended unexpectedly. Try again.'
          }));
        }
      }
      return { ok: !hadError && !controller.signal.aborted, sawUserEvent };
    } catch (e: unknown) {
      if (e instanceof Error && e.name === 'AbortError') {
        return { ok: false, sawUserEvent };
      }
      const msg = e instanceof Error ? e.message : 'Chat request failed';
      patchStream((prev) => ({ ...prev, error: msg }));
      return { ok: false, sawUserEvent };
    } finally {
      if (this.standaloneChatAborts.get(chatId) === controller) {
        this.standaloneChatAborts.delete(chatId);
        const existing = this.standaloneChatStreams[chatId];
        if (existing) {
          this.standaloneChatStreams[chatId] = {
            ...existing,
            streaming: false,
            content: '',
            thought: '',
            toolCalls: []
          };
        }
      }
    }
  }

  async archiveStandaloneChat(chatId: string): Promise<OrchStandaloneChat> {
    this.stopStandaloneChatStream(chatId);
    delete this.standaloneChatStreams[chatId];
    delete this.standaloneChatDrafts[chatId];
    const res = await api.updateOrchestratorStandaloneChat(chatId, { status: 'archived' });
    this.upsertStandaloneChat(res.side_chat);
    return res.side_chat;
  }

  async restoreStandaloneChat(chatId: string): Promise<OrchStandaloneChat> {
    const res = await api.updateOrchestratorStandaloneChat(chatId, { status: 'open' });
    this.upsertStandaloneChat(res.side_chat);
    this.selectStandaloneChat(res.side_chat.id);
    return res.side_chat;
  }

  async discardStandaloneChat(chatId: string): Promise<OrchStandaloneChat> {
    this.stopStandaloneChatStream(chatId);
    delete this.standaloneChatStreams[chatId];
    delete this.standaloneChatDrafts[chatId];
    const res = await api.discardOrchestratorStandaloneChat(chatId);
    this.upsertStandaloneChat(res.side_chat);
    return res.side_chat;
  }

  async seedStandaloneChatFromReply(
    card: OrchReplyCard,
    turn: PendingLauncherReplyTurn,
    projectId?: string | null
  ): Promise<OrchStandaloneChat | null> {
    const seed_messages = card.turns.flatMap((t) => [
      { role: 'user' as const, content: t.promptText },
      {
        role: 'assistant' as const,
        content: t.replyContent,
        ...(t.artifactIds && t.artifactIds.length > 0 ? { artifact_ids: t.artifactIds } : {})
      }
    ]);
    try {
      const res = await api.createOrchestratorStandaloneChat({
        title: deriveStandaloneChatTitle(card.turns[0]?.promptText),
        project_id: projectId ?? null,
        context_items: card.attachedThreads,
        seed_messages
      });
      this.upsertStandaloneChat(res.side_chat);
      this.activeStandaloneChatId = res.side_chat.id;
      if (this.mcpSetupTurnMs !== turn.submittedAtMs) {
        this.standaloneChatOpen = true;
        this.activeCardKey = STANDALONE_CHAT_CARD_KEY;
      }
      return res.side_chat;
    } catch {
      const next = [card, ...this.replyCards.filter((c) => c.id !== card.id)].slice(0, 10);
      this.replyCards = next;
      saveReplyCardsForChat(this.chat?.id ?? this.replyCardsChatId, next);
      this.focusReplyCard(card.id, turn);
      return null;
    }
  }

  async retryPlanExplainer(decisionId: string): Promise<void> {
    this.explainerStatusByDecision = {
      ...this.explainerStatusByDecision,
      [decisionId]: { status: 'queued', reason: null, artifact_id: null }
    };
    try {
      await api.retryPlanExplainer(decisionId);
    } catch (e: unknown) {
      this.explainerStatusByDecision = {
        ...this.explainerStatusByDecision,
        [decisionId]: {
          status: 'failed',
          reason: e instanceof Error ? e.message : 'Explainer retry failed'
        }
      };
    }
  }
  // --- Event reducer -----------------------------------------------------------

  handleEvent(ev: OrchEvent) {
    switch (ev.kind) {
      case 'task_created': {
        this.tasks = upsertById(this.tasks, ev.task, true);
        this.unacknowledgeTask(ev.task.id);
        // Roger's reply did not dispatch a fix thread, even if one starts while it is pending.
        if (isAutoFixTask(ev.task) || ev.task.parent_task_id) break;
        this.lastLaunchEcho = isThreadBlocked(ev.task)
          ? `On hold: ${ev.task.title}`
          : `Started thread: ${ev.task.title}`;
        break;
      }
      case 'task_updated': {
        const transitioningToReview =
          (ev.task.status === 'completed' || ev.task.status === 'ready_to_ship') &&
          !ev.task.acknowledged_at;
        const switchToReview = transitioningToReview
          ? this.wasViewingResultsForTask(ev.task.id)
          : false;
        if (transitioningToReview) {
          this.resolvePendingResultsForTask(ev.task.id, null);
        }
        this.tasks = upsertById(this.tasks, ev.task);
        if (isTaskClosedOrMerging(ev.task)) {
          this.acknowledgeTask(ev.task.id);
        } else if (
          ev.task.status === 'running' ||
          ev.task.status === 'testing' ||
          ev.task.status === 'ready_to_ship' ||
          hasPendingMergePushError(ev.task)
        ) {
          this.unacknowledgeTask(ev.task.id);
        }
        if (
          ev.task.status === 'ready_to_ship' ||
          ev.task.status === 'shipping' ||
          ev.task.status === 'completed' ||
          ev.task.status === 'failed' ||
          ev.task.status === 'cancelled' ||
          ev.task.status === 'paused'
        ) {
          const { [ev.task.id]: _done, ...rest } = this.liveActivity;
          this.liveActivity = rest;
        }
        if (switchToReview) {
          this.activeCardKey = `review:${ev.task.id}`;
          this.recentlySupersededResultsCard = null;
        }
        break;
      }
      case 'wakeup_status': {
        if (this.pendingReplyTurns.length > 0 || this.dispatchSubmitting) break;
        this.lastLaunchEcho = firstEchoLine(ev.text) ?? this.lastLaunchEcho;
        break;
      }
      case 'task_progress': {
        const prev = this.liveActivity[ev.task_id] ?? {
          activity: '',
          toolCalls: [],
          preview: ''
        };
        const nextToolCalls = ev.tool_call
          ? upsertToolCall(prev.toolCalls, withoutToolOutput(ev.tool_call))
          : prev.toolCalls;
        this.liveActivity = {
          ...this.liveActivity,
          [ev.task_id]: {
            activity: ev.activity || prev.activity,
            toolCalls: nextToolCalls,
            preview: ev.delta_preview !== null ? ev.delta_preview : prev.preview
          }
        };
        const existing = this.taskById[ev.task_id];
        if (existing) {
          this.tasks = upsertById(this.tasks, {
            ...existing,
            current_activity: ev.activity || existing.current_activity
          });
        }
        break;
      }
      case 'task_turn_finished': {
        const existing = this.taskById[ev.task_id];
        if (existing) {
          this.tasks = upsertById(this.tasks, {
            ...existing,
            latest_summary: ev.summary || existing.latest_summary,
            current_activity: finishedTurnActivity(existing)
          });
        }
        const prev = this.liveActivity[ev.task_id];
        if (prev) {
          this.liveActivity = {
            ...this.liveActivity,
            [ev.task_id]: {
              ...prev,
              activity: '',
              preview: ev.assistant_message || prev.preview
            }
          };
        }
        if (
          this.modalTarget?.kind === 'activity' &&
          this.modalTarget.taskId === ev.task_id
        ) {
          void this.loadTaskActivitySummary(ev.task_id);
          void this.loadTaskDetail(ev.task_id);
        }
        break;
      }
      case 'task_completed': {
        const switchToReview = this.wasViewingResultsForTask(ev.task_id);
        this.resolvePendingResultsForTask(ev.task_id, null);
        for (const art of ev.artifacts ?? []) {
          this.artifacts = upsertById(this.artifacts, art);
        }
        const existing = this.taskById[ev.task_id];
        if (!existing || (!existing.merge_queued && !existing.merge_in_progress)) {
          this.unacknowledgeTask(ev.task_id);
        }
        if (existing) {
          this.tasks = upsertById(this.tasks, {
            ...existing,
            latest_summary: ev.summary || existing.latest_summary,
            current_activity: finishedTurnActivity(existing),
            updated_at: new Date().toISOString()
          });
        }
        const { [ev.task_id]: _done, ...rest } = this.liveActivity;
        this.liveActivity = rest;
        if (switchToReview) {
          this.activeCardKey = `review:${ev.task_id}`;
          this.recentlySupersededResultsCard = null;
        }
        if (
          this.modalTarget?.kind === 'activity' &&
          this.modalTarget.taskId === ev.task_id
        ) {
          void this.loadTaskActivitySummary(ev.task_id);
          void this.loadTaskDetail(ev.task_id);
        }
        break;
      }
      case 'task_failed': {
        const existing = this.taskById[ev.task_id];
        if (existing) {
          this.tasks = upsertById(this.tasks, {
            ...existing,
            status: 'failed',
            error: ev.error,
            current_activity: null,
            updated_at: new Date().toISOString()
          });
        }
        const { [ev.task_id]: _done, ...rest } = this.liveActivity;
        this.liveActivity = rest;
        if (
          this.modalTarget?.kind === 'activity' &&
          this.modalTarget.taskId === ev.task_id
        ) {
          void this.loadTaskActivitySummary(ev.task_id);
          void this.loadTaskDetail(ev.task_id);
        }
        break;
      }
      case 'task_deleted': {
        this.removeTask(ev.task_id);
        break;
      }
      case 'task_cancelled': {
        const existing = this.taskById[ev.task_id];
        if (existing) {
          this.tasks = upsertById(this.tasks, {
            ...existing,
            status: 'cancelled',
            current_activity: null,
            updated_at: new Date().toISOString()
          });
        }
        const { [ev.task_id]: _done, ...rest } = this.liveActivity;
        this.liveActivity = rest;
        if (ev.task_id in this.taskTestRuns) {
          const { [ev.task_id]: _run, ...restRuns } = this.taskTestRuns;
          this.taskTestRuns = restRuns;
        }
        break;
      }
      case 'decision_requested': {
        const isNonResults = ev.decision.kind !== 'results';
        const switchToNewCard = isNonResults
          ? this.wasViewingResultsForTask(ev.decision.task_id)
          : false;
        if (isNonResults) {
          this.resolvePendingResultsForTask(ev.decision.task_id, null);
        }
        this.decisions = upsertById(this.decisions, ev.decision, true);
        this.carryPlanDraft(ev.decision);
        const linked = ev.artifacts ?? [];
        for (const art of linked) {
          this.artifacts = upsertById(this.artifacts, art);
        }
        if (linked.length > 0) {
          this.decisionArtifactIds = {
            ...this.decisionArtifactIds,
            [ev.decision.id]: linked.map((a) => a.id)
          };
        }
        const existing = this.taskById[ev.decision.task_id];
        if (existing) {
          this.tasks = upsertById(this.tasks, {
            ...existing,
            status: 'needs_decision',
            current_activity: null
          });
        }
        if (switchToNewCard) {
          this.activeCardKey = decisionCardKey(ev.decision.id);
          this.recentlySupersededResultsCard = null;
        }
        break;
      }
      case 'decision_updated': {
        this.decisions = upsertById(this.decisions, ev.decision);
        break;
      }
      case 'decision_resolved': {
        if (
          ev.decision.kind === 'results' &&
          ev.decision.status === 'resolved' &&
          this.activeCardKey === decisionCardKey(ev.decision.id)
        ) {
          this.recentlySupersededResultsCard = {
            taskId: ev.decision.task_id,
            at: Date.now()
          };
        }
        this.decisions = upsertById(this.decisions, ev.decision);
        this.stopPlanSideChatsForDecision(ev.decision.id);
        const currentExplainer = this.explainerStatusByDecision[ev.decision.id];
        if (
          currentExplainer &&
          (currentExplainer.status === 'queued' || currentExplainer.status === 'generating')
        ) {
          const { [ev.decision.id]: _cleared, ...restExplainer } = this.explainerStatusByDecision;
          this.explainerStatusByDecision = restExplainer;
        }
        break;
      }
      case 'plan_explainer_status': {
        this.explainerStatusByDecision = {
          ...this.explainerStatusByDecision,
          [ev.decision_id]: {
            status: ev.status,
            reason: ev.reason ?? null,
            artifact_id: ev.artifact_id ?? null
          }
        };
        break;
      }
      case 'mcp_setup_updated': {
        this.mcpSetupEvents.set(ev.setup_id, (this.mcpSetupEvents.get(ev.setup_id) ?? 0) + 1);
        if (!ev.setup) {
          this.removeMcpSetup(ev.setup_id);
          break;
        }
        const opened = !this.mcpSetups.some((s) => s.id === ev.setup_id);
        this.upsertMcpSetup(ev.setup);
        if (opened) this.focusNewMcpSetup(ev.setup_id);
        break;
      }
      case 'plan_reply_updated': {
        this.upsertPlanReply(ev.reply);
        break;
      }
      case 'plan_side_chat_updated': {
        this.upsertPlanSideChat(ev.side_chat);
        break;
      }
      case 'artifact_side_chat_updated': {
        this.upsertArtifactSideChat(ev.side_chat);
        break;
      }
      case 'standalone_chat_updated': {
        this.upsertStandaloneChat(ev.side_chat);
        break;
      }
      case 'plan_reply_progress': {
        // A throttled frame can land after the turn has already ended.
        const reply = this.planReplies.find((r) => r.id === ev.reply_id);
        if (reply && !reply.working) break;
        this.planReplyProgress[ev.reply_id] = { activity: ev.activity, preview: ev.preview };
        break;
      }
      case 'artifact_published':
      case 'artifact_updated': {
        this.artifacts = upsertById(this.artifacts, ev.artifact);
        if (ev.kind === 'artifact_updated') {
          delete this.loadedPlanText[ev.artifact.id];
        }
        if (
          ev.kind === 'artifact_published' &&
          ev.artifact.decision_id &&
          ev.artifact.kind === 'video' &&
          ev.artifact.metadata?.ref === 'plan-explainer'
        ) {
          this.explainerStatusByDecision = {
            ...this.explainerStatusByDecision,
            [ev.artifact.decision_id]: {
              status: 'ready',
              artifact_id: ev.artifact.id
            }
          };
        }
        if (ev.by_roger) this.attachArtifactToPendingReply(ev.artifact.id);
        break;
      }
      case 'permission_requested': {
        this.upsertPermission(ev.permission, ev.task_id);
        break;
      }
      case 'permission_resolved': {
        this.removePermission(ev.permission_id);
        break;
      }
      case 'approval_requested': {
        this.upsertApproval(ev.approval, ev.task_id);
        break;
      }
      case 'approval_resolved': {
        this.removeApproval(ev.approval.id);
        break;
      }
      case 'task_activity_summary_updated': {
        const taskId = ev.summary.task_id;
        this.activitySummaries = {
          ...this.activitySummaries,
          [taskId]: ev.summary
        };
        this.activitySummaryErrors = {
          ...this.activitySummaryErrors,
          [taskId]: null
        };
        break;
      }
      case 'task_test_run_updated': {
        if (ev.run) {
          this.taskTestRuns = { ...this.taskTestRuns, [ev.task_id]: ev.run };
        } else if (ev.task_id in this.taskTestRuns) {
          const { [ev.task_id]: _removed, ...rest } = this.taskTestRuns;
          this.taskTestRuns = rest;
        }
        break;
      }
      case 'task_merge_completed': {
        this.completedMerges += 1;
        const pushError = ev.merge.push_error?.trim() || null;
        if (pushError) {
          this.unacknowledgeTask(ev.task_id);
        } else {
          this.acknowledgeTask(ev.task_id);
        }
        const existing = this.taskById[ev.task_id];
        if (existing) {
          const nowIso = new Date().toISOString();
          this.tasks = upsertById(this.tasks, {
            ...existing,
            status: 'completed',
            worktree_path: null,
            merge_queued: false,
            merge_queued_strategy: null,
            merge_in_progress: false,
            merge_blocker: null,
            conflict_resolution: null,
            merged_at: existing.merged_at ?? nowIso,
            acknowledged_at: pushError ? null : (existing.acknowledged_at ?? nowIso),
            merge_push_error: pushError,
            current_activity: null,
            error: null
          });
        }
        const { [ev.task_id]: _done, ...rest } = this.liveActivity;
        this.liveActivity = rest;
        break;
      }
      case 'task_merge_blocked': {
        const existing = this.taskById[ev.task_id];
        if (existing) {
          this.tasks = upsertById(this.tasks, {
            ...existing,
            status: existing.status === 'shipping' ? 'ready_to_ship' : existing.status,
            merge_queued: false,
            merge_queued_strategy: null,
            merge_in_progress: false,
            merge_blocker: ev.blocker,
            conflict_resolution: null,
            current_activity: finishedTurnActivity(existing)
          });
        }
        this.unacknowledgeTask(ev.task_id);
        break;
      }
    }
  }
}

export const orchestratorStore = new OrchestratorStore();
