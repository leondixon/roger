import { untrack } from 'svelte';
import { api, initApiBase } from '../api';
import { summarizeUpdateOutcomes } from '../agentUpdates';
import { reportToast, setErrorReporterHost } from '../errorReporter';
import { isAutoFixTask } from '../orchestratorAssignments';
import {
  decideSetupLaunch,
  needsSetup,
  savedTierChoices,
  TIER_IDS,
  tierSettingsPatch,
  type TierChoices
} from '../engineSetup';
import {
  appendChatStreamDelta,
  appendChatStreamThought,
  clearStreamsBySource,
  endChatStream,
  hydrateChatStreamSnapshot,
  mergeLoadedMessages,
  reconcileOptimisticUserMessage,
  setChatStreamPlan,
  setChatStreamUsage,
  startChatStream,
  upsertChatStreamToolCall,
  type ChatStreamMap,
  type ChatStreamState,
  type StreamSource
} from '../chatStreams';
import { setLinearWorkspace } from '../linearIssueLinks';
import {
  claimMergeSuccessToastWindow,
  formatMergeBlockedToast,
  formatMergeSuccessToast,
  type MergeToastNotice
} from '../mergeRecovery';
import {
  clearChatQueue,
  dequeueChatMessage,
  enqueueChatMessage,
  getChatQueue,
  type MessageQueueMap,
  type QueuedMessage
} from '../messageQueue';
import {
  buildApprovalToolKey,
  createApprovalRule,
  findMatchingApprovalRule,
  loadSavedApprovals,
  pickRuleApprovalOption,
  saveSavedApprovals,
  upsertApprovalRule
} from '../permissions';
import {
  addChatAttachments,
  findChatAttachmentKey,
  moveChatAttachments,
  attachChatContextItem,
  clearChatContextItems,
  getChatAttachments,
  getChatContextItems,
  LAUNCHER_DRAFT_KEY,
  removeChatAttachments,
  removeChatContextItem,
  restoreChatContextItems,
  toComposerAttachment,
  updateChatAttachment,
  upsertChatContextItem,
  type ComposerAttachment
} from '../composerAttachments';
import { wsClient } from '../ws';
import { computeStore } from './compute.svelte';
import { slackThreadsStore } from './slackThreads.svelte';
import { isOrchestratorTaskChatId, orchestratorStore } from './orchestrator.svelte';
import { findArtifactForPath } from '../fileTarget';
import { resolveNotificationTarget } from '../notificationTarget';
import { withLoopConfig, withoutTargetProject, withTargetProject } from '../orchestratorPrompt';
import type {
  AgentStatusView,
  AgentUpdatesStatusResponse,
  AntigravityUsageResponse,
  AppSettings,
  AttachedContextItem,
  Attachment,
  ApprovalScope,
  Chat,
  ChatMessage,
  DiscoveredMcpServer,
  OrchLoopConfig,
  OrchestratorEventPayload,
  ExternalIntegrationsStatus,
  IntegrationCheck,
  IntegrationsModelsResponse,
  IntegrationsStatusResponse,
  LinearIssue,
  McpServerConfig,
  UpsertMcpServerRequest,
  PermissionOption,
  PermissionOptionTier,
  PermissionRequestEvent,
  Project,
  ProviderLimitsStatus,
  RunCommandSpec,
  SavedApprovalRule,
  ServerWsEvent,
  SettingsTab,
  SkillInfo,
  DevBackendStatus,
  AppUpdateStatus,
  SetupStatus,
  UpsertAgentRequest,
  WorkerNodeView,
  PairWorkerRequest,
  UpdateWorkerRequest,
  SyncWorkerConfigResponse,
  SyncAllWorkersResponse
} from '../types';
import {
  providerFromAgentId,
  shouldRefreshUsageOnFocus,
  USAGE_POLL_INTERVAL_MS
} from '../providerUsage';
import {
  formatRestartResumeToast,
  latestRestartResume,
  RESUME_ANNOUNCED_STORAGE_KEY,
  RESUME_TOAST_SETTLE_MS
} from '../restartResume';
import { stripStatusRefs } from '../markdownInline';
import { limitTransitionToast } from '../providerLimits';

export type ToastVariant = 'info' | 'success' | 'warning' | 'error';

export interface LauncherRequest {
  /** Undefined leaves the chosen project alone; null means let Roger pick. */
  projectId?: string | null;
  text?: string;
}

/** A message for Roger's own chat. */
interface LauncherPrompt {
  content: string;
  /** What the user typed, without anything added around it; goes back in the launcher if unsent. */
  draft: string;
  attachments: Attachment[];
  contextItems: AttachedContextItem[];
  turnId: string | null;
  requestedNodeId?: string | null;
}

export interface Toast {
  id: string;
  message: string;
  variant: ToastVariant;
  actionLabel?: string;
  onAction?: () => void;
  durationMs: number;
}

export interface ToastOptions {
  variant?: ToastVariant;
  actionLabel?: string;
  onAction?: () => void;
  durationMs?: number;
  /** False for expected errors (input, setup, agent failures) that auto-fix must ignore. */
  autoFix?: boolean;
}

const TOAST_DEFAULT_MS = 4000;
// Undo/Retry toasts stay longer so there is time to reach the action.
const TOAST_ACTION_MS = 6000;
const TOAST_ERROR_MS = 8000;
const TOAST_MAX_QUEUE = 3;

interface ToastTimer {
  handle: ReturnType<typeof setTimeout> | null;
  remainingMs: number;
  startedAt: number;
}

const DEFAULT_SETTINGS: AppSettings = {
  user_name: 'Local User',
  theme: 'Follow system',
  accent: 'Indigo',
  send_with_cmd_enter: false,
  execution_mode: 'Ask every time',
  antigravity_cli_path: '',
  antigravity_model: 'neon',
  antigravity_agent: '',
  antigravity_minimal_customizations: false,
  antigravity_working_dir: '',
  antigravity_permission_mode: 'default',
  claude_cli_path: '',
  claude_model: 'sonnet-high',
  claude_permission_mode: 'default',
  acp_permission_mode: 'default',
  claude_minimal_mode: false,
  linear_api_key: '',
  slack_bot_token: '',
  slack_user_token: '',
  orchestration_dispatcher_agent: 'claude',
  orchestration_dispatcher_model: 'sonnet-low',
  orchestration_main_agent: 'claude',
  orchestration_main_model: 'opus-high',
  orchestration_build_agent: 'claude',
  orchestration_build_model: 'opus-orchestrator-high',
  orchestration_build_writers: {},
  model_presets: [],
  orchestration_sub_agent: 'claude',
  orchestration_sub_model: 'sonnet-medium',
  orchestration_chat_agent: 'agy',
  orchestration_chat_model: 'gemini-4-helium-high',
  orchestration_modeling_3d_agent: 'claude',
  orchestration_modeling_3d_model: 'opus-medium',
  auto_switch_on_provider_limit: true,
  fallback_on_claude_limit: {},
  fallback_on_antigravity_limit: {},
  orchestrator_canvas_mode: 'network',
  dev_auto_fix_errors: true,
  auto_resume_threads: true,
  auto_generate_plan_explainer_video: true,
  onboarding_completed_at: '',
  compute_caps_enabled: true,
  compute_max_cpu_pct: 90,
  compute_max_gpu_pct: 85,
  compute_max_ram_pct: 85,
  compute_max_concurrent_tasks: 4,
  compute_max_heavy_commands: 2,
  compute_sleep_idle_minutes: 10,
  compute_queue_paused: false,
  performance_strip_style: 'chips',
  ticket_manager_autopilot: false,
  ticket_manager_move_to_started: false
};

function appendMessageOnce(list: ChatMessage[], msg: ChatMessage): ChatMessage[] {
  return list.some((m) => m.id === msg.id) ? list : [...list, msg];
}

function affectsProviderLimits(patch: Partial<AppSettings>): boolean {
  return Object.keys(patch).some(
    (key) =>
      key.startsWith('orchestration_') ||
      key.startsWith('fallback_on_') ||
      key === 'auto_switch_on_provider_limit'
  );
}

class AppStore {
  ready = $state(false);
  initError = $state<string | null>(null);
  wsConnected = $state(false);

  /** History of Roger's own chat, which the launcher sends to. */
  messages = $state<ChatMessage[]>([]);
  private launcherHistory: { chatId: string; promise: Promise<boolean> } | null = null;
  projects = $state<Project[]>([]);
  projectPrefixById = $derived(new Map(this.projects.map((p) => [p.id, p.ticket_prefix])));
  settings = $state<AppSettings>({ ...DEFAULT_SETTINGS });

  integrations = $state<IntegrationsStatusResponse | null>(null);
  providerModels = $state<IntegrationsModelsResponse | null>(null);
  antigravityUsage = $state<AntigravityUsageResponse | null>(null);
  antigravityUsageLoading = $state(false);
  usageError = $state<string | null>(null);
  claudeUsage = $state<AntigravityUsageResponse | null>(null);
  claudeUsageLoading = $state(false);
  claudeUsageError = $state<string | null>(null);
  providerLimits = $state<ProviderLimitsStatus | null>(null);
  private providerLimitsSeq = 0;
  externalStatus = $state<ExternalIntegrationsStatus | null>(null);

  // ACP agents, MCP servers, streaming, permissions & approvals
  agents = $state<AgentStatusView[]>([]);
  workers = $state<WorkerNodeView[]>([]);
  mcpServers = $state<McpServerConfig[]>([]);
  discoveredMcpServers = $state<DiscoveredMcpServer[]>([]);
  mcpDiscoverLoading = $state(false);
  agentUpdates = $state<AgentUpdatesStatusResponse | null>(null);
  updatingAgents = $state(false);
  devBackendStatus = $state<DevBackendStatus | null>(null);
  private devBackendUnsub: (() => void) | null = null;
  appUpdate = $state<AppUpdateStatus | null>(null);
  private appUpdateUnsub: (() => void) | null = null;
  setupOpen = $state(false);
  setupStep = $state<'engines' | 'models'>('engines');
  setupStatus = $state<SetupStatus | null>(null);
  /** Why the last status check failed; cleared by the next one that succeeds. */
  setupError = $state<string | null>(null);
  private setupRequest: { promise: Promise<void>; refresh: boolean } | null = null;
  private setupPollTimer: ReturnType<typeof setTimeout> | null = null;
  private agentUpdatesPollTimer: ReturnType<typeof setInterval> | null = null;
  private usagePollTimer: ReturnType<typeof setInterval> | null = null;
  private lastUsageRefreshAt = 0;
  activeStreams = $state<ChatStreamMap>({});
  private queuedMessagesByChat = $state<MessageQueueMap>({});
  /** Pending context items and file attachments, keyed by the input they were added to. */
  private pendingContextItemsByChat = $state<Record<string, AttachedContextItem[]>>({});
  private pendingAttachmentsByChat = $state<Record<string, ComposerAttachment[]>>({});
  private pendingMsgSeq = 0;
  private pendingDeltas = new Map<string, { text: string; createSource?: StreamSource }>();
  private deltaRafId: number | ReturnType<typeof setTimeout> | null = null;
  private deltaRafUsesTimeout = false;

