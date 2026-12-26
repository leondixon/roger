import { isLiveTaskStatus } from './orchestratorActivity';
import { deckCardTaskIds, type DeckCardTone } from './orchestratorDeckCards';
import { isPlanDecision } from './orchestratorPlanCard';
import { isWaitingOnSubthreads } from './orchestratorSubthreads';
import type { OrchDeckCard } from './stores/orchestrator.svelte';
import { isThreadBlocked } from './threadBlocking';
import type { OrchTask } from './types';

export type ThreadHudGroupKey =
  | 'attention'
  | 'working'
  | 'queued'
  | 'blocked'
  | 'paused'
  | 'completed'
  | 'ended';

export type ThreadStepKey = 'plan' | 'decision' | 'approval' | 'review';

export type ThreadDockSectionKey = ThreadStepKey | Exclude<ThreadHudGroupKey, 'attention'>;

export const THREAD_DOCK_SECTION_ORDER: readonly ThreadDockSectionKey[] = [
  'plan',
  'decision',
  'approval',
  'review',
  'working',
  'queued',
  'blocked',
  'paused',
  'completed',
  'ended'
] as const;

export const THREAD_DOCK_SECTION_LABELS: Record<ThreadDockSectionKey, string> = {
  plan: 'Plan',
  decision: 'Decision',
  approval: 'Approval',
  review: 'Review',
  working: 'Working',
  queued: 'Queued · Compute',
  blocked: 'Blocked',
  paused: 'Paused',
  completed: 'Completed',
  ended: 'Failed / Cancelled'
};

export const THREAD_STEP_TONES: Record<ThreadStepKey, DeckCardTone> = {
  plan: 'plan',
  decision: 'warn',
  approval: 'danger',
  review: 'accent'
};

export function isThreadStepSection(key: ThreadDockSectionKey): key is ThreadStepKey {
  return key in THREAD_STEP_TONES;
}

/** Completed (and failed/cancelled) threads age out of the compact dock after 5 minutes. */
export const COMPLETED_THREAD_TTL_MS = 5 * 60 * 1000;

/** Compact total row budget for the bottom-right dock; completed threads yield first. */
export const DEFAULT_HUD_MAX_ROWS = 7;

/** Reactive ticker cadence so aged-out completed threads fade without manual reload. */
export const HUD_TICK_INTERVAL_MS = 15_000;

/** How far back the dock's Failed / Cancelled view reaches. */
export const FAILED_THREADS_WINDOW_MS = 7 * 24 * 60 * 60 * 1000;

/** Dismissal time in epoch milliseconds, keyed by task ID. */
export type ThreadDismissals = Readonly<Record<string, number>>;

export interface ThreadsHudGroups {
  attention: OrchTask[];
  working: OrchTask[];
  queued: OrchTask[];
  blocked: OrchTask[];
  paused: OrchTask[];
  completed: OrchTask[];
  ended: OrchTask[];
}

export interface ThreadsHudOptions {
  /** Current timestamp in epoch milliseconds. */
  nowMs: number;
  /** Task IDs that currently have a card waiting in the deck (Needs card). */
  cardTaskIds?: ReadonlySet<string> | Readonly<Record<string, string>>;
  /** Time-to-live for completed/terminal threads in the compact dock. Defaults to 5 minutes. */
  completedTtlMs?: number;
  /** Maximum total rows before completed/terminal threads yield. Defaults to 7. */
  maxVisibleRows?: number;
}

export interface ThreadsHudSelection {
  /** Filtered groups shown in the compact bottom-right dock. */
  visible: ThreadsHudGroups;
  /** Full unfiltered groups shown when the user expands History. */
  all: ThreadsHudGroups;
  /** Count of rows visible in the compact dock. */
  visibleCount: number;
  /** Count of active priority threads (Needs card + Working). */
  activeCount: number;
  /** Terminal threads (completed/failed/cancelled) hidden by TTL or space budget. */
  hiddenHistoryTasks: OrchTask[];
  /** Number of hidden threads surfaced behind the `History (N)` footer link. */
  hiddenCount: number;
  /** Total terminal threads (completed + failed/cancelled) across visible and hidden. */
  totalHistoryCount: number;
  /** Milliseconds until the earliest visible terminal thread ages out, or null if none. */
  nextExpiryMs: number | null;
}

