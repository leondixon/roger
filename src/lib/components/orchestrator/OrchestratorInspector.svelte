<script lang="ts">
  import { tick, untrack } from 'svelte';
  import {
    Activity,
    AlertCircle,
    Check,
    ChevronDown,
    ChevronRight,
    Clock,
    ExternalLink,
    Eye,
    GitBranch,
    GitCompare,
    Layers,
    ListChecks,
    MessageSquare,
    PanelLeftClose,
    Paperclip,
    Play,
    RefreshCw,
    Repeat,
    Share2,
    Sparkles,
    Terminal,
    Upload,
    Wrench,
    X,
    Zap
  } from 'lucide-svelte';
  import { api, extractMergeBlocker, resolveAttachmentUrl } from '../../api';
  import { DEFAULT_GUIDE_DISPLAY_OPTIONS } from '../../changeGuide';
  import {
    isDesignArtifactKind,
    isEditableDocumentKind,
    isVersionedArtifactKind
  } from '../../designCanvas';
  import { formatMergeBlockedToast, formatMergeSuccessToast } from '../../mergeRecovery';
  import { parentOf } from '../../orchestratorSubthreads';
  import {
    canCancelMerge,
    describeTaskLoopBadge,
    isComputePausedTask
  } from '../../orchestratorThreadsHud';
  import {
    formatActivityModelLabel,
    formatRawLogToggleLabel,
    isLiveTaskStatus,
    isWaitingTaskStatus
  } from '../../orchestratorActivity';
  import {
    formatArtifactTimestamp,
    formatFullTimestamp,
    curateCardArtifacts
  } from '../../orchestratorArtifacts';
  import { pickPrimaryPlanArtifact } from '../../orchestratorPlanCard';
  import { activeEditCount } from '../../orchestratorPlanSideChats';
  import { inlineVideoSrc, isVideoArtifact } from '../../orchestratorVideo';
  import { resolveIndexForTaskDiff } from '../../repoChangeImpact';
  import { isShellScriptArtifact } from '../../orchestratorShellScript';
  import { needsSetup } from '../../engineSetup';
  import { stripStatusRefs } from '../../markdownInline';
  import { describeThreadStatus } from '../../threadStatus';
  import { isResumedAfterRestart } from '../../restartResume';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type {
    Attachment,
    ChangeGuideResponse,
    GitDiffResponse,
    OrchArtifact,
    OrchArtifactAnnotation,
    OrchArtifactRevision,
    OrchDecision,
    OrchLoopStopReason,
    OrchSideChatQuote,
    OrchTask,
    StatusRefTone
  } from '../../types';
  import ChangeGuideView from '../ChangeGuideView.svelte';
  import GitDiffView from '../GitDiffView.svelte';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import { isElectron, isMac, isWin } from '../shell/platform';
  import { assignedIssueKey, internalTicketId, isAutoFixTask } from '../../orchestratorAssignments';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import {
    Badge,
    Banner,
    Button,
    CopyButton,
    EmptyState,
    IconButton,
    Spinner,
    type BadgeTone
  } from '../ui';
  import ArtifactRevisionMenu from './ArtifactRevisionMenu.svelte';
  import DesignCanvas from './DesignCanvas.svelte';
  import EditableDocumentView from './EditableDocumentView.svelte';
  import {
    artifactDisplayIcon,
    artifactKindLabel,
    artifactKindTone,
    safeHttpUrl
  } from './helpers';
  import ArtifactActions from './ArtifactActions.svelte';
  import ArtifactSideChatPane from './ArtifactSideChatPane.svelte';
  import ArtifactVersionTabs from './ArtifactVersionTabs.svelte';
  import AutonomyToggle from './AutonomyToggle.svelte';
  import LinearRelationsStrip from './LinearRelationsStrip.svelte';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';
  import PlanSideChatPane from './PlanSideChatPane.svelte';
  import QueuedMessagesTray from './QueuedMessagesTray.svelte';
  import RepoDomainNetwork from './RepoDomainNetwork.svelte';
  import ShellScriptArtifactView, { type ShellRunState } from './ShellScriptArtifactView.svelte';
  import TaskRunTerminalView from './TaskRunTerminalView.svelte';
  import ImageArtifactView from './ImageArtifactView.svelte';
  import VideoArtifactView from './VideoArtifactView.svelte';
  import OrchestratorFileView from './OrchestratorFileView.svelte';
  import { provideFileThread } from './fileThread';

  const STATUS_BADGE_TONES: Record<StatusRefTone, BadgeTone> = {
    live: 'accent',
    warn: 'warning',
    done: 'success',
    fail: 'danger',
    muted: 'neutral'
  };

  interface Props {
    onClose?: () => void;
  }

  let { onClose }: Props = $props();

  const tasks = $derived(orchestratorStore.tasks);
  const target = $derived(orchestratorStore.modalTarget);

  const currentTask = $derived.by((): OrchTask | null => {
    // A file read from Roger's chat belongs to no thread, so none is borrowed for the header.
    if (target?.kind === 'file') {
      return target.taskId ? (orchestratorStore.taskById[target.taskId] ?? null) : null;
    }
    if (target?.kind === 'artifact') {
      const art = orchestratorStore.artifactById[target.artifactId];
      if (art && orchestratorStore.taskById[art.task_id]) {
        return orchestratorStore.taskById[art.task_id];
      }
    } else if (target) {
      const byTarget = orchestratorStore.taskById[target.taskId];
      if (byTarget) return byTarget;
    }
    if (orchestratorStore.selectedTaskId && orchestratorStore.taskById[orchestratorStore.selectedTaskId]) {
      return orchestratorStore.taskById[orchestratorStore.selectedTaskId];
    }
    return (
      orchestratorStore.needsAttentionTasks[0] ??
      orchestratorStore.runningTasks[0] ??
      tasks[0] ??
      null
    );
  });

  const taskArtifacts = $derived(
    currentTask ? (orchestratorStore.artifactsByTask[currentTask.id] ?? []) : []
  );
  const issueKey = $derived(assignedIssueKey(currentTask));
  const internalId = $derived(internalTicketId(currentTask, store.projectPrefixById));

  const activeArtifact = $derived.by((): OrchArtifact | null => {
    if (target?.kind === 'artifact') {
      return orchestratorStore.artifactById[target.artifactId] ?? null;
    }
    return null;
  });

  provideFileThread(() => currentTask?.id);

  type InspectorMode = 'artifact' | 'diff' | 'guide' | 'impact' | 'activity' | 'run' | 'file' | 'empty';

  const activeMode = $derived.by((): InspectorMode => {
    if (target?.kind === 'file') return 'file';
    if (!currentTask) return 'empty';
    if (target?.kind === 'diff') return 'diff';
    if (target?.kind === 'guide') return 'guide';
    if (target?.kind === 'impact') return 'impact';
    if (target?.kind === 'activity') return 'activity';
    if (target?.kind === 'run') return 'run';
    if (target?.kind === 'artifact' && activeArtifact) {
      if (activeArtifact.kind === 'diff') return 'diff';
      if (activeArtifact.kind === 'review_guide') return 'guide';
      return 'artifact';
    }
    return 'activity';
  });

  const effectiveArtifact = $derived(
    activeArtifact ?? (activeMode === 'artifact' ? (taskArtifacts[0] ?? null) : null)
  );

  const artifactGroups = $derived(
    currentTask ? (orchestratorStore.artifactGroupsByTask[currentTask.id] ?? []) : []
  );

  const activeGroup = $derived(
    artifactGroups.find((g) => g.versions.some((v) => v.id === effectiveArtifact?.id)) ?? null
  );

  const showAllRail = $derived(
    Boolean(currentTask && orchestratorStore.artifactsListOpen && taskArtifacts.length > 0)
  );

  let nowMs = $state(Date.now());
  $effect(() => {
    if (!showAllRail) return;
    nowMs = Date.now();
    const timer = setInterval(() => {
      nowMs = Date.now();
    }, 30_000);
    return () => clearInterval(timer);
  });

  function toggleAllArtifactsRail() {
    orchestratorStore.markInteraction();
    orchestratorStore.artifactsListOpen = !orchestratorStore.artifactsListOpen;
  }

  function handleRailKeydown(e: KeyboardEvent, idx: number) {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const nextIdx = e.key === 'ArrowDown' ? idx + 1 : idx - 1;
    const next = artifactGroups[nextIdx]?.latest;
    if (!next) return;
    e.preventDefault();
    openArtifactChip(next);
    const list = (e.currentTarget as HTMLElement | null)?.closest('.insp-all-list');
    const buttons = list?.querySelectorAll<HTMLButtonElement>('.insp-all-item');
    buttons?.[nextIdx]?.focus();
  }

  function selectTask(taskId: string) {
    orchestratorStore.markInteraction();
    orchestratorStore.selectedTaskId = taskId || null;
    if (taskId) {
      orchestratorStore.openTaskInspector(taskId, 'activity');
    } else {
      orchestratorStore.closeModal();
    }
  }

  function openArtifactChip(art: OrchArtifact) {
    orchestratorStore.markInteraction();
    if (art.kind === 'review_guide') orchestratorStore.reviewGuideRequest = art.task_id;
    orchestratorStore.openArtifact(art);
  }

  function openModeChip(mode: 'diff' | 'guide' | 'impact' | 'activity' | 'run') {
    if (!currentTask) return;
    orchestratorStore.markInteraction();
    if (mode === 'guide') orchestratorStore.reviewGuideRequest = currentTask.id;
    orchestratorStore.openTaskInspector(currentTask.id, mode);
  }

  type LoadedContent =
    | { kind: 'idle' }
    | { kind: 'loading' }
    | { kind: 'error'; message: string }
    | {
        kind: 'file';
        artifactId: string;
        content: string | null;
        path: string;
        diskPath?: string | null;
        truncated?: boolean;
        previewUrl?: string;
      }
    | { kind: 'diff'; diff: GitDiffResponse }
    | { kind: 'impact'; diff: GitDiffResponse }
    | { kind: 'guide'; taskId: string; data: ChangeGuideResponse };

  let loaded = $state<LoadedContent>({ kind: 'idle' });
  let showRawLog = $state(false);
  let showLoopCheckOutput = $state(false);
  let artifactRevisions = $state<OrchArtifactRevision[]>([]);
  let artifactAnnotations = $state<OrchArtifactAnnotation[]>([]);
  let compareVersion = $state<number | null>(null);
  let restoringRevision = $state(false);
  let metaLoadSeq = 0;
  let diffFocusPath = $state<string | null>(null);
  let diffPathFilter = $state<string[] | null>(null);
  let diffFilterLabel = $state<string | null>(null);
  let guideReviewed = $state<Set<string>>(new Set());
  let steerDraft = $state('');
  let steering = $state(false);
  let resumingTask = $state(false);
  let stoppingTaskId = $state<string | null>(null);
  let cancellingQueuedMerge = $state(false);
  let retryingPush = $state(false);
  let shippingNow = $state(false);
  let followupInputRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();
  let shellViewRef = $state<ReturnType<typeof ShellScriptArtifactView> | undefined>();
  let designCanvasRef = $state<ReturnType<typeof DesignCanvas> | undefined>();
  let editableDocRef = $state<ReturnType<typeof EditableDocumentView> | undefined>();
  let planSideChatRef = $state<ReturnType<typeof PlanSideChatPane> | undefined>();
  let artifactSideChatRef = $state<ReturnType<typeof ArtifactSideChatPane> | undefined>();
  let viewingBaseArtifact = $state(false);
  let shellRunState = $state<ShellRunState>({
    sessionId: null,
    starting: false,
    running: false,
    exitCode: null
  });
  let restartingRun = $state(false);
  let stoppingRun = $state(false);
  let loadSeq = 0;

  $effect(() => {
    void currentTask?.id;
    showRawLog = false;
    showLoopCheckOutput = false;
    diffFocusPath = null;
    diffPathFilter = null;
    diffFilterLabel = null;
  });

  $effect(() => {
    const t = target;
    if (t?.kind === 'diff') {
      if (untrack(() => orchestratorStore.diffFilter?.taskId === t.taskId)) return;
      diffPathFilter = t.pathFilter?.length ? [...t.pathFilter] : null;
      diffFilterLabel = t.filterLabel ?? null;
      diffFocusPath = null;
    } else if (t && t.kind !== 'impact') {
      diffPathFilter = null;
      diffFilterLabel = null;
    }
  });

  // Consume pending one-shot diff filters requested from the main Orchestrator Graph canvas.
  $effect(() => {
    const pending = orchestratorStore.diffFilter;
    const taskId = currentTask?.id ?? null;
    if (!pending || !taskId || activeMode !== 'diff' || pending.taskId !== taskId) return;
    untrack(() => {
      diffPathFilter = pending.paths && pending.paths.length > 0 ? [...pending.paths] : null;
      diffFilterLabel = pending.label ?? null;
      diffFocusPath = pending.focusPath ?? null;
      orchestratorStore.diffFilter = null;
    });
  });

  const impactIndex = $derived(
    loaded.kind === 'impact'
      ? resolveIndexForTaskDiff(currentTask, loaded.diff, orchestratorStore.repoIndexes)
      : null
  );

  const pendingPlanDecision = $derived.by((): OrchDecision | null => {
    const art = effectiveArtifact;
    const task = currentTask;
    if (!art || !task || activeMode !== 'artifact') return null;
    if (art.kind !== 'spec' && art.kind !== 'doc') return null;
    const taskArts = orchestratorStore.artifactsByTask[task.id] ?? [];
    for (const d of orchestratorStore.pendingDecisions) {
      if (d.task_id !== task.id || d.kind !== 'plan') continue;
      const curated = curateCardArtifacts({
        taskArtifacts: taskArts,
        decisionArtifacts: taskArts.filter((a) => a.decision_id === d.id),
        decisionId: d.id
      });
      const primary = pickPrimaryPlanArtifact(curated.visible);
      if (primary && primary.id === art.id) return d;
    }
    return null;
  });

  const planSideChats = $derived(
    pendingPlanDecision ? orchestratorStore.sideChatsForDecision(pendingPlanDecision.id) : []
  );
  const activePlanSideChatId = $derived(
    pendingPlanDecision
      ? (orchestratorStore.activeSideChatByDecision[pendingPlanDecision.id] ?? null)
      : null
  );
  const activePlanSideChat = $derived(
    planSideChats.find((chat) => chat.id === activePlanSideChatId) ?? null
  );

  const artifactSideChats = $derived(
    activeMode === 'artifact' && effectiveArtifact && !pendingPlanDecision
      ? orchestratorStore.sideChatsForArtifact(effectiveArtifact.id)
      : []
  );
  const activeArtifactSideChatId = $derived(
    effectiveArtifact
      ? (orchestratorStore.activeSideChatByArtifact[effectiveArtifact.id] ?? null)
      : null
  );
  const activeArtifactSideChat = $derived(
    artifactSideChats.find((chat) => chat.id === activeArtifactSideChatId) ?? null
  );

  const sideChatOpen = $derived(
    activeMode === 'artifact' &&
      Boolean(effectiveArtifact) &&
      (pendingPlanDecision
        ? Boolean(orchestratorStore.sideChatOpenByDecision[pendingPlanDecision.id]) &&
          Boolean(activePlanSideChat)
        : Boolean(
            effectiveArtifact && orchestratorStore.sideChatOpenByArtifact[effectiveArtifact.id]
          ) && Boolean(activeArtifactSideChat))
  );

  const sideChatCount = $derived(
    pendingPlanDecision ? planSideChats.length : artifactSideChats.length
  );

  const sideChatEditCount = $derived(
    pendingPlanDecision
      ? activeEditCount(activePlanSideChat)
      : activeArtifactSideChat
        ? activeArtifactSideChat.edits.filter((e) => !e.undone).length
        : 0
  );

  const isArtifactEditable = $derived(
    Boolean(
      effectiveArtifact &&
        (isDesignArtifactKind(effectiveArtifact.kind) ||
          isEditableDocumentKind(effectiveArtifact.kind))
    )
  );

  const activeDraftContent = $derived.by((): string | null => {
    if (!sideChatOpen || viewingBaseArtifact) return null;
    if (pendingPlanDecision) {
      if (activePlanSideChat?.status !== 'open') return null;
      return activePlanSideChat.draft_spec_markdown ?? null;
    }
    if (activeArtifactSideChat?.status !== 'open') return null;
    return activeArtifactSideChat.draft_content ?? null;
  });

  const showBranchBanner = $derived(
    activeMode === 'artifact' &&
      sideChatOpen &&
      (pendingPlanDecision
        ? activePlanSideChat?.status === 'open' &&
          (sideChatEditCount > 0 || activePlanSideChat.draft_spec_markdown !== null)
        : activeArtifactSideChat?.status === 'open' &&
          (sideChatEditCount > 0 || activeArtifactSideChat.draft_content !== null)) &&
      isArtifactEditable
  );

  $effect(() => {
    if (activeMode !== 'artifact' || !effectiveArtifact || pendingPlanDecision) return;
    const artId = effectiveArtifact.id;
    untrack(() => {
      void orchestratorStore.loadArtifactSideChats(artId);
    });
  });

  $effect(() => {
    void effectiveArtifact?.id;
    void activeArtifactSideChat?.id;
    void activePlanSideChat?.id;
    viewingBaseArtifact = false;
  });

  function closeSideChat() {
    if (pendingPlanDecision) {
      orchestratorStore.closePlanSideChat(pendingPlanDecision.id);
      return;
    }
    if (effectiveArtifact) {
      orchestratorStore.closeArtifactSideChat(effectiveArtifact.id);
    }
  }

  async function createGeneralArtifactSideChat() {
    const art = effectiveArtifact;
    if (!art) return;
    try {
      await orchestratorStore.createArtifactSideChat(art.id, { anchor_kind: 'general' });
      viewingBaseArtifact = false;
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to create side chat');
    }
  }

  async function toggleSideChat() {
    const art = effectiveArtifact;
    if (!art) return;
    if (sideChatOpen) {
      closeSideChat();
      return;
    }
    viewingBaseArtifact = false;
    if (pendingPlanDecision) {
      const decisionId = pendingPlanDecision.id;
      const tabs = orchestratorStore.sideChatsForDecision(decisionId);
      const activeId = orchestratorStore.activeSideChatByDecision[decisionId];
      const targetTab = tabs.find((c) => c.id === activeId) ?? tabs[0] ?? null;
      if (targetTab) {
        orchestratorStore.selectPlanSideChat(decisionId, targetTab.id);
      } else {
        try {
          await orchestratorStore.createPlanSideChat(decisionId, {
            highlight_text: art.title,
            section_heading: null
          });
        } catch (err: unknown) {
          store.showErrorToast(err instanceof Error ? err.message : 'Failed to open side chat');
        }
      }
      return;
    }
    const tabs = orchestratorStore.sideChatsForArtifact(art.id);
    const activeId = orchestratorStore.activeSideChatByArtifact[art.id];
    const targetTab = tabs.find((c) => c.id === activeId) ?? tabs[0] ?? null;
    if (targetTab) {
      orchestratorStore.selectArtifactSideChat(art.id, targetTab.id);
      orchestratorStore.openArtifactSideChatPane(art.id);
    } else {
      await createGeneralArtifactSideChat();
    }
  }

  function normalizeQuote(
    quote: Omit<OrchSideChatQuote, 'id'> | OrchSideChatQuote
  ): OrchSideChatQuote {
    if ('id' in quote && quote.id) return quote;
    return {
      ...quote,
      id: `q_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`
    };
  }

  export function canSideChat(): boolean {
    return activeMode === 'artifact' && Boolean(effectiveArtifact);
  }

  export async function quoteInSideChat(
    quote: Omit<OrchSideChatQuote, 'id'> | OrchSideChatQuote
  ): Promise<void> {
    const art = effectiveArtifact;
    if (!art || activeMode !== 'artifact') return;
    const fullQuote = normalizeQuote(quote);
    viewingBaseArtifact = false;

    if (pendingPlanDecision) {
      const decisionId = pendingPlanDecision.id;
      const tabs = orchestratorStore.sideChatsForDecision(decisionId);
      const activeId = orchestratorStore.activeSideChatByDecision[decisionId];
      const current = tabs.find((c) => c.id === activeId) ?? null;
      if (sideChatOpen && current && current.status === 'open') {
        planSideChatRef?.addQuote(fullQuote);
        return;
      }
      const existingOpen = tabs.find((c) => c.status === 'open') ?? null;
      if (existingOpen) {
        orchestratorStore.selectPlanSideChat(decisionId, existingOpen.id);
        await tick();
        planSideChatRef?.addQuote(fullQuote);
        return;
      }
      try {
        await orchestratorStore.createPlanSideChat(decisionId, {
          highlight_text: fullQuote.text || fullQuote.label || art.title,
          section_heading: fullQuote.section_heading ?? null
        });
      } catch (err: unknown) {
        store.showErrorToast(err instanceof Error ? err.message : 'Failed to open side chat');
      }
      return;
    }

    const tabs = orchestratorStore.sideChatsForArtifact(art.id);
    const activeId = orchestratorStore.activeSideChatByArtifact[art.id];
    const current = tabs.find((c) => c.id === activeId) ?? null;
    if (sideChatOpen && current && current.status === 'open') {
      artifactSideChatRef?.addQuote(fullQuote);
      return;
    }
    const existingOpen = tabs.find((c) => c.status === 'open') ?? null;
    if (existingOpen) {
      orchestratorStore.selectArtifactSideChat(art.id, existingOpen.id);
      orchestratorStore.openArtifactSideChatPane(art.id);
      await tick();
      artifactSideChatRef?.addQuote(fullQuote);
      return;
    }
    try {
      await orchestratorStore.createArtifactSideChat(art.id, {
        anchor_kind: fullQuote.kind,
        anchor: fullQuote
      });
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to open side chat');
    }
  }

  function handleJumpToAnchor(anchor: OrchSideChatQuote) {
    if (anchor.kind === 'element' && anchor.selector && designCanvasRef) {
      designCanvasRef.focusSelector(anchor.selector, anchor.variant_id);
      return;
    }
    if (anchor.kind === 'text' && editableDocRef) {
      editableDocRef.scrollToQuote(anchor.text ?? '', anchor.section_heading ?? null);
    }
  }

  function handleAnnotationsOpenChange(open: boolean) {
    if (open && sideChatOpen) {
      closeSideChat();
    }
  }

  export function insertQuote(quotedText: string, sourceLabel?: string | null) {
    followupInputRef?.insertQuote(quotedText, sourceLabel ?? currentTask?.title ?? null);
  }

  export function focusInput() {
    followupInputRef?.focus();
  }

  async function cancelCurrentQueuedMerge() {
    const task = currentTask;
    if (!task || cancellingQueuedMerge) return;
    cancellingQueuedMerge = true;
    try {
      await orchestratorStore.cancelQueuedMerge(task.id);
      store.showToast(`Cancelled automatic merge for “${task.title}”`);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to cancel queued merge');
    } finally {
      cancellingQueuedMerge = false;
    }
  }

  async function retryPushCurrentTask() {
    const task = currentTask;
    if (!task || retryingPush) return;
    retryingPush = true;
    try {
      const baseBranch = task.base_branch?.trim() || 'main';
      const res = await orchestratorStore.mergeTask(task.id, { strategy: 'retry_push' });
      const notice = formatMergeSuccessToast(task.title, res, baseBranch);
      store.showMergeSuccessToast(task.id, notice);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to push to origin', {
        autoFix: false
      });
    } finally {
      retryingPush = false;
    }
  }

  async function shipCurrentTaskNow() {
    const task = currentTask;
    if (!task || shippingNow) return;
    shippingNow = true;
    try {
      const baseBranch = task.base_branch?.trim() || 'main';
      const res = await orchestratorStore.mergeTask(task.id, { ship_now: true });
      const notice = formatMergeSuccessToast(task.title, res, baseBranch);
      if (!res.queued && !res.merging && !res.rebased_in_thread) {
        store.showMergeSuccessToast(task.id, notice);
      } else {
        store.showToast(notice.message, { variant: notice.variant, autoFix: false });
      }
    } catch (err: unknown) {
      const blocker = extractMergeBlocker(err);
      if (blocker) orchestratorStore.setMergeBlocker(task.id, blocker);
      store.showMergeBlockedToast(
        task.id,
        formatMergeBlockedToast(
          task.title,
          err instanceof Error ? err.message : '',
          blocker,
          task.base_branch?.trim() || 'main'
        )
      );
    } finally {
      shippingNow = false;
    }
  }

  async function resumeCurrentTask() {
    const task = currentTask;
    if (!task || resumingTask) return;
    resumingTask = true;
    try {
      await orchestratorStore.resumeTask(task.id);
      store.showToast(`Resumed “${task.title}”`, { variant: 'success' });
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to resume thread');
    } finally {
      resumingTask = false;
    }
  }

  async function stopCurrentTask() {
    const task = currentTask;
    if (!task || stoppingTaskId === task.id) return;
    stoppingTaskId = task.id;
    try {
      await orchestratorStore.stopTask(task.id);
      store.showToast(`Stopped “${task.title}”`);
      followupInputRef?.focus();
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to stop thread');
    } finally {
      stoppingTaskId = null;
    }
  }

  async function sendThreadFollowup() {
    const task = currentTask;
    if (!task || steering) return;
    const payload = followupInputRef?.getPayload();
    if (payload?.uploading) return;
    const content = payload ? payload.text : steerDraft.trim();
    const attachments = payload?.attachments ?? [];
    if (!content && attachments.length === 0) return;
    const prevQueuedIds = new Set((task.queued_messages ?? []).map((m) => m.id));
    steering = true;
    try {
      const updated = await orchestratorStore.sendTaskFollowup(task.id, content, attachments);
      steerDraft = '';
      followupInputRef?.clearExtras();
      const wasQueued = (updated.queued_messages ?? []).some((m) => !prevQueuedIds.has(m.id));
      store.showToast(
        wasQueued ? `Queued follow-up for “${task.title}”` : `Sent follow-up to “${task.title}”`,
        { variant: 'success' }
      );
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to send follow-up', {
        autoFix: false
      });
    } finally {
      steering = false;
    }
  }

  async function handleEditQueuedMessage(
    messageId: string,
    content: string,
    attachments: Attachment[]
  ) {
    const task = currentTask;
    if (!task) return;
    try {
      await orchestratorStore.updateQueuedMessage(task.id, messageId, content, attachments);
      store.showToast('Updated queued message', { variant: 'success' });
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to update queued message', {
        autoFix: false
      });
      throw err;
    }
  }

  async function handleDeleteQueuedMessage(messageId: string) {
    const task = currentTask;
    if (!task) return;
    try {
      await orchestratorStore.deleteQueuedMessage(task.id, messageId);
      store.showToast('Cancelled queued message');
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to cancel queued message', {
        autoFix: false
      });
    }
  }

  async function handleSendQueuedNow() {
    const task = currentTask;
    if (!task) return;
    const count = task.queued_messages?.length ?? 0;
    try {
      await orchestratorStore.drainQueuedMessages(task.id);
      store.showToast(
        count > 1
          ? `Sent ${count} queued follow-ups to “${task.title}”`
          : `Sent queued follow-up to “${task.title}”`,
        { variant: 'success' }
      );
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to send queued messages', {
        autoFix: false
      });
    }
  }

  function applySavedArtifact(updated: OrchArtifact) {
    if (updated.id !== effectiveArtifact?.id) return;
    loaded = {
      kind: 'file',
      artifactId: updated.id,
      content: updated.content ?? '',
      path: updated.path ?? updated.title,
      diskPath: updated.path ?? null
    };
  }

  async function fetchActive() {
    const seq = ++loadSeq;
    const task = currentTask;
    if (!task || activeMode === 'file') {
      loaded = { kind: 'idle' };
      return;
    }

    if (activeMode === 'run') {
      loaded = { kind: 'idle' };
      void orchestratorStore.loadTaskTestRun(task.id);
      return;
    }

    if (activeMode === 'activity') {
      loaded = { kind: 'idle' };
      void orchestratorStore.loadTaskActivitySummary(task.id);
      void orchestratorStore.loadTaskDetail(task.id);
      return;
    }

    if (activeMode === 'diff' || activeMode === 'impact') {
      if (
        activeMode === 'impact' &&
        !orchestratorStore.repoIndexesLoaded &&
        !orchestratorStore.repoIndexesLoading
      ) {
        void orchestratorStore.loadRepoIndexes();
      }
      loaded = { kind: 'loading' };
      try {
        const diff = await api.getOrchestratorTaskDiff(task.id);
        if (seq === loadSeq) {
          loaded = activeMode === 'impact' ? { kind: 'impact', diff } : { kind: 'diff', diff };
        }
      } catch (e: unknown) {
        if (seq === loadSeq) {
          loaded = {
            kind: 'error',
            message:
              e instanceof Error
                ? e.message
                : activeMode === 'impact'
                  ? 'Failed to load change impact'
                  : 'Failed to load diff'
          };
        }
      }
      return;
    }

    if (activeMode === 'guide') {
      loaded = { kind: 'loading' };
      try {
        const data = await api.getOrchestratorTaskGuide(task.id);
        if (seq === loadSeq) {
          guideReviewed = new Set(data.reviewed_files ?? []);
          guideRefreshError = null;
          loaded = { kind: 'guide', taskId: task.id, data };
        }
      } catch (e: unknown) {
        if (seq === loadSeq) {
          loaded = {
            kind: 'error',
            message: e instanceof Error ? e.message : 'Failed to load review guide'
          };
        }
      }
      return;
    }

    const art = effectiveArtifact;
    if (!art || art.kind === 'url' || art.kind === 'image' || isVideoArtifact(art)) {
      loaded = { kind: 'idle' };
      return;
    }
    if (art.content !== null) {
      loaded = {
        kind: 'file',
        artifactId: art.id,
        content: art.content,
        path: art.path ?? art.title,
        diskPath: art.path ?? null
      };
      return;
    }
    if (!art.path) {
      loaded = { kind: 'error', message: 'This artifact has no inline content or file path.' };
      return;
    }
    loaded = { kind: 'loading' };
    try {
      const file = await api.getOrchestratorArtifactContent(art.id);
      if (seq === loadSeq) {
        loaded = {
          kind: 'file',
          artifactId: art.id,
          content: file.content,
          path: file.display_path,
          diskPath: file.disk_path ?? null,
          truncated: file.truncated
        };
      }
    } catch (e: unknown) {
      if (seq === loadSeq) {
        loaded = {
          kind: 'error',
          message: e instanceof Error ? e.message : 'Failed to load artifact file'
        };
      }
    }
  }

  const loadKey = $derived(
    [
      currentTask?.id ?? '',
      activeMode,
      effectiveArtifact?.id ?? '',
      effectiveArtifact?.version ?? 1,
      effectiveArtifact?.content?.length ?? -1,
      effectiveArtifact?.path ?? ''
    ].join('|')
  );

  $effect(() => {
    void loadKey;
    untrack(() => void fetchActive());
  });

  // Load revision history & annotations for versioned/editable artifacts.
  const metaLoadKey = $derived(
    activeMode === 'artifact' && effectiveArtifact && isVersionedArtifactKind(effectiveArtifact.kind)
      ? `${effectiveArtifact.id}|${effectiveArtifact.version ?? 1}`
      : ''
  );

  let lastMetaArtifactId = '';
  $effect(() => {
    const key = metaLoadKey;
    if (!key) {
      artifactRevisions = [];
      artifactAnnotations = [];
      compareVersion = null;
      lastMetaArtifactId = '';
      return;
    }
    const artId = key.split('|')[0];
    if (artId !== lastMetaArtifactId) {
      lastMetaArtifactId = artId;
      untrack(() => {
        compareVersion = null;
      });
    }
    const seq = ++metaLoadSeq;
    untrack(() => {
      void Promise.all([
        api.listOrchestratorArtifactRevisions(artId).catch(() => []),
        api.listOrchestratorArtifactAnnotations(artId).catch(() => [])
      ]).then(([revs, anns]) => {
        if (seq !== metaLoadSeq) return;
        artifactRevisions = revs;
        artifactAnnotations = anns;
      });
    });
  });

  async function handleRestoreRevision(version: number) {
    const art = effectiveArtifact;
    if (!art || restoringRevision) return;
    restoringRevision = true;
    try {
      const updated = await orchestratorStore.restoreArtifactRevision(art.id, version);
      compareVersion = null;
      const revs = await api.listOrchestratorArtifactRevisions(art.id).catch(() => artifactRevisions);
      artifactRevisions = revs;
      store.showToast(`Restored v${version} as v${updated.version ?? 1}`, { variant: 'success' });
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to restore revision');
    } finally {
      restoringRevision = false;
    }
  }

  function resolveImageSrc(art: OrchArtifact): string | null {
    if (art.content) {
      const trimmed = art.content.trim();
      if (
        trimmed.startsWith('data:') ||
        trimmed.startsWith('http://') ||
        trimmed.startsWith('https://')
      ) {
        return trimmed;
      }
    }
    if (art.path) {
      return api.orchestratorArtifactMediaUrl(art.id);
    }
    return null;
  }

  let guideRefreshError = $state<string | null>(null);

  // AI ranking runs in the background on the server, so poll until it settles.
  const rankingTaskId = $derived(
    activeMode === 'guide' && loaded.kind === 'guide' && loaded.data.review.state === 'pending'
      ? (currentTask?.id ?? null)
      : null
  );

  $effect(() => {
    const taskId = rankingTaskId;
    if (!taskId) return;
    const timer = setInterval(() => void refreshGuide(taskId), 4000);
    return () => clearInterval(timer);
  });

  async function refreshGuide(taskId: string) {
    const seq = loadSeq;
    try {
      const data = await api.getOrchestratorTaskGuide(taskId);
      if (seq !== loadSeq) return;
      guideRefreshError = null;
      loaded = { kind: 'guide', taskId, data };
      if (data.review.state !== 'pending') orchestratorStore.reviewGuideRevision++;
    } catch (e) {
      if (seq === loadSeq) {
        guideRefreshError = e instanceof Error ? e.message : 'Failed to refresh review guide';
      }
    }
  }

  let generatingGuideTaskId = $state<string | null>(null);

  async function generateGuide(taskId: string) {
    if (generatingGuideTaskId === taskId) return;
    generatingGuideTaskId = taskId;
    const seq = loadSeq;
    try {
      const data = await api.generateOrchestratorTaskGuide(taskId);
      orchestratorStore.reviewGuideRevision++;
      if (seq !== loadSeq) return;
      guideRefreshError = null;
      loaded = { kind: 'guide', taskId, data };
    } catch (e) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to generate review guide');
    } finally {
      if (generatingGuideTaskId === taskId) generatingGuideTaskId = null;
    }
  }

  $effect(() => {
    const request = orchestratorStore.reviewGuideRequest;
    if (activeMode !== 'guide' || loaded.kind !== 'guide') return;
    const { taskId, data } = loaded;
    if (request !== taskId || taskId !== currentTask?.id) return;
    untrack(() => {
      orchestratorStore.reviewGuideRequest = null;
      if (data.review.state === 'not_generated' && data.changed_files.length > 0) {
        void generateGuide(taskId);
      }
    });
  });

  const currentDetail = $derived(
    currentTask ? (orchestratorStore.taskDetails[currentTask.id] ?? null) : null
  );
  const currentDetailLoading = $derived(
    currentTask ? Boolean(orchestratorStore.taskDetailLoading[currentTask.id]) : false
  );
  const currentDetailError = $derived(
    currentTask ? (orchestratorStore.taskDetailErrors[currentTask.id] ?? null) : null
  );
  const currentSummary = $derived(
    currentTask ? (orchestratorStore.activitySummaries[currentTask.id] ?? null) : null
  );
  const currentSummaryLoading = $derived(
    currentTask ? Boolean(orchestratorStore.activitySummaryLoading[currentTask.id]) : false
  );
  const currentSummaryError = $derived(
    currentTask ? (orchestratorStore.activitySummaryErrors[currentTask.id] ?? null) : null
  );
  const currentLive = $derived(
    currentTask ? (orchestratorStore.liveActivity[currentTask.id] ?? null) : null
  );

  const rawToolCallCount = $derived.by(() => {
    const persisted =
      currentDetail?.messages.reduce((sum, msg) => sum + (msg.tool_calls?.length ?? 0), 0) ?? 0;
    const liveCount = currentLive?.toolCalls.length ?? 0;
    const computed = persisted + liveCount;
    return computed > 0 ? computed : (currentSummary?.tool_call_count ?? 0);
  });

  const rawMessageCount = $derived(
    currentDetail?.messages.length ?? currentSummary?.message_count ?? 0
  );

  const hasRawLog = $derived(
    rawToolCallCount > 0 ||
      rawMessageCount > 0 ||
      Boolean(currentLive && (currentLive.activity || currentLive.toolCalls.length > 0 || currentLive.preview))
  );

  const rawToggleLabel = $derived(
    formatRawLogToggleLabel(showRawLog, rawToolCallCount, rawMessageCount)
  );

  const activeFocusText = $derived.by(() => {
    if (!currentTask) return null;
    if (isLiveTaskStatus(currentTask.status)) {
      return currentSummary?.current_focus || currentLive?.activity || currentTask.current_activity || null;
    }
    if (isWaitingTaskStatus(currentTask.status)) {
      return currentSummary?.current_focus || 'Waiting for your input';
    }
    return null;
  });

  function refreshActivity() {
    if (!currentTask) return;
    void orchestratorStore.loadTaskActivitySummary(currentTask.id, { refresh: true });
    void orchestratorStore.loadTaskDetail(currentTask.id);
  }

  const activeRun = $derived(
    currentTask ? (orchestratorStore.taskTestRuns[currentTask.id] ?? null) : null
  );

  async function restartActiveRun() {
    if (!currentTask || !activeRun || restartingRun) return;
    restartingRun = true;
    try {
      const res = await orchestratorStore.startTaskTestRun(currentTask.id, {
        target_id: activeRun.target_id,
        command: activeRun.command,
        label: activeRun.label,
        cwd_rel: activeRun.cwd_rel,
        url: activeRun.detected_url,
        source: activeRun.source
      });
      if (res.saved_project) {
        const saved = res.saved_project;
        const exists = store.projects.some((p) => p.id === saved.id);
        store.projects = exists
          ? store.projects.map((p) => (p.id === saved.id ? saved : p))
          : [...store.projects, saved].sort((a, b) => a.name.localeCompare(b.name));
      }
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to restart test run');
    } finally {
      restartingRun = false;
    }
  }

  async function stopActiveRun() {
    if (!currentTask || !activeRun || stoppingRun) return;
    stoppingRun = true;
    try {
      await orchestratorStore.stopTaskTestRun(currentTask.id, activeRun.id);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to stop test run');
    } finally {
      stoppingRun = false;
    }
  }

  const parentTask = $derived(parentOf(currentTask, orchestratorStore.taskById));
  const topbarTitle = $derived(
    activeMode === 'run'
      ? `Run to test · ${activeRun?.label ?? currentTask?.title ?? 'Thread'}`
      : (currentTask?.title ??
          effectiveArtifact?.title ??
          (target?.kind === 'file' ? (target.path.split(/[\\/]/).pop() ?? target.path) : 'Inspect'))
  );
  const activeImageSrc = $derived(
    activeMode === 'artifact' && effectiveArtifact?.kind === 'image'
      ? resolveImageSrc(effectiveArtifact)
      : null
  );
  const activeVideoSrc = $derived(
    activeMode === 'artifact' && effectiveArtifact && isVideoArtifact(effectiveArtifact)
      ? (inlineVideoSrc(effectiveArtifact) ??
          api.orchestratorArtifactMediaUrl(effectiveArtifact.id))
      : null
  );
  const isDesignCanvas = $derived(
    activeMode === 'artifact' &&
      Boolean(effectiveArtifact && isDesignArtifactKind(effectiveArtifact.kind))
  );
  const isEditableDoc = $derived(
    activeMode === 'artifact' &&
      Boolean(effectiveArtifact && isEditableDocumentKind(effectiveArtifact.kind))
  );
  const isImageCanvas = $derived(Boolean(activeImageSrc));
  const isImpactCanvas = $derived(activeMode === 'impact');
  const isRunCanvas = $derived(activeMode === 'run');
  const isShellScript = $derived(
    activeMode === 'artifact' &&
      loaded.kind === 'file' &&
      loaded.content !== null &&
      isShellScriptArtifact(effectiveArtifact, loaded.content)
  );
  const isBleedBody = $derived(
    Boolean(activeVideoSrc) || isDesignCanvas || isEditableDoc || isImageCanvas || isImpactCanvas || isRunCanvas || isShellScript
  );
  const actionArtifact = $derived(
    activeMode === 'artifact' || activeMode === 'diff' || activeMode === 'guide'
      ? effectiveArtifact
      : null
  );

  const showAutonomyToggle = $derived(
    Boolean(
      currentTask &&
        currentTask.status !== 'cancelled' &&
        currentTask.status !== 'completed' &&
        !currentTask.merged_at
    )
  );

  async function handleToggleAutonomy(next: boolean) {
    const task = currentTask;
    if (!task) return;
    try {
      await orchestratorStore.setTaskAutonomy(task.id, next ? 'full' : 'off');
    } catch (err: unknown) {
      store.showErrorToast(
        err instanceof Error ? err.message : 'Failed to update autonomous mode',
        { autoFix: false }
      );
    }
  }

  const currentLoopBadge = $derived(currentTask ? describeTaskLoopBadge(currentTask) : null);
  const currentLoopBusy = $derived(
    currentTask ? orchestratorStore.isLoopBusy(currentTask.id) : false
  );

  function formatLoopStopReason(reason: OrchLoopStopReason | null | undefined): string {
    switch (reason) {
      case 'passed':
        return 'Loop passed';
      case 'max_iterations':
        return 'Loop stopped · Max iterations reached';
      case 'repeated_failure':
        return 'Loop stopped · Repeated identical failure';
      case 'check_timeout':
        return 'Loop stopped · Check timed out';
      case 'user_stopped':
        return 'Loop stopped by user';
      case 'cancelled':
        return 'Loop cancelled';
      case 'turn_error':
        return 'Loop stopped · Turn error';
      default:
        return 'Loop stopped';
    }
  }

  function formatLoopDuration(durationMs: number): string {
    if (!Number.isFinite(durationMs) || durationMs < 0) return '0s';
    if (durationMs < 1000) return `${Math.round(durationMs)}ms`;
    return `${(durationMs / 1000).toFixed(1)}s`;
  }

  async function handleStopLoop(graceful: boolean) {
    const task = currentTask;
    if (!task) return;
    try {
      await orchestratorStore.stopTaskLoop(task.id, graceful);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to stop loop', {
        autoFix: false
      });
    }
  }

  const hasTopRightActions = $derived(
    Boolean(actionArtifact) ||
      Boolean(currentLoopBadge) ||
      showAutonomyToggle ||
      activeMode === 'diff' ||
      activeMode === 'impact' ||
      activeMode === 'guide' ||
      activeMode === 'activity' ||
      activeMode === 'run' ||
      isShellScript
  );

  // Reset tracked shell run state when leaving a shell script artifact.
  $effect(() => {
    if (!isShellScript) {
      shellRunState = { sessionId: null, starting: false, running: false, exitCode: null };
    }
  });