  /** Skills discovered for the launcher's workspace and agent */
  skills = $state<SkillInfo[]>([]);
  skillsLoading = $state(false);
  private skillsFetchSeq = 0;

  /** Cached Linear issues for `@` mentions */
  linearIssues = $state<LinearIssue[]>([]);
  linearIssuesLoading = $state(false);
  linearIssuesError = $state<string | null>(null);
  linearIssuesLoadedAt = $state(0);
  private linearIssuesFetchSeq = 0;
  private linearSearchCache = new Map<string, { issues: LinearIssue[]; loadedAt: number }>();

  // Modals & UI state
  searchOpen = $state(false);
  settingsOpen = $state(false);
  settingsTab = $state<SettingsTab>('general');
  externalConfigVersion = $state(0);
  /** Bumped only when a Slack token changes, so Linear changes never drop Slack drafts. */
  slackConfigVersion = $state(0);
  projectModalOpen = $state(false);
  private onProjectCreated: ((project: Project) => void) | null = null;
  editingProject = $state<Project | null>(null);
  lightboxAttachment = $state<Attachment | null>(null);
  lightboxGallery = $state<Attachment[] | null>(null);
  toasts = $state<Toast[]>([]);
  launcherRequest = $state<LauncherRequest | null>(null);
  /** The project chosen in the launcher; null lets Roger pick. */
  launcherProjectId = $state<string | null>(null);
  launcherNodeId = $state<string | null>(null);

  private electronListenersBound = false;
  /** Guards against a refreshPermissions() racing a ws-triggered auto-approval into a duplicate POST. */
  private autoApprovingPermissionIds = new Set<string>();

  /** 'always' rules persist per project; 'session' rules live until reload. */
  savedApprovals = $state<SavedApprovalRule[]>(loadSavedApprovals());
  sessionApprovals = $state<SavedApprovalRule[]>([]);

  private toastTimers = new Map<string, ToastTimer>();
  private recentMergeSuccessToasts = new Map<string, number>();
  private toastSeq = 0;
  private streamAborts = new Map<string, AbortController>();
  private sseStreamingChatIds = new Set<string>();
  private initPromise: Promise<void> | null = null;
  private wsListenersBound = false;
  private hasConnectedWsOnce = false;
  private nextQueueSeq = 0;

  openLightbox(attachment: Attachment, gallery?: Attachment[]) {
    this.lightboxGallery = gallery && gallery.length > 0 ? gallery : null;
    this.lightboxAttachment = attachment;
  }

  closeLightbox() {
    this.lightboxAttachment = null;
    this.lightboxGallery = null;
  }

  isChatStreaming(chatId: string | null | undefined): boolean {
    return Boolean(chatId && this.activeStreams[chatId]);
  }

  getQueuedMessages(chatId: string | null | undefined): QueuedMessage[] {
    return getChatQueue(this.queuedMessagesByChat, chatId);
  }

  getChatStream(chatId: string | null | undefined): ChatStreamState | null {
    return chatId ? (this.activeStreams[chatId] ?? null) : null;
  }

  /** Only Roger's own chat is held here; threads load their messages in the inspector. */
  getChatMessages(chatId: string | null | undefined): ChatMessage[] {
    return chatId && chatId === orchestratorStore.chat?.id ? this.messages : [];
  }

  /**
   * `options` may be a number for the legacy `showToast(text, durationMs)` signature.
   * Returns the toast id so callers can dismiss it early.
   */
  showToast(text: string, options: ToastOptions | number = {}): string {
    // Toasts often quote agent text, and every one of them comes through here.
    const message = stripStatusRefs(text);
    const opts: ToastOptions = typeof options === 'number' ? { durationMs: options } : options;
    const variant: ToastVariant = opts.variant ?? 'info';
    const setupError = variant === 'error' && needsSetup(message);
    if (variant === 'error' && !setupError && opts.autoFix !== false) reportToast(message);
    // One engine failure can arrive by more than one route; show it once.
    const showing = setupError ? this.toasts.find((t) => t.message === message) : undefined;
    if (showing) return showing.id;
    const onAction = setupError ? () => this.openSetup() : opts.onAction;
    const actionLabel = setupError ? 'Open setup' : opts.actionLabel;
    const defaultDuration =
      variant === 'error' ? TOAST_ERROR_MS : onAction ? TOAST_ACTION_MS : TOAST_DEFAULT_MS;
    const toast: Toast = {
      id: `toast-${++this.toastSeq}`,
      message,
      variant,
      actionLabel: onAction ? actionLabel : undefined,
      onAction,
      durationMs: opts.durationMs ?? defaultDuration
    };

    const overflow = this.toasts.length + 1 - TOAST_MAX_QUEUE;
    if (overflow > 0) {
      for (const old of this.toasts.slice(0, overflow)) this.clearToastTimer(old.id);
    }
    this.toasts = [...this.toasts.slice(Math.max(0, overflow)), toast];
    this.toastTimers.set(toast.id, { handle: null, remainingMs: toast.durationMs, startedAt: 0 });
    this.resumeToast(toast.id);
    return toast.id;
  }

  showErrorToast(message: string, options: Omit<ToastOptions, 'variant'> = {}): string {
    return this.showToast(message, {
      ...options,
      variant: 'error',
      durationMs: options.durationMs ?? TOAST_ERROR_MS
    });
  }

  showMergeSuccessToast(taskId: string, notice: MergeToastNotice): string | null {
    const dedupKey = `${taskId}:${notice.variant}:${notice.message}`;
    if (!claimMergeSuccessToastWindow(this.recentMergeSuccessToasts, dedupKey, Date.now())) {
      return null;
    }
    return this.showToast(notice.message, {
      variant: notice.variant,
      // An error notice here is a failed push or merge, not an app bug.
      autoFix: false,
      ...(notice.durationMs ? { durationMs: notice.durationMs } : {})
    });
  }

  /** The request and the event both report a failed merge; the deck has moved on by then. */
  showMergeBlockedToast(taskId: string, notice: MergeToastNotice): string | null {
    const dedupKey = `${taskId}:${notice.variant}:${notice.message}`;
    if (!claimMergeSuccessToastWindow(this.recentMergeSuccessToasts, dedupKey, Date.now())) {
      return null;
    }
    return this.showToast(notice.message, {
      variant: notice.variant,
      autoFix: false,
      ...(notice.durationMs ? { durationMs: notice.durationMs } : {}),
      actionLabel: 'Show card',
      onAction: () => {
        orchestratorStore.activeCardKey = `review:${taskId}`;
      }
    });
  }

  dismissToast(id: string) {
    this.clearToastTimer(id);
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }

  /** Runs the toast's action (e.g. Undo) and dismisses it. */
  runToastAction(id: string) {
    const toast = this.toasts.find((t) => t.id === id);
    if (!toast) return;
    this.dismissToast(id);
    toast.onAction?.();
  }

  /** Call on hover/focus so the user has time to read or act. */
  pauseToast(id: string) {
    const timer = this.toastTimers.get(id);
    if (!timer?.handle) return;
    clearTimeout(timer.handle);
    timer.handle = null;
    timer.remainingMs = Math.max(0, timer.remainingMs - (Date.now() - timer.startedAt));
  }

  resumeToast(id: string) {
    const timer = this.toastTimers.get(id);
    if (!timer || timer.handle) return;
    timer.startedAt = Date.now();
    timer.handle = setTimeout(() => this.dismissToast(id), timer.remainingMs);
  }

  private clearToastTimer(id: string) {
    const timer = this.toastTimers.get(id);
    if (timer?.handle) clearTimeout(timer.handle);
    this.toastTimers.delete(id);
  }

  private queueStreamDelta(chatId: string, text: string, createSource?: StreamSource) {
    if (!text) return;
    const existing = this.pendingDeltas.get(chatId);
    if (existing) {
      existing.text += text;
      if (!existing.createSource && createSource) {
        existing.createSource = createSource;
      }
    } else {
      this.pendingDeltas.set(chatId, { text, createSource });
    }
    if (this.deltaRafId === null) {
      if (typeof requestAnimationFrame === 'function') {
        this.deltaRafUsesTimeout = false;
        this.deltaRafId = requestAnimationFrame(() => {
          this.deltaRafId = null;
          this.flushPendingDeltas();
        });
      } else {
        this.deltaRafUsesTimeout = true;
        this.deltaRafId = setTimeout(() => {
          this.deltaRafId = null;
          this.flushPendingDeltas();
        }, 16);
      }
    }
  }

  private flushPendingDeltas(onlyChatId?: string) {
    if (onlyChatId !== undefined) {
      const entry = this.pendingDeltas.get(onlyChatId);
      if (!entry) return;
      this.pendingDeltas.delete(onlyChatId);
      this.activeStreams = appendChatStreamDelta(
        this.activeStreams,
        onlyChatId,
        entry.text,
        entry.createSource
      );
      return;
    }
    if (this.deltaRafId !== null) {
      if (this.deltaRafUsesTimeout) {
        clearTimeout(this.deltaRafId as ReturnType<typeof setTimeout>);
      } else if (typeof cancelAnimationFrame === 'function') {
        cancelAnimationFrame(this.deltaRafId as number);
      }
      this.deltaRafId = null;
    }
    if (this.pendingDeltas.size === 0) return;
    let next = this.activeStreams;
    for (const [chatId, entry] of this.pendingDeltas) {
      next = appendChatStreamDelta(next, chatId, entry.text, entry.createSource);
    }
    this.pendingDeltas.clear();
    this.activeStreams = next;
  }

  reconnectWs() {
    wsClient.connect();
  }

  private bindWsListeners() {
    if (this.wsListenersBound) return;
    this.wsListenersBound = true;
    wsClient.onStatus((connected) => {
      this.wsConnected = connected;
      if (!connected) {
        this.flushPendingDeltas();
        this.activeStreams = clearStreamsBySource(this.activeStreams, 'ws');
      } else {
        if (this.hasConnectedWsOnce) {
          void this.resyncAfterWsReconnect();
        }
        this.hasConnectedWsOnce = true;
      }
    });
    wsClient.onEvent((event) => {
      this.handleWsEvent(event);
    });
    $effect.root(() => {
      // Read from the threads, not an event: the restart that resumes them also drops the socket.
      $effect(() => {
        const resumedAt = latestRestartResume(orchestratorStore.tasks)?.at;
        if (resumedAt) this.scheduleRestartResumeToast(resumedAt);
      });
      $effect(() => {
        const chatId = orchestratorStore.chat?.id;
        if (!chatId) return;
        untrack(() => {
          void this.loadLauncherHistory(chatId);
          void this.refreshSkills();
        });
      });
    });
  }

