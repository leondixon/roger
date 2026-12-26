<script lang="ts">
  import { untrack } from 'svelte';
  import { slide } from 'svelte/transition';
  import {
    AlertTriangle,
    ArrowUpCircle,
    ChevronDown,
    ChevronUp,
    Download,
    Flag,
    GitMerge,
    History,
    Loader2,
    Play,
    RefreshCw,
    RotateCcw,
    Settings,
    Cpu,
    Trash2,
    Upload,
    X
  } from 'lucide-svelte';
  import { api } from '../api';
  import { deriveAgentUpdateDisplay } from '../agentUpdates';
  import { deriveAppUpdateDisplay } from '../appUpdate';
  import { isEditableElement, shouldHandleGlobalPaste } from '../clipboardPaste';
  import { deriveDevBackendUpdateDisplay } from '../devBackendUpdate';
  import { registerEscapeLayer } from '../escapeStack';
  import { listenDismissClick, trackFileDrag } from '../fileDrag';
  import { buildOrbitWorld, selectOrbitTasks, signsByTask } from '../orbit25/world';
  import { formatCompactTaskModelLabel } from '../models';
  import { ms } from '../motion';
  import { loadPlainView, savePlainView } from '../plainView';
  import {
    CREW_BOT_DEFS,
    resolveCrewIdentities,
    type CrewThreadIdentity
  } from '../orchestratorCrew';
  import {
    describeGroupProgress,
    isWriterThread,
    isWaitingOnSubthreads,
    openSubthreads,
    shortSubthreadNames,
    subthreadState,
    subthreadStateLabel
  } from '../orchestratorSubthreads';
  import {
    HUD_TICK_INTERVAL_MS,
    THREAD_DOCK_SECTION_LABELS,
    THREAD_DOCK_SECTION_ORDER,
    THREAD_STEP_TONES,
    canCancelMerge,
    computeCardDeckStagePadding,
    computeSlackPanelLayout,
    computeThreadsDockLayout,
    computeThreadsDockMaxHeight,
    describeMergePill,
    describeTaskLoopBadge,
    formatThreadAge,
    hasSidePaneRoom,
    isComputePausedTask,
    isThreadStepSection,
    loadCollapsedThreadSections,
    saveCollapsedThreadSections,
    selectRecentEndedThreads,
    selectThreadsHudState,
    splitDockSections,
    threadStepsByTaskId,
    SLACK_PANEL_WIDTH,
    SLACK_PANEL_MIN_CANVAS_WIDTH,
    THREADS_DOCK_LIFTED_BOTTOM,
    THREADS_DOCK_EDGE_INSET,
    THREADS_DOCK_MAX_WIDTH,
    type ThreadDockSectionKey
  } from '../orchestratorThreadsHud';
  import { DECK_TONE_COLORS, deckCardTaskIds, deckCardThread } from '../orchestratorDeckCards';
  import { isLiveTaskStatus } from '../orchestratorActivity';
  import { repoIndexProjectSet } from '../orchestratorRetention';
  import { withStandingInNote } from '../providerLimits';
  import { buildVisibleProviderUsage, type UsageProviderId } from '../providerUsage';
  import {
    blockCandidates,
    formatWaitingLabel,
    isThreadBlocked,
    waitingBlockers
  } from '../threadBlocking';
  import { stripStatusRefs } from '../markdownInline';
  import { buildStandaloneChatHandoffPrompt } from '../orchestratorStandaloneChats';
  import { describeThreadStatus } from '../threadStatus';
  import { computeSelectionPopoverPosition } from '../inlineQuote';
  import {
    isOrbit25ViewMode,
    knownCanvasMode,
    resolveInitialViewMode,
    resolveLauncherProjectForRepoFilter,
    saveRepoNetworkViewMode,
    viewModeForCanvasSetting,
    type LiveTaskActivityInput,
    type RepoNetworkViewMode,
    type RepoViewFilter,
    type ThreadHoverSource
  } from '../repoDomainNetwork';
  import { store } from '../stores/app.svelte';
  import { computeStore } from '../stores/compute.svelte';
  import { linearPaneStore } from '../stores/linearPane.svelte';
  import { perfStore } from '../stores/perf.svelte';
  import {
    blockedCardKey,
    orchestratorStore,
    type OrchestratorInspectorTarget
  } from '../stores/orchestrator.svelte';
  import { slackThreadsStore } from '../stores/slackThreads.svelte';
  import { ticketManagerStore } from '../stores/ticketManager.svelte';
  import type {
    LinearIssue,
    OrchStandaloneChat,
    OrchTask,
    OrchTaskStatus,
    OrchestratorCanvasMode,
    TicketBatchSpawnItem
  } from '../types';
  import BrandLogo from './BrandLogo.svelte';
  import ComputeStrip from './orchestrator/ComputeStrip.svelte';
  import OrchestratorCardDeck from './orchestrator/OrchestratorCardDeck.svelte';
  import OrchestratorCardStrip from './orchestrator/OrchestratorCardStrip.svelte';
  import FlagWrongModelModal from './orchestrator/FlagWrongModelModal.svelte';
  import LinearIssuesPane from './orchestrator/LinearIssuesPane.svelte';
  import PerfReadout from './orchestrator/PerfReadout.svelte';
  import ProviderUsageStrip from './orchestrator/ProviderUsageStrip.svelte';
  import TicketWaveCard from './orchestrator/TicketWaveCard.svelte';
  import OrchestratorInspector from './orchestrator/OrchestratorInspector.svelte';
  import OrchestratorLauncherPill from './orchestrator/OrchestratorLauncherPill.svelte';
  import OrchestratorSelectionToolbar from './orchestrator/OrchestratorSelectionToolbar.svelte';
  import RepoDomainNetwork from './orchestrator/RepoDomainNetwork.svelte';
  import RogerOrbit25 from './orchestrator/RogerOrbit25.svelte';
  import SlackPanel from './orchestrator/SlackPanel.svelte';
  import StandaloneChatPane from './orchestrator/StandaloneChatPane.svelte';
  import ThreadContextMenu, {
    type ThreadContextAction
  } from './orchestrator/ThreadContextMenu.svelte';
  import ThreadPicker from './orchestrator/ThreadPicker.svelte';
  import { isMac } from './shell/platform';
  import { Badge, Banner, Button, IconButton, Spinner } from './ui';
  import {
    isAutoFixTask,
    secondaryTicketId,
    threadDisplayTitle,
    threadLabel,
    threadTicketId
  } from '../orchestratorAssignments';

  let {
    anchorToasts = false
  }: {
    /** Anchor app toasts directly above the launcher pill instead of bottom-right. */
    anchorToasts?: boolean;
  } = $props();

  let busyTaskId = $state<string | null>(null);
  let jumpCardKey = $state<string | null>(null);
  let hoveredCrewTaskId = $state<string | null>(null);
  let threadContextMenu = $state<{
    task: OrchTask;
    x: number;
    y: number;
    triggerEl: HTMLElement | null;
  } | null>(null);
  let flaggingTask = $state<OrchTask | null>(null);
  let blockPicker = $state<{
    taskId: string;
    anchorEl: HTMLElement | null;
    selectedIds: string[];
  } | null>(null);
  let hoveredTaskSource = $state<ThreadHoverSource>('dock');
  const THREAD_HOVER_CLEAR_DELAY_MS = 100;
  let hoverClearTimer: ReturnType<typeof setTimeout> | null = null;
  let networkRepoFilter = $state<RepoViewFilter>('auto');

  function isHoverTrackableTask(task: OrchTask | undefined): boolean {
    return Boolean(
      task &&
        (task.status === 'running' ||
          task.status === 'needs_decision' ||
          task.status === 'needs_approval')
    );
  }

  function cancelHoverClearTimer() {
    if (hoverClearTimer) {
      clearTimeout(hoverClearTimer);
      hoverClearTimer = null;
    }
  }

  function handleThreadHover(
    taskId: string | null,
    source: ThreadHoverSource = 'dock',
    options?: { expectedTaskId?: string; immediate?: boolean }
  ) {
    cancelHoverClearTimer();
    if (taskId) {
      hoveredCrewTaskId = taskId;
      hoveredTaskSource = source;
      return;
    }
    if (options?.expectedTaskId && hoveredCrewTaskId !== options.expectedTaskId) {
      return;
    }
    if (options?.immediate || source !== 'dock') {
      hoveredCrewTaskId = null;
      return;
    }
    const expected = options?.expectedTaskId ?? hoveredCrewTaskId;
    hoverClearTimer = setTimeout(() => {
      hoverClearTimer = null;
      if (!expected || hoveredCrewTaskId === expected) {
        hoveredCrewTaskId = null;
      }
    }, THREAD_HOVER_CLEAR_DELAY_MS);
  }
  let dragOver = $state(false);
  let canvasEl = $state<HTMLElement | null>(null);
  let canvasWidth = $state(0);
  let canvasHeight = $state(0);
  let launcherHeight = $state(0);
  let dockEl = $state<HTMLElement | null>(null);
  let dockHeight = $state(0);
  let nowMs = $state(Date.now());
  const blockPickerCandidates = $derived(
    blockPicker
      ? blockCandidates(
          orchestratorStore.tasks,
          blockPicker.taskId,
          orchestratorStore.acknowledgedTaskIds,
          nowMs
        )
      : []
  );
  let stageEl = $state<HTMLDivElement | null>(null);
  let modalShellEl = $state<HTMLDivElement | null>(null);
  let modalBodyEl = $state<HTMLDivElement | null>(null);
  let deckRef = $state<ReturnType<typeof OrchestratorCardDeck> | undefined>();
  let launcherRef = $state<ReturnType<typeof OrchestratorLauncherPill> | undefined>();
  let inspectorRef = $state<ReturnType<typeof OrchestratorInspector> | undefined>();

  interface ActiveCardSelection {
    text: string;
    source: 'card' | 'modal';
    hasCardFollowup: boolean;
    canSideChat: boolean;
    sourceLabel: string | null;
    planHeading: string | null;
    top: number;
    left: number;
  }
  let activeSelection = $state<ActiveCardSelection | null>(null);

  const modKey = $derived(isMac ? '⌘' : 'Ctrl+');
  const canvasMode = $derived(knownCanvasMode(store.settings.orchestrator_canvas_mode));
  let canvasViewMode = $state<RepoNetworkViewMode>(resolveInitialViewMode(untrack(() => canvasMode)));
  let lastCanvasMode: OrchestratorCanvasMode | null = null;
  const isOrbit25 = $derived(isOrbit25ViewMode(canvasViewMode));
  const isOrbitLight = $derived(canvasViewMode === 'orbit25light');
  let isPlain = $state(loadPlainView());

  function togglePlain() {
    isPlain = !isPlain;
    savePlainView(isPlain);
  }

  const deckCards = $derived(orchestratorStore.deckCards);
  const isCanvasShown = $derived(isOrbit25 || deckCards.length === 0);
  const isNetworkCanvasActive = $derived(
    orchestratorStore.loaded && !orchestratorStore.error && isCanvasShown
  );
  const workingTasks = $derived(orchestratorStore.runningTasks);
  const workingCount = $derived(orchestratorStore.liveTasks.length);
  const pausedCount = $derived(orchestratorStore.pausedTasks.length);
  const liveActivityInputByTask = $derived.by((): Record<string, LiveTaskActivityInput> => {
    const out: Record<string, LiveTaskActivityInput> = {};
    for (const [tid, live] of Object.entries(orchestratorStore.liveActivity)) {
      out[tid] = {
        activity: live.activity,
        toolCalls: live.toolCalls,
        modifiedFiles: orchestratorStore.taskModifiedFiles[tid] ?? [],
        addedFiles: orchestratorStore.taskAddedFiles[tid] ?? []
      };
    }
    for (const [tid, files] of Object.entries(orchestratorStore.taskModifiedFiles)) {
      if (!out[tid]) {
        out[tid] = {
          activity: orchestratorStore.taskById[tid]?.current_activity ?? '',
          toolCalls: [],
          modifiedFiles: files,
          addedFiles: orchestratorStore.taskAddedFiles[tid] ?? []
        };
      }
    }
    for (const [tid, files] of Object.entries(orchestratorStore.taskAddedFiles)) {
      if (!out[tid]) {
        out[tid] = {
          activity: orchestratorStore.taskById[tid]?.current_activity ?? '',
          toolCalls: [],
          modifiedFiles: [],
          addedFiles: files
        };
      }
    }
    return out;
  });
  const mergeQueuedCount = $derived(orchestratorStore.mergeQueuedTasks.length);
  const cardCount = $derived(deckCards.length);
  const orchChatId = $derived(orchestratorStore.chat?.id ?? null);
  const orchMessages = $derived(orchChatId ? store.getChatMessages(orchChatId) : []);
  const orchStream = $derived(orchChatId ? store.getChatStream(orchChatId) : null);
  const isDispatching = $derived(
    orchestratorStore.dispatchSubmitting ||
      Boolean(orchStream) ||
      Boolean(orchChatId && store.getQueuedMessages(orchChatId).length > 0)
  );

  // why: not gated on an idle chat, or an answer would wait for every queued question to finish.
  $effect(() => {
    const turns = orchestratorStore.pendingReplyTurns;
    const messages = orchMessages;
    if (turns.length === 0) return;
    untrack(() => {
      orchestratorStore.reconcilePendingReplies(messages);
    });
  });

  let previousCrewIdentities: Record<string, CrewThreadIdentity> = {};
  const crewIdentities = $derived.by(() => {
    const next = resolveCrewIdentities(
      [...new Set([...workingTasks, ...threadsHud.all.attention].map((t) => t.id))],
      previousCrewIdentities
    );
    previousCrewIdentities = next;
    return next;
  });

  const hoveredCrewIdentity = $derived(
    hoveredCrewTaskId ? (crewIdentities[hoveredCrewTaskId] ?? null) : null
  );

  const cardKeyByTaskId = $derived.by(() => {
    const map: Record<string, string> = {};
    for (const card of deckCards) {
      // why: Opening it must not move the thread out of Blocked into a step section.
      if (card.kind === 'blocked') continue;
      for (const tid of deckCardTaskIds(card)) map[tid] ??= card.key;
    }
    return map;
  });

  // why: Results the user did not pick are only listed in History, under a parent that may still be here.
  const hasClosedSubthreads = $derived(
    Object.values(orchestratorStore.subthreadsByParent).some(
      (subs) => openSubthreads(subs).length < subs.length
    )
  );

  let foldedParents = $state<Record<string, boolean>>({});

  function dockSubthreads(parent: OrchTask): OrchTask[] {
    const subs = orchestratorStore.subthreadsByParent[parent.id] ?? [];
    return dockView === 'history' ? subs : openSubthreads(subs);
  }

  // why: On the canvas a sub-thread's robot is on its own, so it carries its parent's name.
  const canvasTasks = $derived.by(() => {
    const labels: Record<string, string> = {};
    for (const [parentId, subs] of Object.entries(orchestratorStore.subthreadsByParent)) {
      const parentTitle = orchestratorStore.taskById[parentId].title;
      for (const [id, name] of Object.entries(shortSubthreadNames(subs))) {
        labels[id] = `${parentTitle}: ${name}`;
      }
    }
    return orchestratorStore.tasks.map((t) => (labels[t.id] ? { ...t, title: labels[t.id] } : t));
  });

  const threadsHud = $derived(
    selectThreadsHudState(orchestratorStore.topLevelTasks, {
      nowMs,
      cardTaskIds: cardKeyByTaskId
    })
  );

  const pillCounts = $derived(
    [
      { kind: 'warn', count: cardCount, label: `${cardCount} ${cardCount === 1 ? 'card' : 'cards'}` },
      { kind: 'live', count: workingCount, label: `${workingCount} working` },
      {
        kind: 'queued',
        count: threadsHud.all.queued.length,
        label: `${threadsHud.all.queued.length} queued`
      },
      {
        kind: 'blocked',
        count: threadsHud.all.blocked.length,
        label: `${threadsHud.all.blocked.length} blocked`
      },
      { kind: 'paused', count: pausedCount, label: `${pausedCount} paused` },
      { kind: 'merge', count: mergeQueuedCount, label: `${mergeQueuedCount} merge queued` }
    ].filter((entry) => entry.count > 0)
  );

  const dockLayout = $derived(computeThreadsDockLayout(canvasWidth));
  const dockView = $derived(orchestratorStore.threadsDockView);
  const dockViewExpanded = $derived(dockView !== 'recent');
  const perfStripStyle = $derived(store.settings.performance_strip_style ?? 'chips');
  let dockQueuedOnly = $state(false);
  const showQueuedFilter = $derived(perfStripStyle === 'compact' && dockView === 'recent');
  const queuedFilterActive = $derived(showQueuedFilter && dockQueuedOnly);
  const visibleSectionOrder = $derived(
    queuedFilterActive ? (['queued'] as const) : THREAD_DOCK_SECTION_ORDER
  );
  const displayedGroups = $derived(dockView === 'history' ? threadsHud.all : threadsHud.visible);
  const displayedSections = $derived(
    splitDockSections(displayedGroups, threadStepsByTaskId(deckCards))
  );
  let collapsedSections = $state(loadCollapsedThreadSections());

  function toggleSection(section: ThreadDockSectionKey) {
    collapsedSections = collapsedSections.includes(section)
      ? collapsedSections.filter((key) => key !== section)
      : [...collapsedSections, section];
    saveCollapsedThreadSections(collapsedSections);
  }
  const endedThreadsInWindow = $derived(
    selectRecentEndedThreads(threadsHud.all.ended, nowMs, {})
  );
  const recentEndedThreads = $derived(
    selectRecentEndedThreads(
      threadsHud.all.ended,
      nowMs,
      orchestratorStore.dismissedEndedTasks
    )
  );
  const isDockPanelOpen = $derived(orchestratorStore.threadsDockExpanded);
  const isNarrowOverlayOpen = $derived(dockLayout.narrow && orchestratorStore.threadsDrawerOpen);
  const activeDockWidth = $derived(
    dockViewExpanded ? dockLayout.expandedDockWidth : dockLayout.dockWidth
  );
  const isDockLifted = $derived(
    dockViewExpanded ? dockLayout.liftExpandedDockAboveLauncher : dockLayout.liftDockAboveLauncher
  );
  const linearInline = $derived(hasSidePaneRoom(canvasWidth));
  const linearOpen = $derived(
    linearInline ? !linearPaneStore.paneCollapsed : linearPaneStore.drawerOpen
  );
  const linearInlineOpen = $derived(linearInline && linearOpen);
  const slackConfigured = $derived(store.externalStatus?.slack.configured ?? false);
  const threadsPillReach = $derived(
    (dockLayout.liftPillAboveLauncher ? 86 : THREADS_DOCK_EDGE_INSET) + 28
  );
  const slackLayout = $derived(
    computeSlackPanelLayout({
      canvasWidth,
      canvasHeight,
      dockReach:
        isDockPanelOpen && !isNarrowOverlayOpen
          ? dockHeight + (isDockLifted ? THREADS_DOCK_LIFTED_BOTTOM : THREADS_DOCK_EDGE_INSET)
          : threadsPillReach,
      launcherReach: launcherHeight
    })
  );
  const dockMaxHeight = $derived(
    computeThreadsDockMaxHeight({
      canvasHeight,
      lifted: isDockLifted,
      slack:
        !slackConfigured || isNarrowOverlayOpen
          ? 'none'
          : slackThreadsStore.wantsInlinePanel && canvasWidth >= SLACK_PANEL_MIN_CANVAS_WIDTH
            ? 'panel'
            : 'pill'
    })
  );
  const slackInlineOpen = $derived(
    slackConfigured && slackLayout.inline && slackThreadsStore.isOpen
  );
  const rightPaneWidth = $derived(
    Math.max(
      isDockPanelOpen && !isNarrowOverlayOpen ? activeDockWidth : 0,
      slackInlineOpen ? SLACK_PANEL_WIDTH : 0
    )
  );
  let deckCompareWide = $state(false);
  const stagePadding = $derived(
    computeCardDeckStagePadding(
      canvasWidth,
      rightPaneWidth,
      deckCards.length > 0 && rightPaneWidth > 0,
      deckCards.length > 0 && linearInlineOpen ? THREADS_DOCK_MAX_WIDTH : 0,
      deckCompareWide ? 1240 : undefined
    )
  );
  const CARD_STRIP_ROW_MIN_CANVAS = 1480;
  const LIFTED_CHROME_REACH = 156;

  let isDeckOpen = $state(false);

  const isDeckShown = $derived(isOrbit25 && isDeckOpen && deckCards.length > 0);
  const activeDeckTaskId = $derived(
    deckCards.find((c) => c.key === orchestratorStore.activeCardKey)?.task?.id ?? null
  );
  const openCardTaskIds = $derived.by(() => {
    const card =
      !isCanvasShown || isDeckShown
        ? deckCards.find((c) => c.key === orchestratorStore.activeCardKey)
        : undefined;
    return new Set(card ? [...deckCardTaskIds(card), deckCardThread(card)?.id] : []);
  });
  const replyCardKey = $derived(deckCards.find((c) => c.kind === 'reply')?.key ?? null);
  const standaloneChats = $derived(orchestratorStore.openStandaloneChats);
  const activeStandaloneChat = $derived(orchestratorStore.activeStandaloneChat);
  const standaloneChatOpen = $derived(orchestratorStore.standaloneChatOpen);
  const orbitRepos = $derived(
    [...store.projects].sort((a, b) => a.created_at.localeCompare(b.created_at))
  );
  const orbitThreads = $derived(
    selectThreadsHudState(
      selectOrbitTasks(canvasTasks, orchestratorStore.taskById, cardKeyByTaskId),
      { nowMs, cardTaskIds: cardKeyByTaskId }
    )
  );
  const orbitWorld = $derived(
    buildOrbitWorld({ repos: orbitRepos, groups: orbitThreads.visible, signs: signsByTask(deckCards) })
  );
  const orbitSideInset = $derived.by(() => {
    const width = Math.max(rightPaneWidth, linearInlineOpen ? THREADS_DOCK_MAX_WIDTH : 0);
    return width > 0 ? width + 32 : 0;
  });

  // why: the canvas is unmounted while cards cover it, so Settings changes are followed here too.
  $effect(() => {
    const next = canvasMode;
    if (!store.ready || next === lastCanvasMode) return;
    untrack(() => {
      canvasViewMode =
        lastCanvasMode === null
          ? resolveInitialViewMode(next)
          : viewModeForCanvasSetting(next, canvasViewMode);
      if (lastCanvasMode !== null) saveRepoNetworkViewMode(canvasViewMode);
      lastCanvasMode = next;
    });
  });

  function putCardsAway() {
    jumpCardKey = null;
    orchestratorStore.activeCardKey = null;
    isDeckOpen = false;
  }

  $effect(() => {
    if (!isOrbitLight) return;
    return untrack(() => {
      const wasOpen = {
        threads: !orchestratorStore.threadsDockCollapsed,
        linear: !linearPaneStore.paneCollapsed,
        slack: !slackThreadsStore.paneCollapsed
      };
      orchestratorStore.threadsDockCollapsed = true;
      linearPaneStore.paneCollapsed = true;
      slackThreadsStore.paneCollapsed = true;
      return () => {
        if (wasOpen.threads) orchestratorStore.threadsDockCollapsed = false;
        if (wasOpen.linear) linearPaneStore.paneCollapsed = false;
        if (wasOpen.slack) slackThreadsStore.paneCollapsed = false;
      };
    });
  });

  // why: the strip unmounts on open, so its buttons never report the pointer leaving.
  function openCardFromStrip(cardKey: string) {
    handleThreadHover(null, 'canvas', { immediate: true });
    jumpToThreadCard(cardKey);
  }

  function openThreadFromOrbit(taskId: string) {
    const cardKey = cardKeyByTaskId[taskId];
    if (cardKey) jumpToThreadCard(cardKey);
    else openLogsModal(taskId);
  }

  function orbitThreadStatus(taskId: string): string {
    const task = orchestratorStore.taskById[taskId];
    return task ? describeThreadStatus(task).label : '';
  }

  $effect(() => {
    const key = jumpCardKey ?? orchestratorStore.activeCardKey;
    const wanted = isOrbit25 && key !== null && deckCards.some((c) => c.key === key);
    if (wanted) isDeckOpen = true;
  });

  $effect(() => {
    if (!isDeckShown) isDeckOpen = false;
  });

  $effect(() => {
    if (!isDeckShown) return;
    return untrack(() =>
      registerEscapeLayer('orbit25-cards', () => {
        const focused = document.activeElement;
        if (isEditableElement(focused) && focused instanceof HTMLElement) {
          focused.blur();
          return false;
        }
        putCardsAway();
      })
    );
  });

  const recentCompletedCount = $derived(
    threadsHud.visible.completed.length + threadsHud.visible.ended.length
  );
  const agentUpdate = $derived(
    deriveAgentUpdateDisplay(store.agentUpdates?.agents, store.updatingAgents)
  );
  const appUpdate = $derived(deriveAppUpdateDisplay(store.appUpdate));
  const devBackendUpdate = $derived(deriveDevBackendUpdateDisplay(store.devBackendStatus));
  const UPDATE_PILL_MIN_CANVAS_WIDTH = 1390;
  const liftBottomLeft = $derived(
    dockLayout.liftPillAboveLauncher ||
      (canvasWidth < UPDATE_PILL_MIN_CANVAS_WIDTH &&
        Boolean(appUpdate || agentUpdate || devBackendUpdate))
  );
  const usageItems = $derived(
    buildVisibleProviderUsage({
      integrations: store.integrations,
      claudeUsage: store.claudeUsage,
      claudeLoading: store.claudeUsageLoading,
      claudeError: store.claudeUsageError,
      antigravityUsage: store.antigravityUsage,
      antigravityLoading: store.antigravityUsageLoading,
      antigravityError: store.usageError,
      nowMs
    })
  );

  // Lightweight 15s ticker so completed threads age out right after 5 minutes without a reload.
  $effect(() => {
    const id = setInterval(() => {
      nowMs = Date.now();
    }, HUD_TICK_INTERVAL_MS);
    return () => clearInterval(id);
  });

  // Keep store dock responsiveness flags synced so ⌘\ and titlebar toggle behave identically on wide & narrow viewports.
  $effect(() => {
    orchestratorStore.threadsDockNarrow = dockLayout.narrow;
    orchestratorStore.threadsDockHasRecent = threadsHud.visibleCount > 0;
  });

  $effect(() => {
    return () => {
      orchestratorStore.threadsDockNarrow = false;
      orchestratorStore.threadsDockHasRecent = false;
    };
  });

  $effect(() => {
    if (canvasWidth <= 0) return;
    linearPaneStore.inline = linearInline;
    if (linearInline) linearPaneStore.drawerOpen = false;
  });

  $effect(() => {
    if (canvasWidth <= 0 || canvasHeight <= 0) return;
    slackThreadsStore.inline = slackLayout.inline;
    if (slackLayout.inline) slackThreadsStore.drawerOpen = false;
  });

  // Only one overlay at a time.
  $effect(() => {
    if (!orchestratorStore.threadsDrawerOpen) return;
    linearPaneStore.drawerOpen = false;
    slackThreadsStore.drawerOpen = false;
  });

  $effect(() => {
    if (linearPaneStore.drawerOpen) slackThreadsStore.drawerOpen = false;
  });

  $effect(() => {
    const el = dockEl;
    if (!el) return;
    const observer = new ResizeObserver(() => (dockHeight = el.offsetHeight));
    observer.observe(el);
    return () => observer.disconnect();
  });

  $effect(() => {
    const configured = slackConfigured;
    const version = store.slackConfigVersion;
    if (!store.externalStatus) return;
    untrack(() => slackThreadsStore.configure(configured, version));
  });

  $effect(() => untrack(() => slackThreadsStore.start()));

  $effect(() => {
    const onScreen =
      slackConfigured && slackThreadsStore.isOpen && !orchestratorStore.modalTarget;
    untrack(() => slackThreadsStore.setOnScreen(onScreen));
  });

  // Runs on mount and again when the API key changes; the store drops data older than the key.
  $effect(() => {
    void store.externalConfigVersion;
    if (!store.ready) return;
    untrack(() => void linearPaneStore.refresh());
  });

  $effect(() => {
    const refreshOnReturn = () => {
      if (document.visibilityState === 'visible' && store.ready) {
        void linearPaneStore.refresh();
        store.refreshUsageOnFocus();
      }
    };
    window.addEventListener('focus', refreshOnReturn);
    document.addEventListener('visibilitychange', refreshOnReturn);
    return () => {
      window.removeEventListener('focus', refreshOnReturn);
      document.removeEventListener('visibilitychange', refreshOnReturn);
      linearPaneStore.drawerOpen = false;
    };
  });

  $effect(() => {
    const projectSet = repoIndexProjectSet(store.projects);
    if (!store.ready) return;
    untrack(() => orchestratorStore.syncRepoIndexes(projectSet));
  });

  // Lightweight periodic worktree modified-file refresh while active threads run on the ambient canvas.
  $effect(() => {
    if (deckCards.length > 0 || workingCount === 0) return;
    const hasWorktreeTask = workingTasks.some((t) => Boolean(t.worktree_path));
    if (!hasWorktreeTask) return;
    void orchestratorStore.refreshRepoActivity();
    const id = setInterval(() => {
      void orchestratorStore.refreshRepoActivity();
    }, 8_000);
    return () => clearInterval(id);
  });

  // Clear hover if the highlighted thread is no longer live/waiting or the dock closes.
  $effect(() => {
    if (!hoveredCrewTaskId) return;
    const isShown = isOrbit25
      ? orbitWorld.bots.some((b) => b.taskId === hoveredCrewTaskId)
      : isHoverTrackableTask(orchestratorStore.taskById[hoveredCrewTaskId]);
    if (
      !isCanvasShown ||
      (!isDockPanelOpen && hoveredTaskSource === 'dock') ||
      !isShown
    ) {
      cancelHoverClearTimer();
      hoveredCrewTaskId = null;
    }
  });

  // Load saved routing refinements once so flagged thread indicators stay synced across reloads.
  $effect(() => {
    if (!orchestratorStore.loaded || orchestratorStore.routingFeedbackLoaded) return;
    void orchestratorStore.loadRoutingFeedback().catch(() => {
      // Non-critical background hydration
    });
  });

  $effect(() => {
    return () => cancelHoverClearTimer();
  });

  // Escape collapses an expanded dock view back to the compact bottom-right dock.
  $effect(() => {
    if (!showQueuedFilter && dockQueuedOnly) dockQueuedOnly = false;
  });

  $effect(() => {
    if (!ticketManagerStore.cardOpen) return;
    return untrack(() =>
      registerEscapeLayer('orch-ticket-wave-card', () => ticketManagerStore.closeWaveCard())
    );
  });

  $effect(() => {
    if (!dockViewExpanded) return;
    return untrack(() =>
      registerEscapeLayer('orch-threads-history', () => {
        orchestratorStore.threadsDockView = 'recent';
      })
    );
  });

  function isActiveStatus(status: OrchTaskStatus): boolean {
    return (
      status === 'queued' ||
      status === 'running' ||
      status === 'paused' ||
      status === 'needs_decision' ||
      status === 'needs_approval'
    );
  }

  function canBlockThread(task: OrchTask): boolean {
    if (task.parent_task_id || task.status === 'shipping' || task.merge_in_progress) return false;
    if (task.status === 'completed') return !task.merged_at && !task.acknowledged_at;
    return task.status !== 'failed' && task.status !== 'cancelled';
  }

  function blockedRowDetail(task: OrchTask): string {
    const waiting = formatWaitingLabel(task);
    if (isLiveTaskStatus(task.status)) {
      return `Finishing its turn, then ${waiting[0].toLowerCase()}${waiting.slice(1)}`;
    }
    const failed = waitingBlockers(task).find(
      (b) => orchestratorStore.taskById[b.task_id]?.status === 'failed'
    );
    return failed ? `${failed.title} failed` : waiting;
  }

  function liveActivityText(task: OrchTask): string | null {
    return orchestratorStore.liveActivity[task.id]?.activity || task.current_activity || null;
  }

  function threadRowTooltip(task: OrchTask): string {
    const shiftHint = 'Shift+Click to attach';
    const name = [
      threadLabel(task, store.projectPrefixById),
      secondaryTicketId(task, store.projectPrefixById)
    ]
      .filter(Boolean)
      .join(' · ');
    if (isThreadBlocked(task)) {
      return `${name} — Blocked. ${blockedRowDetail(task)} · ${shiftHint}`;
    }
    const mergePill = describeMergePill(task);
    if (mergePill) {
      return `${name} — ${mergePill.title} · ${shiftHint}`;
    }
    if (cardKeyByTaskId[task.id]) {
      return `${name} — Click to open card · ${shiftHint}`;
    }
    const act = liveActivityText(task);
    if (act && (isLiveTaskStatus(task.status) || task.status === 'ready_to_ship')) {
      return `${name} — ${act} · ${shiftHint}`;
    }
    if (isWaitingOnSubthreads(task)) {
      return `${name} — Waiting for its sub-threads · ${shiftHint}`;
    }
    if (isComputePausedTask(task)) {
      return `${name} — ${task.queue_reason || 'Paused for compute — will resume automatically'} · ${shiftHint}`;
    }
    if (task.status === 'queued' && task.queue_reason) {
      return `${name} — ${task.queue_reason} · ${shiftHint}`;
    }
    if (task.status === 'paused' || task.status === 'queued') {
      return `${name} — ${act || 'Paused — click Resume to continue'} · ${shiftHint}`;
    }
    if (task.error && task.status === 'failed') {
      return `${name} — ${task.error} · ${shiftHint}`;
    }
    if (task.latest_summary) {
      return `${name} — ${task.latest_summary} · ${shiftHint}`;
    }
    return `${name} — Click to view activity · ${shiftHint}`;
  }

  function endedThreadDetail(task: OrchTask): string {
    const projectName = store.projects.find((p) => p.id === task.project_id)?.name;
    return [projectName, task.status === 'failed' ? task.error : null]
      .filter(Boolean)
      .map((part) => ` · ${part}`)
      .join('');
  }

  function openDockFromPill() {
    if (dockLayout.narrow) {
      orchestratorStore.threadsDrawerOpen = true;
    } else {
      orchestratorStore.threadsDockCollapsed = false;
    }
    if (threadsHud.visibleCount === 0 && threadsHud.hiddenCount > 0) {
      orchestratorStore.threadsDockView = 'history';
    }
  }

  function collapseDock() {
    orchestratorStore.threadsDockView = 'recent';
    if (dockLayout.narrow) {
      orchestratorStore.threadsDrawerOpen = false;
    } else {
      orchestratorStore.threadsDockCollapsed = true;
    }
  }

  function openExpandModal(target: OrchestratorInspectorTarget) {
    if (!target) return;
    orchestratorStore.artifactsListOpen = false;
    orchestratorStore.modalTarget = target;
    if (target.kind === 'activity') {
      void orchestratorStore.loadTaskActivitySummary(target.taskId);
      void orchestratorStore.loadTaskDetail(target.taskId);
    } else if (target.kind === 'run') {
      void orchestratorStore.loadTaskTestRun(target.taskId);
    } else if (
      target.kind === 'impact' &&
      !orchestratorStore.repoIndexesLoaded &&
      !orchestratorStore.repoIndexesLoading
    ) {
      void orchestratorStore.loadRepoIndexes();
    }
  }

  function openAllArtifactsModal(taskId: string) {
    orchestratorStore.openAllArtifacts(taskId);
  }

  function openLogsModal(taskId: string) {
    orchestratorStore.openModalTask(taskId, 'activity');
  }

  function attachThreadToLauncher(task: OrchTask) {
    if (dockLayout.narrow) {
      orchestratorStore.threadsDrawerOpen = false;
    }
    launcherRef?.attachThread(task, crewIdentities[task.id] ?? null);
  }

  function openLinearHeldThread(task: OrchTask, e: MouseEvent) {
    linearPaneStore.drawerOpen = false;
    handleThreadRowClick(task, e);
  }

  function startLinearIssue(issue: LinearIssue) {
    linearPaneStore.drawerOpen = false;
    launcherRef?.attachLinearIssue(issue);
  }

  function openLinearSettings() {
    linearPaneStore.drawerOpen = false;
    store.openSettings('integrations');
  }

  function openSlackSettings() {
    slackThreadsStore.drawerOpen = false;
    store.openSettings('integrations');
  }

  function openProviderSettings() {
    store.openSettings('providers');
  }

  function refreshProviderUsage(id: UsageProviderId) {
    if (id === 'claude') {
      void store.refreshClaudeUsage(true);
    } else {
      void store.refreshAntigravityUsage(true);
    }
  }

  function attachThreadById(taskId: string) {
    const task = orchestratorStore.taskById[taskId];
    if (task) attachThreadToLauncher(task);
  }

  function handleStartThreadFromStandaloneChat(chat: OrchStandaloneChat) {
    const prompt = buildStandaloneChatHandoffPrompt(chat);
    orchestratorStore.closeStandaloneChat();
    for (const item of chat.context_items) {
      if (item.kind === 'thread' && item.ref_id) {
        attachThreadById(item.ref_id);
      }
    }
    store.requestLauncher({ projectId: chat.project_id, text: prompt });
  }

  function handleNetworkRepoFilterChange(nextFilter: RepoViewFilter) {
    networkRepoFilter = nextFilter;
    const targetProjectId = resolveLauncherProjectForRepoFilter(
      nextFilter,
      store.projects.map((p) => p.id)
    );
    launcherRef?.setSelectedProjectId(targetProjectId);
  }

  function handleThreadRowClick(task: OrchTask, e: MouseEvent) {
    if (e.shiftKey) {
      e.preventDefault();
      e.stopPropagation();
      attachThreadToLauncher(task);
      return;
    }
    const cardKey = cardKeyByTaskId[task.id];
    if (cardKey) {
      jumpToThreadCard(cardKey);
      return;
    }
    if (isThreadBlocked(task)) {
      openBlockedCard(task);
      return;
    }
    if (dockLayout.narrow) {
      orchestratorStore.threadsDrawerOpen = false;
    }
    openLogsModal(task.id);
  }

  function openBlockedCard(task: OrchTask) {
    orchestratorStore.openBlockedCard(task.id);
    jumpToThreadCard(blockedCardKey(task.id));
  }

  function openThreadContextMenu(task: OrchTask, e: MouseEvent) {
    e.preventDefault();
    e.stopPropagation();
    const triggerEl = e.currentTarget instanceof HTMLElement ? e.currentTarget : null;
    threadContextMenu = {
      task,
      x: e.clientX,
      y: e.clientY,
      triggerEl
    };
  }

  function closeThreadContextMenu(restoreFocus: boolean) {
    const trigger = threadContextMenu?.triggerEl;
    threadContextMenu = null;
    if (restoreFocus && trigger?.isConnected) {
      trigger.focus();
    }
  }

  function openFlagWrongModel(task: OrchTask) {
    threadContextMenu = null;
    flaggingTask = orchestratorStore.taskById[task.id] ?? task;
  }

  function handleThreadContextAction(action: ThreadContextAction) {
    const target = threadContextMenu?.task;
    const anchorEl = threadContextMenu?.triggerEl ?? null;
    threadContextMenu = null;
    if (!target) return;
    const fresh = orchestratorStore.taskById[target.id] ?? target;
    switch (action) {
      case 'flag':
        openFlagWrongModel(fresh);
        break;
      case 'toggle_autonomy':
        void orchestratorStore
          .setTaskAutonomy(fresh.id, fresh.autonomy_mode === 'full' ? 'off' : 'full')
          .catch((err: unknown) => {
            store.showErrorToast(
              err instanceof Error ? err.message : 'Failed to update autonomous mode',
              { autoFix: false }
            );
          });
        break;
      case 'stop_loop_graceful':
        void orchestratorStore.stopTaskLoop(fresh.id, true).catch((err: unknown) => {
          store.showErrorToast(
            err instanceof Error ? err.message : 'Failed to stop loop after current pass',
            { autoFix: false }
          );
        });
        break;
      case 'stop_loop_now':
        void orchestratorStore.stopTaskLoop(fresh.id, false).catch((err: unknown) => {
          store.showErrorToast(err instanceof Error ? err.message : 'Failed to stop loop', {
            autoFix: false
          });
        });
        break;
      case 'open_activity':
        if (dockLayout.narrow) orchestratorStore.threadsDrawerOpen = false;
        openLogsModal(fresh.id);
        break;
      case 'attach':
        attachThreadToLauncher(fresh);
        break;
      case 'block':
        blockPicker = { taskId: fresh.id, anchorEl, selectedIds: [] };
        break;
      case 'cancel':
        void cancelThread(fresh);
        break;
      case 'delete':
        void deleteThread(fresh);
        break;
    }
  }

  function jumpToThreadCard(cardKey: string) {
    if (dockLayout.narrow) {
      orchestratorStore.threadsDrawerOpen = false;
    }
    orchestratorStore.closeModal();
    jumpCardKey = cardKey;
  }

  function toggleBlockPick(id: string) {
    if (!blockPicker) return;
    const { selectedIds } = blockPicker;
    blockPicker.selectedIds = selectedIds.includes(id)
      ? selectedIds.filter((other) => other !== id)
      : [...selectedIds, id];
  }

  function closeBlockPicker(restoreFocus = false) {
    const anchor = blockPicker?.anchorEl;
    blockPicker = null;
    if (restoreFocus && anchor?.isConnected) anchor.querySelector('button')?.focus();
  }

  async function confirmBlockPicker() {
    if (!blockPicker || busyTaskId) return;
    const { taskId, selectedIds } = blockPicker;
    busyTaskId = taskId;
    try {
      const blocked = await orchestratorStore.blockTask(taskId, selectedIds);
      store.showToast(`“${blocked.title}” is on hold`, { variant: 'success' });
      closeBlockPicker();
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to block thread', {
        autoFix: false
      });
    } finally {
      busyTaskId = null;
    }
  }

  async function cancelThread(task: OrchTask) {
    if (busyTaskId) return;
    busyTaskId = task.id;
    try {
      await orchestratorStore.cancelTask(task.id);
      store.showToast(`Cancelled “${task.title}”`);
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to cancel thread');
    } finally {
      busyTaskId = null;
    }
  }

  async function resumeThread(task: OrchTask) {
    if (busyTaskId) return;
    busyTaskId = task.id;
    try {
      await orchestratorStore.resumeTask(task.id);
      store.showToast(`Resumed “${task.title}”`, { variant: 'success' });
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to resume thread');
    } finally {
      busyTaskId = null;
    }
  }

  async function startQueuedNow(task: OrchTask) {
    if (busyTaskId) return;
    const resumed = isComputePausedTask(task);
    busyTaskId = task.id;
    try {
      await api.startQueuedTaskNow(task.id);
      await orchestratorStore.refresh();
      void computeStore.refresh();
      store.showToast(`${resumed ? 'Resumed' : 'Started'} “${task.title}”`, {
        variant: 'success'
      });
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to start queued thread', {
        autoFix: false
      });
    } finally {
      busyTaskId = null;
    }
  }

  async function startBlockedAnyway(task: OrchTask) {
    if (busyTaskId) return;
    busyTaskId = task.id;
    try {
      await orchestratorStore.unblockTask(task.id);
      void computeStore.refresh();
      store.showToast(`Started “${task.title}”`, { variant: 'success' });
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to start blocked thread', {
        autoFix: false
      });
    } finally {
      busyTaskId = null;
    }
  }

  async function handleSpawnTicketWave(items: TicketBatchSpawnItem[], serializeRelated: boolean) {
    try {
      const res = await ticketManagerStore.spawnBatch({
        items,
        serialize_related: serializeRelated
      });
      await orchestratorStore.refresh();
      void computeStore.refresh();
      const spawnedCount = res.spawned.length;
      const skippedCount = res.skipped.length;
      if (spawnedCount > 0 && skippedCount > 0) {
        store.showToast(
          `Queued ${spawnedCount} ${spawnedCount === 1 ? 'ticket' : 'tickets'} (${skippedCount} skipped)`,
          { variant: 'warning', autoFix: false }
        );
      } else if (spawnedCount > 0) {
        store.showToast(`Queued ${spawnedCount} ${spawnedCount === 1 ? 'ticket' : 'tickets'}`, {
          variant: 'success'
        });
      } else if (skippedCount > 0) {
        store.showToast(
          `Skipped ${skippedCount} ${skippedCount === 1 ? 'ticket' : 'tickets'}: ${res.skipped[0].reason}`,
          { variant: 'warning', autoFix: false }
        );
      }
      if (spawnedCount > 0) ticketManagerStore.closeWaveCard();
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to queue ticket wave', {
        autoFix: false
      });
    }
  }

  async function cancelQueuedMerge(task: OrchTask) {
    if (busyTaskId) return;
    busyTaskId = task.id;
    try {
      await orchestratorStore.cancelQueuedMerge(task.id);
      store.showToast(`Cancelled automatic merge for “${task.title}”`);
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to cancel queued merge');
    } finally {
      busyTaskId = null;
    }
  }

  async function showResults(task: OrchTask) {
    if (busyTaskId) return;
    busyTaskId = task.id;
    try {
      await orchestratorStore.showResults(task.id);
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to show the results');
    } finally {
      busyTaskId = null;
    }
  }

  async function deleteThread(task: OrchTask) {
    if (busyTaskId) return;
    busyTaskId = task.id;
    const subCount = orchestratorStore.subthreadsByParent[task.id]?.length ?? 0;
    try {
      await orchestratorStore.deleteTask(task.id);
      store.showToast(
        subCount > 0
          ? `Removed “${task.title}” and its ${subCount} sub-threads`
          : `Removed “${task.title}”`
      );
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to remove thread');
    } finally {
      busyTaskId = null;
    }
  }

  function retryLoad() {
    void orchestratorStore.refresh();
  }

  function modalHeaderTitle(): string {
    const t = orchestratorStore.modalTarget;
    if (!t) return 'Inspect';
    if (t.kind === 'artifact') {
      return orchestratorStore.artifactById[t.artifactId]?.title ?? 'Artifact';
    }
    if (t.kind === 'file') return `File — ${t.path}`;
    const taskTitle = orchestratorStore.taskById[t.taskId]?.title ?? 'Thread';
    if (t.kind === 'diff') return `Diff — ${taskTitle}`;
    if (t.kind === 'impact') return `Impact — ${taskTitle}`;
    if (t.kind === 'guide') return `Review guide — ${taskTitle}`;
    if (t.kind === 'run') {
      const label = orchestratorStore.taskTestRuns[t.taskId]?.label;
      return label ? `Run to test · ${label}` : `Run to test · ${taskTitle}`;
    }
    return `Activity — ${taskTitle}`;
  }

  function clearSelectionToolbar(clearBrowserSelection = false) {
    activeSelection = null;
    if (clearBrowserSelection && typeof window !== 'undefined') {
      window.getSelection()?.removeAllRanges();
    }
  }

  function updateSelectionToolbar() {
    if (!canvasEl) {
      activeSelection = null;
      return;
    }
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
      activeSelection = null;
      return;
    }
    const text = sel.toString().trim();
    if (!text) {
      activeSelection = null;
      return;
    }

    const range = sel.getRangeAt(0);
    const common = range.commonAncestorContainer;
    const inModal = Boolean(orchestratorStore.modalTarget && modalBodyEl?.contains(common));
    const inCard = Boolean(
      !orchestratorStore.modalTarget &&
        stageEl?.contains(common) &&
        (common instanceof HTMLElement ? common : common.parentElement)?.closest('.deck-card')
    );

    if (!inModal && !inCard) {
      activeSelection = null;
      return;
    }

    const anchorEl =
      sel.anchorNode instanceof HTMLElement ? sel.anchorNode : sel.anchorNode?.parentElement;
    if (
      !anchorEl ||
      isEditableElement(anchorEl) ||
      anchorEl.closest(
        '.selection-toolbar, .stage-bar, .card-foot, .deck-nav, .launcher-dock, .orch-bottom-left, .orch-settings-btn, .orch-update-pill, .dev-backend-pill, .threads-dock, .threads-pill, .linear-pane, .linear-pill, .linear-popover, .linear-filter-menu, .slack-panel, .slack-pill, .insp-topbar, .insp-all-rail, .insp-steer-wrap, .steer-box, .mermaid-canvas, .sh-terminal-pane, .sh-subbar, .plan-side-chat, .insp-side-chat'
      )
    ) {
      activeSelection = null;
      return;
    }

    const rect = range.getBoundingClientRect();
    if (rect.width === 0 && rect.height === 0) {
      activeSelection = null;
      return;
    }

    const containerEl = inModal ? modalShellEl : canvasEl;
    if (!containerEl) {
      activeSelection = null;
      return;
    }
    const containerRect = containerEl.getBoundingClientRect();
    const topClip = inModal ? 44 : 36;
    const bottomClip = inModal ? 56 : 36;
    if (rect.bottom < containerRect.top + topClip || rect.top > containerRect.bottom - bottomClip) {
      activeSelection = null;
      return;
    }

    const hasCardFollowup = inModal ? Boolean(inspectorRef) : Boolean(deckRef?.hasActiveCardFollowup());
    const canSideChat = inModal
      ? Boolean(inspectorRef?.canSideChat())
      : inCard && Boolean(deckRef?.isActiveCardPendingPlan());
    const popoverWidth = canSideChat ? 296 : hasCardFollowup ? 196 : 92;
    const pos = computeSelectionPopoverPosition(rect, containerRect, {
      width: popoverWidth,
      height: 36
    });
    const sourceLabel = inModal ? modalHeaderTitle() : (deckRef?.activeCardTitle() ?? 'Card');
    const startEl =
      range.startContainer instanceof Element
        ? range.startContainer
        : range.startContainer.parentElement;
    let planHeading =
      startEl?.closest('[data-plan-section]')?.getAttribute('data-plan-heading') ?? null;
    if (!planHeading && inModal && startEl && modalBodyEl) {
      const headings = Array.from(modalBodyEl.querySelectorAll<HTMLElement>('h1, h2, h3, h4, h5, h6'));
      for (const h of headings) {
        const docPos = h.compareDocumentPosition(startEl);
        if (docPos & Node.DOCUMENT_POSITION_FOLLOWING || h.contains(startEl)) {
          const txt = h.textContent?.trim();
          if (txt) planHeading = txt;
        }
      }
    }
    activeSelection = {
      text,
      source: inModal ? 'modal' : 'card',
      hasCardFollowup,
      canSideChat,
      sourceLabel,
      planHeading,
      top: pos.top,
      left: pos.left
    };
  }

  function handleQuotePrimary() {
    if (!activeSelection) return;
    const { text, source, hasCardFollowup, sourceLabel, planHeading } = activeSelection;
    clearSelectionToolbar(true);
    if (source === 'modal' && inspectorRef) {
      inspectorRef.insertQuote(text, sourceLabel);
      return;
    }
    if (
      source === 'card' &&
      hasCardFollowup &&
      deckRef?.quoteIntoActiveCard(text, sourceLabel, planHeading)
    ) {
      return;
    }
    launcherRef?.insertQuote(text, sourceLabel);
  }

  function handleSideChat() {
    if (!activeSelection) return;
    const { text, source, sourceLabel, planHeading } = activeSelection;
    clearSelectionToolbar(true);
    if (source === 'modal' && inspectorRef) {
      void inspectorRef.quoteInSideChat({
        kind: 'text',
        label: planHeading || sourceLabel || 'Passage',
        text,
        section_heading: planHeading
      });
      return;
    }
    deckRef?.openPlanSideChat(text, planHeading);
  }

  function handleQuoteToLauncher() {
    if (!activeSelection) return;
    const { text, source, sourceLabel } = activeSelection;
    clearSelectionToolbar(true);
    if (source === 'modal') {
      orchestratorStore.closeModal();
    }
    requestAnimationFrame(() => launcherRef?.insertQuote(text, sourceLabel));
  }

  // Selection toolbar lifecycle (show on mouseup/keyup, hide on collapse/outside, reposition on scroll).
  $effect(() => {
    const onSelectionChange = () => {
      if (!activeSelection) return;
      const sel = window.getSelection();
      if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
        activeSelection = null;
        return;
      }
      const common = sel.getRangeAt(0).commonAncestorContainer;
      const inside = Boolean(
        (orchestratorStore.modalTarget && modalBodyEl?.contains(common)) ||
          (!orchestratorStore.modalTarget && stageEl?.contains(common))
      );
      if (!inside) activeSelection = null;
    };
    let mouseupTimer: ReturnType<typeof setTimeout> | null = null;
    const onMouseUp = () => {
      if (mouseupTimer) clearTimeout(mouseupTimer);
      mouseupTimer = setTimeout(() => {
        mouseupTimer = null;
        updateSelectionToolbar();
      }, 0);
    };
    const onKeyUp = () => updateSelectionToolbar();
    const onResize = () => {
      if (activeSelection) updateSelectionToolbar();
    };
    const onScroll = () => {
      if (activeSelection) updateSelectionToolbar();
    };
    document.addEventListener('selectionchange', onSelectionChange);
    document.addEventListener('mouseup', onMouseUp);
    document.addEventListener('keyup', onKeyUp);
    window.addEventListener('resize', onResize);
    canvasEl?.addEventListener('scroll', onScroll, true);
    return () => {
      if (mouseupTimer) clearTimeout(mouseupTimer);
      document.removeEventListener('selectionchange', onSelectionChange);
      document.removeEventListener('mouseup', onMouseUp);
      document.removeEventListener('keyup', onKeyUp);
      window.removeEventListener('resize', onResize);
      canvasEl?.removeEventListener('scroll', onScroll, true);
    };
  });

  // Clear stale selection toolbar when opening, switching, or closing the full-screen viewer.
  $effect(() => {
    void orchestratorStore.modalTarget;
    activeSelection = null;
  });

  // Canvas-level paste fallback: when the user presses Cmd+V without an input focused,
  // forward pasted images/files or text directly into the Orchestrator launcher pill.
  $effect(() => {
    const onWindowPaste = (e: ClipboardEvent) => {
      if (e.defaultPrevented) return;
      if (
        orchestratorStore.modalTarget ||
        orchestratorStore.threadsDrawerOpen ||
        linearPaneStore.drawerOpen ||
        slackThreadsStore.drawerOpen
      ) {
        return;
      }
      if (document.querySelector('[aria-modal="true"]') !== null) return;
      if (!shouldHandleGlobalPaste(e.target, document.activeElement)) return;
      launcherRef?.handleExternalPaste(e);
    };
    window.addEventListener('paste', onWindowPaste);
    return () => window.removeEventListener('paste', onWindowPaste);
  });

  $effect(() => {
    if (!dragOver) return;
    const dismiss = () => {
      dragOver = false;
    };
    return untrack(() => {
      const unregisterEscape = registerEscapeLayer('file-drop-overlay', dismiss);
      const unlistenClick = listenDismissClick(window, dismiss);
      return () => {
        unregisterEscape();
        unlistenClick();
      };
    });
  });

  function handleCanvasDrop(e: DragEvent) {
    e.preventDefault();
    const files = e.dataTransfer?.files;
    if (files && files.length > 0) {
      void launcherRef?.addFiles(files);
    }
  }