</script>

<div class="insp-root">
  <header
    class="insp-topbar"
    class:mac-inset={isElectron && isMac}
    class:is-win={isElectron && isWin}
  >
    <div class="insp-top-left">
      {#if tasks.length > 1 && currentTask}
        <label class="insp-thread-picker" title={currentTask.title}>
          <span class="sr-only">Switch thread</span>
          <select
            class="insp-thread-select"
            value={currentTask.id}
            onchange={(e) => selectTask(e.currentTarget.value)}
          >
            {#each tasks as task (task.id)}
              <option value={task.id}>
                {parentOf(task, orchestratorStore.taskById) ? `↳ ${task.title}` : task.title}
              </option>
            {/each}
          </select>
          <ChevronDown size={12} class="insp-thread-chevron" aria-hidden="true" />
        </label>
      {:else}
        <span class="insp-title" title={topbarTitle}>{topbarTitle}</span>
      {/if}
      {#if isAutoFixTask(currentTask)}<Badge size="xs" tone="accent">Auto-fix</Badge>{/if}
      {#if issueKey}
        <span class="insp-issue-key" title={`This thread is assigned ${issueKey}`}><IssueLinkedText text={issueKey} /></span>
      {:else if internalId}
        <span class="insp-internal-ticket-key" title="Internal ticket">{internalId}</span>
      {/if}
    </div>

    {#if currentTask}
      <span class="insp-top-sep" aria-hidden="true"></span>
      {#if taskArtifacts.length > 0}
        <button
          type="button"
          class="insp-chip insp-all-toggle"
          class:active={showAllRail}
          aria-pressed={showAllRail}
          title={showAllRail ? 'Hide all artifacts list' : 'Browse all artifacts produced by this thread'}
          onclick={toggleAllArtifactsRail}
        >
          <Layers size={11} aria-hidden="true" />
          <span>All artifacts ({artifactGroups.length})</span>
        </button>
      {/if}
      <div class="insp-tabs" role="tablist" aria-label="Thread views and artifacts">
        <button
          type="button"
          role="tab"
          aria-selected={activeMode === 'activity'}
          class="insp-chip"
          class:active={activeMode === 'activity'}
          onclick={() => openModeChip('activity')}
        >
          <Activity size={11} aria-hidden="true" />
          <span>Activity</span>
        </button>
        {#if !showAllRail}
          {#each artifactGroups as group (group.key)}
            {@const art = group.latest}
            {@const Icon = artifactDisplayIcon(art)}
            {@const isSelected = activeGroup?.key === group.key}
            <button
              type="button"
              role="tab"
              aria-selected={isSelected}
              class="insp-chip"
              class:active={isSelected}
              title={`${artifactKindLabel(art.kind)}: ${art.path ?? art.title}`}
              onclick={() => openArtifactChip(art)}
            >
              <Icon size={11} aria-hidden="true" />
              <span>{art.title}</span>
            </button>
          {/each}
        {/if}
        <button
          type="button"
          role="tab"
          aria-selected={activeMode === 'diff' && !activeArtifact}
          class="insp-chip"
          class:active={activeMode === 'diff' && !activeArtifact}
          onclick={() => openModeChip('diff')}
        >
          <GitCompare size={11} aria-hidden="true" />
          <span>Diff</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeMode === 'impact' && !activeArtifact}
          class="insp-chip"
          class:active={activeMode === 'impact' && !activeArtifact}
          onclick={() => openModeChip('impact')}
        >
          <Share2 size={11} aria-hidden="true" />
          <span>Impact</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeMode === 'guide' && !activeArtifact}
          class="insp-chip"
          class:active={activeMode === 'guide' && !activeArtifact}
          onclick={() => openModeChip('guide')}
        >
          <ListChecks size={11} aria-hidden="true" />
          <span>Review guide</span>
        </button>
        {#if activeRun || activeMode === 'run'}
          <button
            type="button"
            role="tab"
            aria-selected={activeMode === 'run'}
            class="insp-chip"
            class:active={activeMode === 'run'}
            onclick={() => openModeChip('run')}
          >
            <Terminal size={11} aria-hidden="true" />
            <span>Run</span>
          </button>
        {/if}
      </div>
    {:else}
      <div class="insp-tabs-spacer"></div>
    {/if}

    <div class="insp-top-right">
      {#if activeMode === 'diff' || activeMode === 'impact'}
        {#if (loaded.kind === 'diff' || loaded.kind === 'impact') && loaded.diff.available && loaded.diff.files.length > 0}
          <span
            class="insp-meta"
            title={`${loaded.diff.branch ?? 'HEAD'} — ${loaded.diff.summary}`}
          >
            <GitBranch size={11} aria-hidden="true" />
            <span class="insp-meta-text">{loaded.diff.branch ?? 'HEAD'}</span>
            {#if loaded.diff.summary}
              <span class="insp-meta-sep" aria-hidden="true">·</span>
              <span class="insp-meta-text insp-mono">{loaded.diff.summary}</span>
            {/if}
          </span>
        {/if}
        <IconButton
          size="xs"
          ariaLabel={activeMode === 'impact' ? 'Refresh change impact' : 'Refresh diff'}
          title="Refresh"
          onclick={() => void fetchActive()}
        >
          <RefreshCw size={12} />
        </IconButton>
      {:else if activeMode === 'guide'}
        <IconButton
          size="xs"
          ariaLabel="Refresh review guide"
          title="Refresh"
          onclick={() => void fetchActive()}
        >
          <RefreshCw size={12} />
        </IconButton>
      {:else if activeMode === 'activity' && currentTask}
        {@const threadStatus = describeThreadStatus(currentTask)}
        {@const computePaused = isComputePausedTask(currentTask)}
        <Badge size="xs" tone={computePaused ? 'warning' : STATUS_BADGE_TONES[threadStatus.tone]}>
          {computePaused ? 'Paused · Compute' : threadStatus.label}
        </Badge>
        <IconButton
          size="xs"
          ariaLabel="Refresh activity summary"
          title="Refresh summary"
          disabled={currentSummaryLoading}
          onclick={refreshActivity}
        >
          <RefreshCw size={12} class={currentSummaryLoading ? 'insp-spin' : ''} />
        </IconButton>
      {:else if activeMode === 'artifact' && effectiveArtifact}
        {#if activeVideoSrc}
          {#if effectiveArtifact.path}
            <span class="insp-meta insp-mono" title={effectiveArtifact.path}>
              <span class="insp-meta-text">{effectiveArtifact.path}</span>
            </span>
          {/if}
        {:else if isVersionedArtifactKind(effectiveArtifact.kind)}
          {#if isShellScript && loaded.kind === 'file'}
            {#if loaded.path && loaded.path !== effectiveArtifact.title}
              <span class="insp-meta insp-mono" title={loaded.path}>
                <span class="insp-meta-text">{loaded.path}</span>
              </span>
            {/if}
            {#if loaded.content}
              <CopyButton text={loaded.content} ariaLabel="Copy script content" />
            {/if}
            {#if !shellRunState.sessionId && !shellRunState.starting}
              <button
                type="button"
                class="insp-run-sh-btn"
                title="Run script in embedded interactive terminal"
                onclick={() => void shellViewRef?.runInTerminal()}
              >
                <Play size={11} aria-hidden="true" />
                <span>Run in Terminal</span>
              </button>
            {/if}
          {/if}
          <ArtifactRevisionMenu
            artifact={effectiveArtifact}
            revisions={artifactRevisions}
            {compareVersion}
            restoring={restoringRevision}
            onCompare={(ver) => (compareVersion = ver)}
            onRestore={(ver) => void handleRestoreRevision(ver)}
          />
        {:else if effectiveArtifact.kind === 'url'}
          <CopyButton
            text={effectiveArtifact.path ?? effectiveArtifact.content ?? ''}
            ariaLabel="Copy link"
          />
        {:else if effectiveArtifact.kind === 'image' && effectiveArtifact.path}
          <span class="insp-meta insp-mono" title={effectiveArtifact.path}>
            <span class="insp-meta-text">{effectiveArtifact.path}</span>
          </span>
        {:else if loaded.kind === 'file'}
          {#if loaded.path && loaded.path !== effectiveArtifact.title}
            <span class="insp-meta insp-mono" title={loaded.path}>
              <span class="insp-meta-text">{loaded.path}</span>
            </span>
          {/if}
          {#if loaded.content}
            <CopyButton text={loaded.content} ariaLabel="Copy document content" />
          {/if}
          {#if isShellScript && !shellRunState.sessionId && !shellRunState.starting}
            <button
              type="button"
              class="insp-run-sh-btn"
              title="Run script in embedded interactive terminal"
              onclick={() => void shellViewRef?.runInTerminal()}
            >
              <Play size={11} aria-hidden="true" />
              <span>Run in Terminal</span>
            </button>
          {/if}
        {/if}
      {/if}

      {#if activeMode === 'artifact' && effectiveArtifact}
        <button
          type="button"
          class="insp-chip insp-side-chat-btn"
          class:active={sideChatOpen}
          aria-pressed={sideChatOpen}
          title={sideChatOpen ? 'Hide side chat panel' : 'Open side chat panel'}
          onclick={() => void toggleSideChat()}
        >
          <MessageSquare size={11} aria-hidden="true" />
          <span>{sideChatCount > 1 ? `Side chats (${sideChatCount})` : 'Side chat'}</span>
        </button>
      {/if}

      {#if actionArtifact}
        {#key actionArtifact.id}
          <ArtifactActions artifact={actionArtifact} />
        {/key}
      {/if}

      {#if currentLoopBadge}
        <Badge size="sm" tone={currentLoopBadge.tone} title={currentLoopBadge.detail}>
          {currentLoopBadge.label}
        </Badge>
      {/if}

      {#if showAutonomyToggle && currentTask}
        <AutonomyToggle
          enabled={currentTask.autonomy_mode === 'full'}
          busy={orchestratorStore.isTaskAutonomyBusy(currentTask.id)}
          taskTitle={currentTask.title}
          onToggle={handleToggleAutonomy}
        />
      {/if}

      {#if onClose}
        {#if hasTopRightActions}
          <span class="insp-top-sep" aria-hidden="true"></span>
        {/if}
        <button
          type="button"
          class="insp-close-btn"
          aria-label="Close full-screen viewer"
          title="Close (Esc)"
          onclick={onClose}
        >
          <kbd class="insp-esc">Esc</kbd>
          <X size={14} aria-hidden="true" />
        </button>
      {/if}
    </div>
  </header>

  {#if currentTask && issueKey}
    <LinearRelationsStrip issueKey={issueKey} compact />
  {/if}

  <div class="insp-main" class:split-open={sideChatOpen}>
    {#if showAllRail}
      <aside class="insp-all-rail" aria-label="All thread artifacts">
        <div class="insp-all-head">
          <div class="insp-all-head-copy">
            <span class="insp-all-title">All artifacts</span>
            <Badge size="xs" tone="neutral" mono>{artifactGroups.length}</Badge>
          </div>
          <IconButton
            size="xs"
            ariaLabel="Collapse all artifacts list"
            title="Hide list"
            onclick={() => (orchestratorStore.artifactsListOpen = false)}
          >
            <PanelLeftClose size={13} />
          </IconButton>
        </div>

        <div class="insp-all-list" role="listbox" aria-label="Artifacts produced by this thread">
          {#each artifactGroups as group, idx (group.key)}
            {@const art = group.latest}
            {@const Icon = artifactDisplayIcon(art)}
            {@const isSelected = activeGroup?.key === group.key}
            {@const relTime = formatArtifactTimestamp(art.created_at, nowMs)}
            <button
              type="button"
              role="option"
              aria-selected={isSelected}
              class="insp-all-item"
              class:active={isSelected}
              title={art.path ? `${art.title} — ${art.path}` : art.title}
              onclick={() => openArtifactChip(art)}
              onkeydown={(e) => handleRailKeydown(e, idx)}
            >
              <span class="insp-all-item-top">
                <Icon size={12} class="insp-all-item-icon" aria-hidden="true" />
                <span class="insp-all-item-title">{art.title}</span>
              </span>
              <span class="insp-all-item-meta">
                <Badge size="xs" tone={artifactKindTone(art.kind)}>
                  {artifactKindLabel(art.kind)}
                </Badge>
                {#if idx === 0}
                  <Badge size="xs" tone="muted" variant="outline">Latest</Badge>
                {/if}
                {#if group.versions.length > 1}
                  <Badge size="xs" tone="muted" variant="outline">
                    {group.versions.length} versions
                  </Badge>
                {/if}
                {#if art.decision_id}
                  <Badge size="xs" tone="warning" variant="outline">Decision</Badge>
                {/if}
                {#if relTime}
                  <time
                    class="insp-all-item-time"
                    datetime={art.created_at}
                    title={formatFullTimestamp(art.created_at)}
                  >
                    {relTime}
                  </time>
                {/if}
              </span>
            </button>
          {/each}
        </div>
      </aside>
    {/if}

    <div class="insp-content-col">
    {#snippet cancelMergeButton()}
      <Button
        size="xs"
        variant="secondary"
        disabled={cancellingQueuedMerge}
        onclick={() => void cancelCurrentQueuedMerge()}
      >
        {cancellingQueuedMerge ? 'Cancelling…' : 'Cancel merge'}
      </Button>
    {/snippet}
    {#if currentTask?.status === 'failed' && currentTask.error}
      <div class="insp-failure">
        <Banner tone="error" noAutoFix compact title="Thread failed">
          <span class="selectable">{stripStatusRefs(currentTask.error)}</span>
          {#snippet actions()}
            {#if needsSetup(currentTask.error)}
              <Button size="xs" variant="primary" onclick={() => store.openSetup()}>Open setup</Button>
            {/if}
          {/snippet}
        </Banner>
      </div>
    {/if}
    {#if activeMode === 'artifact' && activeGroup && effectiveArtifact}
      <ArtifactVersionTabs
        versions={activeGroup.versions}
        activeId={effectiveArtifact.id}
        panelId="insp-artifact-body"
        onSelect={openArtifactChip}
      />
    {/if}
    {#if showBranchBanner}
      <div class="insp-branch-bar" role="status">
        <span class="insp-branch-pill">
          <span class="insp-branch-dot" aria-hidden="true"></span>
          <span>
            Branch · {sideChatEditCount} live {sideChatEditCount === 1 ? 'edit' : 'edits'}
          </span>
          <button
            type="button"
            class="insp-branch-toggle"
            onclick={() => (viewingBaseArtifact = !viewingBaseArtifact)}
          >
            {viewingBaseArtifact ? 'Back to branch' : 'View base'}
          </button>
        </span>
      </div>
    {/if}
    <div
      id="insp-artifact-body"
      class="insp-body"
      data-autofix-task={currentTask?.id}
      data-autofix-artifact={effectiveArtifact?.id}
      data-autofix-artifact-kind={effectiveArtifact?.kind}
      data-autofix-artifact-path={effectiveArtifact?.path}
      class:is-bleed={isBleedBody}
      class:is-diff={activeMode === 'diff'}
    >
    {#if target?.kind === 'file'}
      {#key target}
        <OrchestratorFileView {target} />
      {/key}
    {:else if activeMode === 'run' && currentTask}
      <TaskRunTerminalView
        task={currentTask}
        run={activeRun}
        starting={restartingRun}
        stopping={stoppingRun}
        onBackToCard={onClose}
        onRestart={() => void restartActiveRun()}
        onStop={() => void stopActiveRun()}
      />
    {:else if tasks.length === 0 && !effectiveArtifact}
      <div class="insp-center">
        <EmptyState
          compact
          title="Nothing to inspect yet"
          description="Specs, mockups, diagrams, screenshots, diffs, and thread activity appear here."
        >
          {#snippet icon()}<Eye size={18} />{/snippet}
        </EmptyState>
      </div>
    {:else if activeMode === 'activity' && currentTask}
      <div class="insp-activity">
        {#if parentTask}
          <p class="insp-parent">
            Sub-thread of
            <button type="button" onclick={() => orchestratorStore.openModalTask(parentTask.id, 'activity')}>
              {parentTask.title}
            </button>
          </p>
        {/if}
        {#if currentTask.autonomy_mode === 'full' && !currentTask.merged_at && currentTask.status !== 'cancelled' && currentTask.status !== 'completed'}
          <div class="insp-autonomy-banner" role="status">
            <span class="insp-autonomy-copy">
              <Zap size={12} aria-hidden="true" />
              <span>Autonomous mode active — plans and decisions auto-resolve with recommended defaults.</span>
            </span>
            <Button
              size="xs"
              variant="secondary"
              disabled={orchestratorStore.isTaskAutonomyBusy(currentTask.id)}
              onclick={() => void handleToggleAutonomy(false)}
            >
              Turn off
            </Button>
          </div>
        {/if}
        {#if currentTask.loop_config && currentTask.loop_config.mode !== 'off'}
          {@const loopCfg = currentTask.loop_config}
          {@const loopSt = currentTask.loop_state}
          {@const loopActive = Boolean(currentLoopBadge?.active)}
          {@const lastCheck = loopSt?.last_check ?? null}
          <div
            class="insp-loop-banner"
            class:is-active={loopActive}
            class:is-passed={!loopActive && loopSt?.stop_reason === 'passed'}
            class:is-warn={!loopActive &&
              loopSt?.stop_reason !== 'passed' &&
              loopSt?.stop_reason !== 'user_stopped' &&
              loopSt?.stop_reason !== 'cancelled' &&
              Boolean(loopSt?.stop_reason)}
            role="status"
          >
            <div class="insp-loop-head">
              <div class="insp-loop-copy">
                <Repeat size={12} aria-hidden="true" />
                <div class="insp-loop-text">
                  <span class="insp-loop-heading">
                    {#if loopActive}
                      Loop active · Iteration {Math.max(1, loopSt?.iteration ?? 1)} of {loopCfg.max_iterations}
                      {#if loopSt?.phase === 'checking'}
                        · Checking…
                      {:else if loopSt?.stop_after_current}
                        · Stopping after pass
                      {/if}
                    {:else}
                      {formatLoopStopReason(loopSt?.stop_reason)}
                      {#if (loopSt?.iteration ?? 0) > 0}
                        ({loopSt?.iteration}/{loopCfg.max_iterations})
                      {/if}
                    {/if}
                  </span>
                  <span class="insp-loop-meta">
                    {#if loopCfg.mode === 'shell_check'}
                      Shell check{#if loopCfg.verify_command}: <code class="insp-loop-cmd">{loopCfg.verify_command}</code>{/if}
                    {:else}
                      Self-check{#if loopCfg.check_criteria}: {loopCfg.check_criteria}{/if}
                    {/if}
                  </span>
                </div>
              </div>
              {#if loopActive}
                <div class="insp-loop-actions">
                  <Button
                    size="xs"
                    variant="secondary"
                    disabled={currentLoopBusy || Boolean(loopSt?.stop_after_current)}
                    onclick={() => void handleStopLoop(true)}
                  >
                    Stop after pass
                  </Button>
                  <Button
                    size="xs"
                    variant="danger"
                    disabled={currentLoopBusy}
                    onclick={() => void handleStopLoop(false)}
                  >
                    Stop loop
                  </Button>
                </div>
              {/if}
            </div>
            {#if lastCheck}
              <div class="insp-loop-check">
                <span class="insp-loop-check-summary">
                  Last check (iter {lastCheck.iteration}):
                  {lastCheck.passed
                    ? 'passed'
                    : lastCheck.timed_out
                      ? 'timed out'
                      : `exit ${lastCheck.exit_code ?? 'error'}`}
                  · {formatLoopDuration(lastCheck.duration_ms)}
                </span>
                {#if lastCheck.output_tail}
                  <button
                    type="button"
                    class="insp-loop-output-toggle"
                    aria-expanded={showLoopCheckOutput}
                    onclick={() => (showLoopCheckOutput = !showLoopCheckOutput)}
                  >
                    {showLoopCheckOutput ? 'Hide output' : 'Show output'}
                  </button>
                {/if}
              </div>
              {#if showLoopCheckOutput && lastCheck.output_tail}
                <pre class="insp-loop-output selectable">{lastCheck.output_tail}</pre>
              {/if}
            {/if}
          </div>
        {/if}
        {#if currentTask.merge_in_progress}
          <Banner tone="info" compact title="Merging…">
            Merging changes into <code>{currentTask.base_branch?.trim() || 'main'}</code> and cleaning up the worktree…
          </Banner>
        {:else if currentTask.status === 'testing'}
          <Banner tone="info" compact title="Testing">
            {#if canCancelMerge(currentTask)}
              Ships into <code>{currentTask.base_branch?.trim() || 'main'}</code> when testing finishes.
            {:else}
              Final checks are still running.
            {/if}
            {#snippet actions()}
              {#if currentTask.worktree_path}
                <Button
                  size="xs"
                  variant="primary"
                  disabled={shippingNow}
                  onclick={() => void shipCurrentTaskNow()}
                >
                  {shippingNow ? 'Shipping…' : 'Ship now'}
                </Button>
              {/if}
              {#if canCancelMerge(currentTask)}
                {@render cancelMergeButton()}
              {/if}
            {/snippet}
          </Banner>
        {:else if currentTask.status === 'shipping'}
          <Banner tone="info" compact title="Shipping">
            Waiting to merge into <code>{currentTask.base_branch?.trim() || 'main'}</code>…
            {#snippet actions()}
              {#if canCancelMerge(currentTask)}
                {@render cancelMergeButton()}
              {/if}
            {/snippet}
          </Banner>
        {:else if currentTask.conflict_resolution && currentTask.status === 'running'}
          <Banner tone="info" compact title="Resolving conflicts">
            {#if canCancelMerge(currentTask)}
              Merges into <code>{currentTask.base_branch?.trim() || 'main'}</code> once the conflicts are resolved and the checks pass.
            {:else}
              Comes back for your review when the conflicts are resolved.
            {/if}
            {#snippet actions()}
              {#if canCancelMerge(currentTask)}
                {@render cancelMergeButton()}
              {/if}
            {/snippet}
          </Banner>
        {:else if currentTask.merge_queued}
          <Banner tone="info" compact title="Merge queued">
            Ships into <code>{currentTask.base_branch?.trim() || 'main'}</code> after this thread finishes and its final checks end.
            {#snippet actions()}
              {@render cancelMergeButton()}
            {/snippet}
          </Banner>
        {:else if currentTask.merge_push_error}
          <Banner tone="warning" compact title="Push to origin failed">
            {currentTask.merge_push_error}
            {#snippet actions()}
              <Button
                size="xs"
                variant="primary"
                disabled={retryingPush}
                onclick={() => void retryPushCurrentTask()}
              >
                <Upload size={11} aria-hidden="true" />
                <span>{retryingPush ? 'Retrying…' : 'Retry push'}</span>
              </Button>
            {/snippet}
          </Banner>
        {:else if currentTask.status === 'ready_to_ship' && currentTask.current_activity}
          <Banner tone="warning" compact title="Ready to ship">
            {stripStatusRefs(currentTask.current_activity)}
          </Banner>
        {:else if currentTask.status === 'paused' || currentTask.status === 'queued'}
          {@const computePaused = isComputePausedTask(currentTask)}
          {@const computeQueued =
            !computePaused && currentTask.status === 'queued' && Boolean(currentTask.queue_reason)}
          <Banner
            tone="warning"
            compact
            title={computePaused
              ? 'Paused for compute'
              : computeQueued
                ? 'Queued for compute'
                : currentTask.status === 'paused'
                  ? 'Thread paused'
                  : 'Thread idle'}
          >
            {#if computePaused}
              {currentTask.queue_reason || 'Paused automatically while compute is above cap. Will resume once headroom returns.'}
            {:else if computeQueued}
              {currentTask.queue_reason}
            {:else}
              {stripStatusRefs(currentTask.current_activity || 'This thread is paused and not currently running.')}
            {/if}
            {#snippet actions()}
              <Button
                size="xs"
                variant="primary"
                disabled={resumingTask}
                onclick={() => void resumeCurrentTask()}
              >
                <Play size={11} aria-hidden="true" />
                <span>
                  {resumingTask
                    ? 'Resuming…'
                    : computePaused
                      ? 'Resume now'
                      : computeQueued
                        ? 'Start now'
                        : 'Resume thread'}
                </span>
              </Button>
            {/snippet}
          </Banner>
        {:else if isResumedAfterRestart(currentTask)}
          <Banner tone="info" compact title="Resumed after restart">
            Roger restarted while this thread was working, so it carried on by itself.
          </Banner>
        {/if}
        <section class="insp-breakdown" aria-label="Activity breakdown">
          <header class="insp-breakdown-head">
            <div class="insp-breakdown-title-wrap">
              <span class="insp-breakdown-eyebrow">What it’s been up to</span>
              {#if currentSummary}
                <span
                  class="insp-model-pill"
                  class:is-ai={currentSummary.source !== 'deterministic'}
                  title={currentSummary.cached ? 'Cached summary (click Refresh to regenerate)' : 'Freshly generated summary'}
                >
                  <Sparkles size={10} aria-hidden="true" />
                  <span>{formatActivityModelLabel(currentSummary)}</span>
                </span>
              {/if}
            </div>
            {#if currentSummaryLoading && currentSummary}
              <span class="insp-breakdown-updating">
                <Spinner size={10} />
                <span>Updating…</span>
              </span>
            {/if}
          </header>

          {#if currentSummaryLoading && !currentSummary}
            <div class="insp-shimmer-wrap" aria-busy="true" aria-label="Summarizing thread activity">
              <div class="insp-shimmer-line is-headline"></div>
              <div class="insp-shimmer-timeline">
                <div class="insp-shimmer-row">
                  <span class="insp-shimmer-dot"></span>
                  <span class="insp-shimmer-line is-step-1"></span>
                </div>
                <div class="insp-shimmer-row">
                  <span class="insp-shimmer-dot"></span>
                  <span class="insp-shimmer-line is-step-2"></span>
                </div>
                <div class="insp-shimmer-row">
                  <span class="insp-shimmer-dot"></span>
                  <span class="insp-shimmer-line is-step-3"></span>
                </div>
              </div>
              <p class="insp-shimmer-caption">Summarizing thread dialogue with Helium…</p>
            </div>
          {:else if currentSummaryError && !currentSummary}
            <Banner tone="error" compact>
              {currentSummaryError}
              {#snippet actions()}
                <Button size="xs" variant="secondary" onclick={refreshActivity}>
                  Retry
                </Button>
              {/snippet}
            </Banner>
          {:else if currentSummary}
            <h2 class="insp-breakdown-headline selectable">{stripStatusRefs(currentSummary.headline)}</h2>

            {#if activeFocusText}
              <div
                class="insp-focus-strip"
                class:is-waiting={isWaitingTaskStatus(currentTask.status)}
              >
                {#if isLiveTaskStatus(currentTask.status)}
                  <Spinner size={11} />
                {:else}
                  <Clock size={11} aria-hidden="true" />
                {/if}
                <span class="insp-focus-label">
                  {currentTask.status === 'paused'
                    ? 'Paused'
                    : isWaitingTaskStatus(currentTask.status)
                      ? 'Waiting'
                      : 'Right now'}
                </span>
                <span class="insp-focus-text selectable">{stripStatusRefs(activeFocusText)}</span>
              </div>
            {/if}

            {#if currentSummary.steps.length > 0}
              <ol class="insp-timeline" aria-label="Activity milestones">
                {#each currentSummary.steps as step, idx (`${step.phase}-${idx}`)}
                  <li class="insp-step" data-status={step.status}>
                    <div class="insp-step-rail" aria-hidden="true">
                      <span class="insp-step-node" data-status={step.status}>
                        {#if step.status === 'done'}
                          <Check size={9} strokeWidth={2.6} />
                        {:else if step.status === 'in_progress'}
                          <span class="insp-step-pulse"></span>
                        {:else if step.status === 'failed'}
                          <AlertCircle size={9} />
                        {:else}
                          <Clock size={9} />
                        {/if}
                      </span>
                    </div>
                    <div class="insp-step-content">
                      <span class="insp-step-phase" data-status={step.status}>{step.phase}</span>
                      <p class="insp-step-summary selectable">{stripStatusRefs(step.summary)}</p>
                    </div>
                  </li>
                {/each}
              </ol>
            {/if}
          {/if}
        </section>

        {#if currentTask.goal}
          <div class="insp-goal-bar">
            <span class="insp-goal-label">Goal</span>
            <p class="insp-activity-goal selectable">{stripStatusRefs(currentTask.goal)}</p>
          </div>
        {/if}

        {#if hasRawLog || currentDetailError}
          <section class="insp-raw-section" aria-label="Raw tool calls and dialogue">
            <button
              type="button"
              class="insp-raw-toggle"
              aria-expanded={showRawLog}
              onclick={() => (showRawLog = !showRawLog)}
            >
              {#if showRawLog}
                <ChevronDown size={13} aria-hidden="true" />
              {:else}
                <ChevronRight size={13} aria-hidden="true" />
              {/if}
              <Wrench size={11} aria-hidden="true" />
              <span>{rawToggleLabel}</span>
              {#if rawMessageCount > 0 && rawToolCallCount > 0}
                <span class="insp-raw-meta">
                  {rawMessageCount} {rawMessageCount === 1 ? 'turn' : 'turns'}
                </span>
              {/if}
            </button>

            {#if showRawLog}
              <div class="insp-raw-body">
                {#if currentLive && (currentLive.activity || currentLive.toolCalls.length > 0 || currentLive.preview)}
                  <section class="insp-live-card" aria-label="Live tool calls">
                    <div class="insp-live-head">
                      <Spinner size={12} />
                      <span>{currentLive.activity || 'Working…'}</span>
                    </div>
                    {#if currentLive.toolCalls.length > 0}
                      <ul class="insp-tool-list">
                        {#each currentLive.toolCalls as tc (tc.id)}
                          <li class="insp-tool-item">
                            <Wrench size={11} aria-hidden="true" />
                            <span class="insp-tool-title">{tc.title}</span>
                            <Badge size="xs" tone="muted">{tc.status}</Badge>
                          </li>
                        {/each}
                      </ul>
                    {/if}
                    {#if currentLive.preview}
                      <p class="insp-live-preview selectable">{stripStatusRefs(currentLive.preview)}</p>
                    {/if}
                  </section>
                {/if}

                {#if currentDetailError}
                  <Banner tone="error" compact>
                    {currentDetailError}
                    {#snippet actions()}
                      <Button
                        size="xs"
                        variant="secondary"
                        onclick={() => currentTask && void orchestratorStore.loadTaskDetail(currentTask.id)}
                      >
                        Retry
                      </Button>
                    {/snippet}
                  </Banner>
                {/if}

                {#if currentDetailLoading && !currentDetail}
                  <div class="insp-center"><Spinner size={14} label="Loading raw tool log" /></div>
                {:else if currentDetail && currentDetail.messages.length > 0}
                  <ol class="insp-msg-list">
                    {#each currentDetail.messages as msg (msg.id)}
                      <li class="insp-msg" class:assistant={msg.role === 'assistant'}>
                        <div class="insp-msg-role">
                          {msg.role === 'assistant' ? 'Thread worker' : 'Prompt'}
                        </div>
                        {#if msg.tool_calls.length > 0}
                          <ul class="insp-tool-list">
                            {#each msg.tool_calls as tc (tc.id)}
                              <li class="insp-tool-item">
                                <Wrench size={11} aria-hidden="true" />
                                <span class="insp-tool-title">{tc.title}</span>
                                <Badge size="xs" tone="muted">{tc.status}</Badge>
                              </li>
                            {/each}
                          </ul>
                        {/if}
                        {#if msg.attachments && msg.attachments.length > 0}
                          <div class="insp-msg-atts">
                            {#each msg.attachments as att (att.id)}
                              {#if att.is_image}
                                <button
                                  type="button"
                                  class="insp-att-img-btn"
                                  title={att.original_name || att.filename}
                                  onclick={() => (store.lightboxAttachment = att)}
                                >
                                  <img
                                    class="insp-att-thumb"
                                    src={resolveAttachmentUrl(att.url)}
                                    alt={att.original_name || att.filename}
                                  />
                                  <span>{att.original_name || att.filename}</span>
                                </button>
                              {:else}
                                <span class="insp-att-file">
                                  <Paperclip size={11} aria-hidden="true" />
                                  <span>{att.original_name || att.filename}</span>
                                </span>
                              {/if}
                            {/each}
                          </div>
                        {/if}
                        {#if msg.content}
                          <div class="insp-md">
                            <MessageMarkdown messageId={`orch-msg-${msg.id}`} content={msg.content} />
                          </div>
                        {/if}
                      </li>
                    {/each}
                  </ol>
                {:else if !currentLive}
                  <p class="insp-muted">No recorded steps for this thread yet.</p>
                {/if}
              </div>
            {/if}
          </section>
        {/if}
      </div>
    {:else if activeMode === 'diff'}
      {#if loaded.kind === 'loading' || loaded.kind === 'idle'}
        <div class="insp-center"><Spinner size={14} label="Loading diff" /></div>
      {:else if loaded.kind === 'error'}
        <div class="insp-doc-scroll">
          <Banner tone="error" compact>
            {loaded.message}
            {#snippet actions()}
              <Button size="xs" variant="secondary" onclick={() => void fetchActive()}>Retry</Button>
            {/snippet}
          </Banner>
        </div>
      {:else if loaded.kind === 'diff'}
        {#if !loaded.diff.available}
          <div class="insp-center">
            <p class="insp-muted">{loaded.diff.error || 'No git repository detected for this task.'}</p>
          </div>
        {:else if loaded.diff.files.length === 0}
          <div class="insp-center">
            <p class="insp-muted">Working tree is clean — no changes.</p>
          </div>
        {:else}
          {#if diffPathFilter && diffPathFilter.length > 0}
            <div class="insp-diff-filter-bar" role="status">
              <span class="insp-diff-filter-text">
                Filtered to <strong>{diffFilterLabel || 'domain'}</strong> · {diffPathFilter.length} of {loaded.diff.files.length} {loaded.diff.files.length === 1 ? 'file' : 'files'}
              </span>
              <button
                type="button"
                class="insp-diff-filter-clear"
                onclick={() => {
                  diffPathFilter = null;
                  diffFilterLabel = null;
                }}
              >
                Show all files
              </button>
            </div>
          {/if}
          <GitDiffView
            rawDiff={loaded.diff.raw_diff}
            files={loaded.diff.files}
            truncated={loaded.diff.truncated}
            pathFilter={diffPathFilter}
            focusFilePath={diffFocusPath}
            onFocusHandled={() => (diffFocusPath = null)}
          />
        {/if}
      {/if}
    {:else if activeMode === 'impact' && currentTask}
      {#if loaded.kind === 'loading' || loaded.kind === 'idle'}
        <div class="insp-center"><Spinner size={14} label="Loading change impact" /></div>
      {:else if loaded.kind === 'error'}
        <div class="insp-doc-scroll">
          <Banner tone="error" compact>
            {loaded.message}
            {#snippet actions()}
              <Button size="xs" variant="secondary" onclick={() => void fetchActive()}>Retry</Button>
            {/snippet}
          </Banner>
        </div>
      {:else if loaded.kind === 'impact'}
        {#if !loaded.diff.available}
          <div class="insp-center">
            <p class="insp-muted">{loaded.diff.error || 'No git repository detected for this task.'}</p>
          </div>
        {:else if loaded.diff.files.length === 0}
          <div class="insp-center">
            <p class="insp-muted">Working tree is clean — no changes to map.</p>
          </div>
        {:else if orchestratorStore.repoIndexesLoading && !impactIndex}
          <div class="insp-center"><Spinner size={14} label="Mapping repository domains" /></div>
        {:else if !impactIndex}
          <div class="insp-center">
            <EmptyState
              compact
              title="Repository domains aren’t indexed yet"
              description="Index repositories to visualize which domains and sub-domains this change touches."
            >
              {#snippet icon()}<Share2 size={18} />{/snippet}
              {#snippet actions()}
                <Button
                  size="xs"
                  variant="primary"
                  onclick={() => void orchestratorStore.reindexAllProjects()}
                >
                  Index repositories
                </Button>
                <Button size="xs" variant="secondary" onclick={() => openModeChip('diff')}>
                  Open Diff
                </Button>
              {/snippet}
            </EmptyState>
          </div>
        {:else}
          <div class="insp-impact-stage">
            <RepoDomainNetwork
              embeddedImpact={{ task: currentTask, diff: loaded.diff, index: impactIndex }}
              indexes={[impactIndex]}
              tasks={[]}
              liveActivityByTask={{}}
              identities={{}}
              onOpenThread={() => openModeChip('activity')}
              onInspectDiff={(opts) => {
                orchestratorStore.openTaskDiff(currentTask.id, opts);
              }}
            />
          </div>
        {/if}
      {/if}
    {:else if activeMode === 'guide'}
      {#if loaded.kind === 'loading' || loaded.kind === 'idle'}
        <div class="insp-center"><Spinner size={14} label="Loading review guide" /></div>
      {:else if loaded.kind === 'error'}
        <div class="insp-doc-scroll">
          <Banner tone="error" compact>
            {loaded.message}
            {#snippet actions()}
              <Button size="xs" variant="secondary" onclick={() => void fetchActive()}>Retry</Button>
            {/snippet}
          </Banner>
        </div>
      {:else if loaded.kind === 'guide'}
        {#if !loaded.data.available}
          <div class="insp-center">
            <p class="insp-muted">{loaded.data.error || 'No review guide available for this task.'}</p>
          </div>
        {:else}
          <div class="insp-guide-wrap">
            <ChangeGuideView
              guide={loaded.data}
              reviewed={guideReviewed}
              options={DEFAULT_GUIDE_DISPLAY_OPTIONS}
              onSetReviewed={(next) => (guideReviewed = new Set(next))}
              onOpenInDiff={(path) => {
                if (!currentTask) return;
                diffFocusPath = path;
                openModeChip('diff');
              }}
              refreshError={guideRefreshError}
              onRetry={() => currentTask && void refreshGuide(currentTask.id)}
              onRetryRanking={() => currentTask && void generateGuide(currentTask.id)}
              onGenerate={() => currentTask && void generateGuide(currentTask.id)}
              generating={generatingGuideTaskId === currentTask?.id}
            />
          </div>
        {/if}
      {/if}
    {:else if effectiveArtifact}
      {#if activeVideoSrc}
        {#key `${effectiveArtifact.id}:${activeVideoSrc}`}
          <VideoArtifactView src={activeVideoSrc} title={effectiveArtifact.title} />
        {/key}
      {:else if effectiveArtifact.kind === 'image'}
        {#if activeImageSrc}
          {#key activeImageSrc}
            <ImageArtifactView src={activeImageSrc} title={effectiveArtifact.title} />
          {/key}
        {:else}
          <div class="insp-center">
            <p class="insp-muted">This screenshot artifact has no image source.</p>
          </div>
        {/if}
      {:else if effectiveArtifact.kind === 'url'}
        {@const safeUrl = safeHttpUrl(effectiveArtifact.path)}
        <div class="insp-doc-scroll">
          {#if safeUrl}
            <button type="button" class="insp-url" onclick={() => store.openExternalUrl(safeUrl)}>
              <ExternalLink size={12} aria-hidden="true" />
              {safeUrl}
            </button>
          {:else if effectiveArtifact.path}
            <p class="insp-muted insp-mono">{effectiveArtifact.path}</p>
          {/if}
          {#if effectiveArtifact.content}
            <div class="insp-md">
              <MessageMarkdown
                messageId={`orch-art-${effectiveArtifact.id}`}
                content={effectiveArtifact.content}
              />
            </div>
          {/if}
        </div>
      {:else if loaded.kind === 'loading' || loaded.kind === 'idle' || (loaded.kind === 'file' && loaded.artifactId !== effectiveArtifact.id)}
        <!-- `loaded` updates after render, so it can still hold the previous artifact's content. -->
        <div class="insp-center"><Spinner size={14} label="Loading artifact" /></div>
      {:else if loaded.kind === 'error'}
        <div class="insp-doc-scroll">
          <Banner tone="error" compact>
            {loaded.message}
            {#snippet actions()}
              <Button size="xs" variant="secondary" onclick={() => void fetchActive()}>Retry</Button>
            {/snippet}
          </Banner>
        </div>
      {:else if loaded.kind === 'file'}
        {#if isDesignArtifactKind(effectiveArtifact.kind)}
          <DesignCanvas
            bind:this={designCanvasRef}
            artifact={effectiveArtifact}
            rawContent={loaded.content ?? ''}
            draftContent={activeDraftContent}
            revisions={artifactRevisions}
            annotations={artifactAnnotations}
            {compareVersion}
            {sideChatOpen}
            onClearCompare={() => (compareVersion = null)}
            onSaved={applySavedArtifact}
            onAnnotationsChange={(next) => (artifactAnnotations = next)}
            onAnnotationsOpenChange={handleAnnotationsOpenChange}
            onQuoteInSideChat={(quote) => void quoteInSideChat(quote)}
            onQuoteToFollowup={(text, label) => insertQuote(text, label)}
          />
        {:else if isShellScript && loaded.content !== null}
          <ShellScriptArtifactView
            bind:this={shellViewRef}
            artifact={effectiveArtifact}
            content={loaded.content}
            displayPath={loaded.path}
            diskPath={loaded.diskPath ?? null}
            truncated={Boolean(loaded.truncated)}
            onBackToCard={onClose}
            onRunStateChange={(next) => (shellRunState = next)}
          />
        {:else if isEditableDocumentKind(effectiveArtifact.kind)}
          <EditableDocumentView
            bind:this={editableDocRef}
            artifact={effectiveArtifact}
            rawContent={loaded.content ?? ''}
            draftContent={activeDraftContent}
            revisions={artifactRevisions}
            annotations={artifactAnnotations}
            {compareVersion}
            {sideChatOpen}
            onClearCompare={() => (compareVersion = null)}
            onSaved={applySavedArtifact}
            onAnnotationsChange={(next) => (artifactAnnotations = next)}
            onAnnotationsOpenChange={handleAnnotationsOpenChange}
            onQuoteInSideChat={(quote) => void quoteInSideChat(quote)}
          />
        {:else}
          <div class="insp-doc-scroll">
            {#if loaded.truncated}
              <p class="insp-muted">Preview truncated to the first section of the file.</p>
            {/if}
            {#if loaded.content === null}
              <p class="insp-muted">This file cannot be previewed inline.</p>
            {:else}
              <div class="insp-md">
                <MessageMarkdown
                  messageId={`orch-art-${effectiveArtifact.id}`}
                  content={loaded.content}
                />
              </div>
            {/if}
          </div>
        {/if}
      {/if}
    {:else}
      <div class="insp-center">
        <p class="insp-muted">Select an artifact or view tab above.</p>
      </div>
    {/if}
    </div>

    {#if currentTask && activeMode !== 'run'}
      <div class="insp-steer-wrap">
        <div class="insp-steer-inner">
          {#if (currentTask.queued_messages?.length ?? 0) > 0}
            <QueuedMessagesTray
              messages={currentTask.queued_messages ?? []}
              taskStatus={currentTask.status}
              onEdit={handleEditQueuedMessage}
              onDelete={handleDeleteQueuedMessage}
              onSendNow={handleSendQueuedNow}
            />
          {/if}
          <OrchestratorFollowupInput
            bind:this={followupInputRef}
            id="insp-steer-input"
            draftKey={`orch-insp:${currentTask.id}`}
            bind:value={steerDraft}
            variant="pill"
            sendLabel={currentTask.status === 'running' ? 'Queue follow-up' : 'Send follow-up'}
            ariaLabel={`Follow up on ${currentTask.title}`}
            placeholder={currentTask.status === 'running'
              ? 'Queue a follow-up for when this turn finishes…'
              : 'Steer or follow up on this thread…'}
            disabled={steering}
            busy={steering}
            onSubmit={() => void sendThreadFollowup()}
            onStop={currentTask.status === 'running' ? () => void stopCurrentTask() : undefined}
            stopping={stoppingTaskId === currentTask.id}
          />
        </div>
      </div>
    {/if}
    </div>

    {#if sideChatOpen && pendingPlanDecision && activePlanSideChat}
      <aside class="insp-side-chat plan-side-chat" aria-label="Plan side chat">
        <PlanSideChatPane
          bind:this={planSideChatRef}
          tabs={planSideChats}
          sideChat={activePlanSideChat}
          taskModel={currentTask?.model ?? null}
          onSelectTab={(chatId) => {
            viewingBaseArtifact = false;
            orchestratorStore.selectPlanSideChat(pendingPlanDecision.id, chatId);
          }}
          onClose={() => orchestratorStore.closePlanSideChat(pendingPlanDecision.id)}
          onJumpToHighlight={() => {
            if (editableDocRef) {
              editableDocRef.scrollToQuote(
                activePlanSideChat.highlight_text,
                activePlanSideChat.section_heading
              );
            }
          }}
          onLiveEdit={() => {
            viewingBaseArtifact = false;
          }}
          onMerged={() => {
            viewingBaseArtifact = false;
          }}
        />
      </aside>
    {:else if sideChatOpen && effectiveArtifact && activeArtifactSideChat}
      <aside class="insp-side-chat plan-side-chat" aria-label="Artifact side chat">
        <ArtifactSideChatPane
          bind:this={artifactSideChatRef}
          artifact={effectiveArtifact}
          tabs={artifactSideChats}
          sideChat={activeArtifactSideChat}
          taskModel={currentTask?.model ?? null}
          editable={isArtifactEditable}
          onSelectTab={(chatId) => {
            viewingBaseArtifact = false;
            orchestratorStore.selectArtifactSideChat(effectiveArtifact.id, chatId);
          }}
          onNewTab={() => void createGeneralArtifactSideChat()}
          onClose={() => orchestratorStore.closeArtifactSideChat(effectiveArtifact.id)}
          onJumpToAnchor={handleJumpToAnchor}
          onLiveEdit={() => {
            viewingBaseArtifact = false;
          }}
          onApplied={(updated) => {
            viewingBaseArtifact = false;
            applySavedArtifact(updated);
          }}
        />
      </aside>
    {/if}
  </div>
</div>

<style>
  .insp-root {
    display: flex;
    flex: 1;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    min-width: 0;
    background: var(--bg-chat);
    overflow: hidden;
  }

  /* Minimal single-row full-screen top bar with Electron traffic-light safe clearance */
  .insp-topbar {
    flex: 0 0 auto;
    height: 44px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 12px 0 16px;
    background: var(--bg-sidebar);
    border-bottom: 1px solid var(--border-subtle);
    user-select: none;
    -webkit-app-region: drag;
  }

  .insp-topbar.mac-inset {
    padding-left: 88px;
  }

  .insp-topbar.is-win {
    padding-right: calc(100vw - env(titlebar-area-width, 100vw) + 12px);
  }

  .insp-top-left {
    -webkit-app-region: no-drag;
    flex: 0 1 auto;
    min-width: 0;
    max-width: 340px;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .insp-issue-key {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    padding: 1px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 600;
    white-space: nowrap;
  }

  .insp-internal-ticket-key {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    padding: 1px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .insp-parent {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .insp-parent button {
    padding: 0;
    border: 0;
    background: none;
    color: var(--text-primary);
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }

  .insp-parent button:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .insp-title {
    color: var(--text-strong);
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: -0.01em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .insp-thread-picker {
    position: relative;
    display: inline-flex;
    align-items: center;
    max-width: 100%;
    min-width: 0;
  }

  .insp-thread-select {
    appearance: none;
    -webkit-appearance: none;
    max-width: 100%;
    min-width: 0;
    height: 28px;
    padding: 0 22px 0 8px;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-strong);
    font: inherit;
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: -0.01em;
    text-overflow: ellipsis;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .insp-thread-select:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-subtle);
  }

  .insp-thread-select option {
    background: var(--bg-elevated);
    color: var(--text-primary);
  }

  .insp-thread-picker :global(.insp-thread-chevron) {
    position: absolute;
    right: 6px;
    color: var(--text-muted);
    pointer-events: none;
  }

  .insp-top-sep {
    flex: 0 0 auto;
    width: 1px;
    height: 16px;
    background: var(--border-subtle);
  }

  .insp-tabs {
    -webkit-app-region: no-drag;
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 4px;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .insp-tabs::-webkit-scrollbar {
    display: none;
  }

  .insp-tabs-spacer {
    flex: 1 1 0;
  }

  .insp-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex: 0 0 auto;
    height: 26px;
    max-width: 210px;
    padding: 0 9px;
    border: 1px solid transparent;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .insp-chip span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .insp-chip:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .insp-chip.active {
    border-color: var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .insp-top-right {
    -webkit-app-region: no-drag;
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .insp-meta {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 220px;
    min-width: 0;
    margin-right: 2px;
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .insp-meta-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .insp-meta-sep {
    flex: 0 0 auto;
    opacity: 0.6;
  }

  .insp-close-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 28px;
    padding: 0 8px 0 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .insp-close-btn:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .insp-run-sh-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--accent-color);
    border-radius: var(--radius-sm);
    background: var(--accent-color);
    color: var(--text-on-accent);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      opacity var(--dur-fast) var(--ease-out);
  }

  .insp-run-sh-btn:hover:not(:disabled) {
    background: var(--accent-hover);
    border-color: var(--accent-hover);
  }

  .insp-run-sh-btn:disabled {
    opacity: 0.72;
    cursor: default;
  }

  .insp-run-sh-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .insp-esc {
    font-family: var(--font-mono);
    font-size: 10px;
    line-height: 1;
    color: var(--text-muted);
  }

  .insp-thread-select:focus-visible,
  .insp-chip:focus-visible,
  .insp-close-btn:focus-visible,
  .insp-url:focus-visible,
  .insp-att-img-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .insp-all-toggle {
    -webkit-app-region: no-drag;
    border-color: var(--border-subtle);
  }

  .insp-main {
    display: flex;
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: hidden;
    container-type: inline-size;
  }

  .insp-side-chat {
    width: clamp(350px, 38%, 450px);
    flex: none;
    border-left: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .insp-side-chat-btn {
    -webkit-app-region: no-drag;
    border-color: var(--border-subtle);
  }

  .insp-branch-bar {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    padding: 6px 14px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border-subtle);
  }

  .insp-branch-pill {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 3px 4px 3px 9px;
    border: 1px solid var(--warning-border);
    border-radius: 999px;
    background: var(--warning-soft);
    color: var(--text-primary);
    font-size: 11px;
    font-weight: 500;
    white-space: nowrap;
  }

  .insp-branch-dot {
    width: 6px;
    height: 6px;
    flex: none;
    border-radius: 50%;
    background: var(--roger-amber);
  }

  .insp-branch-toggle {
    padding: 1px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: 11px;
    font-weight: 500;
    cursor: pointer;
  }

  .insp-branch-toggle:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .insp-branch-toggle:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  @container (max-width: 780px) {
    .insp-main.split-open .insp-content-col,
    .insp-main.split-open .insp-all-rail {
      display: none;
    }

    .insp-main.split-open .insp-side-chat {
      width: 100%;
      border-left: none;
    }
  }

  .insp-all-rail {
    flex: 0 0 284px;
    width: 284px;
    max-width: 42vw;
    min-width: 210px;
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-right: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
    overflow: hidden;
  }

  .insp-all-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 10px 10px 12px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .insp-all-head-copy {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .insp-all-title {
    color: var(--text-strong);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.01em;
  }

  .insp-all-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .insp-all-item {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .insp-all-item:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-subtle);
  }

  .insp-all-item.active {
    background: var(--accent-soft);
    border-color: var(--accent-border);
  }

  .insp-all-item:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .insp-all-item-top {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    min-width: 0;
  }

  .insp-all-item :global(.insp-all-item-icon) {
    flex: 0 0 auto;
    margin-top: 2px;
    color: var(--text-muted);
  }

  .insp-all-item.active :global(.insp-all-item-icon) {
    color: var(--accent-text);
  }

  .insp-all-item-title {
    flex: 1;
    min-width: 0;
    color: var(--text-strong);
    font-size: var(--text-xs);
    font-weight: 500;
    line-height: 1.35;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    word-break: break-word;
  }

  .insp-all-item-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    padding-left: 19px;
  }

  .insp-all-item-time {
    margin-left: auto;
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .insp-content-col {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    background: var(--bg-chat);
    overflow: hidden;
  }

  /* Full-bleed flexible content canvas */
  .insp-body {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    overflow-y: auto;
    background: var(--bg-chat);
  }

  .insp-failure {
    flex: none;
    padding: 10px 20px 0;
    background: var(--bg-chat);
  }

  .insp-body.is-bleed {
    overflow: hidden;
  }

  .insp-body.is-diff {
    padding: 12px 20px 28px;
  }

  .insp-doc-scroll {
    width: 100%;
    max-width: 860px;
    margin: 0 auto;
    padding: 28px 36px 44px;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    min-width: 0;
  }

  .insp-guide-wrap {
    width: 100%;
    max-width: 1120px;
    margin: 0 auto;
    padding: 18px 28px 36px;
    min-width: 0;
  }

  .insp-steer-wrap {
    flex: 0 0 auto;
    padding: 12px 20px 18px;
    background: var(--bg-chat);
  }

  .insp-steer-inner {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
    max-width: 680px;
    margin: 0 auto;
  }

  .insp-msg-atts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .insp-att-img-btn,
  .insp-att-file {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
    max-width: 220px;
  }

  .insp-att-img-btn {
    cursor: pointer;
  }

  .insp-att-img-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .insp-att-img-btn span,
  .insp-att-file span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .insp-att-thumb {
    width: 18px;
    height: 18px;
    border-radius: 3px;
    object-fit: cover;
    flex: 0 0 auto;
  }

  .insp-center {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    padding: var(--space-5);
  }

  .insp-md {
    font-size: var(--text-base);
    line-height: 1.6;
    min-width: 0;
  }

  .insp-url {
    display: inline-flex;
    align-items: center;
    align-self: flex-start;
    gap: 6px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent-text);
    font: inherit;
    font-size: var(--text-xs);
    text-align: left;
    text-decoration: underline;
    word-break: break-all;
    cursor: pointer;
  }

  .insp-muted {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .insp-mono {
    font-family: var(--font-mono);
    word-break: break-all;
  }

  .insp-activity {
    width: 100%;
    max-width: 820px;
    margin: 0 auto;
    padding: 24px 28px 40px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
  }

  .insp-autonomy-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 12px;
    border: 1px solid var(--accent-border);
    border-radius: var(--radius-md);
    background: var(--accent-soft);
    color: var(--accent-text);
    font-size: var(--text-xs);
  }

  .insp-autonomy-copy {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .insp-autonomy-copy :global(svg) {
    flex: 0 0 auto;
  }

  .insp-loop-banner {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 9px 12px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    color: var(--text-primary);
    font-size: var(--text-xs);
  }

  .insp-loop-banner.is-active {
    border-color: var(--accent-border);
    background: var(--accent-soft);
  }

  .insp-loop-banner.is-passed {
    border-color: var(--success-border);
    background: var(--success-soft);
  }

  .insp-loop-banner.is-warn {
    border-color: var(--warning-border);
    background: var(--warning-soft);
  }

  .insp-loop-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .insp-loop-copy {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    min-width: 0;
    flex: 1 1 240px;
  }

  .insp-loop-copy :global(svg) {
    flex: 0 0 auto;
    margin-top: 2px;
    color: var(--text-secondary);
  }

  .insp-loop-banner.is-active .insp-loop-copy :global(svg) {
    color: var(--accent-text);
  }

  .insp-loop-banner.is-passed .insp-loop-copy :global(svg) {
    color: var(--success);
  }

  .insp-loop-banner.is-warn .insp-loop-copy :global(svg) {
    color: var(--warning);
  }

  .insp-loop-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .insp-loop-heading {
    color: var(--text-strong);
    font-weight: 600;
    line-height: 1.35;
  }

  .insp-loop-meta {
    color: var(--text-secondary);
    line-height: 1.4;
    overflow-wrap: anywhere;
  }

  .insp-loop-cmd {
    padding: 1px 5px;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
  }

  .insp-loop-actions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: 0 0 auto;
  }

  .insp-loop-check {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    padding-top: 6px;
    border-top: 1px solid var(--border-subtle);
  }

  .insp-loop-check-summary {
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
  }

  .insp-loop-output-toggle {
    padding: 2px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .insp-loop-output-toggle:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
  }

  .insp-loop-output-toggle:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .insp-loop-output {
    margin: 0;
    padding: 8px 10px;
    max-height: 220px;
    overflow: auto;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-sidebar);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    line-height: 1.45;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .insp-breakdown {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 20px 22px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-lg);
    background: var(--bg-elevated);
  }

  .insp-breakdown-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .insp-breakdown-title-wrap {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .insp-breakdown-eyebrow {
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
  }

  .insp-model-pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--bg-surface);
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 500;
  }

  .insp-model-pill.is-ai {
    border-color: var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .insp-breakdown-updating {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .insp-breakdown-headline {
    margin: 0;
    color: var(--text-strong);
    font-size: var(--text-md);
    font-weight: 600;
    line-height: 1.45;
    letter-spacing: -0.01em;
  }

  .insp-focus-strip {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 9px 12px;
    border: 1px solid var(--accent-border);
    border-radius: var(--radius-md);
    background: var(--accent-soft);
    color: var(--text-primary);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .insp-focus-strip.is-waiting {
    border-color: var(--warning-border, color-mix(in srgb, var(--warning) 35%, transparent));
    background: var(--warning-soft, color-mix(in srgb, var(--warning) 10%, transparent));
  }

  .insp-focus-label {
    flex: 0 0 auto;
    color: var(--accent-text);
    font-size: var(--text-2xs);
    font-weight: 600;
    letter-spacing: 0.03em;
    text-transform: uppercase;
  }

  .insp-focus-strip.is-waiting .insp-focus-label {
    color: var(--warning);
  }

  .insp-focus-text {
    flex: 1;
    min-width: 0;
    color: var(--text-primary);
  }

  .insp-timeline {
    display: flex;
    flex-direction: column;
    margin: 2px 0 0;
    padding: 0;
    list-style: none;
  }

  .insp-step {
    display: flex;
    align-items: stretch;
    gap: 12px;
  }

  .insp-step-rail {
    position: relative;
    flex: 0 0 18px;
    display: flex;
    flex-direction: column;
    align-items: center;
    padding-top: 2px;
  }

  .insp-step:not(:last-child) .insp-step-rail::after {
    content: '';
    flex: 1;
    width: 1px;
    margin-top: 4px;
    margin-bottom: 2px;
    background: var(--border-subtle);
  }

  .insp-step-node {
    width: 18px;
    height: 18px;
    border-radius: 50%;
    border: 1px solid var(--border-medium);
    background: var(--bg-surface);
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
  }

  .insp-step-node[data-status='done'] {
    border-color: var(--success-border, color-mix(in srgb, var(--success) 42%, transparent));
    background: var(--success-soft, color-mix(in srgb, var(--success) 12%, transparent));
    color: var(--success);
  }

  .insp-step-node[data-status='in_progress'] {
    border-color: var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .insp-step-node[data-status='blocked'] {
    border-color: var(--warning-border, color-mix(in srgb, var(--warning) 42%, transparent));
    background: var(--warning-soft, color-mix(in srgb, var(--warning) 12%, transparent));
    color: var(--warning);
  }

  .insp-step-node[data-status='failed'] {
    border-color: var(--danger-border, color-mix(in srgb, var(--danger) 42%, transparent));
    background: var(--danger-soft, color-mix(in srgb, var(--danger) 12%, transparent));
    color: var(--danger);
  }

  .insp-step-pulse {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent-text);
    animation: insp-pulse 1.5s ease-in-out infinite;
  }

  .insp-step-content {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding-bottom: 14px;
  }

  .insp-step:last-child .insp-step-content {
    padding-bottom: 0;
  }

  .insp-step-phase {
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .insp-step-phase[data-status='in_progress'] {
    color: var(--accent-text);
  }

  .insp-step-phase[data-status='blocked'] {
    color: var(--warning);
  }

  .insp-step-phase[data-status='failed'] {
    color: var(--danger);
  }

  .insp-step-summary {
    margin: 0;
    color: var(--text-primary);
    font-size: var(--text-sm);
    line-height: 1.5;
  }

  /* Subtle shimmer while Helium generates the initial breakdown */
  .insp-shimmer-wrap {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .insp-shimmer-timeline {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .insp-shimmer-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .insp-shimmer-dot {
    width: 16px;
    height: 16px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--bg-surface-hover);
  }

  .insp-shimmer-line {
    height: 12px;
    border-radius: 6px;
    background: linear-gradient(
      90deg,
      var(--bg-surface) 0%,
      var(--bg-surface-hover) 50%,
      var(--bg-surface) 100%
    );
    background-size: 200% 100%;
    animation: insp-shimmer 1.4s ease-in-out infinite;
  }

  .insp-shimmer-line.is-headline {
    height: 18px;
    width: 78%;
  }

  .insp-shimmer-line.is-step-1 {
    width: 86%;
  }

  .insp-shimmer-line.is-step-2 {
    width: 68%;
  }

  .insp-shimmer-line.is-step-3 {
    width: 54%;
  }

  .insp-shimmer-caption {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .insp-goal-bar {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 10px 14px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
  }

  .insp-goal-label {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .insp-activity-goal {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    line-height: 1.5;
  }

  .insp-raw-section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .insp-raw-toggle {
    display: inline-flex;
    align-items: center;
    align-self: flex-start;
    gap: 6px;
    height: 30px;
    padding: 0 11px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .insp-raw-toggle:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-primary);
  }

  .insp-raw-toggle:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .insp-raw-meta {
    margin-left: 2px;
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .insp-raw-body {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  :global(.insp-spin) {
    animation: insp-rotate 0.9s linear infinite;
  }

  @keyframes insp-shimmer {
    0% {
      background-position: 200% 0;
    }
    100% {
      background-position: -200% 0;
    }
  }

  @keyframes insp-pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.35;
    }
  }

  @keyframes insp-rotate {
    to {
      transform: rotate(360deg);
    }
  }

  .insp-live-card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 12px;
    border: 1px solid var(--success-border);
    border-radius: var(--radius-md);
    background: linear-gradient(var(--success-soft), var(--success-soft)) var(--bg-elevated);
  }

  .insp-live-head {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .insp-live-preview {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    line-height: 1.5;
    white-space: pre-wrap;
  }

  .insp-tool-list {
    display: flex;
    flex-direction: column;
    gap: 3px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .insp-tool-item {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    padding: 4px 8px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
  }

  .insp-tool-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .insp-msg-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .insp-msg {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 14px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
  }

  .insp-msg.assistant {
    background: var(--bg-elevated);
  }

  .insp-msg-role {
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 600;
    letter-spacing: 0.03em;
    text-transform: uppercase;
  }

  .insp-impact-stage {
    position: relative;
    display: flex;
    flex: 1;
    flex-direction: column;
    width: 100%;
    height: 100%;
    min-height: 0;
    overflow: hidden;
  }

  .insp-diff-filter-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin-bottom: 10px;
    padding: 7px 12px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--accent-soft) 55%, var(--bg-surface));
    color: var(--text-primary);
    font-size: var(--text-xs);
  }

  .insp-diff-filter-text {
    color: var(--text-secondary);
  }

  .insp-diff-filter-text strong {
    color: var(--text-strong);
    font-weight: 600;
  }

  .insp-diff-filter-clear {
    height: 22px;
    padding: 0 8px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .insp-diff-filter-clear:hover {
    background: var(--bg-surface-hover);
    border-color: var(--accent-border);
    color: var(--text-strong);
  }

  @media (max-width: 900px) {
    .insp-meta {
      display: none;
    }

    .insp-top-left {
      max-width: 170px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .insp-chip,
    .insp-all-item,
    .insp-thread-select,
    .insp-close-btn,
    .insp-raw-toggle {
      transition: none;
    }

    .insp-shimmer-line,
    .insp-step-pulse,
    :global(.insp-spin) {
      animation: none;
    }
  }
</style>