  private announcedResumeAt: string | null = null;

  private scheduleRestartResumeToast(at: string) {
    try {
      this.announcedResumeAt ??= localStorage.getItem(RESUME_ANNOUNCED_STORAGE_KEY);
    } catch {
      // Storage can be blocked; the toast may then repeat after a page reload.
    }
    if (this.announcedResumeAt === at) return;
    this.announcedResumeAt = at;
    setTimeout(async () => {
      if (!orchestratorStore.loaded) await orchestratorStore.refresh();
      const latest = latestRestartResume(orchestratorStore.tasks);
      if (latest?.at !== at) return;
      this.showToast(formatRestartResumeToast(latest.count), { variant: 'success' });
      try {
        localStorage.setItem(RESUME_ANNOUNCED_STORAGE_KEY, at);
      } catch {
        // See above.
      }
    }, RESUME_TOAST_SETTLE_MS);
  }

  private async resyncAfterWsReconnect() {
    void this.refreshPermissions();
    void this.refreshApprovals();
    void this.loadProviderLimits();
    void this.refreshWorkers();
    void computeStore.refresh();
    slackThreadsStore.resyncAfterReconnect();
    await orchestratorStore.refresh();

    let streamsKnown = false;
    try {
      this.hydrateActiveStreams(await api.listActiveStreams());
      streamsKnown = true;
    } catch {
      // active streams snapshot is best-effort
    }

    const chatId = orchestratorStore.chat?.id;
    const synced =
      !chatId ||
      this.sseStreamingChatIds.has(chatId) ||
      (await this.refreshLauncherMessages(chatId));
    if (chatId && synced && streamsKnown && !this.isChatStreaming(chatId)) {
      orchestratorStore.finishAskedReplyTurns(this.messages);
    }
    if (chatId) this.drainNextQueuedMessage(chatId);

    if (!synced || orchestratorStore.error) {
      this.showErrorToast('Reconnected, but failed to sync latest updates', {
        actionLabel: 'Retry',
        onAction: () => {
          void this.resyncAfterWsReconnect();
        }
      });
    }
  }

  private hydrateActiveStreams(snapshots: Awaited<ReturnType<typeof api.listActiveStreams>>) {
    let next = this.activeStreams;
    for (const snapshot of snapshots) {
      if (!this.sseStreamingChatIds.has(snapshot.chat_id) && !next[snapshot.chat_id]) {
        next = hydrateChatStreamSnapshot(next, snapshot);
      }
    }
    this.activeStreams = next;
  }

  /** Loads the launcher chat's history once; later calls share that load, and a failed one retries. */
  private loadLauncherHistory(chatId: string): Promise<boolean> {
    if (this.launcherHistory?.chatId === chatId) return this.launcherHistory.promise;
    this.messages = this.messages.filter((m) => m.chat_id === chatId);
    const promise = this.refreshLauncherMessages(chatId).then((ok) => {
      if (!ok && this.launcherHistory?.promise === promise) this.launcherHistory = null;
      return ok;
    });
    this.launcherHistory = { chatId, promise };
    return promise;
  }

  private async refreshLauncherMessages(chatId: string): Promise<boolean> {
    try {
      const loaded = await api.listMessages(chatId);
      if (orchestratorStore.chat?.id === chatId) {
        this.messages = mergeLoadedMessages(loaded, this.messages, chatId);
      }
      return true;
    } catch {
      return false;
    }
  }

  private appendLauncherMessage(msg: ChatMessage) {
    if (msg.chat_id === orchestratorStore.chat?.id) {
      this.messages = appendMessageOnce(this.messages, msg);
    }
  }

  private handleWsEvent(event: ServerWsEvent) {
    switch (event.type) {
      case 'chat:user_message': {
        const msg = event.payload;
        if (this.sseStreamingChatIds.has(msg.chat_id)) return;
        this.appendLauncherMessage(msg);
        break;
      }
      case 'chat:updated': {
        orchestratorStore.syncChat(event.payload);
        break;
      }
      case 'chat:stream_snapshot': {
        const snapshot = event.payload;
        if (this.sseStreamingChatIds.has(snapshot.chat_id)) return;
        this.pendingDeltas.delete(snapshot.chat_id);
        this.activeStreams = hydrateChatStreamSnapshot(this.activeStreams, snapshot);
        break;
      }
      case 'chat:delta': {
        const { chat_id, text } = event.payload;
        // Dedupe with active SSE stream for this chat
        if (this.sseStreamingChatIds.has(chat_id)) return;
        this.queueStreamDelta(chat_id, text, 'ws');
        break;
      }
      case 'chat:thought': {
        const { chat_id, text } = event.payload;
        if (!text || this.sseStreamingChatIds.has(chat_id)) return;
        this.activeStreams = appendChatStreamThought(this.activeStreams, chat_id, text, 'ws');
        break;
      }
      case 'chat:tool_call': {
        const { chat_id, tool_call } = event.payload;
        if (this.sseStreamingChatIds.has(chat_id)) return;
        this.activeStreams = upsertChatStreamToolCall(
          this.activeStreams,
          chat_id,
          tool_call,
          'ws'
        );
        break;
      }
      case 'chat:plan': {
        const { chat_id, entries } = event.payload;
        if (this.sseStreamingChatIds.has(chat_id)) return;
        this.activeStreams = setChatStreamPlan(this.activeStreams, chat_id, entries, 'ws');
        break;
      }
      case 'chat:usage': {
        const { chat_id, usage } = event.payload;
        if (this.sseStreamingChatIds.has(chat_id)) return;
        this.activeStreams = setChatStreamUsage(this.activeStreams, chat_id, usage, 'ws');
        break;
      }
      case 'chat:done': {
        const { chat_id, message } = event.payload;
        if (this.sseStreamingChatIds.has(chat_id)) return;
        this.flushPendingDeltas(chat_id);
        if (message) this.appendLauncherMessage(message);
        this.activeStreams = endChatStream(this.activeStreams, chat_id);
        const turn = orchestratorStore.answeringReplyTurn;
        const endedEmpty = !message?.content.trim() && chat_id === orchestratorStore.chat?.id;
        if (endedEmpty && turn?.userMessageId) {
          orchestratorStore.finishReplyTurn(turn.id, this.messages);
        }
        this.notifyChatFinished(chat_id, message?.content);
        this.refreshUsageForAgent(orchestratorStore.chat?.agent_id ?? '');
        this.drainNextQueuedMessage(chat_id);
        break;
      }
      case 'chat:error': {
        const { chat_id, error } = event.payload;
        if (this.sseStreamingChatIds.has(chat_id)) return;
        this.flushPendingDeltas(chat_id);
        this.activeStreams = endChatStream(this.activeStreams, chat_id);
        if (error) this.reportChatError(chat_id, error);
        this.drainNextQueuedMessage(chat_id);
        break;
      }
      case 'permission:requested': {
        const req = event.payload;
        const known = orchestratorStore.pendingPermissions.some((p) => p.id === req.id);
        if (!known && !isOrchestratorTaskChatId(req.chat_id) && this.autoApproveFromRule(req)) break;
        orchestratorStore.upsertPermission(req);
        if (known) break;
        this.notifyChatNeedsInput(req.chat_id, req.title);
        break;
      }
      case 'permission:resolved': {
        const { id } = event.payload;
        orchestratorStore.removePermission(id);
        break;
      }
      case 'approval:requested': {
        const req = event.payload;
        if (req.status === 'pending') {
          const known = orchestratorStore.pendingApprovals.some((a) => a.id === req.id);
          orchestratorStore.upsertApproval(req);
          if (!known && req.chat_id) this.notifyChatNeedsInput(req.chat_id, req.summary);
        }
        break;
      }
      case 'approval:resolved': {
        const resolved = event.payload;
        orchestratorStore.removeApproval(resolved.id);
        break;
      }
      case 'skills:updated': {
        const { agent_id, skills } = event.payload;
        if (agent_id === orchestratorStore.chat?.agent_id) {
          this.skills = skills;
        }
        break;
      }
      case 'usage:claude_updated': {
        this.claudeUsage = event.payload;
        this.claudeUsageError = event.payload.error ?? null;
        break;
      }
      case 'provider_limits:updated': {
        this.applyProviderLimits(event.payload);
        break;
      }
      case 'settings:updated': {
        this.settings = { ...DEFAULT_SETTINGS, ...event.payload };
        break;
      }
      case 'system:compute_updated': {
        computeStore.handleWsSnapshot(event.payload);
        break;
      }
      case 'workers:updated': {
        this.workers = Array.isArray(event.payload) ? event.payload : [];
        break;
      }
      case 'repo_index:updated': {
        orchestratorStore.upsertRepoIndex(event.payload);
        break;
      }
      case 'slack_thread:updated': {
        slackThreadsStore.receive(event.payload);
        break;
      }
      case 'orchestrator:event': {
        this.handleOrchestratorEvent(event.payload);
        break;
      }
    }
  }

  async init() {
    this.initError = null;
    // Synchronous on mount: a cold-created window gets notification:open-chat / quick-entry:submit
    // right after did-finish-load, and Electron does not queue them for late listeners.
    this.bindElectronListeners();
    setErrorReporterHost({
      view: () => (this.settingsOpen ? 'settings' : 'orchestrator'),
      notify: (message, taskId) => {
        this.showToast(
          message,
          taskId ? { actionLabel: 'View thread', onAction: () => this.openThreadInspector(taskId) } : {}
        );
      }
    });
    const run = (async () => {
      try {
        await initApiBase();
        this.bindWsListeners();
        wsClient.connect();

        const [projects, settings, activeSnapshots] = await Promise.all([
          api.listProjects(),
          api.getSettings(),
          api.listActiveStreams().catch(() => [])
        ]);
        this.projects = projects;
        this.settings = { ...DEFAULT_SETTINGS, ...settings };
        if (!this.wsConnected) this.hydrateActiveStreams(activeSnapshots);
        this.ready = true;

        // Load threads, agents, MCP servers, pending permissions/approvals, integrations & models in background
        void this.openSetupIfFirstRun(orchestratorStore.ensureLoaded());
        void this.refreshAgents();
        void this.refreshMcpServers();
        void this.refreshAgentUpdates(false);
        this.startAgentUpdatesPolling();
        this.startUsagePolling();
        this.bindDevBackendStatus();
        this.bindAppUpdateStatus();
        void this.refreshPermissions();
        void this.refreshApprovals();
        void this.refreshExternalStatus();
        void this.refreshIntegrations();
        void this.refreshProviderModels(false);
        void this.refreshAllUsage(false);
        void this.loadProviderLimits();
        void this.refreshWorkers();
        void computeStore.refresh();
      } catch (e: any) {
        this.initError = e?.message || 'Failed to connect to Roger backend';
        this.ready = true;
      }
    })();
    this.initPromise = run;
    try {
      await run;
    } finally {
      if (this.initPromise === run) {
        this.initPromise = null;
      }
    }
  }