function cardKeyForTask(
  taskId: string,
  cardTaskIds: ReadonlySet<string> | Readonly<Record<string, string>> | undefined
): string | null {
  if (!cardTaskIds) return null;
  if (cardTaskIds instanceof Set) return cardTaskIds.has(taskId) ? '' : null;
  const key = (cardTaskIds as Readonly<Record<string, string>>)[taskId];
  return key ? key : null;
}

/**
 * Parse a task's completion/update timestamp (`updated_at`, falling back to `created_at`).
 * Returns `null` when missing or invalid.
 */
export function parseThreadTimestampMs(task: Pick<OrchTask, 'updated_at' | 'created_at'>): number | null {
  const primary = task.updated_at?.trim();
  if (primary) {
    const parsed = Date.parse(primary);
    if (Number.isFinite(parsed)) return parsed;
  }
  const fallback = task.created_at?.trim();
  if (fallback) {
    const parsed = Date.parse(fallback);
    if (Number.isFinite(parsed)) return parsed;
  }
  return null;
}

/** A merge that will happen without the user can still be called off until it starts. */
export function canCancelMerge(
  task: Pick<OrchTask, 'merge_queued' | 'merge_in_progress' | 'conflict_resolution'>
): boolean {
  return (
    !task.merge_in_progress &&
    (Boolean(task.merge_queued) || task.conflict_resolution?.mode === 'merge')
  );
}

export function describeMergePill(
  task: Pick<
    OrchTask,
    'status' | 'merge_queued' | 'merge_in_progress' | 'base_branch' | 'conflict_resolution'
  >
): { label: string; title: string } | null {
  const base = task.base_branch?.trim() || 'main';
  if (task.merge_in_progress) return { label: 'Merging…', title: `Merging into ${base}…` };
  if (task.status === 'shipping') {
    return { label: 'Shipping', title: `Waiting to merge into ${base}…` };
  }
  if (task.conflict_resolution?.mode === 'merge') {
    return {
      label: 'Merges after',
      title: `Merges into ${base} once the conflicts are resolved and the checks pass`
    };
  }
  if (!task.merge_queued) return null;
  if (task.status === 'testing') {
    return { label: 'Ships after testing', title: `Ships into ${base} when testing finishes` };
  }
  return {
    label: 'Merge queued',
    title: `Ships into ${base} after this thread finishes and its final checks end`
  };
}

export function isComputePausedTask(
  task: Pick<OrchTask, 'status' | 'compute_paused_at'>
): boolean {
  return task.status === 'queued' && Boolean(task.compute_paused_at);
}

/**
 * Classify a task into its Orchestrator Threads HUD status group.
 */
export function classifyThreadGroup(
  task: OrchTask,
  cardTaskIds?: ReadonlySet<string> | Readonly<Record<string, string>>
): ThreadHudGroupKey {
  const cardKey = cardKeyForTask(task.id, cardTaskIds);
  // why: a stale decision or early review card must not pull a live thread out of Working.
  const ignoredLiveCard =
    isLiveTaskStatus(task.status) &&
    cardKey !== null &&
    (cardKey.startsWith('decision:') || cardKey.startsWith('review:'));
  const hasCard = cardKey !== null && !ignoredLiveCard;
  if (!hasCard && isThreadBlocked(task)) return 'blocked';
  if (
    hasCard ||
    task.status === 'needs_decision' ||
    task.status === 'needs_approval'
  ) {
    return 'attention';
  }
  if (task.status === 'queued' && (Boolean(task.queue_reason) || Boolean(task.compute_paused_at))) {
    return 'queued';
  }
  if (
    isLiveTaskStatus(task.status) ||
    isWaitingOnSubthreads(task) ||
    Boolean(task.merge_queued) ||
    Boolean(task.merge_in_progress)
  ) {
    return 'working';
  }
  if (task.status === 'ready_to_ship') {
    return 'attention';
  }
  if (task.status === 'paused' || task.status === 'queued') {
    return 'paused';
  }
  if (task.status === 'completed') {
    return 'completed';
  }
  return 'ended';
}

function deckCardStep(card: OrchDeckCard): ThreadStepKey | null {
  switch (card.kind) {
    case 'decision':
      return isPlanDecision(card.decision) ? 'plan' : 'decision';
    case 'approval':
    case 'permission':
      return 'approval';
    case 'review':
    case 'results':
      return 'review';
    default:
      return null;
  }
}