</script>

{#snippet backToRecentButton(alignEnd: boolean)}
  <button
    type="button"
    class="dock-history-btn"
    class:dock-foot-end={alignEnd}
    onclick={() => (orchestratorStore.threadsDockView = 'recent')}
  >
    <span>Back to recent</span>
    {#if threadsHud.visibleCount > 0}
      <span class="dock-foot-meta">({threadsHud.visibleCount})</span>
    {/if}
  </button>
{/snippet}

{#snippet whyBlockedPill(task: OrchTask)}
  <button
    type="button"
    class="dock-resume-pill neutral"
    title="See why this thread is blocked"
    aria-label={`Why is ${threadLabel(task, store.projectPrefixById)} blocked?`}
    onclick={() => openBlockedCard(task)}
  >
    Why?
  </button>
{/snippet}

{#snippet startAnywayPill(task: OrchTask, busy: boolean)}
  <button
    type="button"
    class="dock-resume-pill"
    disabled={busy}
    title="Start this blocked thread anyway"
    aria-label={`Start ${threadLabel(task, store.projectPrefixById)} anyway`}
    onclick={(e) => {
      e.stopPropagation();
      void startBlockedAnyway(task);
    }}
  >
    <Play size={8} aria-hidden="true" />
    <span>Start anyway</span>
  </button>
{/snippet}

{#snippet ticketTitle(task: OrchTask)}
  {@const ticketId = threadTicketId(task, store.projectPrefixById)}
  {#if ticketId}<span class="dock-row-ticket">{ticketId}:</span>{/if}
  {threadDisplayTitle(task, store.projectPrefixById)}
{/snippet}

{#snippet threadStatusIndicator(
  status: OrchTaskStatus,
  needsCard: boolean,
  crewIdentity?: CrewThreadIdentity,
  working = false,
  blocked = false
)}
  {#if blocked && !isLiveTaskStatus(status)}
    <span class="dock-dot muted"></span>
  {:else if crewIdentity && (needsCard || status === 'running')}
    {@const def = CREW_BOT_DEFS[crewIdentity.botId]}
    <span class="dock-crew-badge">
      <svg viewBox="0 0 16 16" shape-rendering="crispEdges" aria-hidden="true">
        {#each def.rects as rect, i (i)}
          <rect
            x={rect.x}
            y={rect.y}
            width={rect.width}
            height={rect.height}
            fill={crewIdentity.palette[rect.ink]}
          />
        {/each}
      </svg>
    </span>
  {:else if isLiveTaskStatus(status) || working}
    <Spinner size={10} />
  {:else if status === 'ready_to_ship'}
    <span class="dock-dot ready"></span>
  {:else if status === 'paused' || status === 'queued'}
    <span class="dock-dot paused"></span>
  {:else if status === 'completed'}
    <span class="dock-dot done"></span>
  {:else if status === 'failed'}
    <span class="dock-dot fail"></span>
  {:else}
    <span class="dock-dot muted"></span>
  {/if}
{/snippet}

{#snippet cardDeck(onPutAway?: () => void)}
  <OrchestratorCardDeck
    bind:this={deckRef}
    cards={deckCards}
    selectedCardKey={jumpCardKey}
    {modKey}
    onSelectCardKey={(k) => (jumpCardKey = k)}
    onExpandArtifact={openExpandModal}
    onOpenAllArtifacts={openAllArtifactsModal}
    onOpenLogs={openLogsModal}
    onFlagWrongModel={openFlagWrongModel}
    onCompareWideChange={(wide) => (deckCompareWide = wide)}
    {onPutAway}
  />
{/snippet}

{#snippet orbit25()}
  <RogerOrbit25
    world={orbitWorld}
    isQuiet={isOrbitLight}
    identities={crewIdentities}
    forging={isDispatching}
    hasReply={replyCardKey !== null}
    sideInset={orbitSideInset}
    isCardOpen={isDeckShown}
    liftedChrome={dockLayout.liftPillAboveLauncher}
    hoveredTaskId={hoveredCrewTaskId}
    showHoverTip={hoveredTaskSource !== 'strip'}
    selectedTaskId={isDeckShown ? activeDeckTaskId : null}
    isMerged={(id) => orchestratorStore.taskById[id]?.status === 'completed'}
    statusLabel={orbitThreadStatus}
    onHoverThread={(id) => handleThreadHover(id, 'canvas', { immediate: true })}
    onOpenThread={openThreadFromOrbit}
    onAttachThread={attachThreadById}
    onOpenReply={() => {
      if (replyCardKey) {
        jumpToThreadCard(replyCardKey);
      } else if (standaloneChats.length > 0) {
        orchestratorStore.openStandaloneChat({ createIfEmpty: false });
      }
    }}
    onFocusRepo={(id) => launcherRef?.setSelectedProjectId(id)}
  />
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<section
  bind:this={canvasEl}
  bind:clientWidth={canvasWidth}
  bind:clientHeight={canvasHeight}
  class="orch-canvas"
  class:network-fullbleed={isNetworkCanvasActive}
  class:orbit25-active={isOrbit25}
  class:orbit-light={isOrbitLight}
  class:file-dragging={dragOver}
  data-plain={isPlain ? '' : undefined}
  aria-label="Orchestrator"
  use:trackFileDrag={(over) => (dragOver = over)}
  ondragover={(e) => e.preventDefault()}
  ondrop={handleCanvasDrop}
>
  {#if activeSelection && activeSelection.source === 'card'}
    <OrchestratorSelectionToolbar
      top={activeSelection.top}
      left={activeSelection.left}
      primaryLabel="Quote"
      sideChatLabel={activeSelection.canSideChat ? 'Side chat' : null}
      secondaryLabel={activeSelection.hasCardFollowup ? 'To launcher' : null}
      onPrimary={handleQuotePrimary}
      onSideChat={activeSelection.canSideChat ? handleSideChat : undefined}
      onSecondary={activeSelection.hasCardFollowup ? handleQuoteToLauncher : undefined}
      onDismiss={() => clearSelectionToolbar(true)}
    />
  {/if}

  {#if dragOver}
    <div class="drop-overlay" aria-hidden="true">
      <Upload size={26} />
      <span>Drop files or images to attach</span>
    </div>
  {/if}

  <!-- Center Stage: Focused Card Deck OR Calm Ambient View -->
  <div
    bind:this={stageEl}
    class="orch-stage"
    style:--stage-pad-left={isNetworkCanvasActive ? undefined : `${stagePadding.left}px`}
    style:--stage-pad-right={isNetworkCanvasActive ? undefined : `${stagePadding.right}px`}
  >
    {#if orchestratorStore.error && !orchestratorStore.loaded}
      <div class="orch-center-msg">
        <Banner tone="error" title="Couldn’t load Orchestrator">
          {orchestratorStore.error}
          {#snippet actions()}
            <Button size="xs" variant="secondary" onclick={retryLoad}>Retry</Button>
          {/snippet}
        </Banner>
      </div>
    {:else if !orchestratorStore.loaded && orchestratorStore.loading}
      <div class="orch-center-msg">
        <Spinner size={16} label="Loading Orchestrator" />
      </div>
    {:else if !isCanvasShown}
      {@render cardDeck()}
    {:else}
      <RepoDomainNetwork
        indexes={orchestratorStore.repoIndexes}
        indexesLoading={orchestratorStore.repoIndexesLoading}
        reindexingProjectIds={orchestratorStore.reindexingProjectIds}
        refiningProjectIds={orchestratorStore.refiningProjectIds}
        tasks={canvasTasks}
        liveActivityByTask={liveActivityInputByTask}
        identities={crewIdentities}
        forging={isDispatching}
        dispatchSeq={orchestratorStore.dispatchSeq}
        preferredCanvasMode={canvasMode}
        hoveredTaskId={hoveredCrewTaskId}
        hoveredTaskSource={hoveredTaskSource}
        rightDockInset={rightPaneWidth > 0 ? rightPaneWidth + 32 : 0}
        leftDockInset={linearInlineOpen ? THREADS_DOCK_MAX_WIDTH + 32 : 0}
        bottomLeftPill={canvasWidth > 0 && !linearInlineOpen}
        repoFilter={networkRepoFilter}
        bottomLift={liftBottomLeft}
        onRepoFilterChange={handleNetworkRepoFilterChange}
        onHoverThread={(id, source) => handleThreadHover(id, source ?? 'canvas', { immediate: true })}
        onOpenThread={openLogsModal}
        onAttachThread={attachThreadById}
        onInspectDiff={(opts) => orchestratorStore.openTaskDiff(opts.taskId, opts)}
        onReindexProject={(pid) => void orchestratorStore.reindexProject(pid)}
        onRefineProject={(pid) => void orchestratorStore.refineProjectRepo(pid)}
        onReindexAll={() => void orchestratorStore.reindexAllProjects()}
        onOpenSettings={() => (store.settingsOpen = true)}
        {orbit25}
        toolbarHidden={isDeckShown}
        {isPlain}
        onTogglePlain={togglePlain}
        onViewModeChange={(mode) => (canvasViewMode = mode)}
      />
      {#if isDeckShown}
        <div
          class="deck-overlay"
          style:padding-left={`${stagePadding.left}px`}
          style:padding-right={`${stagePadding.right}px`}
          style:bottom={`${dockLayout.liftPillAboveLauncher ? Math.max(launcherHeight, LIFTED_CHROME_REACH) : launcherHeight}px`}
        >
          {@render cardDeck(putCardsAway)}
        </div>
      {:else if isOrbit25 && deckCards.length > 0}
        <div class="card-strip-dock" class:second-row={canvasWidth < CARD_STRIP_ROW_MIN_CANVAS}>
          <OrchestratorCardStrip
            cards={deckCards}
            isQuiet={isOrbitLight}
            onOpenCard={openCardFromStrip}
            onHoverThread={(id) => handleThreadHover(id, 'strip', { immediate: true })}
          />
        </div>
      {/if}
    {/if}
  </div>

  {#if ticketManagerStore.cardOpen}
    <div
      class="deck-overlay ticket-wave-overlay"
      style:padding-left={`${stagePadding.left}px`}
      style:padding-right={`${stagePadding.right}px`}
      style:bottom={`${dockLayout.liftPillAboveLauncher ? Math.max(launcherHeight, LIFTED_CHROME_REACH) : launcherHeight}px`}
    >
      <div class="ticket-wave-shell">
        <TicketWaveCard
          wave={ticketManagerStore.wave}
          loading={ticketManagerStore.loading}
          spawning={ticketManagerStore.spawning}
          compute={computeStore.snapshot}
          autopilot={Boolean(store.settings.ticket_manager_autopilot)}
          onRefresh={() => void ticketManagerStore.refresh({ force: true })}
          onToggleAutopilot={() =>
            void store.patchSettings({
              ticket_manager_autopilot: !store.settings.ticket_manager_autopilot
            })}
          onSpawn={handleSpawnTicketWave}
          onDismiss={() => ticketManagerStore.closeWaveCard()}
        />
      </div>
    </div>
  {/if}

  {#if perfStore.recorder}
    <PerfReadout recorder={perfStore.recorder} onClose={() => perfStore.toggle()} />
  {/if}

  <!-- Floating Bottom Launcher Pill -->
  <OrchestratorLauncherPill
    bind:this={launcherRef}
    bind:height={launcherHeight}
    showToasts={anchorToasts}
    onOpenThread={openLogsModal}
  />

  <!-- Bottom-Left Utility Cluster (Settings + optional App / CLI / Dev Backend Update Pills) -->
  <div class="orch-bottom-left" class:lifted={liftBottomLeft}>
    <button
      type="button"
      class="orch-settings-btn"
      aria-label="Settings"
      aria-keyshortcuts={isMac ? 'Meta+,' : 'Control+,'}
      title={`Settings (${modKey},)`}
      onclick={() => (store.settingsOpen = true)}
    >
      <Settings size={14} aria-hidden="true" />
      <span>Settings</span>
    </button>
    <button
      type="button"
      class="orch-settings-btn"
      aria-label="Models"
      aria-haspopup="dialog"
      title="Choose models"
      onclick={() => store.openSetup('models')}
    >
      <Cpu size={14} aria-hidden="true" />
      <span>Models</span>
    </button>

    {#if appUpdate}
      <button
        type="button"
        class="orch-update-pill app-update-pill"
        class:updating={appUpdate.busy}
        class:error={appUpdate.isError}
        disabled={appUpdate.busy}
        aria-busy={appUpdate.busy}
        aria-label={appUpdate.ariaLabel}
        title={appUpdate.tooltip}
        onclick={() => void store.runAppUpdateAction()}
      >
        <span class="orch-update-icons" aria-hidden="true">
          {#if appUpdate.isError}
            <AlertTriangle size={13} class="orch-update-error-icon" />
          {:else}
            <Download size={13} />
          {/if}
        </span>
        <span class="orch-update-label">{appUpdate.label}</span>
        {#if appUpdate.busy}
          <Loader2 size={13} class="orch-update-spin" aria-hidden="true" />
        {:else}
          <ArrowUpCircle size={13} class="orch-update-arrow" aria-hidden="true" />
        {/if}
      </button>
    {/if}

    {#if agentUpdate}
      <button
        type="button"
        class="orch-update-pill cli-update-pill"
        class:updating={store.updatingAgents}
        disabled={store.updatingAgents}
        aria-busy={store.updatingAgents}
        aria-label={agentUpdate.ariaLabel}
        title={agentUpdate.tooltip}
        onclick={() => void store.updateOutdatedAgents()}
      >
        {#if agentUpdate.brands.length > 0}
          <span class="orch-update-icons" aria-hidden="true">
            {#each agentUpdate.brands as brand (brand)}
              <BrandLogo {brand} size={13} />
            {/each}
          </span>
        {/if}
        <span class="orch-update-label">{agentUpdate.label}</span>
        {#if store.updatingAgents}
          <Loader2 size={13} class="orch-update-spin" aria-hidden="true" />
        {:else}
          <ArrowUpCircle size={13} class="orch-update-arrow" aria-hidden="true" />
        {/if}
      </button>
    {/if}

    {#if devBackendUpdate}
      <button
        type="button"
        class="orch-update-pill dev-backend-pill"
        class:updating={devBackendUpdate.busy}
        class:error={devBackendUpdate.isError}
        disabled={devBackendUpdate.busy}
        aria-busy={devBackendUpdate.busy}
        aria-label={devBackendUpdate.ariaLabel}
        title={devBackendUpdate.tooltip}
        onclick={() => void store.reloadDevBackend()}
      >
        <span class="orch-update-icons" aria-hidden="true">
          {#if devBackendUpdate.isError}
            <AlertTriangle size={13} class="orch-update-error-icon" />
          {:else}
            <RefreshCw size={13} />
          {/if}
        </span>
        <span class="orch-update-label">{devBackendUpdate.label}</span>
        {#if devBackendUpdate.busy}
          <Loader2 size={13} class="orch-update-spin" aria-hidden="true" />
        {:else}
          <ArrowUpCircle size={13} class="orch-update-arrow" aria-hidden="true" />
        {/if}
      </button>
    {/if}
  </div>

  <!-- Bottom-Left Linear Issues Pane (or Collapsed Status Pill); unmeasured width would guess the wrong mode -->
  {#if canvasWidth > 0}
    {#if !linearInline && linearOpen}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="dock-scrim" aria-hidden="true" onclick={() => linearPaneStore.close()}></div>
    {/if}
    <LinearIssuesPane
      open={linearOpen}
      overlay={!linearInline}
      lifted={liftBottomLeft}
      {nowMs}
      cardTaskIds={cardKeyByTaskId}
      onOpenThread={openLinearHeldThread}
      onStart={startLinearIssue}
      onOpenSettings={openLinearSettings}
    />
  {/if}

  <!-- Bottom-Right Floating Threads Dock (Compact HUD or Collapsed Status Pill) -->
  {#if isNarrowOverlayOpen}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="dock-scrim"
      aria-hidden="true"
      onclick={collapseDock}
    ></div>
  {/if}

  {#if isDockPanelOpen}
    <aside
      bind:this={dockEl}
      class="threads-dock"
      class:lifted={isDockLifted}
      class:expanded={dockViewExpanded}
      class:overlay={isNarrowOverlayOpen}
      style:--threads-dock-width={`${activeDockWidth}px`}
      style:max-height={canvasHeight > 0 ? `${dockMaxHeight}px` : undefined}
      aria-label="Background threads"
    >
      <ProviderUsageStrip
        items={usageItems}
        claudeLoading={store.claudeUsageLoading}
        antigravityLoading={store.antigravityUsageLoading}
        onRefresh={(id) => refreshProviderUsage(id)}
        onOpenSettings={openProviderSettings}
      />
      <ComputeStrip
        snapshot={computeStore.snapshot}
        styleMode={perfStripStyle}
        autoPauseEnabled={store.settings.compute_auto_pause_enabled ?? true}
        autopilot={Boolean(store.settings.ticket_manager_autopilot)}
        onToggleQueuePaused={() =>
          void store.patchSettings({
            compute_queue_paused: !store.settings.compute_queue_paused
          })}
        onToggleAutoPause={() =>
          void store.patchSettings({
            compute_auto_pause_enabled: !(store.settings.compute_auto_pause_enabled ?? true)
          })}
        onToggleAutopilot={() =>
          void store.patchSettings({
            ticket_manager_autopilot: !store.settings.ticket_manager_autopilot
          })}
        onChangeStyle={(style) =>
          void store.patchSettings({ performance_strip_style: style })}
        onOpenSettings={openProviderSettings}
      />
      <header class="dock-head">
        <div class="dock-head-title">
          {#if dockView === 'failed'}
            <h2>Failed / Cancelled</h2>
            <span class="dock-head-count">{recentEndedThreads.length}</span>
            <span class="dock-head-note">Last 7 days</span>
          {:else}
            <h2>{dockView === 'history' ? 'Thread history' : 'Threads'}</h2>
            <span class="dock-head-count">
              {dockView === 'history' ? orchestratorStore.topLevelTasks.length : threadsHud.visibleCount}
            </span>
          {/if}
        </div>

        <div class="dock-head-end">
          {#if showQueuedFilter}
            <div class="dock-filter-pills" role="group" aria-label="Filter threads">
              <button
                type="button"
                class="dock-filter-pill"
                class:active={!dockQueuedOnly}
                aria-pressed={!dockQueuedOnly}
                onclick={() => (dockQueuedOnly = false)}
              >
                All
              </button>
              <button
                type="button"
                class="dock-filter-pill"
                class:active={dockQueuedOnly}
                aria-pressed={dockQueuedOnly}
                onclick={() => (dockQueuedOnly = true)}
              >
                Queued ({displayedGroups.queued.length})
              </button>
            </div>
          {/if}
          <div class="dock-head-actions">
            <IconButton
              size="xs"
              ariaLabel="Reset intake session"
              title="Start fresh intake session"
              disabled={orchestratorStore.resetting}
              onclick={() => void store.resetOrchestratorSession()}
            >
              <RotateCcw size={11} />
            </IconButton>
            <IconButton
              size="xs"
              ariaLabel="Collapse threads dock"
              title={`Collapse threads (${modKey}\\)`}
              onclick={collapseDock}
            >
              <ChevronDown size={13} />
            </IconButton>
          </div>
        </div>
      </header>

      <div class="dock-body">
        {#if dockView === 'failed'}
          {#if recentEndedThreads.length === 0}
            <p class="dock-empty">
              {endedThreadsInWindow.length > 0
                ? 'Nothing left to look at from the last 7 days.'
                : 'Nothing failed or cancelled in the last 7 days.'}
            </p>
          {:else}
            <section class="dock-group" aria-label="Failed and cancelled threads">
              <div class="dock-group-list">
                {#each recentEndedThreads as task (task.id)}
                  {@const busy = busyTaskId === task.id}
                  <!-- svelte-ignore a11y_no_static_element_interactions -->
                  <div
                    class="dock-row"
                    class:context-open={threadContextMenu?.task.id === task.id}
                    transition:slide={{ duration: ms(160) }}
                    oncontextmenu={(e) => openThreadContextMenu(task, e)}
                  >
                    <button
                      type="button"
                      class="dock-row-main"
                      title={`${stripStatusRefs(threadRowTooltip(task))} · Right-click for options`}
                      onmousedown={(e) => {
                        if (e.shiftKey) e.preventDefault();
                      }}
                      onclick={(e) => handleThreadRowClick(task, e)}
                    >
                      <span class="dock-row-indicator" aria-hidden="true">
                        {@render threadStatusIndicator(task.status, false)}
                      </span>
                      <span class="dock-row-text">
                        <span class="dock-row-title">{@render ticketTitle(task)}</span>
                        <span class="dock-row-detail">
                          <span class:failed={task.status === 'failed'}
                            >{task.status === 'failed' ? 'Failed' : 'Cancelled'}</span
                          >{endedThreadDetail(task)}
                        </span>
                      </span>
                      <span class="dock-row-age">{formatThreadAge(task, nowMs)}</span>
                    </button>

                    <div class="dock-row-actions full-height">
                      <button
                        type="button"
                        class="dock-resume-pill"
                        disabled={busy}
                        title="Resume thread"
                        onclick={() => void resumeThread(task)}
                      >
                        <Play size={8} aria-hidden="true" />
                        <span>Resume</span>
                      </button>
                      <IconButton
                        size="xs"
                        ariaLabel={`Dismiss ${threadLabel(task, store.projectPrefixById)}`}
                        title="Dismiss — stays in History"
                        disabled={busy}
                        onclick={() => orchestratorStore.dismissEndedTask(task.id)}
                      >
                        <X size={11} />
                      </IconButton>
                    </div>
                  </div>
                {/each}
              </div>
            </section>
          {/if}
        {:else if orchestratorStore.tasks.length === 0}
          <p class="dock-empty">No threads yet. Use the bar below to start one.</p>
        {:else if dockView === 'recent' && threadsHud.visibleCount === 0}
          <p class="dock-empty">All recent threads cleared.</p>
        {:else if queuedFilterActive && displayedGroups.queued.length === 0}
          <p class="dock-empty">No queued threads.</p>
        {:else}
          {#each visibleSectionOrder as group (group)}
            {#if displayedSections[group].length > 0}
              {@const collapsed = !queuedFilterActive && collapsedSections.includes(group)}
              <section class="dock-group" aria-label={THREAD_DOCK_SECTION_LABELS[group]}>
                <h3 class="dock-group-title">
                  <button
                    type="button"
                    class="dock-group-toggle"
                    aria-expanded={!collapsed}
                    aria-controls={`dock-section-${group}`}
                    disabled={queuedFilterActive}
                    onclick={() => toggleSection(group)}
                  >
                    <ChevronDown
                      size={10}
                      class={collapsed ? 'dock-group-chevron collapsed' : 'dock-group-chevron'}
                      aria-hidden="true"
                    />
                    {#if isThreadStepSection(group)}
                      <span
                        class="dock-step-dot"
                        style:background={DECK_TONE_COLORS[THREAD_STEP_TONES[group]]}
                        aria-hidden="true"
                      ></span>
                    {/if}
                    <span>{THREAD_DOCK_SECTION_LABELS[group]}</span>
                    <span class="dock-group-count">{displayedSections[group].length}</span>
                  </button>
                </h3>

                <div class="dock-group-list" id={`dock-section-${group}`}>
                  {#each collapsed ? [] : displayedSections[group] as task (task.id)}
                    {@const busy = busyTaskId === task.id}
                    {@const mergePill = describeMergePill(task)}
                    {@const loopBadge = describeTaskLoopBadge(task)}
                    {@const needsCard = isThreadStepSection(group)}
                    {@const blocked = group === 'blocked'}
                    {@const isQueued = group === 'queued'}
                    {@const computePaused = isComputePausedTask(task)}
                    {@const cardKey = cardKeyByTaskId[task.id] ?? null}
                    {@const crewIdentity = crewIdentities[task.id]}
                    {@const canHoverBoard = isHoverTrackableTask(task)}
                    {@const isCrewHighlighted =
                      Boolean(crewIdentity) && hoveredCrewTaskId === task.id}
                    {@const ageLabel =
                      group === 'completed' || group === 'ended'
                        ? formatThreadAge(task, nowMs)
                        : ''}
                    {@const taskModel = formatCompactTaskModelLabel(
                      task.model,
                      store.providerModels
                    )}
                    {@const isFlagged = orchestratorStore.flaggedTaskIds.has(task.id)}
                    {@const waiting = isWaitingOnSubthreads(task)}
                    {@const resumable =
                      !cardKey &&
                      !waiting &&
                      !isQueued &&
                      (task.status === 'paused' || task.status === 'queued')}
                    {@const subs = dockSubthreads(task)}
                    {@const openSubs = openSubthreads(subs)}
                    {@const canShowNow =
                      waiting &&
                      !openSubs.some(isWriterThread) &&
                      openSubs.some((s) => subthreadState(s) === 'ready')}
                    {@const folded = Boolean(foldedParents[task.id])}
                    {@const isCardOpen = openCardTaskIds.has(task.id)}
                    <!-- svelte-ignore a11y_no_static_element_interactions -->
                    <div
                      class="dock-row"
                      class:crew-highlighted={isCrewHighlighted}
                      class:context-open={threadContextMenu?.task.id === task.id}
                      class:thread-hovered={hoveredCrewTaskId === task.id}
                      class:card-open={isCardOpen}
                      style:--crew-accent={crewIdentity?.accent}
                      transition:slide={{ duration: ms(160) }}
                      oncontextmenu={(e) => openThreadContextMenu(task, e)}
                    >
                      <button
                        type="button"
                        class="dock-row-main"
                        aria-current={isCardOpen ? 'true' : undefined}
                        title={`${stripStatusRefs(threadRowTooltip(task))} · Right-click for options`}
                        onmouseenter={() => {
                          if (canHoverBoard || crewIdentity) handleThreadHover(task.id, 'dock');
                        }}
                        onmouseleave={() => {
                          handleThreadHover(null, 'dock', { expectedTaskId: task.id });
                        }}
                        onfocus={() => {
                          if (canHoverBoard || crewIdentity) handleThreadHover(task.id, 'dock');
                        }}
                        onblur={() => {
                          handleThreadHover(null, 'dock', { expectedTaskId: task.id });
                        }}
                        onmousedown={(e) => {
                          if (e.shiftKey) e.preventDefault();
                        }}
                        onclick={(e) => handleThreadRowClick(task, e)}
                      >
                        <span class="dock-row-indicator" aria-hidden="true">
                          {@render threadStatusIndicator(
                            task.status,
                            needsCard,
                            crewIdentity,
                            Boolean(task.merge_queued || task.merge_in_progress || waiting),
                            group === 'blocked'
                          )}
                        </span>
                        <span class="dock-row-text">
                          <span class="dock-row-title">
                            {#if isAutoFixTask(task)}<Badge size="xs" tone="accent">Auto-fix</Badge>{/if}
                            {#if task.autonomy_mode === 'full' && !task.merged_at && !task.acknowledged_at && task.status !== 'cancelled' && task.status !== 'completed'}<Badge size="xs" tone="accent">Auto</Badge>{/if}
                            {#if loopBadge && !task.merged_at && !task.acknowledged_at}<Badge size="xs" tone={loopBadge.tone} title={loopBadge.detail}>{loopBadge.label}</Badge>{/if}
                            {#if computePaused}<Badge size="xs" tone="warning">Paused · Compute</Badge>{/if}
                            {@render ticketTitle(task)}
                          </span>
                          {#if blocked}
                            <span class="dock-row-detail">{blockedRowDetail(task)}</span>
                          {:else if isQueued && (task.queue_reason || computePaused)}
                            <span
                              class="dock-row-detail"
                              title={task.queue_reason || 'Paused for compute — will resume automatically'}
                            >
                              {task.queue_reason || 'Paused for compute — will resume automatically'}
                            </span>
                          {:else if openSubs.length > 0}
                            <span class="dock-row-model">{describeGroupProgress(task, openSubs)}</span>
                          {:else if taskModel}
                            <span
                              class="dock-row-model"
                              class:flagged={isFlagged}
                              title={withStandingInNote(
                                isFlagged
                                  ? `${taskModel.fullLabel} (model routing flagged)`
                                  : taskModel.fullLabel,
                                task,
                                store.providerModels
                              )}
                            >
                              {#if isFlagged}
                                <Flag size={8} class="dock-flag-icon" aria-hidden="true" />
                              {/if}
                              <span>
                                {#if group === 'working' || needsCard}
                                  <!-- The merge pill already says when a merge is queued. -->
                                  {describeThreadStatus({ ...task, merge_queued: false }).label} ·
                                {/if}
                                {taskModel.label}
                              </span>
                            </span>
                          {/if}
                        </span>
                        {#if isCrewHighlighted && crewIdentity && !mergePill}
                          <span class="dock-crew-tag">{crewIdentity.botName}</span>
                        {:else if ageLabel && !mergePill}
                          <span class="dock-row-age">{ageLabel}</span>
                        {/if}
                      </button>

                      {#if blocked}
                        {@render whyBlockedPill(task)}
                      {:else if isQueued}
                        <button
                          type="button"
                          class="dock-resume-pill"
                          disabled={busy}
                          title={computePaused
                            ? 'Resume now (override compute pause for this turn)'
                            : 'Start queued thread now'}
                          aria-label={computePaused
                            ? 'Resume now (override compute pause for this turn)'
                            : undefined}
                          onclick={() => void startQueuedNow(task)}
                        >
                          <Play size={8} aria-hidden="true" />
                          <span>{computePaused ? 'Resume now' : 'Start now'}</span>
                        </button>
                      {:else if mergePill}
                        <span class="dock-merge-pill" title={mergePill.title}>
                          <GitMerge size={9} aria-hidden="true" />
                          <span>{mergePill.label}</span>
                        </span>
                      {:else if resumable}
                        <button
                          type="button"
                          class="dock-resume-pill"
                          disabled={busy}
                          title="Resume thread"
                          onclick={() => void resumeThread(task)}
                        >
                          <Play size={8} aria-hidden="true" />
                          <span>Resume</span>
                        </button>
                      {/if}

                      <div class="dock-row-actions" class:inline={subs.length > 0}>
                        {#if blocked}
                          {@render startAnywayPill(task, busy)}
                        {:else if isQueued}
                          <button
                            type="button"
                            class="dock-resume-pill"
                            disabled={busy}
                            title={computePaused
                              ? 'Resume now (override compute pause for this turn)'
                              : 'Start queued thread now'}
                            aria-label={computePaused
                              ? 'Resume now (override compute pause for this turn)'
                              : undefined}
                            onclick={() => void startQueuedNow(task)}
                          >
                            <Play size={8} aria-hidden="true" />
                            <span>{computePaused ? 'Resume now' : 'Start now'}</span>
                          </button>
                        {:else if canCancelMerge(task)}
                          <button
                            type="button"
                            class="dock-merge-cancel-pill"
                            disabled={busy}
                            title="Cancel automatic merge"
                            onclick={() => void cancelQueuedMerge(task)}
                          >
                            Cancel merge
                          </button>
                        {:else if mergePill}
                          <span class="dock-merge-pill" title={mergePill.title}>
                            <GitMerge size={9} aria-hidden="true" />
                            <span>{mergePill.label}</span>
                          </span>
                        {:else if resumable}
                          <button
                            type="button"
                            class="dock-resume-pill"
                            disabled={busy}
                            title="Resume thread"
                            onclick={() => void resumeThread(task)}
                          >
                            <Play size={8} aria-hidden="true" />
                            <span>Resume</span>
                          </button>
                        {/if}
                        {#if isActiveStatus(task.status)}
                          <IconButton
                            size="xs"
                            ariaLabel={`Cancel thread ${threadLabel(task, store.projectPrefixById)}`}
                            title="Cancel thread"
                            disabled={busy}
                            onclick={() => void cancelThread(task)}
                          >
                            <X size={11} />
                          </IconButton>
                        {:else}
                          <IconButton
                            size="xs"
                            ariaLabel={`Remove thread ${threadLabel(task, store.projectPrefixById)}`}
                            title="Remove thread"
                            disabled={busy}
                            onclick={() => void deleteThread(task)}
                          >
                            <Trash2 size={11} />
                          </IconButton>
                        {/if}
                      </div>
                      {#if canShowNow}
                        <button
                          type="button"
                          class="dock-show-now"
                          disabled={busy}
                          title="Compare what is ready now and let the rest finish"
                          onclick={() => void showResults(task)}
                        >
                          Show now
                        </button>
                      {/if}
                      {#if subs.length > 0}
                        <IconButton
                          size="xs"
                          ariaLabel={`${folded ? 'Show' : 'Hide'} sub-threads of ${threadLabel(task, store.projectPrefixById)}`}
                          aria-expanded={!folded}
                          onclick={() => (foldedParents[task.id] = !folded)}
                        >
                          <ChevronDown size={11} class={folded ? 'dock-folded' : ''} />
                        </IconButton>
                      {/if}
                    </div>
                    {#if subs.length > 0 && !folded}
                      {@const subNames = shortSubthreadNames(subs)}
                      <ul class="dock-subs" aria-label={`Sub-threads of ${threadLabel(task, store.projectPrefixById)}`}>
                        {#each subs as sub (sub.id)}
                          {@const state = subthreadState(sub)}
                          <li>
                            <button
                              type="button"
                              class="dock-sub"
                              class:thread-hovered={hoveredCrewTaskId === sub.id}
                              class:card-open={openCardTaskIds.has(sub.id)}
                              aria-current={openCardTaskIds.has(sub.id) ? 'true' : undefined}
                              title={`${threadRowTooltip(sub)} · Right-click for options`}
                              onmouseenter={() => handleThreadHover(sub.id, 'dock')}
                              onmouseleave={() =>
                                handleThreadHover(null, 'dock', { expectedTaskId: sub.id })}
                              oncontextmenu={(e) => openThreadContextMenu(sub, e)}
                              onclick={(e) => handleThreadRowClick(sub, e)}
                            >
                              <span
                                class="dock-dot"
                                class:done={state === 'ready' && !sub.acknowledged_at}
                                class:live={state === 'updating'}
                                class:paused={state === 'asking'}
                                class:fail={sub.status === 'failed'}
                                aria-hidden="true"
                              ></span>
                              <span class="dock-sub-name">{subNames[sub.id]}</span>
                              <span class="dock-sub-state">
                                {subthreadStateLabel(sub, Boolean(cardKeyByTaskId[sub.id]))}
                              </span>
                            </button>
                          </li>
                        {/each}
                      </ul>
                    {/if}
                  {/each}
                </div>
              </section>
            {/if}
          {/each}
        {/if}
      </div>

      {#if dockViewExpanded || threadsHud.hiddenCount > 0 || recentEndedThreads.length > 0 || hasClosedSubthreads}
        <footer class="dock-foot">
          {#if dockView === 'failed'}
            {@render backToRecentButton(false)}
          {:else if recentEndedThreads.length > 0}
            <button
              type="button"
              class="dock-history-btn"
              onclick={() => (orchestratorStore.threadsDockView = 'failed')}
            >
              {#if recentEndedThreads.some((task) => task.status === 'failed')}
                <span class="dock-dot fail" aria-hidden="true"></span>
              {/if}
              <span>Failed / Cancelled ({recentEndedThreads.length})</span>
            </button>
          {/if}
          {#if dockView === 'history'}
            {@render backToRecentButton(true)}
          {:else if threadsHud.hiddenCount > 0 || hasClosedSubthreads}
            <button
              type="button"
              class="dock-history-btn dock-foot-end"
              onclick={() => (orchestratorStore.threadsDockView = 'history')}
            >
              <History size={11} aria-hidden="true" />
              <span>History{threadsHud.hiddenCount > 0 ? ` (${threadsHud.hiddenCount})` : ''}</span>
            </button>
          {/if}
        </footer>
      {/if}
    </aside>
  {:else}
    <button
      type="button"
      class="threads-pill"
      class:lifted={dockLayout.liftPillAboveLauncher}
      class:crew-highlighted={Boolean(hoveredCrewIdentity)}
      style:--crew-accent={hoveredCrewIdentity?.accent}
      aria-expanded="false"
      title={`Show background threads (${modKey}\\)`}
      onclick={openDockFromPill}
    >
      {#if pillCounts.length > 0}
        {#each pillCounts as { kind, label }, index (kind)}
          {#if index > 0}
            <span class="pill-sep" aria-hidden="true"></span>
          {/if}
          <span class="pill-seg">
            {#if kind === 'merge'}
              <GitMerge size={11} class="pill-merge-icon" aria-hidden="true" />
            {:else}
              <span class={['status-dot', kind]} aria-hidden="true"></span>
            {/if}
            <span>{label}</span>
          </span>
        {/each}
      {:else if recentCompletedCount > 0}
        <span class="pill-seg">
          <span class="status-dot done" aria-hidden="true"></span>
          <span>{recentCompletedCount} done</span>
        </span>
      {:else if threadsHud.hiddenCount > 0}
        <span class="pill-seg">
          <History size={11} aria-hidden="true" />
          <span>History ({threadsHud.hiddenCount})</span>
        </span>
      {:else}
        <span class="pill-seg">
          <span class="status-dot" aria-hidden="true"></span>
          <span>Threads</span>
        </span>
      {/if}
      <ChevronUp size={12} class="pill-chevron" aria-hidden="true" />
    </button>
  {/if}

  <!-- Slack, above the Threads dock -->
  {#if canvasWidth > 0 && slackConfigured}
    {#if slackThreadsStore.drawerOpen}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="dock-scrim" aria-hidden="true" onclick={() => slackThreadsStore.close()}></div>
    {/if}
    <SlackPanel
      overlay={!slackLayout.inline}
      bottom={slackLayout.bottom}
      {nowMs}
      onOpenSettings={openSlackSettings}
    />
  {/if}

  {#if standaloneChatOpen}
    {#if canvasWidth > 0 && canvasWidth < 780}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="standalone-chat-scrim"
        aria-hidden="true"
        onclick={() => orchestratorStore.closeStandaloneChat()}
      ></div>
    {/if}
    <aside
      class="standalone-chat-dock"
      class:overlay={canvasWidth > 0 && canvasWidth < 780}
      aria-label="Standalone chat"
    >
      {#if activeStandaloneChat}
        <StandaloneChatPane
          tabs={standaloneChats}
          sideChat={activeStandaloneChat}
          onSelectTab={(chatId) => orchestratorStore.selectStandaloneChat(chatId)}
          onNewTab={() =>
            void orchestratorStore.createStandaloneChat({
              project_id: store.launcherProjectId
            })}
          onClose={() => orchestratorStore.closeStandaloneChat()}
          onOpenThread={openLogsModal}
          onStartThread={handleStartThreadFromStandaloneChat}
        />
      {:else}
        <div class="standalone-chat-loading">
          <Spinner size={16} label="Opening chat" />
        </div>
      {/if}
    </aside>
  {/if}

  <!-- Truly Full-Screen Expanded Artifact / Diff / Logs Viewer -->
  {#if orchestratorStore.modalTarget}
    <div
      bind:this={modalShellEl}
      class="orch-fullscreen"
      role="dialog"
      aria-modal="true"
      aria-label={modalHeaderTitle()}
    >
      {#if activeSelection && activeSelection.source === 'modal'}
        <OrchestratorSelectionToolbar
          top={activeSelection.top}
          left={activeSelection.left}
          primaryLabel="Quote"
          sideChatLabel={activeSelection.canSideChat ? 'Side chat' : null}
          secondaryLabel={activeSelection.hasCardFollowup ? 'To launcher' : null}
          onPrimary={handleQuotePrimary}
          onSideChat={activeSelection.canSideChat ? handleSideChat : undefined}
          onSecondary={activeSelection.hasCardFollowup ? handleQuoteToLauncher : undefined}
          onDismiss={() => clearSelectionToolbar(true)}
        />
      {/if}
      <div bind:this={modalBodyEl} class="orch-fullscreen-body">
        <OrchestratorInspector
          bind:this={inspectorRef}
          onClose={() => orchestratorStore.closeModal()}
        />
      </div>
    </div>
  {/if}

  {#if threadContextMenu}
    <ThreadContextMenu
      task={threadContextMenu.task}
      x={threadContextMenu.x}
      y={threadContextMenu.y}
      active={isActiveStatus(threadContextMenu.task.status)}
      canBlock={canBlockThread(threadContextMenu.task)}
      onAction={handleThreadContextAction}
      onClose={closeThreadContextMenu}
    />
  {/if}

  <ThreadPicker
    open={blockPicker !== null}
    anchorEl={blockPicker?.anchorEl ?? null}
    label="Threads to wait for"
    candidates={blockPickerCandidates}
    selectedIds={blockPicker?.selectedIds ?? []}
    onToggle={toggleBlockPick}
    onClose={closeBlockPicker}
    confirmLabel="Hold until done"
    onConfirm={() => void confirmBlockPicker()}
    busy={busyTaskId !== null && busyTaskId === blockPicker?.taskId}
  />

  <FlagWrongModelModal task={flaggingTask} onClose={() => (flaggingTask = null)} />
</section>

<style>
  .orch-canvas {
    position: relative;
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    height: 100%;
    background:
      radial-gradient(860px 380px at 50% -110px, rgba(94, 106, 210, 0.08), transparent 70%),
      radial-gradient(620px 300px at 50% 108%, rgba(94, 106, 210, 0.05), transparent 70%),
      var(--bg-chat);
    overflow: hidden;
    overscroll-behavior: none;
  }

  /* why: iframes swallow drag events, so the canvas would never see the drag leave */
  .orch-canvas.file-dragging :global(iframe) {
    pointer-events: none;
  }

  .drop-overlay {
    position: absolute;
    inset: 14px;
    z-index: 50;
    border-radius: var(--radius-xl);
    border: 1.5px dashed var(--accent-border);
    background: color-mix(in srgb, var(--bg-chat) 84%, transparent);
    backdrop-filter: blur(4px);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--accent-text);
    font-size: var(--text-md);
    font-weight: 500;
    pointer-events: none;
  }

  .orch-settings-btn:focus-visible,
  .orch-update-pill:focus-visible,
  .threads-pill:focus-visible,
  .dock-row-main:focus-visible,
  .dock-history-btn:focus-visible,
  .dock-group-toggle:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .status-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--text-muted);
  }

  .status-dot.live {
    background: var(--success);
    animation: orch-pulse 1.8s var(--ease-in-out) infinite;
  }

  .status-dot.warn {
    background: var(--warning);
  }

  .status-dot.paused {
    background: var(--warning);
    opacity: 0.8;
  }

  .status-dot.queued {
    background: var(--warning);
  }

  .status-dot.done {
    background: var(--success);
  }

  @keyframes orch-pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.35;
    }
  }

  .orch-stage {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 18px var(--stage-pad-right, 20px) var(--stage-pad-left, 20px);
    overflow: hidden;
    transition:
      padding-left var(--dur-base) var(--ease-out),
      padding-right var(--dur-base) var(--ease-out);
  }

  /* Full-bleed neural canvas layering: dot-grid canvas fills 100% behind floating chrome */
  .orch-canvas.network-fullbleed .orch-stage {
    position: absolute;
    inset: 0;
    padding: 0;
    z-index: 1;
  }

  .orch-canvas.network-fullbleed :global(.launcher-dock) {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 19;
    pointer-events: none;
  }

  .orch-canvas.network-fullbleed :global(.launcher-stack > *) {
    pointer-events: auto;
  }

  .orch-canvas.network-fullbleed :global(.launcher-echo) {
    pointer-events: none;
  }

  /* why: stars would otherwise show through the text of the open side panels and card tabs. */
  .orch-canvas.orbit25-active .threads-dock:not(.overlay),
  .orch-canvas.orbit25-active :global(.linear-pane:not(.overlay)) {
    background: color-mix(in srgb, var(--bg-chat) 86%, transparent);
    box-shadow: 0 0 0 8px color-mix(in srgb, var(--bg-chat) 86%, transparent);
  }

  .orch-canvas.orbit-light :global(.launcher-stack) {
    max-width: 500px;
  }

  .orch-canvas.orbit-light :global(.launcher-pill:not(:focus-within, .drag-over)) {
    border-color: var(--border-subtle);
    box-shadow: none;
  }

  .deck-overlay {
    position: absolute;
    inset: 0;
    z-index: 30;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding-block: 18px 20px;
    pointer-events: none;
    transition:
      padding-left var(--dur-base) var(--ease-out),
      padding-right var(--dur-base) var(--ease-out);
  }

  .deck-overlay > :global(*) {
    pointer-events: auto;
  }

  .ticket-wave-overlay {
    z-index: 31;
    background: color-mix(in srgb, var(--bg-chat) 72%, transparent);
    backdrop-filter: blur(3px);
  }

  .ticket-wave-shell {
    width: 100%;
    max-width: 820px;
    max-height: 100%;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .deck-overlay :global(.deck-nav) {
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--bg-chat) 86%, transparent);
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--bg-chat) 86%, transparent);
  }

  .card-strip-dock {
    position: absolute;
    top: 12px;
    left: 50%;
    z-index: 21;
    max-width: calc(100% - 32px);
    transform: translateX(-50%);
  }

  .card-strip-dock.second-row {
    top: 54px;
  }

  .orch-center-msg {
    display: flex;
    align-items: center;
    justify-content: center;
    padding: var(--space-5);
  }

  /* Bottom-Right Floating Threads Dock */
  .dock-scrim {
    position: absolute;
    inset: 0;
    z-index: 25;
  }

  .threads-dock {
    position: absolute;
    right: 16px;
    bottom: 16px;
    width: var(--threads-dock-width, 264px);
    max-width: calc(100% - 32px);
    display: flex;
    flex-direction: column;
    border: none;
    border-radius: var(--radius-lg);
    background: transparent;
    box-shadow: none;
    z-index: 20;
    overflow: hidden;
    transition:
      width var(--dur-base) var(--ease-out),
      bottom var(--dur-base) var(--ease-out),
      background-color var(--dur-base) var(--ease-out),
      box-shadow var(--dur-base) var(--ease-out);
  }

  .threads-dock.lifted {
    bottom: 88px;
  }

  .threads-dock.expanded,
  .threads-dock.overlay {
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    box-shadow: var(--shadow-pop);
  }

  .threads-dock.overlay {
    z-index: 30;
  }

  .dock-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 4px 4px 4px 7px;
  }

  .threads-dock.expanded .dock-head,
  .threads-dock.overlay .dock-head {
    padding: 8px 8px 6px 11px;
  }

  .dock-head-title {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }

  .dock-head h2 {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
    letter-spacing: 0.01em;
    transition: color var(--dur-fast) var(--ease-out);
  }

  .threads-dock:hover .dock-head h2,
  .threads-dock:focus-within .dock-head h2,
  .threads-dock.expanded .dock-head h2,
  .threads-dock.overlay .dock-head h2 {
    color: var(--text-secondary);
  }

  .dock-head-count {
    color: var(--text-muted);
    opacity: 0.68;
    font-size: var(--text-2xs);
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }

  .dock-head-note {
    color: var(--text-muted);
    opacity: 0.68;
    font-size: var(--text-2xs);
    white-space: nowrap;
  }

  .dock-head-end {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: 0 0 auto;
  }

  .dock-filter-pills {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 1px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: color-mix(in srgb, var(--bg-surface) 72%, transparent);
  }

  .dock-filter-pill {
    height: 18px;
    padding: 0 6px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 9.5px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    line-height: 1;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .dock-filter-pill:hover {
    color: var(--text-primary);
  }

  .dock-filter-pill.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .dock-filter-pill:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .dock-head-actions {
    display: flex;
    align-items: center;
    gap: 2px;
    opacity: 0;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .threads-dock:hover .dock-head-actions,
  .threads-dock:focus-within .dock-head-actions,
  .threads-dock.expanded .dock-head-actions,
  .threads-dock.overlay .dock-head-actions {
    opacity: 1;
  }

  @media (hover: none) {
    .dock-head-actions {
      opacity: 0.72;
    }
  }

  .dock-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 2px 3px 4px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .threads-dock.expanded .dock-body,
  .threads-dock.overlay .dock-body {
    padding: 4px 6px 6px;
  }

  .dock-empty {
    margin: 10px 6px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    text-align: center;
  }

  .dock-group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .dock-group-title {
    margin: 0 0 2px;
    color: var(--text-muted);
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    font-variant-numeric: tabular-nums;
  }

  .dock-group-toggle {
    display: flex;
    align-items: center;
    gap: 5px;
    width: 100%;
    padding: 1px 7px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: inherit;
    font: inherit;
    letter-spacing: inherit;
    text-transform: inherit;
    text-align: left;
    cursor: pointer;
  }

  .dock-group-toggle:disabled {
    cursor: default;
  }

  .dock-group-toggle:not(:disabled):hover {
    background: var(--sidebar-row-hover);
    color: var(--text-primary);
  }

  .dock-group-toggle > :global(:not(.dock-step-dot)) {
    opacity: 0.72;
  }

  .dock-group-toggle > :global(.dock-group-chevron) {
    flex: 0 0 auto;
    transition: transform var(--dur-fast) var(--ease-out);
  }

  .dock-group-toggle > :global(.dock-group-chevron.collapsed) {
    transform: rotate(-90deg);
  }

  @media (prefers-reduced-motion: reduce) {
    .dock-group-toggle > :global(.dock-group-chevron) {
      transition: none;
    }
  }

  .dock-step-dot {
    width: 6px;
    height: 6px;
    flex: 0 0 auto;
    border-radius: 50%;
  }

  .dock-group-count {
    margin-left: auto;
  }

  .dock-group-list {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .dock-row {
    position: relative;
    display: flex;
    align-items: center;
    min-height: 26px;
    border-radius: var(--radius-sm);
    transition:
      background-color var(--dur-fast) var(--ease-out),
      box-shadow var(--dur-fast) var(--ease-out);
  }

  .dock-row:hover,
  .dock-row:focus-within,
  .dock-row.context-open,
  .dock-row.card-open {
    background: var(--sidebar-row-hover);
  }

  .dock-row.context-open {
    box-shadow: inset 0 0 0 1px var(--border-subtle);
  }

  /* Industrial bot-matched highlighting synced with hovering a crew robot or thread row */
  .dock-row.crew-highlighted {
    background:
      repeating-linear-gradient(
        -45deg,
        color-mix(in srgb, var(--crew-accent) 16%, transparent) 0 4px,
        color-mix(in srgb, var(--crew-accent) 4%, transparent) 4px 8px
      ),
      color-mix(in srgb, var(--crew-accent) 8%, var(--bg-chat));
    box-shadow:
      inset 0 0 0 1px color-mix(in srgb, var(--crew-accent) 58%, transparent),
      0 0 12px color-mix(in srgb, var(--crew-accent) 22%, transparent);
    z-index: 2;
  }

  .dock-row.crew-highlighted::before,
  .dock-row.crew-highlighted::after {
    content: '';
    position: absolute;
    width: 6px;
    height: 6px;
    border-radius: 0;
    pointer-events: none;
  }

  .dock-row.crew-highlighted::before {
    top: 0;
    left: 0;
    border-top: 1.5px solid var(--crew-accent);
    border-left: 1.5px solid var(--crew-accent);
  }

  .dock-row.crew-highlighted::after {
    right: 0;
    bottom: 0;
    border-right: 1.5px solid var(--crew-accent);
    border-bottom: 1.5px solid var(--crew-accent);
  }

  .dock-row.crew-highlighted .dock-row-indicator {
    color: var(--crew-accent);
  }

  .dock-row.crew-highlighted .dock-row-title {
    color: var(--text-strong);
  }

  .dock-crew-tag {
    flex: 0 0 auto;
    align-self: flex-start;
    padding: 1px 5px;
    border-radius: 3px;
    border: 1px solid color-mix(in srgb, var(--crew-accent) 55%, transparent);
    background: color-mix(in srgb, var(--crew-accent) 16%, var(--bg-surface));
    color: var(--crew-accent);
    font-family: var(--font-mono);
    font-size: 9px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    line-height: 1.3;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .dock-row:hover .dock-crew-tag,
  .dock-row:focus-within .dock-crew-tag {
    opacity: 0;
  }

  .dock-row-main {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: flex-start;
    gap: 7px;
    min-height: 26px;
    padding: 5px 7px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .dock-row-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .dock-row-model {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    max-width: 100%;
    color: var(--text-muted);
    opacity: 0.72;
    font-size: 9.5px;
    font-weight: 500;
    letter-spacing: 0.01em;
    line-height: 1.25;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    transition:
      color var(--dur-fast) var(--ease-out),
      opacity var(--dur-fast) var(--ease-out);
  }

  .dock-row-model.flagged {
    color: var(--roger-amber);
    opacity: 0.92;
  }

  .dock-row-model :global(.dock-flag-icon) {
    flex: 0 0 auto;
    color: var(--roger-amber);
  }

  .dock-row:hover .dock-row-model,
  .dock-row:focus-within .dock-row-model,
  .dock-row.context-open .dock-row-model {
    color: var(--text-secondary);
    opacity: 0.95;
  }

  .dock-row.crew-highlighted .dock-row-model {
    color: color-mix(in srgb, var(--crew-accent) 78%, var(--text-primary));
    opacity: 1;
  }

  .dock-row-indicator {
    width: 16px;
    height: 16px;
    flex: 0 0 16px;
    align-self: center;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  /* 16px = one CSS px per sprite cell; other sizes smear the pixel art. */
  .dock-crew-badge svg {
    width: 16px;
    height: 16px;
    display: block;
    transition: filter var(--dur-fast) var(--ease-out);
  }

  .dock-row.crew-highlighted .dock-crew-badge svg {
    filter: drop-shadow(0 0 3px color-mix(in srgb, var(--crew-accent) 70%, transparent));
  }

  .dock-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--text-muted);
  }

  .dock-dot.paused {
    background: var(--warning);
    opacity: 0.8;
  }

  .dock-dot.ready {
    background: var(--warning);
  }

  .dock-dot.done {
    background: var(--success);
    opacity: 0.85;
  }

  .dock-dot.fail {
    background: var(--danger);
  }

  .dock-dot.live {
    background: var(--accent-text);
  }

  .dock-subs {
    margin: 0 0 3px;
    padding: 0;
    list-style: none;
  }

  .dock-sub {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    min-height: 22px;
    padding: 2px 7px 2px 28px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    text-align: left;
    cursor: pointer;
  }

  .dock-sub:hover,
  .dock-sub.thread-hovered,
  .dock-sub.card-open {
    background: var(--sidebar-row-hover);
    color: var(--text-primary);
  }

  .dock-sub:focus-visible,
  .dock-show-now:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -1px;
  }

  .dock-sub-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dock-sub-state {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-size: 10px;
  }

  .dock-show-now {
    flex: 0 0 auto;
    height: 18px;
    padding: 0 7px;
    border: 1px solid var(--border-medium);
    border-radius: 999px;
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: 10px;
    font-weight: 600;
    white-space: nowrap;
    cursor: pointer;
  }

  .dock-show-now:hover:not(:disabled) {
    background: var(--bg-surface-hover);
  }

  .dock-row :global(.dock-folded) {
    transform: rotate(-90deg);
  }

  .dock-dot.muted {
    background: var(--text-muted);
    opacity: 0.7;
  }

  .dock-row-title {
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 500;
    line-height: 16px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dock-row-ticket {
    color: var(--text-secondary);
  }

  .dock-row-detail {
    color: var(--text-muted);
    font-size: 9.5px;
    line-height: 1.25;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .dock-row-detail .failed {
    color: var(--danger);
  }

  .dock-row-age {
    flex: 0 0 auto;
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    height: 16px;
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .dock-row:hover .dock-row-age,
  .dock-row:focus-within .dock-row-age,
  .dock-row:hover > .dock-resume-pill,
  .dock-row:focus-within > .dock-resume-pill,
  .dock-row:hover > .dock-merge-pill,
  .dock-row:focus-within > .dock-merge-pill {
    opacity: 0;
  }

  .dock-merge-pill {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 18px;
    padding: 0 6px;
    margin-right: 4px;
    border: 1px solid var(--accent-border);
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent-text);
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.02em;
    line-height: 1;
    white-space: nowrap;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .dock-merge-cancel-pill {
    flex: 0 0 auto;
    height: 18px;
    padding: 0 6px;
    margin-right: 2px;
    border: 1px solid var(--border-medium);
    border-radius: 999px;
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.02em;
    line-height: 1;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .dock-merge-cancel-pill:hover:not(:disabled) {
    border-color: var(--danger-border, color-mix(in srgb, var(--danger) 48%, transparent));
    background: var(--danger-soft, color-mix(in srgb, var(--danger) 14%, transparent));
    color: var(--danger);
  }

  .dock-merge-cancel-pill:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .dock-merge-cancel-pill:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .dock-resume-pill {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 18px;
    padding: 0 6px;
    margin-right: 4px;
    border: 1px solid var(--warning-border, color-mix(in srgb, var(--warning) 42%, transparent));
    border-radius: 999px;
    background: var(--warning-soft, color-mix(in srgb, var(--warning) 14%, transparent));
    color: var(--warning);
    font: inherit;
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.02em;
    line-height: 1;
    cursor: pointer;
    transition:
      opacity var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .dock-resume-pill:hover:not(:disabled) {
    background: color-mix(in srgb, var(--warning) 22%, transparent);
    border-color: color-mix(in srgb, var(--warning) 62%, transparent);
  }

  .dock-resume-pill.neutral {
    border-color: var(--border-medium);
    background: var(--bg-surface);
    color: var(--text-primary);
  }

  .dock-resume-pill.neutral:hover:not(:disabled) {
    border-color: var(--border-strong);
    background: var(--bg-surface-hover);
  }

  .dock-resume-pill:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .dock-resume-pill:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .dock-row-actions {
    position: absolute;
    right: 3px;
    top: 50%;
    transform: translateY(-50%);
    display: flex;
    align-items: center;
    gap: 1px;
    padding-left: 16px;
    background: linear-gradient(
      90deg,
      transparent,
      color-mix(in srgb, var(--bg-chat) 95%, var(--text-primary)) 34%
    );
    border-radius: 0 var(--radius-sm) var(--radius-sm) 0;
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .dock-row-actions.full-height {
    top: 0;
    bottom: 0;
    padding-left: 36px;
    transform: none;
  }

  /* why: Beside Show now and the fold arrow, which must stay reachable. */
  .dock-row .dock-row-actions.inline {
    display: none;
    position: static;
    padding-left: 0;
    transform: none;
    background: none;
  }

  .dock-row:hover .dock-row-actions.inline,
  .dock-row:focus-within .dock-row-actions.inline {
    display: flex;
  }

  .threads-dock.expanded .dock-row-actions,
  .threads-dock.overlay .dock-row-actions {
    background: linear-gradient(
      90deg,
      transparent,
      color-mix(in srgb, var(--bg-surface) 92%, var(--text-primary)) 34%
    );
  }

  .dock-row:hover .dock-row-actions,
  .dock-row:focus-within .dock-row-actions {
    opacity: 1;
    pointer-events: auto;
  }

  .dock-row.crew-highlighted .dock-row-actions {
    background: linear-gradient(
      90deg,
      transparent,
      color-mix(in srgb, var(--crew-accent) 16%, var(--bg-chat)) 36%
    );
  }

  .dock-foot {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    padding: 4px 2px 0;
  }

  .dock-foot-end {
    margin-left: auto;
  }

  .threads-dock.expanded .dock-foot,
  .threads-dock.overlay .dock-foot {
    padding: 6px 8px;
  }

  .dock-history-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 6px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    opacity: 0.8;
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out),
      opacity var(--dur-fast) var(--ease-out);
  }

  .dock-history-btn:hover {
    background: var(--sidebar-row-hover);
    color: var(--text-primary);
    opacity: 1;
  }

  .dock-foot-meta {
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  /* Collapsed Bottom-Right Status Pill */
  .threads-pill {
    position: absolute;
    right: 16px;
    bottom: 16px;
    z-index: 20;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: 28px;
    padding: 0 9px;
    border: none;
    border-radius: 999px;
    background: transparent;
    box-shadow: none;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out),
      bottom var(--dur-base) var(--ease-out);
  }

  .threads-pill.lifted {
    bottom: 86px;
  }

  .threads-pill:hover {
    background: var(--sidebar-row-hover);
    color: var(--text-primary);
  }

  .threads-pill.crew-highlighted {
    background:
      repeating-linear-gradient(
        -45deg,
        color-mix(in srgb, var(--crew-accent) 14%, transparent) 0 4px,
        color-mix(in srgb, var(--crew-accent) 3%, transparent) 4px 8px
      ),
      color-mix(in srgb, var(--crew-accent) 8%, var(--bg-chat));
    box-shadow:
      inset 0 0 0 1px color-mix(in srgb, var(--crew-accent) 62%, transparent),
      0 0 12px color-mix(in srgb, var(--crew-accent) 26%, transparent);
    color: var(--text-strong);
  }

  .pill-seg {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .pill-sep {
    width: 1px;
    height: 11px;
    background: var(--border-medium);
  }

  .threads-pill :global(.pill-chevron) {
    color: var(--text-muted);
    flex: 0 0 auto;
  }

  .threads-pill :global(.pill-merge-icon) {
    color: var(--accent-text);
    flex: 0 0 auto;
  }

  /* Bottom-Left Utility Cluster (Settings + optional App / CLI / Dev Backend Update Pills) */
  .orch-bottom-left {
    position: absolute;
    left: 16px;
    bottom: 16px;
    z-index: 20;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: calc(100% - 32px);
    transition: bottom var(--dur-base) var(--ease-out);
  }

  .orch-bottom-left:not(.lifted) {
    max-width: min(calc(100% - 32px), max(180px, calc((100% - 680px) / 2 - 28px)));
  }

  .orch-bottom-left.lifted {
    bottom: 86px;
  }

  .orch-settings-btn {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 9px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    user-select: none;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .orch-settings-btn:hover {
    background: var(--sidebar-row-hover);
    color: var(--text-primary);
  }

  .orch-settings-btn:active {
    background: var(--bg-selected);
    color: var(--text-primary);
  }

  /* App Update, CLI Agent Update & Dev Backend Reload Pills */
  .orch-update-pill {
    flex: 0 1 auto;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    height: 28px;
    max-width: 100%;
    padding: 0 11px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--bg-surface);
    color: var(--text-secondary);
    opacity: 0.78;
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    user-select: none;
    transition:
      opacity var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .orch-update-pill:hover:not(:disabled),
  .orch-update-pill:focus-visible {
    opacity: 1;
    background: var(--bg-surface-hover);
    border-color: var(--accent-border);
    color: var(--text-primary);
  }

  .orch-update-pill.updating {
    opacity: 1;
    background: var(--bg-surface);
    border-color: var(--border-medium);
    color: var(--text-primary);
    cursor: default;
  }

  .orch-update-pill.error {
    opacity: 1;
    background: var(--bg-surface);
    border-color: var(--danger);
    color: var(--text-primary);
  }

  .orch-update-pill.error:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    border-color: var(--danger);
  }

  .orch-update-icons {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: 0 0 auto;
  }

  .orch-update-label {
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .orch-update-pill :global(.orch-update-arrow),
  .orch-update-pill :global(.orch-update-spin) {
    flex: 0 0 auto;
    color: var(--accent-text);
  }

  .orch-update-pill :global(.orch-update-error-icon) {
    color: var(--danger);
  }

  .orch-update-pill :global(.orch-update-spin) {
    animation: orch-update-spin var(--dur-spin, 1s) linear infinite;
  }

  @keyframes orch-update-spin {
    from {
      transform: rotate(0deg);
    }
    to {
      transform: rotate(360deg);
    }
  }

  .standalone-chat-scrim {
    position: absolute;
    inset: 0;
    z-index: 31;
    background: color-mix(in srgb, var(--bg-chat) 45%, transparent);
  }

  .standalone-chat-dock {
    position: absolute;
    top: 12px;
    right: 12px;
    bottom: 12px;
    width: clamp(380px, 34vw, 460px);
    z-index: 32;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-elevated, var(--bg-surface));
    box-shadow: var(--shadow-pop);
  }

  .standalone-chat-dock.overlay {
    left: 12px;
    right: 12px;
    width: auto;
  }

  .standalone-chat-loading {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
  }

  /* Truly Full-Screen Expanded Artifact / Diff / Logs Viewer */
  .orch-fullscreen {
    position: fixed;
    inset: 0;
    z-index: calc(var(--z-modal) - 10);
    display: flex;
    flex-direction: column;
    background: var(--bg-chat);
    overflow: hidden;
    animation: orch-fs-in var(--dur-fast) var(--ease-out);
  }

  .orch-fullscreen-body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  @keyframes orch-fs-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .status-dot.live,
    .orch-fullscreen,
    .orch-update-pill :global(.orch-update-spin) {
      animation: none;
    }
    .orch-stage,
    .deck-overlay,
    .threads-dock,
    .threads-pill,
    .orch-bottom-left,
    .orch-settings-btn,
    .orch-update-pill {
      transition: none;
    }
  }
</style>