  async retryInit() {
    await this.init();
  }

  async refreshSkills() {
    const chat = orchestratorStore.chat;
    const seq = ++this.skillsFetchSeq;
    this.skillsLoading = true;
    try {
      const res = await api.listSkills({
        chatId: chat?.id ?? null,
        projectId: chat?.project_id ?? null,
        agentId: chat?.agent_id ?? 'claude'
      });
      if (seq === this.skillsFetchSeq) {
        this.skills = res.skills;
      }
    } catch {
      // ignore transient skill fetch errors
    } finally {
      if (seq === this.skillsFetchSeq) {
        this.skillsLoading = false;
      }
    }
  }

  private revokeAttachmentPreviews(items: ComposerAttachment[]) {
    if (typeof URL === 'undefined' || typeof URL.revokeObjectURL !== 'function') return;
    for (const item of items) {
      if (item.previewUrl) URL.revokeObjectURL(item.previewUrl);
    }
  }

  getPendingContextItems(draftKey: string): AttachedContextItem[] {
    return getChatContextItems(this.pendingContextItemsByChat, draftKey);
  }

  attachContextItem(item: AttachedContextItem, opts: { silent?: boolean; chatId: string }) {
    const res = attachChatContextItem(this.pendingContextItemsByChat, opts.chatId, item);
    if (res.status === 'duplicate') {
      if (!opts.silent) this.showToast(`"${item.title}" is already attached`);
      return;
    }
    this.pendingContextItemsByChat = res.byChat;
    if (!opts.silent) {
      this.showToast(res.status === 'updated' ? `Updated ${item.title}` : `Attached ${item.title}`);
    }
  }

  removeContextItem(id: string, draftKey: string) {
    this.pendingContextItemsByChat = removeChatContextItem(
      this.pendingContextItemsByChat,
      draftKey,
      id
    );
  }

  /** Replace an existing pending context item in place (no-op if the user already removed it). */
  replaceContextItem(item: AttachedContextItem, draftKey: string) {
    if (!this.getPendingContextItems(draftKey).some((c) => c.id === item.id)) return;
    this.pendingContextItemsByChat = upsertChatContextItem(
      this.pendingContextItemsByChat,
      draftKey,
      item
    );
  }

  clearContextItems(draftKey: string) {
    this.pendingContextItemsByChat = clearChatContextItems(this.pendingContextItemsByChat, draftKey);
  }

  getPendingAttachments(draftKey: string): ComposerAttachment[] {
    return getChatAttachments(this.pendingAttachmentsByChat, draftKey);
  }

  pendingAttachmentDraftKey(key: string): string | null {
    return findChatAttachmentKey(this.pendingAttachmentsByChat, key);
  }

  movePendingAttachments(from: string, to: string) {
    this.pendingAttachmentsByChat = moveChatAttachments(this.pendingAttachmentsByChat, from, to);
  }

  addPendingAttachments(draftKey: string, items: ComposerAttachment[]) {
    this.pendingAttachmentsByChat = addChatAttachments(
      this.pendingAttachmentsByChat,
      draftKey,
      items
    );
  }

  updatePendingAttachment(
    draftKey: string,
    key: string,
    updater: (item: ComposerAttachment) => ComposerAttachment
  ) {
    this.pendingAttachmentsByChat = updateChatAttachment(
      this.pendingAttachmentsByChat,
      draftKey,
      key,
      updater
    );
  }

  removePendingAttachment(draftKey: string, key: string) {
    const res = removeChatAttachments(this.pendingAttachmentsByChat, draftKey, new Set([key]));
    this.pendingAttachmentsByChat = res.byChat;
    this.revokeAttachmentPreviews(res.removed);
  }

  clearPendingAttachments(draftKey: string, keys?: Set<string>) {
    const res = removeChatAttachments(this.pendingAttachmentsByChat, draftKey, keys);
    this.pendingAttachmentsByChat = res.byChat;
    this.revokeAttachmentPreviews(res.removed);
  }

  private drainNextQueuedMessage(chatId: string) {
    if (this.isChatStreaming(chatId)) return;
    const { next, queues } = dequeueChatMessage(this.queuedMessagesByChat, chatId);
    if (!next) return;
    this.queuedMessagesByChat = queues;
    const chat = orchestratorStore.chat;
    if (chat?.id === chatId) this.startMessageStream(chat, next);
  }

  private startMessageStream(chat: Chat, prompt: LauncherPrompt) {
    const pendingId = `pending-${Date.now()}-${++this.pendingMsgSeq}`;
    this.appendLauncherMessage({
      id: pendingId,
      chat_id: chat.id,
      role: 'user',
      content: prompt.content,
      model: chat.model,
      attachments: [...prompt.attachments],
      thoughts: [],
      tool_calls: [],
      plan: [],
      context_items: [...prompt.contextItems],
      created_at: new Date().toISOString(),
      pending: true
    });

    const abort = new AbortController();
    this.streamAborts.set(chat.id, abort);
    this.sseStreamingChatIds.add(chat.id);
    this.activeStreams = startChatStream(this.activeStreams, chat.id, 'sse');

    void this.runMessageStream(chat, prompt, abort, pendingId);
  }

  // --- Orchestrator --------------------------------------------------------------

  openThreadInspector(taskId: string) {
    this.settingsOpen = false;
    orchestratorStore.openTaskInspector(taskId, 'activity');
  }

  async resetOrchestratorSession() {
    const currentId = orchestratorStore.chat?.id ?? null;
    try {
      if (currentId) {
        for (const queued of this.getQueuedMessages(currentId)) {
          orchestratorStore.cancelPendingReplyTurn(queued.turnId);
        }
        this.queuedMessagesByChat = clearChatQueue(this.queuedMessagesByChat, currentId);
        await this.stopGeneration();
      }
      await orchestratorStore.resetSession();
      this.showToast('Fresh Orchestrator session started', { variant: 'success' });
    } catch (e: unknown) {
      this.showErrorToast(e instanceof Error ? e.message : 'Failed to reset the Orchestrator');
    }
  }

  /**
   * Sends a new request to Roger. When it can't be sent, everything goes back into the launcher and
   * an error is shown, so nothing typed is lost.
   */
  async sendFromLauncher(
    text: string,
    projectId: string | null = null,
    attachments: Attachment[] = [],
    contextItems: AttachedContextItem[] = [],
    autonomous = false,
    loopConfig?: OrchLoopConfig | null,
    requestedNodeId?: string | null
  ): Promise<void> {
    const threads = contextItems.filter((c) => c.kind === 'thread');
    if (threads.length === 0) orchestratorStore.beginDispatch();
    const turnId = orchestratorStore.beginLauncherTurn({
      targetReplyCardId: null,
      promptText: text,
      attachedThreads: threads
    });
    const label = stripStatusRefs(
      text ||
        (attachments.length > 0
          ? `Sent ${attachments.length} ${attachments.length === 1 ? 'attachment' : 'attachments'}`
          : contextItems[0]?.title || 'New thread')
    );
    orchestratorStore.lastLaunchEcho = `${threads.length > 0 ? 'Checking' : 'Dispatching'}: ${
      label.length > 72 ? `${label.slice(0, 71)}…` : label
    }`;
    let problem: string;
    try {
      const sent = await this.sendOrchestratorPrompt(
        text,
        projectId,
        attachments,
        contextItems,
        turnId,
        autonomous,
        loopConfig,
        requestedNodeId
      );
      if (sent) return;
      problem = 'Orchestrator is still initializing — try again';
    } catch (e: unknown) {
      problem = e instanceof Error ? e.message : 'Failed to start thread';
    } finally {
      orchestratorStore.endDispatchSubmit();
    }
    this.returnToLauncher({ draft: text, attachments, contextItems, turnId }, problem);
  }

  /** Hands a request that never reached Roger back to the launcher and says why. */
  private returnToLauncher(
    prompt: Pick<LauncherPrompt, 'draft' | 'attachments' | 'contextItems' | 'turnId'>,
    problem: string
  ) {
    orchestratorStore.cancelPendingReplyTurn(prompt.turnId);
    orchestratorStore.lastLaunchEcho = null;
    this.addPendingAttachments(LAUNCHER_DRAFT_KEY, prompt.attachments.map(toComposerAttachment));
    this.pendingContextItemsByChat = restoreChatContextItems(
      this.pendingContextItemsByChat,
      LAUNCHER_DRAFT_KEY,
      prompt.contextItems
    );
    this.requestLauncher({ text: prompt.draft });
    this.showErrorToast(`Not sent: ${problem}`, { autoFix: false });
  }

  /** Focuses the launcher, optionally choosing a project or handing it text. */
  requestLauncher(request: LauncherRequest = {}) {
    this.launcherRequest = request;
  }

  /** Sends straight into the single Orchestrator intake session (queues if already streaming). */
  async sendOrchestratorPrompt(
    text: string,
    projectId?: string | null,
    attachments: Attachment[] = [],
    contextItems: AttachedContextItem[] = [],
    turnId: string | null = null,
    autonomous = false,
    loopConfig?: OrchLoopConfig | null,
    requestedNodeId?: string | null
  ): Promise<boolean> {
    const trimmed = text.trim();
    if (!trimmed && attachments.length === 0 && contextItems.length === 0) return false;
    if (!this.ready && this.initPromise) await this.initPromise;
    const chat = orchestratorStore.chat ?? (await orchestratorStore.ensureLoaded());
    if (!chat) return false;
    const project = this.projects.find((p) => p.id === projectId);
    const baseContent = withTargetProject(trimmed, project);
    const withAutonomy = autonomous ? `[Autonomous mode: full]\n${baseContent}` : baseContent;
    const content =
      loopConfig && loopConfig.mode !== 'off'
        ? withLoopConfig(withAutonomy, loopConfig)
        : withAutonomy;
    this.sendToChat(chat, {
      content,
      draft: text,
      attachments,
      contextItems,
      turnId,
      requestedNodeId: requestedNodeId ?? null
    });
    return true;
  }

  private sendToChat(chat: Chat, prompt: LauncherPrompt) {
    if (!this.isChatStreaming(chat.id)) {
      this.startMessageStream(chat, prompt);
      return;
    }
    const queued: QueuedMessage = {
      ...prompt,
      id: `q-${Date.now()}-${++this.nextQueueSeq}`,
      chatId: chat.id
    };
    this.queuedMessagesByChat = enqueueChatMessage(this.queuedMessagesByChat, queued);
  }