export function threadStepsByTaskId(
  cards: readonly OrchDeckCard[]
): Record<string, ThreadStepKey> {
  const steps: Record<string, ThreadStepKey> = {};
  for (const card of cards) {
    const step = deckCardStep(card);
    if (!step) continue;
    for (const taskId of deckCardTaskIds(card)) steps[taskId] ??= step;
  }
  return steps;
}

function threadStep(
  task: Pick<OrchTask, 'id' | 'status'>,
  steps: Readonly<Record<string, ThreadStepKey>>
): ThreadStepKey {
  if (steps[task.id]) return steps[task.id];
  if (task.status === 'needs_decision') return 'decision';
  if (task.status === 'needs_approval') return 'approval';
  return 'review';
}

export function splitDockSections(
  groups: ThreadsHudGroups,
  steps: Readonly<Record<string, ThreadStepKey>>
): Record<ThreadDockSectionKey, OrchTask[]> {
  const { attention, ...rest } = groups;
  const sections: Record<ThreadDockSectionKey, OrchTask[]> = {
    plan: [],
    decision: [],
    approval: [],
    review: [],
    ...rest
  };
  for (const task of attention) sections[threadStep(task, steps)].push(task);
  return sections;
}

export const COLLAPSED_THREAD_SECTIONS_STORAGE_KEY = 'roger.orchestrator.collapsedThreadSections';

export function parseCollapsedThreadSections(raw: string | null): ThreadDockSectionKey[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return THREAD_DOCK_SECTION_ORDER.filter((key) => parsed.includes(key));
  } catch {
    return [];
  }
}

export function loadCollapsedThreadSections(): ThreadDockSectionKey[] {
  try {
    return parseCollapsedThreadSections(
      localStorage.getItem(COLLAPSED_THREAD_SECTIONS_STORAGE_KEY)
    );
  } catch {
    return [];
  }
}

export function saveCollapsedThreadSections(keys: readonly ThreadDockSectionKey[]): void {
  try {
    localStorage.setItem(COLLAPSED_THREAD_SECTIONS_STORAGE_KEY, JSON.stringify(keys));
  } catch {
    return;
  }
}

/**
 * Select which threads appear in the compact bottom-right HUD vs. older History.
 *
 * Rules:
 * - Active `Needs card`, `Working` and `Blocked` threads always take priority and stay visible.
 * - `Completed` (and failed/cancelled) threads only appear if updated within `completedTtlMs`
 *   (default 5 minutes) AND within the remaining `maxVisibleRows` budget (default 7),
 *   newest first, so completed threads yield automatically when space fills up.
 * - Any aged-out or space-culled terminal threads remain accessible in `hiddenHistoryTasks`
 *   and `all` for the expandable `History (N)` view.
 */