  private handleOrchestratorEvent(payload: OrchestratorEventPayload) {
    orchestratorStore.handleEvent(payload);
    if (payload.kind === 'wakeup_status') {
      const chatId = orchestratorStore.chat?.id;
      if (chatId) this.notifyChatFinished(chatId, payload.text);
      return;
    }
    if (
      payload.kind === 'task_completed' ||
      payload.kind === 'task_failed' ||
      payload.kind === 'task_turn_finished'
    ) {
      const task = orchestratorStore.taskById[payload.task_id];
      this.refreshUsageForAgent(task?.agent_id ?? 'orchestration', false);
    }
    if (payload.kind === 'task_created' && isAutoFixTask(payload.task)) {
      const taskId = payload.task.id;
      this.showToast(`Fixing: ${payload.task.title.replace(/^Fix:\s*/, '')}`, {
        actionLabel: 'View thread',
        onAction: () => this.openThreadInspector(taskId)
      });
      return;
    }
    if (payload.kind === 'task_merge_completed') {
      const notice = formatMergeSuccessToast(payload.title, { merge: payload.merge });
      this.showMergeSuccessToast(payload.task_id, notice);
      return;
    }
    if (payload.kind === 'task_merge_blocked') {
      const task = orchestratorStore.taskById[payload.task_id];
      const baseBranch = task?.base_branch?.trim() || 'main';
      this.showMergeBlockedToast(
        payload.task_id,
        formatMergeBlockedToast(payload.title, payload.error, payload.blocker, baseBranch)
      );
      return;
    }
    if (payload.kind === 'task_failed' && needsSetup(payload.error)) {
      this.showErrorToast(`${payload.title}: ${payload.error}`, { autoFix: false });
    }
  }

  /** Opens http(s) and claude:// URLs externally; anything else is refused. */
  openExternalUrl(raw: string): boolean {
    let url: URL;
    try {
      url = new URL(raw.trim());
    } catch {
      this.showErrorToast(`Invalid link: ${raw}`, { autoFix: false });
      return false;
    }
    if (url.protocol !== 'http:' && url.protocol !== 'https:' && url.protocol !== 'claude:') {
      this.showErrorToast('Only http://, https://, and claude:// links can be opened', {
        autoFix: false
      });
      return false;
    }
    if (window.rogerDesktop?.openExternal) {
      void window.rogerDesktop.openExternal(url.href);
    } else {
      window.open(url.href, '_blank', 'noopener,noreferrer');
    }
    return true;
  }

  private async runMessageStream(
    chat: Chat,
    prompt: LauncherPrompt,
    abort: AbortController,
    pendingId: string
  ) {
    const chatId = chat.id;
    let userMessageConfirmed = false;
    const fail = (reason: string) => {
      if (userMessageConfirmed) {
        this.reportReplyFailure(prompt, reason);
        return;
      }
      this.messages = this.messages.filter((m) => m.id !== pendingId);
      this.returnToLauncher(prompt, reason);
    };
    try {
      await api.streamMessage(
        chatId,
        {
          content: prompt.content,
          model: chat.model,
          agent_id: chat.agent_id,
          attachments: prompt.attachments,
          context_items: prompt.contextItems,
          ...(prompt.requestedNodeId ? { requested_node_id: prompt.requestedNodeId } : {})
        },
        {
          onUserMessage: (msg) => {
            userMessageConfirmed = true;
            if (prompt.turnId) orchestratorStore.bindReplyTurn(prompt.turnId, msg.id);
            this.messages = reconcileOptimisticUserMessage(this.messages, pendingId, msg);
          },
          onChatUpdated: (updated) => {
            orchestratorStore.syncChat(updated);
          },
          onDelta: (text) => {
            this.queueStreamDelta(chatId, text);
          },
          onThought: (text) => {
            this.activeStreams = appendChatStreamThought(this.activeStreams, chatId, text);
          },
          onToolCall: (toolCall) => {
            this.activeStreams = upsertChatStreamToolCall(this.activeStreams, chatId, toolCall);
          },
          onPlan: (entries) => {
            this.activeStreams = setChatStreamPlan(this.activeStreams, chatId, entries);
          },
          onUsage: (usage) => {
            this.activeStreams = setChatStreamUsage(this.activeStreams, chatId, usage);
          },
          onDone: (assistantMsg) => {
            this.flushPendingDeltas(chatId);
            if (assistantMsg) this.appendLauncherMessage(assistantMsg);
            if (prompt.turnId) orchestratorStore.finishReplyTurn(prompt.turnId, this.messages);
            this.notifyChatFinished(chatId, assistantMsg?.content);
          },
          onError: (err) => {
            this.flushPendingDeltas(chatId);
            if (!abort.signal.aborted) fail(err);
          }
        },
        abort.signal
      );
    } catch (e: any) {
      if (e?.name !== 'AbortError') {
        if (userMessageConfirmed) {
          // The reply may still be running; the reconnect picks it up.
          this.showErrorToast('Lost the connection while Roger was replying', { autoFix: false });
        } else {
          fail(e?.message || 'Could not reach Roger');
        }
      }
    } finally {
      this.flushPendingDeltas(chatId);
      const isCurrentStream = this.streamAborts.get(chatId) === abort;
      if (isCurrentStream) {
        this.streamAborts.delete(chatId);
        this.sseStreamingChatIds.delete(chatId);
        this.activeStreams = endChatStream(this.activeStreams, chatId);
      }
      this.refreshUsageForAgent(chat.agent_id);
      // why: without its saved id no reply can ever be matched to this question.
      if (!userMessageConfirmed) orchestratorStore.cancelPendingReplyTurn(prompt.turnId);
      // A stopped reply is saved as far as it got.
      if (abort.signal.aborted && (await this.refreshLauncherMessages(chatId)) && prompt.turnId) {
        orchestratorStore.finishReplyTurn(prompt.turnId, this.messages);
      }
      if (isCurrentStream) this.drainNextQueuedMessage(chatId);
    }
  }

  /** Stops Roger's current reply. */
  async stopGeneration() {
    const chatId = orchestratorStore.chat?.id;
    if (!chatId || !this.isChatStreaming(chatId)) return;
    this.flushPendingDeltas(chatId);
    try {
      await api.stopChat(chatId);
    } catch {
      // ignore
    }
    this.streamAborts.get(chatId)?.abort();
    if (!this.sseStreamingChatIds.has(chatId)) {
      this.activeStreams = endChatStream(this.activeStreams, chatId);
      this.drainNextQueuedMessage(chatId);
    }
  }

  async uploadAttachment(file: { name: string; mime: string; base64: string }): Promise<Attachment> {
    return api.uploadAttachment(file);
  }

  async uploadAttachmentRaw(file: File): Promise<Attachment> {
    return api.uploadAttachmentRaw(file);
  }

  // Agents Registry
  async refreshAgents() {
    try {
      const list = await api.listAgents();
      this.agents = list;
    } catch {
      // ignore background error
    }
  }

  private startAgentUpdatesPolling() {
    if (typeof window === 'undefined' || this.agentUpdatesPollTimer !== null) return;
    this.agentUpdatesPollTimer = setInterval(() => {
      if (!this.updatingAgents) {
        void this.refreshAgentUpdates(false);
      }
    }, 30 * 60 * 1000);
  }

  private startUsagePolling() {
    if (typeof window === 'undefined' || this.usagePollTimer !== null) return;
    this.usagePollTimer = setInterval(() => {
      if (this.ready && document.visibilityState === 'visible') {
        void this.refreshAllUsage(false);
      }
    }, USAGE_POLL_INTERVAL_MS);
  }

  async refreshAgentUpdates(refresh = false) {
    try {
      this.agentUpdates = await api.getAgentUpdates(refresh);
    } catch {
      // ignore background error (e.g. offline)
    }
  }

  async updateOutdatedAgents(agentIds?: string[]) {
    if (this.updatingAgents) return;
    this.updatingAgents = true;
    try {
      const res = await api.updateAgents(agentIds);
      this.agentUpdates = res.status;
      const summary = summarizeUpdateOutcomes(res.outcomes);
      this.showToast(summary.message, { variant: summary.variant, autoFix: false });
      if (res.outcomes.some((o) => o.success)) {
        void this.refreshIntegrations();
        void this.refreshProviderModels(true);
      }
    } catch (e: any) {
      this.showToast(e?.message || 'Failed to update ACP agents', { variant: 'error', autoFix: false });
    } finally {
      this.updatingAgents = false;
    }
  }

  private bindDevBackendStatus() {
    if (typeof window === 'undefined') return;
    const bridge = window.rogerDesktop;
    if (!bridge?.getDevBackendStatus) return;
    void bridge
      .getDevBackendStatus()
      .then((status) => {
        this.devBackendStatus = status;
      })
      .catch(() => {});
    if (bridge.onDevBackendStatus && !this.devBackendUnsub) {
      this.devBackendUnsub = bridge.onDevBackendStatus((status) => {
        this.devBackendStatus = status;
      });
    }
  }

  async reloadDevBackend() {
    const bridge = typeof window !== 'undefined' ? window.rogerDesktop : undefined;
    if (!bridge?.reloadDevBackend) return;
    const state = this.devBackendStatus?.state;
    if (state === 'building' || state === 'reloading') return;
    try {
      const res = await bridge.reloadDevBackend();
      if (res.status) {
        this.devBackendStatus = res.status;
      }
      if (res.ok) {
        const threads = res.resumedThreads ?? 0;
        const detail =
          threads > 0 ? ` — continuing ${threads} ${threads === 1 ? 'thread' : 'threads'}` : '';
        this.showToast(`Backend reloaded${detail}`, { variant: 'success' });
      } else {
        this.showToast(res.error || 'Backend build failed', { variant: 'error' });
      }
    } catch (e: any) {
      this.showToast(e?.message || 'Failed to reload backend', { variant: 'error' });
    }
  }

  private bindAppUpdateStatus() {
    const bridge = typeof window !== 'undefined' ? window.rogerDesktop : undefined;
    if (!bridge?.getAppUpdateStatus) return;
    void bridge.getAppUpdateStatus().then((status) => {
      this.appUpdate = status;
    });
    if (bridge.onAppUpdateStatus && !this.appUpdateUnsub) {
      this.appUpdateUnsub = bridge.onAppUpdateStatus((status) => {
        this.appUpdate = status;
      });
    }
  }

  async checkForAppUpdate() {
    const bridge = typeof window !== 'undefined' ? window.rogerDesktop : undefined;
    if (!bridge?.checkForAppUpdate) return;
    this.appUpdate = await bridge.checkForAppUpdate();
    if (this.appUpdate.state === 'up-to-date') {
      this.showToast(`Roger ${this.appUpdate.currentVersion} is up to date`, { variant: 'success' });
    } else if (this.appUpdate.state === 'error') {
      this.showToast(this.appUpdate.error || 'Update check failed', { variant: 'error' });
    }
  }