export function selectThreadsHudState(
  tasks: readonly OrchTask[],
  options: ThreadsHudOptions
): ThreadsHudSelection {
  const ttlMs = Math.max(0, options.completedTtlMs ?? COMPLETED_THREAD_TTL_MS);
  const maxRows = Math.max(0, Math.floor(options.maxVisibleRows ?? DEFAULT_HUD_MAX_ROWS));
  const nowMs = options.nowMs;

  const all: ThreadsHudGroups = {
    attention: [],
    working: [],
    queued: [],
    blocked: [],
    paused: [],
    completed: [],
    ended: []
  };

  for (const task of tasks) {
    const group = classifyThreadGroup(task, options.cardTaskIds);
    all[group].push(task);
  }

  // Sort terminal history newest-first while preserving relative order for ties.
  const sortNewestFirst = (list: OrchTask[]): OrchTask[] =>
    list
      .map((task, idx) => ({
        task,
        idx,
        ts: parseThreadTimestampMs(task) ?? Number.NEGATIVE_INFINITY
      }))
      .sort((a, b) => (b.ts !== a.ts ? b.ts - a.ts : a.idx - b.idx))
      .map((entry) => entry.task);

  all.paused = sortNewestFirst(all.paused);
  all.completed = sortNewestFirst(all.completed);
  all.ended = sortNewestFirst(all.ended);

  // Active threads (attention, working, blocked, paused) always stay visible.
  const visibleAttention = all.attention.slice();
  const visibleWorking = all.working.slice();
  const visibleQueued = all.queued.slice();
  const visibleBlocked = all.blocked.slice();
  const visiblePaused = all.paused.slice();
  const activeCount =
    visibleAttention.length +
    visibleWorking.length +
    visibleQueued.length +
    visibleBlocked.length +
    visiblePaused.length;
  const remainingSlots = Math.max(0, maxRows - activeCount);

  // Combine terminal candidates (completed + ended), preferring newest recent ones
  // so fresh completions/failures stay visible within the remaining row budget.
  interface TerminalCandidate {
    task: OrchTask;
    group: 'completed' | 'ended';
    ts: number | null;
    isFresh: boolean;
    order: number;
  }

  const terminalCandidates: TerminalCandidate[] = [];
  let order = 0;
  for (const task of all.completed) {
    const ts = parseThreadTimestampMs(task);
    const isFresh = ts !== null && nowMs - ts <= ttlMs;
    terminalCandidates.push({ task, group: 'completed', ts, isFresh, order: order++ });
  }
  for (const task of all.ended) {
    const ts = parseThreadTimestampMs(task);
    const isFresh = ts !== null && nowMs - ts <= ttlMs;
    terminalCandidates.push({ task, group: 'ended', ts, isFresh, order: order++ });
  }

  terminalCandidates.sort((a, b) => {
    const aTs = a.ts ?? Number.NEGATIVE_INFINITY;
    const bTs = b.ts ?? Number.NEGATIVE_INFINITY;
    if (bTs !== aTs) return bTs - aTs;
    return a.order - b.order;
  });

  const visibleCompleted: OrchTask[] = [];
  const visibleEnded: OrchTask[] = [];
  const hiddenHistoryTasks: OrchTask[] = [];
  let takenTerminal = 0;
  let nextExpiryMs: number | null = null;

  for (const cand of terminalCandidates) {
    if (cand.isFresh && takenTerminal < remainingSlots) {
      if (cand.group === 'completed') {
        visibleCompleted.push(cand.task);
      } else {
        visibleEnded.push(cand.task);
      }
      takenTerminal += 1;
      if (cand.ts !== null) {
        const remainingTtl = Math.max(0, cand.ts + ttlMs - nowMs);
        if (nextExpiryMs === null || remainingTtl < nextExpiryMs) {
          nextExpiryMs = remainingTtl;
        }
      }
    } else {
      hiddenHistoryTasks.push(cand.task);
    }
  }

  const visible: ThreadsHudGroups = {
    attention: visibleAttention,
    working: visibleWorking,
    queued: visibleQueued,
    blocked: visibleBlocked,
    paused: visiblePaused,
    completed: visibleCompleted,
    ended: visibleEnded
  };

  const visibleCount = activeCount + visibleCompleted.length + visibleEnded.length;
  const totalHistoryCount = all.completed.length + all.ended.length;

  return {
    visible,
    all,
    visibleCount,
    activeCount,
    hiddenHistoryTasks,
    hiddenCount: hiddenHistoryTasks.length,
    totalHistoryCount,
    nextExpiryMs
  };
}

/**
 * Threads for the Failed / Cancelled view, preserving the newest-first order of `ended`.
 * A thread updated after its dismissal (resumed, then failed again) is listed again.
 */
export function selectRecentEndedThreads(
  ended: readonly OrchTask[],
  nowMs: number,
  dismissals: ThreadDismissals
): OrchTask[] {
  return ended.filter((task) => {
    const ts = parseThreadTimestampMs(task);
    if (ts === null || nowMs - ts > FAILED_THREADS_WINDOW_MS) return false;
    const dismissedAtMs = dismissals[task.id];
    return dismissedAtMs === undefined || ts > dismissedAtMs;
  });
}

/**
 * Compact human-readable age label for completed threads in the HUD / History view.
 */