  async runAppUpdateAction() {
    const bridge = typeof window !== 'undefined' ? window.rogerDesktop : undefined;
    const state = this.appUpdate?.state;
    if (!bridge) return;
    try {
      if (state === 'available' && bridge.downloadAppUpdate) {
        this.appUpdate = await bridge.downloadAppUpdate();
        if (this.appUpdate.error) this.showToast(this.appUpdate.error, { variant: 'error' });
      } else if (state === 'ready' && bridge.installAppUpdate) {
        await bridge.installAppUpdate();
      }
    } catch (e: any) {
      this.showToast(e?.message || 'Update failed', { variant: 'error' });
    }
  }

  private static readonly SETUP_SEEN_KEY = 'roger.setup.seen';

  private async openSetupIfFirstRun(threadsLoaded: Promise<unknown>) {
    if (this.settings.onboarding_completed_at) return;
    await threadsLoaded;
    const seenFlag =
      typeof localStorage !== 'undefined' && localStorage.getItem(AppStore.SETUP_SEEN_KEY) !== null;
    const hasHistory = orchestratorStore.tasks.length > 0 || this.projects.length > 0;
    // Brand-new users always get the window, so show it without waiting for the engine checks.
    if (!seenFlag && !hasHistory) {
      this.openSetup();
      return;
    }
    await this.refreshSetupStatus(true);
    const action = decideSetupLaunch({
      completedAt: this.settings.onboarding_completed_at,
      seenFlag,
      hasHistory,
      status: this.setupStatus,
      saved: savedTierChoices(this.settings)
    });
    if (action === 'complete') await this.markOnboardingComplete();
    if (action === 'open') {
      this.setupOpen = true;
      this.scheduleSetupPoll();
    }
  }

  openSetup(step: 'engines' | 'models' = 'engines') {
    this.setupStep = step;
    this.setupOpen = true;
    void this.refreshSetupStatus(true);
  }

  closeSetup() {
    this.hideSetup();
    void this.markOnboardingComplete();
  }

  /** Leaving for the Agents settings doesn't count as finishing setup. */
  openAgentSettings() {
    this.hideSetup();
    this.openSettings('agents');
  }

  private hideSetup() {
    this.setupOpen = false;
    this.scheduleSetupPoll();
  }

  private async markOnboardingComplete() {
    if (this.settings.onboarding_completed_at) return;
    await this.patchSettings({ onboarding_completed_at: new Date().toISOString() });
  }

  /** Saves the chosen models and closes setup. Returns false, leaving it open, if the save failed. */
  async finishSetup(
    choices: TierChoices,
    buildWriters?: Record<string, string>
  ): Promise<boolean> {
    const patch: Partial<AppSettings> = Object.assign(
      {},
      ...TIER_IDS.map((tier) => tierSettingsPatch(tier, choices[tier]))
    );
    if (buildWriters) {
      patch.orchestration_build_writers = buildWriters;
    }
    if (!this.settings.onboarding_completed_at) {
      patch.onboarding_completed_at = new Date().toISOString();
    }
    if (!(await this.patchSettings(patch))) return false;
    this.hideSetup();
    void this.refreshIntegrations();
    void this.refreshProviderModels(true);
    void this.refreshAgents();
    return true;
  }

  refreshSetupStatus(refresh = false): Promise<void> {
    const inFlight = this.setupRequest;
    if (inFlight) {
      if (inFlight.refresh || !refresh) return inFlight.promise;
      // A cached check is running; re-test once it ends rather than alongside it.
      return inFlight.promise.then(() => this.refreshSetupStatus(true));
    }
    const promise = this.loadSetupStatus(refresh);
    this.setupRequest = { promise, refresh };
    return promise;
  }

  private async loadSetupStatus(refresh: boolean): Promise<void> {
    try {
      this.setupStatus = await api.getSetupStatus(refresh);
      this.setupError = null;
      void this.loadProviderLimits();
    } catch (e: unknown) {
      this.setupError = e instanceof Error ? e.message : 'Could not check this Mac';
    } finally {
      this.setupRequest = null;
      this.scheduleSetupPoll();
    }
  }

  private scheduleSetupPoll() {
    if (this.setupPollTimer) clearTimeout(this.setupPollTimer);
    this.setupPollTimer = null;
    const status = this.setupStatus;
    const installing = Boolean(
      status?.tools.some((t) => t.installing) || status?.engines.some((e) => e.installing)
    );
    const allReady = Boolean(
      status?.engines.every((e) => e.state === 'ready') &&
        status.tools.find((t) => t.id === 'git')?.ready
    );
    // Keep polling while the window is open so sign-ins done in Terminal show up on their own.
    if (!installing && (!this.setupOpen || allReady)) return;
    this.setupPollTimer = setTimeout(
      () => void this.refreshSetupStatus(),
      installing ? 2000 : 5000
    );
  }

  async installSetupTool(id: string) {
    try {
      this.setupStatus = await api.installSetupTool(id);
      if (id === 'git') {
        this.showToast('Follow the macOS installer window, then come back here.', { variant: 'info' });
      }
      this.scheduleSetupPoll();
    } catch (e: any) {
      this.showToast(e?.message || `Failed to install ${id}`, { variant: 'error', autoFix: false });
    }
  }

  async signInSetupTool(id: string) {
    try {
      await api.signInSetupTool(id);
      this.showToast('Finish signing in in the Terminal window that opened.', { variant: 'info' });
    } catch (e: any) {
      this.showToast(e?.message || 'Failed to start sign-in', { variant: 'error', autoFix: false });
    }
  }

  async upsertAgent(req: UpsertAgentRequest): Promise<AgentStatusView> {
    const exists = this.agents.some((a) => a.id === req.id);
    const saved = exists
      ? await api.updateAgent(req.id, req)
      : await api.createAgent(req);
    await this.refreshAgents();
    void this.refreshAgentUpdates(true);
    return saved;
  }

  async deleteAgent(id: string) {
    await api.deleteAgent(id);
    this.agents = this.agents.filter((a) => a.id !== id);
  }

  private upsertWorker(node: WorkerNodeView) {
    const idx = this.workers.findIndex((w) => w.id === node.id);
    if (idx >= 0) {
      this.workers = [...this.workers.slice(0, idx), node, ...this.workers.slice(idx + 1)];
    } else {
      this.workers = [...this.workers, node];
    }
  }

  async refreshWorkers() {
    try {
      const res = await api.listWorkers();
      this.workers = Array.isArray(res.workers) ? res.workers : [];
    } catch {
      return;
    }
  }

  async pairWorker(req: PairWorkerRequest): Promise<WorkerNodeView> {
    const node = await api.pairWorker(req);
    this.upsertWorker(node);
    return node;
  }

  async updateWorker(id: string, req: UpdateWorkerRequest): Promise<WorkerNodeView> {
    const node = await api.updateWorker(id, req);
    this.upsertWorker(node);
    return node;
  }

  async deleteWorker(id: string) {
    await api.deleteWorker(id);
    this.workers = this.workers.filter((w) => w.id !== id);
    if (this.launcherNodeId === id) {
      this.launcherNodeId = null;
    }
  }

  async drainWorker(id: string): Promise<WorkerNodeView> {
    const node = await api.drainWorker(id);
    this.upsertWorker(node);
    return node;
  }

  async testWorker(id: string): Promise<WorkerNodeView> {
    const node = await api.testWorker(id);
    this.upsertWorker(node);
    return node;
  }

  async syncWorkerConfig(id: string, includeMcpSecrets = true): Promise<SyncWorkerConfigResponse> {
    const res = await api.syncWorkerConfig(id, { include_mcp_secrets: includeMcpSecrets });
    if (res.node) {
      this.upsertWorker(res.node);
    }
    return res;
  }

  async syncAllWorkersConfig(includeMcpSecrets = true): Promise<SyncAllWorkersResponse> {
    const res = await api.syncAllWorkersConfig({ include_mcp_secrets: includeMcpSecrets });
    if (Array.isArray(res.workers)) {
      this.workers = res.workers;
    }
    return res;
  }

  // MCP Servers Registry
  async refreshMcpServers() {
    try {
      this.mcpServers = await api.listMcpServers();
    } catch {
      // ignore background error
    }
  }

  async discoverMcpServers() {
    this.mcpDiscoverLoading = true;
    try {
      this.discoveredMcpServers = await api.discoverMcpServers();
    } catch {
      this.discoveredMcpServers = [];
    } finally {
      this.mcpDiscoverLoading = false;
    }
  }

  async upsertMcpServer(req: UpsertMcpServerRequest): Promise<McpServerConfig> {
    const exists = this.mcpServers.some((s) => s.id === req.id);
    const saved = exists
      ? await api.updateMcpServer(req.id, req)
      : await api.createMcpServer(req);
    await this.refreshMcpServers();
    if (this.discoveredMcpServers.length > 0) {
      void this.discoverMcpServers();
    }
    return saved;
  }

  async deleteMcpServer(id: string) {
    await api.deleteMcpServer(id);
    this.mcpServers = this.mcpServers.filter((s) => s.id !== id);
    if (this.discoveredMcpServers.length > 0) {
      void this.discoverMcpServers();
    }
  }

  async importMcpServers(payload: unknown) {
    const res = await api.importMcpServers(payload);
    this.mcpServers = res.servers;
    if (this.discoveredMcpServers.length > 0) {
      void this.discoverMcpServers();
    }
    return res;
  }

  // Permissions (ACP request_permission)
  async refreshPermissions() {
    try {
      const list = await api.listPermissions();
      const pending = list.filter(
        (req) => isOrchestratorTaskChatId(req.chat_id) || !this.autoApproveFromRule(req)
      );
      orchestratorStore.syncPermissionsFromList(pending);
    } catch {
      // ignore background error
    }
  }

  async respondPermission(
    id: string,
    outcome: 'selected' | 'cancelled',
    optionId?: string
  ) {
    try {
      await api.respondPermission(id, { outcome, option_id: optionId });
      orchestratorStore.removePermission(id);
    } catch (e: any) {
      this.showErrorToast(e?.message || 'Failed to send permission response');
    }
  }

  // Approvals (Linear / Slack mutation gate)
  async refreshApprovals() {
    try {
      const list = await api.listApprovals();
      const pending = list.filter((a) => a.status === 'pending');
      orchestratorStore.syncApprovalsFromList(pending);
    } catch {
      // ignore background error
    }
  }