export function formatThreadAge(
  task: Pick<OrchTask, 'updated_at' | 'created_at'>,
  nowMs: number
): string {
  const ts = parseThreadTimestampMs(task);
  if (ts === null) return '';
  const diffSec = Math.max(0, Math.floor((nowMs - ts) / 1000));
  if (diffSec < 45) return 'now';
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h`;
  const diffDays = Math.floor(diffHr / 24);
  return `${diffDays}d`;
}

export const THREADS_DOCK_LAUNCHER_MAX_WIDTH = 680;
export const THREADS_DOCK_EDGE_INSET = 16;
export const THREADS_DOCK_LAUNCHER_GAP = 16;
export const THREADS_DOCK_MAX_WIDTH = 264;
export const THREADS_DOCK_EXPANDED_MAX_WIDTH = 308;
export const THREADS_DOCK_MIN_SIDE_WIDTH = 264;
export const THREADS_DOCK_EXPANDED_MIN_SIDE_WIDTH = 308;
export const ORCH_STAGE_MIN_PADDING_X = 20;
export const THREADS_DOCK_LIFTED_BOTTOM = 88;
/** why: clears the canvas toolbar, its legend and the second-row card strip. */
export const THREADS_DOCK_TOP_CLEARANCE = 80;
export const THREADS_DOCK_MIN_HEIGHT_BESIDE_SLACK_PANEL = 380;

export interface CardDeckStagePadding {
  left: number;
  right: number;
}

/** Horizontal stage space a side dock needs, or the plain stage padding when there is none. */
function dockClearance(dockWidth: number): number {
  if (!Number.isFinite(dockWidth) || dockWidth <= 0) return ORCH_STAGE_MIN_PADDING_X;
  return Math.max(
    ORCH_STAGE_MIN_PADDING_X,
    Math.ceil(dockWidth) + THREADS_DOCK_EDGE_INSET + THREADS_DOCK_LAUNCHER_GAP
  );
}

/**
 * Compute horizontal padding for the Card Deck stage so an open, non-overlay
 * Threads dock (right) or side pane (left) never overlaps centered normal, wide,
 * or compare-wide cards. Keeps cards centered in the viewport whenever at least
 * `THREADS_DOCK_LAUNCHER_MAX_WIDTH` fits symmetrically; on tighter widths shifts
 * off centre only as far as needed to stay readable.
 */
export function computeCardDeckStagePadding(
  canvasWidth: number,
  dockWidth: number,
  dockVisible: boolean,
  leftDockWidth = 0,
  cardMaxWidth = THREADS_DOCK_LAUNCHER_MAX_WIDTH
): CardDeckStagePadding {
  if (!Number.isFinite(canvasWidth) || canvasWidth <= 0) {
    return { left: ORCH_STAGE_MIN_PADDING_X, right: ORCH_STAGE_MIN_PADDING_X };
  }
  const rightClearance = dockClearance(dockVisible ? dockWidth : 0);
  const leftClearance = dockClearance(leftDockWidth);
  const mirror = (side: number, other: number) =>
    Math.max(
      side,
      Math.min(other, Math.floor(canvasWidth - cardMaxWidth - other))
    );
  const right = mirror(rightClearance, leftClearance);
  return { left: mirror(leftClearance, right), right };
}

/** True when a side pane fits beside the launcher: the same room that keeps Threads un-lifted. */
export function hasSidePaneRoom(canvasWidth: number): boolean {
  if (!Number.isFinite(canvasWidth) || canvasWidth <= 0) return false;
  return !computeThreadsDockLayout(canvasWidth).liftDockAboveLauncher;
}

export const SLACK_PANEL_WIDTH = 320;
export const SLACK_PANEL_GAP = 12;
/** Clears the top bar. */
export const SLACK_PANEL_TOP = 52;
export const SLACK_PANEL_MIN_HEIGHT = 280;
export const SLACK_PILL_HEIGHT = 28;
export const SLACK_PANEL_MIN_CANVAS_WIDTH =
  THREADS_DOCK_LAUNCHER_MAX_WIDTH +
  SLACK_PANEL_WIDTH +
  THREADS_DOCK_MAX_WIDTH +
  2 * (THREADS_DOCK_EDGE_INSET + THREADS_DOCK_LAUNCHER_GAP);

export interface SlackPanelLayout {
  /** True when the panel sits beside the card; otherwise it opens as an overlay. */
  inline: boolean;
  /** Distance from the canvas bottom to the panel bottom. */
  bottom: number;
}

/**
 * Place the Slack panel above the Threads dock. `dockReach` and `launcherReach` are the
 * distances from the canvas bottom to the top of the dock (or its pill) and of the launcher.
 */
export function computeSlackPanelLayout(params: {
  canvasWidth: number;
  canvasHeight: number;
  dockReach: number;
  launcherReach: number;
}): SlackPanelLayout {
  const { canvasWidth, canvasHeight, dockReach, launcherReach } = params;
  const sideRoom =
    (canvasWidth - THREADS_DOCK_LAUNCHER_MAX_WIDTH) / 2 -
    THREADS_DOCK_EDGE_INSET -
    THREADS_DOCK_LAUNCHER_GAP;
  const overLauncher = sideRoom < SLACK_PANEL_WIDTH;
  const bottom =
    Math.ceil(Math.max(dockReach, overLauncher ? launcherReach : 0)) + SLACK_PANEL_GAP;
  const inline =
    canvasWidth >= SLACK_PANEL_MIN_CANVAS_WIDTH &&
    canvasHeight - SLACK_PANEL_TOP - bottom >= SLACK_PANEL_MIN_HEIGHT;
  return { inline, bottom };
}

/** why: the dock only gives up height for an open Slack panel while it stays a usable size itself. */
export function computeThreadsDockMaxHeight(params: {
  canvasHeight: number;
  lifted: boolean;
  slack: 'none' | 'pill' | 'panel';
}): number {
  const { canvasHeight, lifted, slack } = params;
  const bottom = lifted ? THREADS_DOCK_LIFTED_BOTTOM : THREADS_DOCK_EDGE_INSET;
  const available = Math.max(0, Math.floor(canvasHeight - bottom - THREADS_DOCK_TOP_CLEARANCE));
  if (slack === 'none') return available;
  const below = (slackHeight: number) =>
    Math.floor(canvasHeight - SLACK_PANEL_TOP - slackHeight - SLACK_PANEL_GAP - bottom);
  const belowPanel = below(SLACK_PANEL_MIN_HEIGHT);
  const keepsPanel = slack === 'panel' && belowPanel >= THREADS_DOCK_MIN_HEIGHT_BESIDE_SLACK_PANEL;
  return Math.max(0, Math.min(available, keepsPanel ? belowPanel : below(SLACK_PILL_HEIGHT)));
}

export interface DockViewportLayout {
  /** True when the viewport is too narrow to keep the dock expanded by default. */
  narrow: boolean;
  /** True when the compact dock must sit above the centered launcher pill to avoid collision. */
  liftDockAboveLauncher: boolean;
  /** True when the expanded history dock must sit above the centered launcher pill to avoid collision. */
  liftExpandedDockAboveLauncher: boolean;
  /** True when even the collapsed status pill must sit above the launcher pill. */
  liftPillAboveLauncher: boolean;
  /** Computed responsive width in pixels for the compact dock. */
  dockWidth: number;
  /** Computed responsive width in pixels for the expanded history dock. */
  expandedDockWidth: number;
}

/**
 * Compute responsive bottom-right placement and width relative to the centered 680px launcher pill
 * so the Threads dock never overlaps the launcher on any viewport width.
 */
export function computeThreadsDockLayout(canvasWidth: number): DockViewportLayout {
  if (!Number.isFinite(canvasWidth) || canvasWidth <= 0) {
    return {
      narrow: false,
      liftDockAboveLauncher: false,
      liftExpandedDockAboveLauncher: false,
      liftPillAboveLauncher: false,
      dockWidth: THREADS_DOCK_MAX_WIDTH,
      expandedDockWidth: THREADS_DOCK_EXPANDED_MAX_WIDTH
    };
  }
  const sideRoom =
    Math.floor((canvasWidth - THREADS_DOCK_LAUNCHER_MAX_WIDTH) / 2) -
    THREADS_DOCK_EDGE_INSET -
    THREADS_DOCK_LAUNCHER_GAP;
  const maxOverlayWidth = Math.max(264, Math.floor(canvasWidth - THREADS_DOCK_EDGE_INSET * 2));
  const liftDockAboveLauncher = sideRoom < THREADS_DOCK_MIN_SIDE_WIDTH;
  const liftExpandedDockAboveLauncher = sideRoom < THREADS_DOCK_EXPANDED_MIN_SIDE_WIDTH;
  const dockWidth = liftDockAboveLauncher
    ? Math.min(THREADS_DOCK_MAX_WIDTH, maxOverlayWidth)
    : Math.min(THREADS_DOCK_MAX_WIDTH, sideRoom);
  const expandedDockWidth = liftExpandedDockAboveLauncher
    ? Math.min(THREADS_DOCK_EXPANDED_MAX_WIDTH, maxOverlayWidth)
    : Math.min(THREADS_DOCK_EXPANDED_MAX_WIDTH, sideRoom);

  return {
    narrow: canvasWidth < 940,
    liftDockAboveLauncher,
    liftExpandedDockAboveLauncher,
    liftPillAboveLauncher: canvasWidth < 1104,
    dockWidth,
    expandedDockWidth
  };
}

export interface OrchestratorToastAnchorState {
  /** True when the Orchestrator full-screen artifact/diff/activity inspector is open. */
  inspectorModalOpen: boolean;
  /** True when a shell-level modal (Settings, Project, Search, Setup, Lightbox) is open. */
  shellModalOpen: boolean;
}

/**
 * Decide whether toasts should anchor directly above the Orchestrator launcher pill
 * (keeping them clear of the bottom-right Threads dock) instead of using the global
 * bottom-right ToastStack. Falls back to the global ToastStack whenever a full-screen
 * inspector or shell modal covers the launcher pill so toasts remain visible on top.
 */
export function shouldAnchorOrchestratorToast(state: OrchestratorToastAnchorState): boolean {
  return !state.inspectorModalOpen && !state.shellModalOpen;
}

export interface OrchLoopBadge {
  label: string;
  detail: string;
  tone: 'accent' | 'success' | 'warning' | 'danger' | 'neutral';
  active: boolean;
}

export function describeTaskLoopBadge(task: OrchTask): OrchLoopBadge | null {
  if (!task.loop_config || task.loop_config.mode === 'off') return null;
  const max = task.loop_config.max_iterations || 5;
  const iter = Math.max(1, task.loop_state?.iteration ?? 1);
  const phase = task.loop_state?.phase;

  if (phase === 'stopped') {
    switch (task.loop_state?.stop_reason) {
      case 'passed':
        return {
          label: `Loop ${iter}/${max} · Passed`,
          detail: `Loop passed on iteration ${iter} of ${max}`,
          tone: 'success',
          active: false
        };
      case 'max_iterations':
        return {
          label: `Loop ${iter}/${max} · Cap`,
          detail: `Stopped at max iterations (${iter}/${max})`,
          tone: 'warning',
          active: false
        };
      case 'repeated_failure':
        return {
          label: `Loop ${iter}/${max} · Repeat`,
          detail: 'Stopped after repeated identical failure',
          tone: 'warning',
          active: false
        };
      case 'check_timeout':
        return {
          label: `Loop ${iter}/${max} · Timeout`,
          detail: 'Verification command timed out',
          tone: 'warning',
          active: false
        };
      case 'user_stopped':
        return {
          label: `Loop ${iter}/${max} · Stopped`,
          detail: 'Loop stopped by user',
          tone: 'neutral',
          active: false
        };
      case 'cancelled':
        return {
          label: 'Loop · Cancelled',
          detail: 'Loop cancelled',
          tone: 'neutral',
          active: false
        };
      case 'turn_error':
        return {
          label: 'Loop · Error',
          detail: 'Loop stopped on turn error',
          tone: 'danger',
          active: false
        };
      default:
        return {
          label: `Loop ${iter}/${max} · Stopped`,
          detail: 'Loop stopped',
          tone: 'neutral',
          active: false
        };
    }
  }

  if (phase === 'checking') {
    return {
      label: `Check ${iter}/${max}`,
      detail: `Verifying iteration ${iter} of ${max}`,
      tone: 'accent',
      active: true
    };
  }
  if (phase === 'waiting_retry') {
    return {
      label: `Retry ${iter}/${max}`,
      detail: `Queued for iteration ${iter} of ${max}`,
      tone: 'warning',
      active: true
    };
  }
  const stopping = Boolean(task.loop_state?.stop_after_current);
  return {
    label: stopping ? `Loop ${iter}/${max} · Stopping` : `Loop ${iter}/${max}`,
    detail: stopping
      ? `Stopping after iteration ${iter} of ${max}`
      : `Loop iteration ${iter} of ${max}`,
    tone: 'accent',
    active: true
  };
}