  async respondApproval(
    id: string,
    decision: 'approve' | 'reject',
    editedPayload?: any,
    reason?: string,
    options: { attachments?: Attachment[]; asRevision?: boolean } = {}
  ): Promise<boolean> {
    try {
      await api.respondApproval(id, {
        decision,
        edited_payload: editedPayload,
        reason,
        attachments: options.attachments
      });
      orchestratorStore.removeApproval(id);
      this.showToast(
        decision === 'approve'
          ? 'Action approved'
          : options.asRevision
            ? 'Sent back for changes'
            : 'Action rejected'
      );
      return true;
    } catch (e: any) {
      this.showErrorToast(e?.message || 'Failed to respond to approval');
      return false;
    }
  }

  /** Opens a file link in the inspector, as the thread's artifact when it published that file. */
  openDocFile(filePath: string, lineStart?: number, lineEnd?: number, taskId: string | null = null) {
    const match = findArtifactForPath(orchestratorStore.artifacts, filePath, taskId);
    if (match) orchestratorStore.openArtifact(match);
    else orchestratorStore.openFile({ taskId, path: filePath, lineStart, lineEnd });
  }

  // Projects
  openCreateProject(onCreated?: (project: Project) => void) {
    this.onProjectCreated = onCreated ?? null;
    this.editingProject = null;
    this.projectModalOpen = true;
  }

  openEditProject(project: Project) {
    this.editingProject = project;
    this.projectModalOpen = true;
  }

  async createProject(body: {
    name: string;
    ticket_prefix?: string;
    description?: string;
    path?: string | null;
    color?: string;
    default_use_worktree?: boolean;
    auto_push_on_merge?: boolean;
    linear_team_keys?: string[];
    linear_project_ids?: string[];
    run_commands?: RunCommandSpec[];
  }) {
    const created = await api.createProject(body);
    this.projects = [...this.projects, created].sort((a, b) => a.name.localeCompare(b.name));
    this.projectModalOpen = false;
    this.editingProject = null;
    this.showToast(`Added repo "${created.name}"`);
    this.onProjectCreated?.(created);
    this.onProjectCreated = null;
    return created;
  }

  async updateProject(
    id: string,
    body: {
      name?: string;
      ticket_prefix?: string;
      description?: string;
      path?: string;
      color?: string;
      default_branch?: string;
      default_use_worktree?: boolean;
      auto_push_on_merge?: boolean;
      linear_team_keys?: string[];
      linear_project_ids?: string[];
      run_commands?: RunCommandSpec[];
    }
  ) {
    const updated = await api.updateProject(id, body);
    this.projects = this.projects
      .map((p) => (p.id === id ? updated : p))
      .sort((a, b) => a.name.localeCompare(b.name));
    this.projectModalOpen = false;
    this.editingProject = null;
    this.showToast(`Updated repo "${updated.name}"`);
    return updated;
  }

  async deleteProject(id: string) {
    await api.deleteProject(id);
    this.projects = this.projects.filter((p) => p.id !== id);
    this.projectModalOpen = false;
    this.editingProject = null;
    this.showToast('Repo removed');
  }

  openSettings(tab?: SettingsTab) {
    if (tab) {
      this.settingsTab = tab;
    }
    this.settingsOpen = true;
  }

  // Settings & Integrations
  /** Failures are reported here as a toast; returns whether the save went through. */
  async patchSettings(patch: Partial<AppSettings>): Promise<boolean> {
    try {
      this.settings = { ...DEFAULT_SETTINGS, ...(await api.patchSettings(patch)) };
      if (affectsProviderLimits(patch)) void this.loadProviderLimits();
      if (
        patch.linear_api_key !== undefined ||
        patch.slack_bot_token !== undefined ||
        patch.slack_user_token !== undefined
      ) {
        this.externalConfigVersion += 1;
        if (patch.slack_bot_token !== undefined || patch.slack_user_token !== undefined) {
          this.slackConfigVersion += 1;
        }
        if (patch.linear_api_key !== undefined) {
          setLinearWorkspace(undefined);
          this.linearIssuesLoadedAt = 0;
          this.linearIssuesError = null;
          this.linearSearchCache.clear();
          if (!patch.linear_api_key.trim()) {
            this.linearIssues = [];
          }
        }
        await this.refreshExternalStatus();
      }
      return true;
    } catch (e: any) {
      this.showErrorToast(e?.message || 'Failed to save settings');
      return false;
    }
  }

  applyProviderLimits(next: ProviderLimitsStatus) {
    this.providerLimitsSeq += 1;
    const toast = limitTransitionToast(this.providerLimits, next);
    this.providerLimits = next;
    if (toast) this.showToast(toast.message, { variant: toast.variant });
  }

  async loadProviderLimits() {
    const seq = ++this.providerLimitsSeq;
    try {
      const next = await api.getProviderLimits();
      if (seq === this.providerLimitsSeq) this.applyProviderLimits(next);
    } catch {
      // why: limit status is optional; Settings offers a retry and nothing else depends on it.
    }
  }

  async checkProviderLimits() {
    try {
      this.applyProviderLimits(await api.checkProviderLimits());
    } catch (e: unknown) {
      this.showErrorToast(e instanceof Error ? e.message : 'Could not check provider limits', {
        autoFix: false
      });
    }
  }

  async refreshIntegrations() {
    try {
      this.integrations = await api.getIntegrationsStatus();
    } catch {
      // ignore background error
    }
  }

  private async refreshLinearWorkspace() {
    try {
      setLinearWorkspace(await api.getLinearWorkspace());
    } catch (e) {
      // Issue keys just stay plain text; keep any workspace already loaded.
      console.warn('Failed to load the Linear workspace', e);
    }
  }

  async refreshExternalStatus() {
    try {
      const prevLinearConfigured = this.externalStatus?.linear.configured ?? null;
      const next = await api.getExternalStatus();
      this.externalStatus = next;
      if (next.linear.configured) void this.refreshLinearWorkspace();
      else setLinearWorkspace(undefined);
      if (
        next.linear.configured &&
        (prevLinearConfigured === false || this.linearIssuesError !== null)
      ) {
        this.linearIssuesLoadedAt = 0;
        this.linearIssuesError = null;
        this.linearSearchCache.clear();
        this.externalConfigVersion += 1;
      } else if (!next.linear.configured && prevLinearConfigured === true) {
        this.linearIssues = [];
        this.linearIssuesLoadedAt = 0;
        this.linearIssuesError = null;
        this.linearSearchCache.clear();
        this.externalConfigVersion += 1;
      }
    } catch {
      // ignore background error
    }
  }

  async refreshLinearIssues(opts?: { force?: boolean }) {
    const force = Boolean(opts?.force);
    const STALE_MS = 60_000;
    if (force) {
      this.linearSearchCache.clear();
    }
    if (
      !force &&
      this.linearIssuesLoadedAt > 0 &&
      !this.linearIssuesError &&
      Date.now() - this.linearIssuesLoadedAt < STALE_MS
    ) {
      return;
    }
    if (this.externalStatus && !this.externalStatus.linear.configured) {
      this.linearIssues = [];
      this.linearIssuesError = null;
      this.linearIssuesLoading = false;
      return;
    }
    const seq = ++this.linearIssuesFetchSeq;
    this.linearIssuesLoading = true;
    this.linearIssuesError = null;
    try {
      const res = await api.listLinearIssues();
      if (seq !== this.linearIssuesFetchSeq) return;
      this.linearIssues = res.issues ?? [];
      this.linearIssuesLoadedAt = Date.now();
    } catch (e: any) {
      if (seq !== this.linearIssuesFetchSeq) return;
      this.linearIssuesError = e?.message || 'Failed to load Linear issues';
    } finally {
      if (seq === this.linearIssuesFetchSeq) {
        this.linearIssuesLoading = false;
      }
    }
  }

  getCachedLinearSearch(query: string): LinearIssue[] | null {
    const key = query.trim().toLowerCase();
    if (!key) return null;
    const entry = this.linearSearchCache.get(key);
    if (!entry) return null;
    if (Date.now() - entry.loadedAt >= 60_000) {
      this.linearSearchCache.delete(key);
      return null;
    }
    return entry.issues;
  }

  async searchLinearIssues(
    query: string,
    opts?: { force?: boolean }
  ): Promise<{ issues: LinearIssue[]; error: string | null }> {
    const trimmed = query.trim();
    const key = trimmed.toLowerCase();
    if (!key) {
      return { issues: this.linearIssues, error: this.linearIssuesError };
    }
    if (this.externalStatus && !this.externalStatus.linear.configured) {
      return { issues: [], error: null };
    }
    if (!opts?.force) {
      const cached = this.getCachedLinearSearch(key);
      if (cached) return { issues: cached, error: null };
    }
    try {
      const res = await api.listLinearIssues({ q: trimmed });
      const issues = res.issues ?? [];
      this.linearSearchCache.set(key, { issues, loadedAt: Date.now() });
      if (this.linearSearchCache.size > 40) {
        const oldestKey = this.linearSearchCache.keys().next().value;
        if (oldestKey !== undefined) this.linearSearchCache.delete(oldestKey);
      }
      return { issues, error: null };
    } catch (e: any) {
      return { issues: [], error: e?.message || 'Failed to search Linear issues' };
    }
  }

  cacheLinearIssue(issue: LinearIssue) {
    const code = (issue.identifier || issue.id || '').toLowerCase();
    if (!code) return;
    const idx = this.linearIssues.findIndex(
      (existing) => (existing.identifier || existing.id || '').toLowerCase() === code
    );
    if (idx >= 0) {
      this.linearIssues = [
        ...this.linearIssues.slice(0, idx),
        issue,
        ...this.linearIssues.slice(idx + 1)
      ];
    } else {
      this.linearIssues = [issue, ...this.linearIssues];
    }
  }

  async refreshProviderModels(refresh = false) {
    try {
      this.providerModels = await api.getIntegrationsModels(refresh);
    } catch {
      // ignore background error
    }
  }

  async testIntegration(id: 'antigravity' | 'claude_code'): Promise<IntegrationCheck> {
    const check = await api.testIntegration(id);
    if (this.integrations) {
      this.integrations = {
        ...this.integrations,
        [id]: check
      };
    } else {
      await this.refreshIntegrations();
    }
    return check;
  }

  async refreshAntigravityUsage(refresh = false) {
    if (this.antigravityUsageLoading && !refresh) return;
    this.lastUsageRefreshAt = Date.now();
    this.antigravityUsageLoading = true;
    this.usageError = null;
    try {
      const res = await api.getAntigravityUsage(refresh);
      this.antigravityUsage = res;
      this.usageError = res.error ?? null;
    } catch (e: any) {
      this.usageError = e?.message || 'Failed to load usage';
    } finally {
      this.antigravityUsageLoading = false;
    }
  }

  async refreshClaudeUsage(refresh = false) {
    if (this.claudeUsageLoading && !refresh) return;
    this.lastUsageRefreshAt = Date.now();
    this.claudeUsageLoading = true;
    this.claudeUsageError = null;
    try {
      const res = await api.getClaudeUsage(refresh);
      this.claudeUsage = res;
      this.claudeUsageError = res.error ?? null;
    } catch (e: any) {
      this.claudeUsageError = e?.message || 'Failed to load Claude usage';
    } finally {
      this.claudeUsageLoading = false;
    }
  }

  refreshUsageOnFocus() {
    if (!this.ready) return;
    if (typeof document !== 'undefined' && document.visibilityState !== 'visible') return;
    if (!shouldRefreshUsageOnFocus(this.lastUsageRefreshAt, Date.now())) return;
    void this.refreshAllUsage(false);
  }

  private refreshUsageForAgent(agentId: string, force = true) {
    const provider = providerFromAgentId(agentId);
    if (provider === 'both') {
      const tierAgents = [
        this.settings.orchestration_dispatcher_agent,
        this.settings.orchestration_main_agent,
        this.settings.orchestration_build_agent,
        this.settings.orchestration_sub_agent,
        this.settings.orchestration_chat_agent,
        this.settings.orchestration_modeling_3d_agent
      ].map((agent) => (agent || 'agy').trim().toLowerCase() || 'agy');
      if (tierAgents.some((agent) => providerFromAgentId(agent) === 'antigravity')) {
        void this.refreshAntigravityUsage(force);
      }
      if (tierAgents.some((agent) => providerFromAgentId(agent) === 'claude')) {
        void this.refreshClaudeUsage(force);
      }
      return;
    }
    if (provider === 'antigravity') {
      void this.refreshAntigravityUsage(force);
    } else if (provider === 'claude') {
      void this.refreshClaudeUsage(force);
    }
  }

  async refreshAllUsage(refresh = false) {
    await Promise.all([
      this.refreshAntigravityUsage(refresh),
      this.refreshClaudeUsage(refresh)
    ]);
  }

  // --- Failures ------------------------------------------------------------------

  private reportChatError(chatId: string, reason: string) {
    if (chatId === orchestratorStore.chat?.id) {
      const prompt = this.messages.findLast((m) => m.role === 'user' && !m.hidden);
      this.reportReplyFailure(
        prompt
          ? {
              content: prompt.content,
              draft: withoutTargetProject(prompt.content),
              attachments: prompt.attachments,
              contextItems: prompt.context_items,
              turnId: orchestratorStore.answeringReplyTurn?.id ?? null
            }
          : null,
        reason
      );
      return;
    }
    // A failed thread already toasts from its task_failed event.
    if (needsSetup(reason) && isOrchestratorTaskChatId(chatId)) return;
    const taskId = orchestratorStore.taskIdForChatId(chatId);
    const title = taskId ? orchestratorStore.taskById[taskId]?.title : null;
    this.showErrorToast(title ? `${title}: ${reason}` : reason, { autoFix: false });
  }

  /** Roger got the message but his reply failed. */
  private reportReplyFailure(prompt: LauncherPrompt | null, reason: string) {
    orchestratorStore.cancelPendingReplyTurn(prompt ? prompt.turnId : undefined);
    orchestratorStore.lastLaunchEcho = null;
    this.showErrorToast(reason, {
      autoFix: false,
      ...(prompt
        ? {
            actionLabel: 'Try again',
            onAction: () => {
              const chat = orchestratorStore.chat;
              if (chat) this.sendToChat(chat, prompt);
            }
          }
        : {})
    });
  }

  // --- OS notifications & Quick Entry --------------------------------------------

  private bindElectronListeners() {
    if (this.electronListenersBound || typeof window === 'undefined') return;
    const bridge = window.rogerDesktop;
    if (!bridge) return;
    this.electronListenersBound = true;
    bridge.onNotificationOpenChat?.((payload) => {
      if (payload?.chatId) void this.openFromNotification(payload.chatId);
    });
    bridge.onQuickEntrySubmit?.((payload) => {
      void this.submitQuickEntry(payload);
    });
  }

  private notifyOs(chatId: string, body: string) {
    if (typeof window === 'undefined') return;
    if (!window.rogerDesktop?.notify) return;
    const taskId = orchestratorStore.taskIdForChatId(chatId);
    const taskTitle = taskId ? orchestratorStore.taskById[taskId]?.title : null;
    // Best-effort: the main process decides whether to show it (skips when Roger is focused).
    void window.rogerDesktop.notify({ title: taskTitle ?? 'Roger', body, chatId }).catch(() => {});
  }

  private notifyChatFinished(chatId: string, reply?: string | null) {
    const preview = stripStatusRefs(reply ?? '').replace(/\s+/g, ' ').trim();
    this.notifyOs(chatId, preview ? preview.slice(0, 140) : 'Finished');
  }

  private notifyChatNeedsInput(chatId: string, detail?: string | null) {
    const text = stripStatusRefs(detail ?? '').trim();
    this.notifyOs(chatId, text ? `Needs your input: ${text.slice(0, 120)}` : 'Needs your input');
  }

  async openFromNotification(chatId: string) {
    if (!this.ready && this.initPromise) await this.initPromise;
    this.settingsOpen = false;
    await orchestratorStore.ensureLoaded();
    const taskId = orchestratorStore.taskIdForChatId(chatId);
    const target = resolveNotificationTarget(
      chatId,
      orchestratorStore.deckCards,
      taskId && orchestratorStore.taskById[taskId] ? taskId : null
    );
    if (target?.kind === 'card') {
      orchestratorStore.closeModal();
      orchestratorStore.activeCardKey = target.cardKey;
    } else if (target) {
      orchestratorStore.openTaskInspector(target.taskId, 'activity');
    } else if (taskId) {
      this.showErrorToast('That thread is no longer available', { autoFix: false });
    }
  }

  /** Quick-entry window submit (forwarded by the Electron main process). */
  async submitQuickEntry(payload: { text: string }): Promise<void> {
    const text = (payload?.text ?? '').trim();
    if (!text) return;
    if (!this.ready && this.initPromise) await this.initPromise;
    await orchestratorStore.ensureLoaded();
    await this.sendFromLauncher(text);
  }

  // --- Saved approvals -----------------------------------------------------------

  /** The project a request outside a thread belongs to: Roger's own chat, or a Question's thread. */
  projectForChat(chatId: string | null | undefined): { projectId: string; projectName: string } {
    const chat = orchestratorStore.chat;
    const decision = chatId?.startsWith('dchat_')
      ? orchestratorStore.decisions.find((d) => chatId.startsWith(`dchat_${d.id}__`))
      : undefined;
    const projectId =
      (chatId === chat?.id
        ? chat?.project_id
        : decision && orchestratorStore.taskById[decision.task_id]?.project_id) ?? '';
    const projectName = projectId ? (this.projects.find((p) => p.id === projectId)?.name ?? '') : '';
    return { projectId, projectName };
  }

  /** Session rules win over persisted ones so a revoke of the 'always' rule is immediately honest. */
  findApprovalRuleFor(request: PermissionRequestEvent): SavedApprovalRule | null {
    const { projectId } = this.projectForChat(request.chat_id);
    return (
      findMatchingApprovalRule(request, projectId, this.sessionApprovals) ??
      findMatchingApprovalRule(request, projectId, this.savedApprovals)
    );
  }

  recordApprovalRule(
    request: PermissionRequestEvent,
    scope: ApprovalScope,
    overrides: { toolKey?: string; label?: string } = {}
  ): SavedApprovalRule {
    const { projectId, projectName } = this.projectForChat(request.chat_id);
    // 'always' rules are keyed by project; project-less chats fall back to the session tier.
    const effectiveScope: ApprovalScope = scope === 'always' && !projectId ? 'session' : scope;
    const rule = createApprovalRule({
      projectId,
      projectName,
      toolKey: overrides.toolKey ?? buildApprovalToolKey(request),
      label: overrides.label ?? (request.title.trim() || request.kind),
      scope: effectiveScope
    });
    if (effectiveScope === 'always') {
      this.savedApprovals = upsertApprovalRule(this.savedApprovals, rule);
      saveSavedApprovals(this.savedApprovals);
    } else {
      this.sessionApprovals = upsertApprovalRule(this.sessionApprovals, rule);
    }
    return rule;
  }

  revokeSavedApproval(ruleId: string) {
    if (this.savedApprovals.some((r) => r.id === ruleId)) {
      this.savedApprovals = this.savedApprovals.filter((r) => r.id !== ruleId);
      saveSavedApprovals(this.savedApprovals);
    }
    this.sessionApprovals = this.sessionApprovals.filter((r) => r.id !== ruleId);
  }

  clearSavedApprovalsForProject(projectId: string) {
    this.savedApprovals = this.savedApprovals.filter((r) => r.projectId !== projectId);
    saveSavedApprovals(this.savedApprovals);
    this.sessionApprovals = this.sessionApprovals.filter((r) => r.projectId !== projectId);
  }

  /**
   * Answers a permission request by tier. 'session'/'always' record a rule and answer with an
   * allow-once option (see pickRuleApprovalOption for why).
   */
  async respondPermissionWithTier(
    request: PermissionRequestEvent,
    tier: PermissionOptionTier,
    option?: PermissionOption
  ) {
    if (tier === 'deny') {
      if (option) {
        await this.respondPermission(request.id, 'selected', option.option_id);
      } else {
        await this.respondPermission(request.id, 'cancelled');
      }
      return;
    }
    const chosen = tier === 'once' && option ? option : pickRuleApprovalOption(request.options);
    if (!chosen) {
      this.showErrorToast('This request has no allow option', { autoFix: false });
      return;
    }
    if (tier === 'session' || tier === 'always') {
      this.recordApprovalRule(request, tier);
    }
    await this.respondPermission(request.id, 'selected', chosen.option_id);
  }

  /** Returns true when a session/always rule answered the request, so it never reaches the UI. */
  private autoApproveFromRule(request: PermissionRequestEvent): boolean {
    if (this.autoApprovingPermissionIds.has(request.id)) return true;
    if (!this.findApprovalRuleFor(request)) return false;
    const option = pickRuleApprovalOption(request.options);
    if (!option) return false;
    this.autoApprovingPermissionIds.add(request.id);
    void api
      .respondPermission(request.id, { outcome: 'selected', option_id: option.option_id })
      .finally(() => this.autoApprovingPermissionIds.delete(request.id))
      .catch(() => {
        // Surface the request for a manual answer rather than leaving the agent hanging.
        orchestratorStore.upsertPermission(request);
      });
    return true;
  }
}

export const store = new AppStore();

orchestratorStore.movePendingFiles = (moves) => {
  for (const { from, to } of moves) store.movePendingAttachments(from, to);
};
orchestratorStore.onErrorToast = (message) => {
  store.showErrorToast(message, { autoFix: false });
};
