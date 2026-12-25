<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import {
    AlertTriangle,
    ArrowLeft,
    ArrowUpRight,
    Box,
    ChevronDown,
    Crosshair,
    Database,
    EyeOff,
    FileCode2,
    FileMinus2,
    FilePlus2,
    FolderGit2,
    GitBranch,
    GitCommitHorizontal,
    GitCompare,
    Layers,
    LayoutGrid,
    Minus,
    Orbit,
    Package,
    Plus,
    RefreshCw,
    Scan,
    Share2,
    Sparkles,
    X
  } from 'lucide-svelte';
  import { api } from '../../api';
  import { registerEscapeLayer } from '../../escapeStack';
  import {
    CREW_BOT_DEFS,
    ROGER_APP_AVATAR_ANTENNA_TIP_RECTS,
    ROGER_APP_AVATAR_BODY_RECTS,
    ROGER_APP_AVATAR_PALETTE,
    ROGER_APP_AVATAR_VISOR_BAR,
    ROGER_APP_AVATAR_VISOR_CAVITY,
    type CrewThreadIdentity
  } from '../../orchestratorCrew';
  import { isReviewableTaskStatus } from '../../orchestratorReviewMeta';
  import { stripStatusRefs } from '../../markdownInline';
  import { describeThreadStatus } from '../../threadStatus';
  import {
    classifyChangeImpactEdge,
    computeRepoChangeImpact,
    resolveIndexForTaskDiff,
    selectImpactEligibleTasks,
    type ChangeImpactEdgeClass,
    type DomainChangeImpact,
    type RepoChangeImpactModel,
    type SubmoduleChangeImpact
  } from '../../repoChangeImpact';
  import {
    LAYER_LABELS,
    buildRepoNetworkModel,
    layoutUnifiedNetworkCanvas,
    layoutUnifiedObsidianCanvas,
    ORBIT_STYLES,
    ORBIT_STYLE_STORAGE_KEY,
    isOrbit25ViewMode,
    isOrbitViewMode,
    loadOrbitStyle,
    resolveBoardThreadIsolation,
    resolveGraphZoomLod,
    resolveInitialViewMode,
    saveRepoNetworkViewMode,
    viewModeForCanvasSetting,
    type AppViewFilter,
    type BoardThreadIsolation,
    type DomainEmergingItem,
    type GraphZoomLod,
    type LiveTaskActivityInput,
    type PositionedDomainNode,
    type PositionedGraphHubNode,
    type RepoDomainView,
    type RepoNetworkFrame,
    type OrbitViewMode,
    type RepoNetworkViewMode,
    type RepoViewFilter,
    type ThreadHoverSource
  } from '../../repoDomainNetwork';
  import type {
    GitDiffFile,
    GitDiffResponse,
    OrchTask,
    OrchestratorCanvasMode,
    ProjectRepoIndex,
    RepoAppNode
  } from '../../types';
  import { Spinner } from '../ui';
  import OrbitStyleMenu from './OrbitStyleMenu.svelte';
  import RogerCrewAmbient from './RogerCrewAmbient.svelte';

  interface EmbeddedImpactInput {
    task: OrchTask;
    diff: GitDiffResponse;
    index: ProjectRepoIndex;
  }

  interface InspectDiffOpts {
    taskId: string;
    paths?: string[] | null;
    focusPath?: string | null;
    label?: string | null;
  }

  interface Props {
    indexes: readonly ProjectRepoIndex[];
    indexesLoading?: boolean;
    reindexingProjectIds?: Readonly<Record<string, boolean>>;
    refiningProjectIds?: Readonly<Record<string, boolean>>;
    tasks: readonly OrchTask[];
    liveActivityByTask: Readonly<Record<string, LiveTaskActivityInput>>;
    identities: Readonly<Record<string, CrewThreadIdentity>>;
    forging?: boolean;
    dispatchSeq?: number;
    preferredCanvasMode?: OrchestratorCanvasMode;
    hoveredTaskId?: string | null;
    hoveredTaskSource?: ThreadHoverSource;
    rightDockInset?: number;
    leftDockInset?: number;
    /** A collapsed side pane's pill sits where the bottom-left controls normally do. */
    bottomLeftPill?: boolean;
    repoFilter?: RepoViewFilter;
    bottomLift?: boolean;
    embeddedImpact?: EmbeddedImpactInput | null;
    orbit25?: Snippet;
    toolbarHidden?: boolean;
    isPlain?: boolean;
    onTogglePlain?: () => void;
    onViewModeChange?: (mode: RepoNetworkViewMode) => void;
    onRepoFilterChange?: (filter: RepoViewFilter) => void;
    onHoverThread?: (taskId: string | null, source?: ThreadHoverSource) => void;
    onOpenThread: (taskId: string) => void;
    onAttachThread?: (taskId: string) => void;
    onInspectDiff?: (opts: InspectDiffOpts) => void;
    onReindexProject?: (projectId: string) => void;
    onRefineProject?: (projectId: string) => void;
    onReindexAll?: () => void;
    onOpenSettings?: () => void;
  }

  let {
    indexes,
    indexesLoading = false,
    reindexingProjectIds = {},
    refiningProjectIds = {},
    tasks,
    liveActivityByTask,
    identities,
    forging = false,
    dispatchSeq = 0,
    preferredCanvasMode,
    hoveredTaskId = null,
    hoveredTaskSource = 'dock',
    rightDockInset = 0,
    leftDockInset = 0,
    bottomLeftPill = false,
    repoFilter = 'auto',
    bottomLift = false,
    embeddedImpact = null,
    orbit25,
    toolbarHidden = false,
    isPlain = false,
    onTogglePlain,
    onViewModeChange,
    onRepoFilterChange,
    onHoverThread,
    onOpenThread,
    onAttachThread,
    onInspectDiff,
    onReindexProject,
    onRefineProject,
    onReindexAll,
    onOpenSettings
  }: Props = $props();

  const MIN_ZOOM = 0.18;
  const MAX_ZOOM = 2.2;
  const CANVAS_EDGE_PAD = 36;
  const DOT_GRID_STEP = 24;
  const INTERACT_IDLE_MS = 140;
  const UI_SCALE_SYNC_INTERVAL_MS = 100;

  let viewMode = $state<RepoNetworkViewMode>(
    resolveInitialViewMode(untrack(() => preferredCanvasMode))
  );
  let orbitStyle = $state<OrbitViewMode>(
    untrack(() => (isOrbitViewMode(viewMode) ? viewMode : loadOrbitStyle()))
  );
  let lastPreferredCanvasMode = untrack(() => preferredCanvasMode);
  let smartFocus = $state(true);
  let localRepoFilter = $state<RepoViewFilter>(untrack(() => repoFilter));
  let lastPropRepoFilter = untrack(() => repoFilter);
  let localAppFilter = $state<AppViewFilter>('all');
  let selectedDomainRef = $state<{ repoId: string; domainId: string } | null>(null);
  let selectedSubmoduleId = $state<string | null>(null);
  let hoveredDomainKey = $state<string | null>(null);
  let hoveredSatelliteKey = $state<string | null>(null);
  let hoveredLayer = $state<string | null>(null);
  let indexPopoverOpen = $state(false);
  let indexPopoverWrapEl = $state<HTMLDivElement | null>(null);

  // Change Impact selector & cached diff state (main canvas)
  let selectedImpactTaskId = $state<string | null>(null);
  let impactPickerOpen = $state(false);
  let impactPickerWrapEl = $state<HTMLDivElement | null>(null);
  let impactDiffCache = $state<
    Record<
      string,
      { key: string; status: 'loading' | 'loaded' | 'error'; diff: GitDiffResponse | null; error?: string }
    >
  >({});
  let lastImpactFitSig = '';

  // Spatial canvas camera state (reactive only for settled HUD display / label LOD)
  let viewportEl = $state<HTMLDivElement | null>(null);
  let worldEl = $state<HTMLDivElement | null>(null);
  let dotGridEl = $state<HTMLDivElement | null>(null);
  let viewW = $state(0);
  let viewH = $state(0);
  let uiScale = $state(1);
  let showAllSatLabels = $state(false);
  let smoothTransform = $state(false);
  let isDragging = $state(false);

  // Imperative live camera coordinates (never trigger per-tick Svelte reactivity)
  let camScale = 1;
  let camTx = 0;
  let camTy = 0;
  let currentLod: GraphZoomLod = 'mid';
  let viewportLeft = 0;
  let viewportTop = 0;
  let userInteracted = false;
  let cameraRafId: number | null = null;
  let interactIdleTimer: ReturnType<typeof setTimeout> | null = null;
  let isInteracting = false;
  let lastUiSyncMs = 0;

  let dragPointerId: number | null = null;
  let dragStartX = 0;
  let dragStartY = 0;
  let dragOriginTx = 0;
  let dragOriginTy = 0;
  let lastLayoutSig = '';
  let smoothTimer: ReturnType<typeof setTimeout> | null = null;
  let savedCameraBeforeHover: {
    scale: number;
    tx: number;
    ty: number;
    userInteracted: boolean;
  } | null = null;
  let lastFramedHoverSig = '';

  function cancelHoverCameraRestore() {
    savedCameraBeforeHover = null;
  }

  function setViewMode(next: RepoNetworkViewMode) {
    if (viewMode === next) return;
    const leavingOrbit = isOrbitViewMode(viewMode) && !isOrbitViewMode(next);
    viewMode = next;
    saveRepoNetworkViewMode(next);
    onViewModeChange?.(next);
    hoveredDomainKey = null;
    hoveredSatelliteKey = null;
    hoveredLayer = null;
    if (isOrbitViewMode(next)) {
      orbitStyle = next;
      saveRepoNetworkViewMode(next, ORBIT_STYLE_STORAGE_KEY);
      selectedDomainRef = null;
      selectedSubmoduleId = null;
      impactPickerOpen = false;
    } else if (leavingOrbit) {
      userInteracted = false;
      lastLayoutSig = '';
    }
  }

  // Sync preferredCanvasMode only when the Settings value changes after mount
  $effect(() => {
    const pref = preferredCanvasMode;
    if (pref === undefined || pref === lastPreferredCanvasMode) return;
    lastPreferredCanvasMode = pref;
    untrack(() => setViewMode(viewModeForCanvasSetting(pref, viewMode)));
  });

  // Keep controlled prop synced only when parent updates repoFilter externally
  $effect(() => {
    const next = repoFilter;
    if (next === lastPropRepoFilter) return;
    lastPropRepoFilter = next;
    if (localRepoFilter !== next) {
      localRepoFilter = next;
      localAppFilter = 'all';
    }
  });

  const isEmbeddedImpact = $derived(Boolean(embeddedImpact));
  const effectiveViewMode = $derived<RepoNetworkViewMode>(isEmbeddedImpact ? 'graph' : viewMode);
  const isOrbitView = $derived(isOrbitViewMode(effectiveViewMode));
  const orbitLabel = $derived(ORBIT_STYLES.find((style) => style.mode === orbitStyle)?.label);
  const activeRepoFilter = $derived(localRepoFilter);
  const runningTasks = $derived(tasks.filter((t) => t.status === 'running'));
  const impactEligibleTasks = $derived(
    isEmbeddedImpact ? [] : selectImpactEligibleTasks(tasks, indexes)
  );

  // Clear selected impact task if it is no longer eligible (e.g. merged/cancelled/removed)
  $effect(() => {
    if (!selectedImpactTaskId) return;
    if (!impactEligibleTasks.some((t) => t.id === selectedImpactTaskId)) {
      selectedImpactTaskId = null;
    }
  });

  const taskById = $derived.by(() => {
    const map: Record<string, OrchTask> = {};
    for (const t of tasks) map[t.id] = t;
    return map;
  });

  const selectedImpactTask = $derived(
    selectedImpactTaskId ? (taskById[selectedImpactTaskId] ?? null) : null
  );

  const selectedImpactCacheKey = $derived(
    selectedImpactTask
      ? `${selectedImpactTask.id}|${selectedImpactTask.updated_at}|${selectedImpactTask.worktree_path ?? ''}`
      : null
  );

  const selectedImpactDiffEntry = $derived(
    selectedImpactTaskId ? (impactDiffCache[selectedImpactTaskId] ?? null) : null
  );

  const isImpactDiffLoading = $derived(
    !isEmbeddedImpact &&
      Boolean(selectedImpactTaskId) &&
      selectedImpactDiffEntry?.key === selectedImpactCacheKey &&
      selectedImpactDiffEntry?.status === 'loading'
  );

  const impactDiffError = $derived(
    !isEmbeddedImpact &&
      selectedImpactTaskId &&
      selectedImpactDiffEntry?.key === selectedImpactCacheKey &&
      selectedImpactDiffEntry?.status === 'error'
      ? (selectedImpactDiffEntry.error ?? 'Failed to load diff')
      : null
  );

  // Lazy-fetch task diff when user selects a change on the main Graph canvas
  $effect(() => {
    if (isEmbeddedImpact) return;
    const task = selectedImpactTask;
    const cacheKey = selectedImpactCacheKey;
    if (!task || !cacheKey) return;
    const existing = untrack(() => impactDiffCache[task.id]);
    if (existing && existing.key === cacheKey && (existing.status === 'loading' || existing.status === 'loaded')) {
      return;
    }
    untrack(() => {
      impactDiffCache = {
        ...impactDiffCache,
        [task.id]: { key: cacheKey, status: 'loading', diff: null }
      };
      void api
        .getOrchestratorTaskDiff(task.id)
        .then((diff) => {
          if (impactDiffCache[task.id]?.key !== cacheKey) return;
          impactDiffCache = {
            ...impactDiffCache,
            [task.id]: { key: cacheKey, status: 'loaded', diff }
          };
        })
        .catch((err: unknown) => {
          if (impactDiffCache[task.id]?.key !== cacheKey) return;
          impactDiffCache = {
            ...impactDiffCache,
            [task.id]: {
              key: cacheKey,
              status: 'error',
              diff: null,
              error: err instanceof Error ? err.message : 'Failed to load diff'
            }
          };
        });
    });
  });

  const activeImpact = $derived.by((): RepoChangeImpactModel | null => {
    if (embeddedImpact) {
      return computeRepoChangeImpact({
        index: embeddedImpact.index,
        diff: embeddedImpact.diff,
        taskId: embeddedImpact.task.id,
        title: embeddedImpact.task.title,
        branch: embeddedImpact.task.branch
      });
    }
    if (
      selectedImpactTask &&
      selectedImpactDiffEntry &&
      selectedImpactDiffEntry.key === selectedImpactCacheKey &&
      selectedImpactDiffEntry.status === 'loaded' &&
      selectedImpactDiffEntry.diff
    ) {
      const idx = resolveIndexForTaskDiff(selectedImpactTask, selectedImpactDiffEntry.diff, indexes);
      if (!idx) return null;
      return computeRepoChangeImpact({
        index: idx,
        diff: selectedImpactDiffEntry.diff,
        taskId: selectedImpactTask.id,
        title: selectedImpactTask.title,
        branch: selectedImpactTask.branch
      });
    }
    return null;
  });

  const effectiveIndexes = $derived(embeddedImpact ? [embeddedImpact.index] : indexes);

  const model = $derived(
    buildRepoNetworkModel({
      indexes: effectiveIndexes,
      tasks: isEmbeddedImpact ? [] : tasks,
      liveActivityByTask: isEmbeddedImpact ? {} : liveActivityByTask,
      smartFocus: activeImpact ? false : smartFocus,
      repoFilter: embeddedImpact ? embeddedImpact.index.project_id : activeRepoFilter,
      appFilter: localAppFilter
    })
  );

  // Merge newly added sub-modules from Change Impact into orbital emerging satellites (zero layout shift)
  const enrichedFrames = $derived.by((): RepoNetworkFrame[] => {
    const impact = activeImpact;
    if (!impact) return model.frames;
    return model.frames.map((frame) => {
      if (frame.index.project_id !== impact.repoId) return frame;
      const augmentDomain = (d: RepoDomainView): RepoDomainView => {
        const di = impact.byDomain[d.node.id];
        if (!di || di.emergingSubmodules.length === 0) return d;
        const existingIds = new Set(d.activity.emergingSubmodules.map((e) => e.id));
        const extra: DomainEmergingItem[] = [];
        for (const em of di.emergingSubmodules) {
          if (existingIds.has(em.submoduleId)) continue;
          extra.push({
            id: em.submoduleId,
            label: em.label,
            path: em.path,
            fileCount: em.fileCount,
            files: em.files.map((f) => f.path),
            taskIds: impact.taskId ? [impact.taskId] : []
          });
        }
        if (extra.length === 0) return d;
        return {
          ...d,
          activity: {
            ...d.activity,
            emergingSubmodules: [...d.activity.emergingSubmodules, ...extra]
          }
        };
      };
      return {
        ...frame,
        allDomains: frame.allDomains.map(augmentDomain),
        visibleDomains: frame.visibleDomains.map(augmentDomain),
        dormantDomains: frame.dormantDomains.map(augmentDomain)
      };
    });
  });

  const boardLayout = $derived(
    effectiveViewMode === 'board'
      ? layoutUnifiedNetworkCanvas(enrichedFrames, model.bridges)
      : null
  );
  const graphLayout = $derived(
    effectiveViewMode === 'graph'
      ? layoutUnifiedObsidianCanvas(enrichedFrames, model.bridges)
      : null
  );

  const boardIsolationEnabled = $derived(
    !activeImpact &&
      effectiveViewMode === 'board' &&
      hoveredTaskId !== null &&
      hoveredTaskSource !== 'canvas'
  );
  const boardIsolation = $derived.by((): BoardThreadIsolation =>
    boardIsolationEnabled
      ? resolveBoardThreadIsolation(boardLayout, hoveredTaskId)
      : resolveBoardThreadIsolation(null, null)
  );
  const hoveredTask = $derived(hoveredTaskId ? (taskById[hoveredTaskId] ?? null) : null);
  const isolatedZoneLabelLeftByKey = $derived.by((): Record<string, number> => {
    const out: Record<string, number> = {};
    if (!boardIsolation.active) return out;
    for (const n of boardIsolation.visibleNodes) {
      const zk =
        n.zoneKey ?? (n.view.appId ? `${n.view.repoId}::${n.view.appId}` : `${n.view.repoId}::repo`);
      const prev = out[zk];
      if (prev === undefined || n.x < prev) {
        out[zk] = n.x;
      }
    }
    return out;
  });

  const canvasSize = $derived(
    effectiveViewMode === 'graph' && graphLayout
      ? { width: graphLayout.width, height: graphLayout.height }
      : { width: boardLayout?.width ?? 640, height: boardLayout?.height ?? 360 }
  );

  const activeEdges = $derived(
    effectiveViewMode === 'graph' && graphLayout ? graphLayout.edges : (boardLayout?.edges ?? [])
  );

  const activeBridges = $derived(
    effectiveViewMode === 'graph' && graphLayout
      ? graphLayout.bridges
      : (boardLayout?.bridges ?? [])
  );

  const activeZones = $derived(
    effectiveViewMode === 'graph' && graphLayout ? graphLayout.zones : (boardLayout?.zones ?? [])
  );

  const graphLayerLegend = $derived.by(() => {
    if (effectiveViewMode !== 'graph' || !graphLayout) return [];
    const seen = new Set<string>();
    for (const h of graphLayout.hubs) {
      seen.add(h.view.node.layer || 'core');
    }
    const order = ['ui', 'api', 'core', 'data', 'infra', 'tools', 'docs'];
    return Array.from(seen)
      .sort((a, b) => {
        const ia = order.indexOf(a);
        const ib = order.indexOf(b);
        return (ia === -1 ? 99 : ia) - (ib === -1 ? 99 : ib);
      })
      .map((layer) => ({
        layer,
        label: layerLegendLabel(layer)
      }));
  });

  const isSingleRepo = $derived(model.frames.length === 1);
  const singleFrame = $derived(isSingleRepo ? model.frames[0] : null);
  const monorepoApps = $derived.by((): readonly RepoAppNode[] => {
    if (!singleFrame?.index.is_monorepo) return [];
    const apps = singleFrame.index.apps ?? [];
    return apps.length > 1 ? apps : [];
  });
  const selectedAppNode = $derived.by((): RepoAppNode | null => {
    if (!singleFrame?.selectedAppId) return null;
    return monorepoApps.find((a) => a.id === singleFrame.selectedAppId) ?? null;
  });
  const appDomainCounts = $derived.by(() => {
    const counts: Record<string, number> = {};
    if (!singleFrame) return counts;
    for (const d of singleFrame.index.domains) {
      if (d.app_id) counts[d.app_id] = (counts[d.app_id] ?? 0) + 1;
    }
    return counts;
  });
  const activeAppIds = $derived.by(() => {
    const set = new Set<string>();
    if (!singleFrame) return set;
    for (const d of singleFrame.allDomains) {
      if (
        d.appId &&
        (d.activity.stationedTaskIds.length > 0 || d.activity.touchedByTaskIds.length > 0)
      ) {
        set.add(d.appId);
      }
    }
    return set;
  });
  const zoomPercent = $derived(Math.round(uiScale * 100));

  // Set of focused `${repoId}::${domainId}` keys for Smart Focus in-place dimming (zero layout shift)
  const focusedDomainKeys = $derived.by(() => {
    const keys = new Set<string>();
    for (const frame of model.frames) {
      for (const d of frame.visibleDomains) {
        keys.add(`${frame.index.project_id}::${d.node.id}`);
      }
    }
    return keys;
  });

  const hasActiveSynapses = $derived(
    activeEdges.some((e) => e.synapseState === 'firing' || e.synapseState === 'warm') ||
      activeBridges.some((b) => b.active)
  );

  const hasActiveNodes = $derived.by(() => {
    const views =
      effectiveViewMode === 'graph' && graphLayout
        ? graphLayout.hubs.map((h) => h.view)
        : (boardLayout?.nodes.map((n) => n.view) ?? []);
    return views.some(
      (v) => v.activity.stationedTaskIds.length > 0 || v.activity.touchedByTaskIds.length > 0
    );
  });

  const selectedDomainKey = $derived(
    selectedDomainRef ? `${selectedDomainRef.repoId}::${selectedDomainRef.domainId}` : null
  );

  const focusAnchorKey = $derived(hoveredDomainKey ?? selectedDomainKey);

  // 1-hop neighborhood of hovered or selected domain for synaptic trace highlighting
  const tracedNeighborKeys = $derived.by((): Set<string> | null => {
    if (!focusAnchorKey) return null;
    const set = new Set<string>([focusAnchorKey]);
    for (const edge of activeEdges) {
      const rid = edge.repoId ?? '';
      const fromKey = `${rid}::${edge.from}`;
      const toKey = `${rid}::${edge.to}`;
      if (fromKey === focusAnchorKey) set.add(toKey);
      else if (toKey === focusAnchorKey) set.add(fromKey);
    }
    for (const b of activeBridges) {
      const fromKey = `${b.fromRepoId}::${b.fromDomainId}`;
      const toKey = `${b.toRepoId}::${b.toDomainId}`;
      if (fromKey === focusAnchorKey) set.add(toKey);
      else if (toKey === focusAnchorKey) set.add(fromKey);
    }
    return set;
  });

  const selectedDomainView = $derived.by((): RepoDomainView | null => {
    if (!selectedDomainRef) return null;
    const frame = enrichedFrames.find((f) => f.index.project_id === selectedDomainRef?.repoId);
    if (!frame) return null;
    return frame.allDomains.find((d) => d.node.id === selectedDomainRef?.domainId) ?? null;
  });

  const selectedFrame = $derived.by((): RepoNetworkFrame | null => {
    if (!selectedDomainRef) return null;
    return enrichedFrames.find((f) => f.index.project_id === selectedDomainRef?.repoId) ?? null;
  });

  const selectedDomainImpact = $derived.by((): DomainChangeImpact | null => {
    if (!activeImpact || !selectedDomainView) return null;
    if (selectedDomainView.repoId !== activeImpact.repoId) return null;
    return activeImpact.byDomain[selectedDomainView.node.id] ?? null;
  });

  const selectedSubmoduleImpact = $derived.by((): SubmoduleChangeImpact | null => {
    if (!selectedDomainImpact || !selectedSubmoduleId) return null;
    return selectedDomainImpact.submodules[selectedSubmoduleId] ?? null;
  });

  // Escape closes inspector or popovers cleanly
  $effect(() => {
    if (!selectedDomainRef && !indexPopoverOpen && !impactPickerOpen) return;
    return untrack(() =>
      registerEscapeLayer('orch-repo-network', () => {
        if (impactPickerOpen) {
          impactPickerOpen = false;
        } else if (indexPopoverOpen) {
          indexPopoverOpen = false;
        } else if (selectedDomainRef) {
          selectedDomainRef = null;
          selectedSubmoduleId = null;
        }
      })
    );
  });

  // Close indexed repos popover on outside click
  $effect(() => {
    if (!indexPopoverOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      if (indexPopoverWrapEl && !indexPopoverWrapEl.contains(e.target as Node)) {
        indexPopoverOpen = false;
      }
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    return () => document.removeEventListener('pointerdown', onPointerDown, true);
  });

  // Close Change Impact picker popover on outside click
  $effect(() => {
    if (!impactPickerOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      if (impactPickerWrapEl && !impactPickerWrapEl.contains(e.target as Node)) {
        impactPickerOpen = false;
      }
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    return () => document.removeEventListener('pointerdown', onPointerDown, true);
  });

  // Clear selection if selected repo is no longer in active frames
  $effect(() => {
    if (!selectedDomainRef) return;
    const stillVisible = model.frames.some(
      (f) => f.index.project_id === selectedDomainRef?.repoId
    );
    if (!stillVisible) {
      selectedDomainRef = null;
    }
  });

  function clamp(val: number, lo: number, hi: number): number {
    return Math.max(lo, Math.min(hi, val));
  }

  function clearSmoothTransform() {
    smoothTransform = false;
    worldEl?.classList.remove('smooth');
    if (smoothTimer) {
      clearTimeout(smoothTimer);
      smoothTimer = null;
    }
  }

  function triggerSmoothTransform() {
    smoothTransform = true;
    worldEl?.classList.add('smooth');
    if (smoothTimer) clearTimeout(smoothTimer);
    smoothTimer = setTimeout(() => {
      smoothTransform = false;
      worldEl?.classList.remove('smooth');
      smoothTimer = null;
    }, 280);
  }

  function applyCameraDom() {
    const nextLod = resolveGraphZoomLod(camScale, currentLod);
    currentLod = nextLod;
    if (worldEl) {
      worldEl.style.transform = `translate3d(${camTx}px, ${camTy}px, 0) scale(${camScale})`;
      worldEl.classList.toggle('lod-overview', currentLod === 'overview');
      worldEl.classList.toggle('lod-detail', currentLod === 'detail');
    }
    if (dotGridEl) {
      const ox = ((camTx % DOT_GRID_STEP) + DOT_GRID_STEP) % DOT_GRID_STEP;
      const oy = ((camTy % DOT_GRID_STEP) + DOT_GRID_STEP) % DOT_GRID_STEP;
      dotGridEl.style.transform = `translate3d(${ox}px, ${oy}px, 0)`;
    }
  }

  function syncUiScale(force = false) {
    if (force) {
      uiScale = camScale;
      showAllSatLabels = currentLod === 'detail';
      lastUiSyncMs = typeof performance !== 'undefined' ? performance.now() : Date.now();
      return;
    }
    const now = typeof performance !== 'undefined' ? performance.now() : Date.now();
    if (now - lastUiSyncMs >= UI_SCALE_SYNC_INTERVAL_MS) {
      uiScale = camScale;
      lastUiSyncMs = now;
    }
  }

  function endInteraction() {
    if (interactIdleTimer) {
      clearTimeout(interactIdleTimer);
      interactIdleTimer = null;
    }
    isInteracting = false;
    viewportEl?.classList.remove('is-interacting');
    syncUiScale(true);
  }

  function beginInteraction(autoRelease = true) {
    if (!isInteracting) {
      isInteracting = true;
      viewportEl?.classList.add('is-interacting');
    }
    if (interactIdleTimer) {
      clearTimeout(interactIdleTimer);
      interactIdleTimer = null;
    }
    if (autoRelease) {
      interactIdleTimer = setTimeout(endInteraction, INTERACT_IDLE_MS);
    }
  }

  function scheduleCameraFrame(autoRelease = true) {
    clearSmoothTransform();
    beginInteraction(autoRelease);
    if (cameraRafId === null) {
      cameraRafId = requestAnimationFrame(() => {
        cameraRafId = null;
        applyCameraDom();
        syncUiScale(false);
      });
    }
  }

  function commitCamera(animate = false) {
    if (cameraRafId !== null) {
      cancelAnimationFrame(cameraRafId);
      cameraRafId = null;
    }
    if (animate) triggerSmoothTransform();
    else clearSmoothTransform();
    applyCameraDom();
    syncUiScale(true);
  }

  function getSafeInsets() {
    const hasAppBar = monorepoApps.length > 1;
    const top = activeImpact
      ? isEmbeddedImpact
        ? hasAppBar
          ? 104
          : 64
        : hasAppBar
          ? 140
          : 104
      : hasAppBar
        ? 132
        : isSingleRepo
          ? 96
          : 64;
    return {
      top,
      bottom: bottomLift ? 148 : 88,
      left: CANVAS_EDGE_PAD,
      right: selectedDomainView && viewW > 860 ? 336 : CANVAS_EDGE_PAD
    };
  }

  function clampTranslation(nextTx: number, nextTy: number, s: number): { x: number; y: number } {
    if (viewW <= 0 || viewH <= 0 || canvasSize.width <= 0 || canvasSize.height <= 0) {
      return { x: nextTx, y: nextTy };
    }
    const scaledW = canvasSize.width * s;
    const scaledH = canvasSize.height * s;
    const keepVisibleX = Math.min(180, scaledW * 0.45);
    const keepVisibleY = Math.min(140, scaledH * 0.45);

    const minX = keepVisibleX - scaledW;
    const maxX = viewW - keepVisibleX;
    const minY = keepVisibleY - scaledH;
    const maxY = viewH - keepVisibleY;

    return {
      x: clamp(nextTx, Math.min(minX, maxX), Math.max(minX, maxX)),
      y: clamp(nextTy, Math.min(minY, maxY), Math.max(minY, maxY))
    };
  }

  function fitToView(animate = true) {
    if (viewW <= 0 || viewH <= 0 || canvasSize.width <= 0 || canvasSize.height <= 0) return;
    const insets = getSafeInsets();
    const availW = Math.max(180, viewW - insets.left - insets.right);
    const availH = Math.max(160, viewH - insets.top - insets.bottom);
    const fit = clamp(
      Math.min(availW / canvasSize.width, availH / canvasSize.height, 1),
      MIN_ZOOM,
      1
    );
    camScale = fit;
    camTx = Math.round(insets.left + (availW - canvasSize.width * fit) / 2);
    camTy = Math.round(insets.top + (availH - canvasSize.height * fit) / 2);
    commitCamera(animate);
  }

  function zoomToActual(anchorX?: number, anchorY?: number) {
    if (viewW <= 0 || viewH <= 0) return;
    cancelHoverCameraRestore();
    userInteracted = true;
    if (anchorX !== undefined && anchorY !== undefined) {
      const ratio = 1 / camScale;
      const clamped = clampTranslation(
        anchorX - (anchorX - camTx) * ratio,
        anchorY - (anchorY - camTy) * ratio,
        1
      );
      camScale = 1;
      camTx = Math.round(clamped.x);
      camTy = Math.round(clamped.y);
      commitCamera(true);
      return;
    }
    const insets = getSafeInsets();
    const availW = Math.max(180, viewW - insets.left - insets.right);
    const availH = Math.max(160, viewH - insets.top - insets.bottom);
    camScale = 1;
    camTx = Math.round(insets.left + (availW - canvasSize.width) / 2);
    camTy = Math.round(insets.top + (availH - canvasSize.height) / 2);
    commitCamera(true);
  }

  function zoomBy(factor: number, anchorX?: number, anchorY?: number, animate = false) {
    if (viewW <= 0 || viewH <= 0) return;
    cancelHoverCameraRestore();
    userInteracted = true;
    const nextScale = clamp(camScale * factor, MIN_ZOOM, MAX_ZOOM);
    if (Math.abs(nextScale - camScale) < 0.001) return;
    const ax = anchorX ?? viewW / 2;
    const ay = anchorY ?? viewH / 2;
    const ratio = nextScale / camScale;
    const clamped = clampTranslation(
      ax - (ax - camTx) * ratio,
      ay - (ay - camTy) * ratio,
      nextScale
    );
    camScale = nextScale;
    camTx = clamped.x;
    camTy = clamped.y;
    commitCamera(animate);
  }

  function panToNode(repoId: string, domainId: string) {
    const candidates: ReadonlyArray<{ view: RepoDomainView; x: number; y: number; width: number; height: number }> =
      effectiveViewMode === 'graph' && graphLayout ? graphLayout.hubs : (boardLayout?.nodes ?? []);
    const hit = candidates.find(
      (n) => n.view.repoId === repoId && n.view.node.id === domainId
    );
    if (!hit || viewW <= 0 || viewH <= 0) return;
    cancelHoverCameraRestore();
    userInteracted = true;
    const insets = getSafeInsets();
    const targetCx = insets.left + Math.max(180, viewW - insets.left - insets.right) / 2;
    const targetCy = insets.top + Math.max(160, viewH - insets.top - insets.bottom) / 2;
    const targetScale = Math.max(camScale, 0.85);
    const clamped = clampTranslation(
      targetCx - (hit.x + hit.width / 2) * targetScale,
      targetCy - (hit.y + hit.height / 2) * targetScale,
      targetScale
    );
    camScale = targetScale;
    camTx = Math.round(clamped.x);
    camTy = Math.round(clamped.y);
    commitCamera(true);
  }

  function focusActiveDomains() {
    const candidates: ReadonlyArray<{ view: RepoDomainView; x: number; y: number; width: number; height: number }> =
      effectiveViewMode === 'graph' && graphLayout ? graphLayout.hubs : (boardLayout?.nodes ?? []);
    const activeNodes = candidates.filter(
      (n) =>
        n.view.activity.stationedTaskIds.length > 0 ||
        n.view.activity.touchedByTaskIds.length > 0
    );
    if (activeNodes.length === 0 || viewW <= 0 || viewH <= 0) {
      cancelHoverCameraRestore();
      userInteracted = false;
      fitToView(true);
      return;
    }
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const n of activeNodes) {
      minX = Math.min(minX, n.x);
      minY = Math.min(minY, n.y);
      maxX = Math.max(maxX, n.x + n.width);
      maxY = Math.max(maxY, n.y + n.height);
    }
    const pad = effectiveViewMode === 'graph' ? 96 : 64;
    const boxW = Math.max(220, maxX - minX + pad * 2);
    const boxH = Math.max(140, maxY - minY + pad * 2);
    const insets = getSafeInsets();
    const availW = Math.max(180, viewW - insets.left - insets.right);
    const availH = Math.max(160, viewH - insets.top - insets.bottom);
    const targetScale = clamp(Math.min(availW / boxW, availH / boxH, 1.0), 0.55, 1.0);
    const boxCx = (minX + maxX) / 2;
    const boxCy = (minY + maxY) / 2;
    const viewCx = insets.left + availW / 2;
    const viewCy = insets.top + availH / 2;
    const clamped = clampTranslation(
      viewCx - boxCx * targetScale,
      viewCy - boxCy * targetScale,
      targetScale
    );
    cancelHoverCameraRestore();
    userInteracted = true;
    camScale = targetScale;
    camTx = Math.round(clamped.x);
    camTy = Math.round(clamped.y);
    commitCamera(true);
  }

  function focusImpactDomains() {
    const impact = activeImpact;
    if (!impact || viewW <= 0 || viewH <= 0) {
      userInteracted = false;
      fitToView(true);
      return;
    }
    const candidates: ReadonlyArray<{ view: RepoDomainView; x: number; y: number; width: number; height: number }> =
      effectiveViewMode === 'graph' && graphLayout ? graphLayout.hubs : (boardLayout?.nodes ?? []);
    const touchedNodes = candidates.filter(
      (n) => n.view.repoId === impact.repoId && Boolean(impact.byDomain[n.view.node.id])
    );
    if (touchedNodes.length === 0) {
      userInteracted = false;
      fitToView(true);
      return;
    }
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const n of touchedNodes) {
      minX = Math.min(minX, n.x);
      minY = Math.min(minY, n.y);
      maxX = Math.max(maxX, n.x + n.width);
      maxY = Math.max(maxY, n.y + n.height);
    }
    const pad = effectiveViewMode === 'graph' ? 116 : 72;
    const boxW = Math.max(260, maxX - minX + pad * 2);
    const boxH = Math.max(180, maxY - minY + pad * 2);
    const insets = getSafeInsets();
    const availW = Math.max(180, viewW - insets.left - insets.right);
    const availH = Math.max(160, viewH - insets.top - insets.bottom);
    const targetScale = clamp(Math.min(availW / boxW, availH / boxH, 1.05), 0.5, 1.05);
    const boxCx = (minX + maxX) / 2;
    const boxCy = (minY + maxY) / 2;
    const viewCx = insets.left + availW / 2;
    const viewCy = insets.top + availH / 2;
    const clamped = clampTranslation(
      viewCx - boxCx * targetScale,
      viewCy - boxCy * targetScale,
      targetScale
    );
    userInteracted = true;
    camScale = targetScale;
    camTx = Math.round(clamped.x);
    camTy = Math.round(clamped.y);
    commitCamera(true);
  }

  function frameBoardNodes(nodes: readonly PositionedDomainNode[], animate = true) {
    if (nodes.length === 0 || viewW <= 0 || viewH <= 0) return;
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const n of nodes) {
      minX = Math.min(minX, n.x);
      minY = Math.min(minY, n.y);
      maxX = Math.max(maxX, n.x + n.width);
      maxY = Math.max(maxY, n.y + n.height);
    }
    const padX = 72;
    const padY = 84;
    const boxW = Math.max(220, maxX - minX + padX * 2);
    const boxH = Math.max(160, maxY - minY + padY * 2);
    const insets = getSafeInsets();
    const rightInset = Math.max(insets.right, viewW > 860 ? rightDockInset : 0);
    const leftInset = Math.max(insets.left, viewW > 860 ? leftDockInset : 0);
    const availW = Math.max(180, viewW - leftInset - rightInset);
    const availH = Math.max(160, viewH - insets.top - insets.bottom);
    const targetScale = clamp(Math.min(availW / boxW, availH / boxH, 1.0), MIN_ZOOM, 1.0);
    const boxCx = (minX + maxX) / 2;
    const boxCy = (minY + maxY) / 2;
    const viewCx = leftInset + availW / 2;
    const viewCy = insets.top + availH / 2;
    const clamped = clampTranslation(
      viewCx - boxCx * targetScale,
      viewCy - boxCy * targetScale,
      targetScale
    );
    camScale = targetScale;
    camTx = Math.round(clamped.x);
    camTy = Math.round(clamped.y);
    commitCamera(animate);
  }

  // Auto-fit once when Change Impact selection changes
  $effect(() => {
    const impact = activeImpact;
    const mode = effectiveViewMode;
    const hasSize = viewW > 0 && viewH > 0;
    if (!impact || isOrbitViewMode(mode) || !hasSize) {
      if (!impact) lastImpactFitSig = '';
      return;
    }
    const sig = `${mode}::${impact.repoId}::${impact.taskId ?? 'inline'}::${impact.touchedDomainIds.join(',')}`;
    if (sig === lastImpactFitSig) return;
    lastImpactFitSig = sig;
    untrack(() => {
      focusImpactDomains();
    });
  });

  const shouldFrameHoveredBoard = $derived(
    !activeImpact &&
      effectiveViewMode === 'board' &&
      hoveredTaskSource === 'dock' &&
      boardIsolation.active &&
      boardIsolation.visibleNodes.length > 0 &&
      viewW > 0 &&
      viewH > 0
  );
  const hoverFrameSig = $derived(
    shouldFrameHoveredBoard
      ? `${hoveredTaskId}::${boardIsolation.visibleNodes
          .map((n) => `${n.view.repoId}:${n.view.node.id}`)
          .join(',')}`
      : ''
  );

  // Gently frame isolated cards on Threads-dock hover and restore the pre-hover camera on exit.
  $effect(() => {
    const active = shouldFrameHoveredBoard;
    const sig = hoverFrameSig;
    const nodes = boardIsolation.visibleNodes;
    untrack(() => {
      if (active) {
        if (savedCameraBeforeHover === null) {
          savedCameraBeforeHover = {
            scale: camScale,
            tx: camTx,
            ty: camTy,
            userInteracted
          };
        }
        if (sig && sig !== lastFramedHoverSig) {
          lastFramedHoverSig = sig;
          frameBoardNodes(nodes, true);
        }
      } else {
        lastFramedHoverSig = '';
        if (savedCameraBeforeHover !== null) {
          const prev = savedCameraBeforeHover;
          savedCameraBeforeHover = null;
          camScale = prev.scale;
          camTx = prev.tx;
          camTy = prev.ty;
          userInteracted = prev.userInteracted;
          commitCamera(true);
        }
      }
    });
  });

  // Sync imperative camera transform & LOD classes whenever world/grid elements mount
  $effect(() => {
    if (worldEl || dotGridEl) {
      applyCameraDom();
    }
  });

  // Track viewport size cleanly via ResizeObserver
  $effect(() => {
    const el = viewportEl;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const measure = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        viewportLeft = rect.left;
        viewportTop = rect.top;
        viewW = rect.width;
        viewH = rect.height;
        if (!userInteracted && savedCameraBeforeHover === null) {
          fitToView(false);
        }
      }
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  });

  // Auto-fit when switching view mode, repos, monorepo app filter, or structural canvas dimensions (never on live activity ticks!)
  $effect(() => {
    const mode = effectiveViewMode;
    if (isOrbitViewMode(mode)) return;
    const sig = `${mode}::${model.frames.map((f) => `${f.index.project_id}:${f.selectedAppId ?? 'all'}`).join(',')}::${canvasSize.width}x${canvasSize.height}`;
    const hasSize = viewW > 0 && viewH > 0;
    if (!hasSize || model.frames.length === 0) return;
    if (sig !== lastLayoutSig) {
      const animate = lastLayoutSig !== '';
      lastLayoutSig = sig;
      untrack(() => {
        cancelHoverCameraRestore();
        userInteracted = false;
        fitToView(animate);
      });
    }
  });

  // Non-passive wheel listener: Trackpad/Figma style (scroll pans X/Y, pinch or Cmd/Ctrl+wheel zooms at cursor)
  $effect(() => {
    const el = viewportEl;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (isOrbitView || model.frames.length === 0) return;
      const target = e.target as HTMLElement | null;
      if (target?.closest('.domain-inspector, .index-popover, .impact-popover')) return;

      e.preventDefault();
      if (!isInteracting) {
        const rect = el.getBoundingClientRect();
        viewportLeft = rect.left;
        viewportTop = rect.top;
      }
      if (e.ctrlKey || e.metaKey) {
        const factor = Math.exp(-e.deltaY * 0.0045);
        const ax = e.clientX - viewportLeft;
        const ay = e.clientY - viewportTop;
        cancelHoverCameraRestore();
        userInteracted = true;
        const nextScale = clamp(camScale * factor, MIN_ZOOM, MAX_ZOOM);
        if (Math.abs(nextScale - camScale) < 0.001) return;
        const ratio = nextScale / camScale;
        const clamped = clampTranslation(
          ax - (ax - camTx) * ratio,
          ay - (ay - camTy) * ratio,
          nextScale
        );
        camScale = nextScale;
        camTx = clamped.x;
        camTy = clamped.y;
        scheduleCameraFrame(true);
        return;
      }

      cancelHoverCameraRestore();
      userInteracted = true;
      const clamped = clampTranslation(camTx - e.deltaX, camTy - e.deltaY, camScale);
      camTx = clamped.x;
      camTy = clamped.y;
      scheduleCameraFrame(true);
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  });

  $effect(() => {
    return () => {
      if (smoothTimer) clearTimeout(smoothTimer);
      if (interactIdleTimer) clearTimeout(interactIdleTimer);
      if (cameraRafId !== null) cancelAnimationFrame(cameraRafId);
    };
  });

  function handlePointerDown(e: PointerEvent) {
    if (isOrbitView || e.button !== 0 || model.frames.length === 0) return;
    const target = e.target as HTMLElement | null;
    if (
      target?.closest(
        'button, a, input, .net-toolbar, .impact-summary-strip, .floating-repo-caption, .monorepo-app-bar, .synapse-legend, .impact-legend, .graph-layer-legend, .zoom-controls, .domain-inspector, .index-popover, .impact-popover'
      )
    ) {
      return;
    }
    const el = viewportEl;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    viewportLeft = rect.left;
    viewportTop = rect.top;
    dragPointerId = e.pointerId;
    dragStartX = e.clientX;
    dragStartY = e.clientY;
    dragOriginTx = camTx;
    dragOriginTy = camTy;
    isDragging = true;
    clearSmoothTransform();
    try {
      el.setPointerCapture(e.pointerId);
    } catch {
      // Ignore synthetic events without pointer capture.
    }
  }

  function handlePointerMove(e: PointerEvent) {
    if (!isDragging || e.pointerId !== dragPointerId) return;
    const dx = e.clientX - dragStartX;
    const dy = e.clientY - dragStartY;
    const moved = Math.abs(dx) > 2 || Math.abs(dy) > 2;
    if (moved) {
      cancelHoverCameraRestore();
      userInteracted = true;
    }
    const clamped = clampTranslation(dragOriginTx + dx, dragOriginTy + dy, camScale);
    camTx = clamped.x;
    camTy = clamped.y;
    if (moved) {
      scheduleCameraFrame(false);
    }
  }

  function endDrag(e: PointerEvent) {
    if (!isDragging || e.pointerId !== dragPointerId) return;
    isDragging = false;
    dragPointerId = null;
    if (cameraRafId !== null) {
      cancelAnimationFrame(cameraRafId);
      cameraRafId = null;
      applyCameraDom();
    }
    if (isInteracting) {
      endInteraction();
    }
    try {
      viewportEl?.releasePointerCapture(e.pointerId);
    } catch {
      // Ignore if already released.
    }
  }

  function handleDoubleClick(e: MouseEvent) {
    const target = e.target as HTMLElement | null;
    if (
      isOrbitView ||
      model.frames.length === 0 ||
      target?.closest(
        'button, a, .domain-node-wrap, .graph-hub-wrap, .graph-satellite-wrap, .net-toolbar, .impact-summary-strip, .floating-repo-caption, .monorepo-app-bar, .graph-layer-legend, .impact-legend, .zoom-controls, .domain-inspector'
      )
    ) {
      return;
    }
    const rect = viewportEl?.getBoundingClientRect();
    if (Math.abs(camScale - 1) < 0.05) {
      cancelHoverCameraRestore();
      userInteracted = false;
      fitToView(true);
    } else if (rect) {
      viewportLeft = rect.left;
      viewportTop = rect.top;
      zoomToActual(e.clientX - viewportLeft, e.clientY - viewportTop);
    } else {
      zoomToActual();
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (isOrbitView || model.frames.length === 0) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const target = e.target as HTMLElement | null;
    if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)) {
      return;
    }
    if (e.key === '+' || e.key === '=') {
      e.preventDefault();
      zoomBy(1.2, undefined, undefined, true);
    } else if (e.key === '-' || e.key === '_') {
      e.preventDefault();
      zoomBy(1 / 1.2, undefined, undefined, true);
    } else if (e.key === '0') {
      e.preventDefault();
      cancelHoverCameraRestore();
      userInteracted = false;
      fitToView(true);
    } else if (e.key === '1') {
      e.preventDefault();
      zoomToActual();
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault();
      cancelHoverCameraRestore();
      userInteracted = true;
      const c = clampTranslation(camTx + 64, camTy, camScale);
      camTx = c.x;
      camTy = c.y;
      commitCamera(false);
    } else if (e.key === 'ArrowRight') {
      e.preventDefault();
      cancelHoverCameraRestore();
      userInteracted = true;
      const c = clampTranslation(camTx - 64, camTy, camScale);
      camTx = c.x;
      camTy = c.y;
      commitCamera(false);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      cancelHoverCameraRestore();
      userInteracted = true;
      const c = clampTranslation(camTx, camTy + 64, camScale);
      camTx = c.x;
      camTy = c.y;
      commitCamera(false);
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      cancelHoverCameraRestore();
      userInteracted = true;
      const c = clampTranslation(camTx, camTy - 64, camScale);
      camTx = c.x;
      camTy = c.y;
      commitCamera(false);
    }
  }

  function selectRepoFilter(next: RepoViewFilter) {
    localRepoFilter = next;
    localAppFilter = 'all';
    onRepoFilterChange?.(next);
  }

  function selectAppFilter(next: AppViewFilter) {
    localAppFilter = next;
    hoveredDomainKey = null;
    hoveredSatelliteKey = null;
    if (next !== 'all' && selectedDomainRef && singleFrame) {
      const stillInApp = singleFrame.index.domains.some(
        (d) => d.id === selectedDomainRef?.domainId && d.app_id === next
      );
      if (!stillInApp) {
        selectedDomainRef = null;
        selectedSubmoduleId = null;
      }
    }
  }

  function selectDomain(repoId: string, domainId: string, pan = false, submoduleId: string | null = null) {
    if (
      !pan &&
      !submoduleId &&
      selectedDomainRef?.repoId === repoId &&
      selectedDomainRef?.domainId === domainId
    ) {
      selectedDomainRef = null;
      selectedSubmoduleId = null;
    } else {
      selectedDomainRef = { repoId, domainId };
      selectedSubmoduleId = submoduleId;
      if (pan) {
        panToNode(repoId, domainId);
      }
    }
  }

  function jumpToFirstOverlap() {
    for (const frame of model.frames) {
      const hit = frame.allDomains.find((d) => d.activity.overlapRisk);
      if (hit) {
        selectDomain(frame.index.project_id, hit.node.id, true);
        return;
      }
    }
  }

  function activateMainCanvasImpact(taskId: string) {
    selectedImpactTaskId = taskId;
    impactPickerOpen = false;
    selectedDomainRef = null;
    selectedSubmoduleId = null;
    if (isOrbitView) {
      setViewMode('graph');
    } else if (viewMode === 'board') {
      setViewMode('graph');
    }
    const task = taskById[taskId];
    if (task) {
      const targetIdx = resolveIndexForTaskDiff(task, impactDiffCache[taskId]?.diff ?? null, indexes);
      if (targetIdx && localRepoFilter !== targetIdx.project_id) {
        selectRepoFilter(targetIdx.project_id);
      }
    }
  }

  function clearMainCanvasImpact() {
    selectedImpactTaskId = null;
    impactPickerOpen = false;
    selectedDomainRef = null;
    selectedSubmoduleId = null;
    lastImpactFitSig = '';
  }

  function domainImpactFor(repoId: string, domainId: string): DomainChangeImpact | null {
    const impact = activeImpact;
    if (!impact || impact.repoId !== repoId) return null;
    return impact.byDomain[domainId] ?? null;
  }

  function edgeImpactClass(edge: { from: string; to: string; repoId?: string }): ChangeImpactEdgeClass {
    return classifyChangeImpactEdge(edge, activeImpact);
  }

  function formatImpactStatusLabel(state: 'added' | 'modified' | 'deleted'): string {
    if (state === 'added') return 'Added';
    if (state === 'deleted') return 'Deleted';
    return 'Modified';
  }

  function diffFileShortStatus(status: string): 'A' | 'M' | 'D' | 'R' {
    const norm = status.trim().toUpperCase();
    if (norm === 'A' || norm === '?' || norm === '??' || norm === 'ADDED' || norm === 'UNTRACKED') {
      return 'A';
    }
    if (norm === 'D' || norm === 'DELETED') return 'D';
    if (norm.startsWith('R')) return 'R';
    return 'M';
  }

  function fileBaseName(fp: string): string {
    const norm = fp.replace(/\\/g, '/');
    const idx = norm.lastIndexOf('/');
    return idx >= 0 ? norm.slice(idx + 1) : norm;
  }

  function fileDirHint(fp: string): string {
    const norm = fp.replace(/\\/g, '/');
    const idx = norm.lastIndexOf('/');
    return idx > 0 ? norm.slice(0, idx) : '';
  }

  function isNodeDimmed(item: PositionedDomainNode | PositionedGraphHubNode): boolean {
    const key = `${item.view.repoId}::${item.view.node.id}`;
    if (activeImpact) {
      if (hoveredLayer) {
        return (item.view.node.layer || 'core') !== hoveredLayer;
      }
      if (tracedNeighborKeys && tracedNeighborKeys.has(key)) {
        return false;
      }
      return !domainImpactFor(item.view.repoId, item.view.node.id);
    }
    if (effectiveViewMode === 'board' && hoveredTaskId && hoveredTaskSource !== 'canvas') {
      if (boardIsolation.active) {
        return !boardIsolation.visibleDomainKeys.has(key);
      }
      // Zero-match fallback: keep normal board presentation instead of dimming every card
    } else if (hoveredTaskId) {
      const touchesHoveredTask =
        item.view.activity.stationedTaskIds.includes(hoveredTaskId) ||
        item.view.activity.touchedByTaskIds.includes(hoveredTaskId);
      return !touchesHoveredTask;
    }
    if (hoveredLayer) {
      return (item.view.node.layer || 'core') !== hoveredLayer;
    }
    if (tracedNeighborKeys) {
      return !tracedNeighborKeys.has(key);
    }
    if (smartFocus) {
      return !focusedDomainKeys.has(key);
    }
    return false;
  }

  function isEdgeHighlighted(edge: (typeof activeEdges)[number]): boolean {
    if (activeImpact) {
      if (edgeImpactClass(edge) === 'co_changed') return true;
      if (focusAnchorKey) {
        const rid = edge.repoId ?? '';
        return (
          `${rid}::${edge.from}` === focusAnchorKey ||
          `${rid}::${edge.to}` === focusAnchorKey
        );
      }
      return false;
    }
    if (effectiveViewMode === 'board' && hoveredTaskId && hoveredTaskSource !== 'canvas') {
      if (
        boardIsolation.active &&
        boardIsolation.visibleEdgeIds.has(edge.id) &&
        edge.taskIds.includes(hoveredTaskId)
      ) {
        return true;
      }
    } else if (hoveredTaskId && edge.taskIds.includes(hoveredTaskId)) {
      return true;
    }
    if (focusAnchorKey) {
      const rid = edge.repoId ?? '';
      return (
        `${rid}::${edge.from}` === focusAnchorKey ||
        `${rid}::${edge.to}` === focusAnchorKey
      );
    }
    return false;
  }

  function isEdgeDimmed(edge: (typeof activeEdges)[number]): boolean {
    if (activeImpact) {
      if (hoveredLayer) return true;
      if (focusAnchorKey) {
        const rid = edge.repoId ?? '';
        const connected =
          `${rid}::${edge.from}` === focusAnchorKey ||
          `${rid}::${edge.to}` === focusAnchorKey;
        if (connected) return false;
      }
      return edgeImpactClass(edge) === 'untouched';
    }
    if (effectiveViewMode === 'board' && hoveredTaskId && hoveredTaskSource !== 'canvas') {
      if (boardIsolation.active) {
        return !boardIsolation.visibleEdgeIds.has(edge.id);
      }
      // Zero-match fallback: leave board edges in their normal state
    } else if (hoveredTaskId) {
      return !edge.taskIds.includes(hoveredTaskId);
    }
    if (hoveredLayer) {
      return true;
    }
    if (focusAnchorKey) {
      return !isEdgeHighlighted(edge);
    }
    if (smartFocus && edge.synapseState === 'idle') {
      const rid = edge.repoId ?? '';
      return (
        !focusedDomainKeys.has(`${rid}::${edge.from}`) ||
        !focusedDomainKeys.has(`${rid}::${edge.to}`)
      );
    }
    return false;
  }

  function layerLegendLabel(layer: string): string {
    switch (layer) {
      case 'ui':
        return 'Interface';
      case 'api':
        return 'API';
      case 'core':
        return 'Core';
      case 'data':
        return 'Data';
      case 'infra':
        return 'Infra';
      case 'tools':
        return 'Tooling';
      case 'docs':
        return 'Docs';
      default:
        return layer;
    }
  }

  function formatRelativeIndexed(iso: string): string {
    const ts = Date.parse(iso);
    if (!Number.isFinite(ts)) return 'just now';
    const sec = Math.max(0, Math.round((Date.now() - ts) / 1000));
    if (sec < 60) return 'just now';
    const min = Math.round(sec / 60);
    if (min < 60) return `${min}m ago`;
    const hr = Math.round(min / 60);
    if (hr < 24) return `${hr}h ago`;
    const days = Math.round(hr / 24);
    return `${days}d ago`;
  }

  function layerShort(layer: string): string {
    switch (layer) {
      case 'ui':
        return 'UI';
      case 'api':
        return 'API';
      case 'core':
        return 'CORE';
      case 'data':
        return 'DATA';
      case 'infra':
        return 'INFRA';
      case 'tools':
        return 'TOOLS';
      case 'docs':
        return 'DOCS';
      default:
        return layer.slice(0, 5).toUpperCase();
    }
  }

  function resolveStationedCrew(
    taskIds: readonly string[]
  ): Array<{ taskId: string; identity: CrewThreadIdentity; task: OrchTask | undefined }> {
    const list: Array<{ taskId: string; identity: CrewThreadIdentity; task: OrchTask | undefined }> =
      [];
    for (const tid of taskIds) {
      const identity = identities[tid];
      if (!identity) continue;
      list.push({ taskId: tid, identity, task: taskById[tid] });
    }
    return list;
  }

  function heatSparkBars(heat: number): number[] {
    if (heat <= 0.05) return [0.18, 0.24, 0.2, 0.16];
    return [
      Math.min(1, 0.22 + heat * 0.45),
      Math.min(1, 0.3 + heat * 0.72),
      Math.min(1, 0.28 + heat * 0.88),
      Math.min(1, 0.35 + heat * 0.64)
    ];
  }

  const stageAriaLabel = $derived.by(() => {
    if (isOrbitView) {
      return `Roger generic orbit view with ${runningTasks.length} active ${runningTasks.length === 1 ? 'thread' : 'threads'} across all repositories`;
    }
    if (activeImpact) {
      return `Change impact architecture graph showing ${activeImpact.touchedDomainIds.length} touched domains and ${activeImpact.totalFiles} changed files`;
    }
    if (model.mode === 'resting') {
      return `Interactive repository neural domain canvas across ${model.frames.length} ${model.frames.length === 1 ? 'repository' : 'repositories'}`;
    }
    return `Live repository neural domain canvas with ${model.totalActiveThreads} active ${model.totalActiveThreads === 1 ? 'thread' : 'threads'} across ${model.frames.length} ${model.frames.length === 1 ? 'repository' : 'repositories'}`;
  });
</script>

{#snippet crewSprite(identity: CrewThreadIdentity)}
  {@const def = CREW_BOT_DEFS[identity.botId]}
  <svg viewBox="0 0 16 16" shape-rendering="crispEdges" aria-hidden="true">
    {#each def.rects as rect, i (i)}
      <rect
        x={rect.x}
        y={rect.y}
        width={rect.width}
        height={rect.height}
        fill={identity.palette[rect.ink]}
      />
    {/each}
  </svg>
{/snippet}

{#snippet rogerMicroIcon()}
  <svg class="roger-micro-svg" viewBox="0 0 16 16" shape-rendering="crispEdges" aria-hidden="true">
    {#each ROGER_APP_AVATAR_BODY_RECTS as rect, i (i)}
      <rect
        x={rect.x}
        y={rect.y}
        width={rect.width}
        height={rect.height}
        fill={ROGER_APP_AVATAR_PALETTE[rect.ink]}
      />
    {/each}
    {#each ROGER_APP_AVATAR_ANTENNA_TIP_RECTS as tip, i (i)}
      <rect
        x={tip.x}
        y={tip.y}
        width={tip.width}
        height={tip.height}
        fill={ROGER_APP_AVATAR_PALETTE.G}
      />
    {/each}
    <rect
      x={ROGER_APP_AVATAR_VISOR_CAVITY.x}
      y={ROGER_APP_AVATAR_VISOR_CAVITY.y}
      width={ROGER_APP_AVATAR_VISOR_CAVITY.width}
      height={ROGER_APP_AVATAR_VISOR_CAVITY.height}
      fill={ROGER_APP_AVATAR_PALETTE.V}
    />
    <rect
      x={ROGER_APP_AVATAR_VISOR_BAR.x}
      y={ROGER_APP_AVATAR_VISOR_BAR.y}
      width={ROGER_APP_AVATAR_VISOR_BAR.width}
      height={ROGER_APP_AVATAR_VISOR_BAR.height}
      fill={ROGER_APP_AVATAR_PALETTE.G}
    />
  </svg>
{/snippet}

<section
  class="repo-network-root"
  class:is-resting={model.mode === 'resting' && !activeImpact}
  class:is-multi={model.frames.length >= 2}
  class:is-orbit-mode={isOrbitView}
  class:is-impact-active={Boolean(activeImpact)}
  class:is-embedded={isEmbeddedImpact}
  class:has-inspector={selectedDomainView !== null}
  aria-label={stageAriaLabel}
>
  <!-- Full-Bleed Interactive Spatial Canvas -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    bind:this={viewportEl}
    class="net-canvas-viewport"
    class:pannable={!isOrbitView && model.frames.length > 0}
    class:dragging={isDragging}
    role="region"
    aria-roledescription="interactive domain canvas"
    aria-label={isOrbitView
      ? isPlain
        ? 'Plain background'
        : 'Generic Roger and orbiting crew robots'
      : 'Repository neural domain canvas — drag or scroll to pan, pinch or hold Command/Control while scrolling to zoom'}
    tabindex="0"
    onpointerdown={handlePointerDown}
    onpointermove={handlePointerMove}
    onpointerup={endDrag}
    onpointercancel={endDrag}
    ondblclick={handleDoubleClick}
    onkeydown={handleKeydown}
  >
    <div bind:this={dotGridEl} class="net-dot-grid" aria-hidden="true"></div>
    {#if isOrbit25ViewMode(effectiveViewMode)}
      {#if !isPlain}
        {@render orbit25?.()}
      {/if}
    {:else if isOrbitView}
      {#if !isPlain}
        <div class="orbit-tab-stage">
          <RogerCrewAmbient
            tasks={runningTasks}
            {identities}
            {forging}
            {dispatchSeq}
            {hoveredTaskId}
            {onHoverThread}
            {onOpenThread}
            {onAttachThread}
          />
        </div>
      {/if}
    {:else if indexesLoading && effectiveIndexes.length === 0}
      <div class="net-empty-state">
        <Spinner size={16} label="Indexing repositories" />
        <p class="empty-sub">Building repository domain boundaries…</p>
      </div>
    {:else if model.frames.length === 0}
      <div class="net-empty-state">
        <div class="empty-roger-hub">{@render rogerMicroIcon()}</div>
        <h2>No repositories indexed yet</h2>
        <p class="empty-sub">
          Add a project folder in Roger to automatically map its domain boundaries, architecture summaries, and live crew activity — or switch to Orbit for the generic crew view.
        </p>
        {#if !isEmbeddedImpact}
          <button type="button" class="empty-action-btn" onclick={() => setViewMode(orbitStyle)}>
            <span>Switch to Orbit View</span>
          </button>
        {:else if onOpenSettings}
          <button type="button" class="empty-action-btn" onclick={onOpenSettings}>
            <span>Switch to Classic Orbit in Settings</span>
          </button>
        {/if}
      </div>
    {:else}
      <div
        bind:this={worldEl}
        class="net-canvas-world"
        class:smooth={smoothTransform}
        class:is-graph-mode={effectiveViewMode === 'graph'}
        class:is-board-isolated={boardIsolation.active}
        style:width={`${canvasSize.width}px`}
        style:height={`${canvasSize.height}px`}
      >
        <!-- Lightweight Spatial Repo / Monorepo App Zones -->
        {#each activeZones as zone (`${zone.repoId}::${zone.appId ?? 'repo'}`)}
          {@const zoneKey = `${zone.repoId}::${zone.appId ?? 'repo'}`}
          {@const zoneReindexing = Boolean(reindexingProjectIds[zone.repoId])}
          {@const isAppZone = zone.zoneKind === 'app' && Boolean(zone.appId)}
          {@const isAppTouched = Boolean(
            activeImpact &&
              isAppZone &&
              zone.appId &&
              activeImpact.touchedAppIds.includes(zone.appId)
          )}
          {@const zoneIsolatedHidden =
            boardIsolation.active && !boardIsolation.visibleZoneKeys.has(zoneKey)}
          {@const isolatedZoneCount = boardIsolation.visibleCountByZoneKey[zoneKey] ?? 0}
          {@const isolatedLabelNodeX = isolatedZoneLabelLeftByKey[zoneKey]}
          {@const isolatedLabelLeft =
            boardIsolation.active && isolatedLabelNodeX !== undefined
              ? Math.max(14, Math.min(Math.max(14, zone.width - 260), isolatedLabelNodeX - zone.x))
              : null}
          <div
            class="repo-zone"
            class:is-app-zone={isAppZone}
            class:is-secondary-app={isAppZone && !zone.primary}
            class:is-active={zone.isActive || isAppTouched}
            class:is-impact-dimmed={Boolean(activeImpact && isAppZone && !isAppTouched)}
            class:has-overlap={zone.overlapCount > 0}
            class:is-isolated-hidden={zoneIsolatedHidden}
            aria-hidden={zoneIsolatedHidden || undefined}
            style:left={`${zone.x}px`}
            style:top={`${zone.y}px`}
            style:width={`${zone.width}px`}
            style:height={`${zone.height}px`}
          >
            <button
              type="button"
              class="repo-zone-label"
              style:left={isolatedLabelLeft !== null ? `${isolatedLabelLeft}px` : undefined}
              tabindex={zoneIsolatedHidden ? -1 : undefined}
              title={isAppZone
                ? `Focus ${zone.repoName} app full-bleed (${zone.architectureSummary})`
                : `Focus ${zone.repoName} on canvas and set as work repo`}
              onclick={() => {
                if (isAppZone && zone.appId) {
                  selectAppFilter(zone.appId);
                } else {
                  selectRepoFilter(zone.repoId);
                }
              }}
            >
              {#if zone.isActive}
                <span class="live-dot" aria-hidden="true"></span>
              {:else if isAppZone && zone.appKind === 'package_group'}
                <Package size={11} class="zone-repo-icon" aria-hidden="true" />
              {:else if isAppZone && zone.appKind === 'infra'}
                <Layers size={11} class="zone-repo-icon" aria-hidden="true" />
              {:else if isAppZone}
                <Box size={11} class="zone-repo-icon" aria-hidden="true" />
              {:else}
                <FolderGit2 size={11} class="zone-repo-icon" aria-hidden="true" />
              {/if}
              <span class="zone-repo-name">{zone.repoName}</span>
              {#if isAppZone && zone.runtime}
                <span class="zone-runtime-chip">{zone.runtime}</span>
              {/if}
              <span class="zone-repo-count">
                {#if boardIsolation.active && isolatedZoneCount > 0}
                  {isolatedZoneCount} of {zone.totalDomains} {zone.totalDomains === 1 ? 'domain' : 'domains'}
                {:else}
                  {zone.totalDomains} {zone.totalDomains === 1 ? 'domain' : 'domains'}
                {/if}
              </span>
              {#if zone.isActive}
                <span class="zone-working-chip">{zone.activeTaskCount} working</span>
              {/if}
              {#if zoneReindexing}
                <Spinner size={9} />
              {/if}
            </button>
          </div>
        {/each}

        {#if effectiveViewMode === 'graph' && graphLayout}
          <!-- Obsidian-Style Architecture Graph SVG Layer -->
          <svg
            class="synapse-svg graph-svg"
            viewBox={`0 0 ${graphLayout.width} ${graphLayout.height}`}
            width={graphLayout.width}
            height={graphLayout.height}
            aria-hidden="true"
          >
            <!-- Delicate Orbital Guide Rings around Multi-Subdomain Hubs -->
            {#each graphLayout.hubs as hub (`orbit:${hub.view.repoId}::${hub.view.node.id}`)}
              {#if hub.orbitRadius > 0 && hub.satellites.length > 0}
                {@const hubKey = `${hub.view.repoId}::${hub.view.node.id}`}
                {@const hubDimmed = isNodeDimmed(hub)}
                {@const hubFocused = hoveredDomainKey === hubKey || selectedDomainKey === hubKey}
                {@const hubImpact = domainImpactFor(hub.view.repoId, hub.view.node.id)}
                <circle
                  class="graph-orbit-ring"
                  class:focused={hubFocused || Boolean(hubImpact)}
                  class:impact-added={hubImpact?.state === 'added'}
                  class:impact-modified={hubImpact?.state === 'modified'}
                  class:impact-deleted={hubImpact?.state === 'deleted'}
                  class:dimmed={hubDimmed}
                  cx={hub.cx}
                  cy={hub.cy}
                  r={hub.orbitRadius}
                />
              {/if}
            {/each}

            <!-- Cross-Domain Curved Architecture Arcs -->
            {#each graphLayout.edges as edge (edge.id)}
              {@const highlighted = isEdgeHighlighted(edge)}
              {@const dimmed = isEdgeDimmed(edge)}
              {@const isEdit = edge.activityKind === 'edit'}
              {@const eImpact = activeImpact ? edgeImpactClass(edge) : 'untouched'}
              {@const isCoChanged = Boolean(activeImpact && eImpact === 'co_changed')}
              {@const isOneHop = Boolean(activeImpact && eImpact === 'one_hop')}
              {#if isCoChanged || (!activeImpact && (edge.synapseState === 'firing' || edge.overlapRisk))}
                <path
                  class="edge-glow"
                  class:is-impact={isCoChanged}
                  class:is-read={!isCoChanged && !isEdit && !edge.overlapRisk}
                  class:is-edit={!isCoChanged && isEdit && !edge.overlapRisk}
                  class:is-overlap={!isCoChanged && edge.overlapRisk}
                  class:dimmed={dimmed}
                  d={edge.path}
                />
              {/if}

              <path
                class="domain-edge graph-arc"
                class:warm={!activeImpact && edge.synapseState === 'warm'}
                class:firing={!activeImpact && edge.synapseState === 'firing'}
                class:is-read={!activeImpact && edge.activityKind === 'read'}
                class:is-edit={!activeImpact && isEdit}
                class:is-overlap={!activeImpact && edge.overlapRisk}
                class:is-impact-cochanged={isCoChanged}
                class:is-impact-onehop={isOneHop}
                class:data-flow={edge.kind === 'data_flow'}
                class:transient={Boolean(edge.transient)}
                class:highlighted={highlighted}
                class:dimmed={dimmed}
                d={edge.path}
              />
            {/each}

            <!-- Cross-Repo Curved Bridges -->
            {#each graphLayout.bridges as bridge (bridge.id)}
              {@const bridgeFocus =
                focusAnchorKey !== null &&
                (`${bridge.fromRepoId}::${bridge.fromDomainId}` === focusAnchorKey ||
                  `${bridge.toRepoId}::${bridge.toDomainId}` === focusAnchorKey)}
              {@const bridgeDimmed =
                (focusAnchorKey !== null && !bridgeFocus) ||
                (hoveredLayer !== null) ||
                (hoveredTaskId !== null && !bridge.active)}
              {#if bridge.active}
                <path
                  class="edge-glow is-read"
                  class:dimmed={bridgeDimmed}
                  d={bridge.path}
                />
              {/if}
              <path
                class="domain-edge graph-arc bridge"
                class:firing={bridge.active}
                class:highlighted={bridgeFocus}
                class:dimmed={bridgeDimmed}
                d={bridge.path}
              />
            {/each}

            <!-- why: pulses share one compositor layer, so each frame redraws only these lines and not the whole map. -->
            <g class="edge-pulses">
              {#each graphLayout.edges as edge (edge.id)}
                {@const isEdit = edge.activityKind === 'edit'}
                {@const isCoChanged = Boolean(activeImpact && edgeImpactClass(edge) === 'co_changed')}
                {#if isCoChanged || (!activeImpact && edge.synapseState === 'firing')}
                  <path
                    class="edge-pulse"
                    class:is-impact={isCoChanged}
                    class:is-read={!isCoChanged && !isEdit && !edge.overlapRisk}
                    class:is-edit={!isCoChanged && isEdit && !edge.overlapRisk}
                    class:is-overlap={!isCoChanged && edge.overlapRisk}
                    class:dimmed={isEdgeDimmed(edge)}
                    d={edge.path}
                  />
                {/if}
              {/each}
              {#each graphLayout.bridges.filter((b) => b.active) as bridge (bridge.id)}
                {@const bridgeFocus =
                  `${bridge.fromRepoId}::${bridge.fromDomainId}` === focusAnchorKey ||
                  `${bridge.toRepoId}::${bridge.toDomainId}` === focusAnchorKey}
                <path
                  class="edge-pulse is-bridge"
                  class:dimmed={(focusAnchorKey !== null && !bridgeFocus) || hoveredLayer !== null}
                  d={bridge.path}
                />
              {/each}
            </g>

            <!-- Short Radial Spokes from Each Domain Hub to Its Orbital Sub-Domains -->
            {#each graphLayout.hubs as hub (`spokes:${hub.view.repoId}::${hub.view.node.id}`)}
              {@const hubKey = `${hub.view.repoId}::${hub.view.node.id}`}
              {@const hubDimmed = isNodeDimmed(hub)}
              {@const hubFocused = hoveredDomainKey === hubKey || selectedDomainKey === hubKey}
              {@const hubImpact = domainImpactFor(hub.view.repoId, hub.view.node.id)}
              {#each hub.satellites as sat (`spoke:${hubKey}:${sat.id}`)}
                {@const satKey = `${hubKey}::${sat.id}`}
                {@const satImpact = hubImpact?.submodules[sat.id] ?? null}
                {@const satFocused = hubFocused || hoveredSatelliteKey === satKey || Boolean(satImpact)}
                <path
                  class="graph-sat-spoke"
                  class:emerging={sat.emerging}
                  class:focused={satFocused}
                  class:impact-added={satImpact?.state === 'added'}
                  class:impact-modified={satImpact?.state === 'modified'}
                  class:impact-deleted={satImpact?.state === 'deleted'}
                  class:is-impact-quiet={Boolean(hubImpact && !satImpact)}
                  class:dimmed={hubDimmed}
                  d={sat.spokePath}
                />
              {/each}
            {/each}
          </svg>

          <!-- Highlighted Cross-Domain Edge Relationship Labels (Only Visible on Hover/Select to Avoid Overlap) -->
          {#each graphLayout.edges as edge (`lbl:${edge.id}`)}
            {@const isCoChanged = Boolean(activeImpact && edgeImpactClass(edge) === 'co_changed')}
            {@const rid = edge.repoId ?? ''}
            {@const isAnchorEdge =
              focusAnchorKey !== null &&
              (`${rid}::${edge.from}` === focusAnchorKey ||
                `${rid}::${edge.to}` === focusAnchorKey)}
            {#if (edge.label || isCoChanged) && isAnchorEdge && !isEdgeDimmed(edge)}
              <div
                class="graph-edge-label"
                class:is-impact={isCoChanged}
                style:left={`${edge.labelX}px`}
                style:top={`${edge.labelY}px`}
                aria-hidden="true"
              >
                {isCoChanged ? (edge.label ? `${edge.label} · co-changed` : 'co-changed') : edge.label}
              </div>
            {/if}
          {/each}

          <!-- Large Circular Domain Hub Nodes + Orbital Sub-Domain Satellites -->
          {#each graphLayout.hubs as hub (`hub:${hub.view.repoId}::${hub.view.node.id}`)}
            {@const d = hub.view}
            {@const act = d.activity}
            {@const nodeKey = `${d.repoId}::${d.node.id}`}
            {@const domainImpact = domainImpactFor(d.repoId, d.node.id)}
            {@const isSelected =
              selectedDomainRef?.repoId === d.repoId && selectedDomainRef?.domainId === d.node.id}
            {@const hasHoveredBot =
              !activeImpact &&
              hoveredTaskId !== null &&
              (act.stationedTaskIds.includes(hoveredTaskId) ||
                act.touchedByTaskIds.includes(hoveredTaskId))}
            {@const dimmed = isNodeDimmed(hub)}
            {@const hubFocused = hoveredDomainKey === nodeKey || isSelected}
            {@const stationedIdentities = activeImpact ? [] : resolveStationedCrew(act.stationedTaskIds)}
            {@const isEditing = !activeImpact && act.edits > 0}

            <!-- Orbital Sub-Domain Satellite Dots -->
            {#each hub.satellites as sat (`sat:${nodeKey}:${sat.id}`)}
              {@const satKey = `${nodeKey}::${sat.id}`}
              {@const satImpact = domainImpact?.submodules[sat.id] ?? null}
              {@const isSatHovered = hoveredSatelliteKey === satKey}
              {@const isSatSelected = isSelected && selectedSubmoduleId === sat.id}
              {@const showSatLabel =
                !dimmed &&
                (Boolean(satImpact) ||
                  isSatHovered ||
                  isSatSelected ||
                  hubFocused ||
                  showAllSatLabels)}
              <div
                class="graph-satellite-wrap"
                class:is-dimmed={dimmed}
                class:is-impact-quiet={Boolean(domainImpact && !satImpact && !isSatHovered && !isSatSelected)}
                class:is-focused={isSatHovered || isSatSelected || hubFocused || Boolean(satImpact)}
                style:left={`${sat.cx}px`}
                style:top={`${sat.cy}px`}
                data-layer={d.node.layer}
              >
                <button
                  type="button"
                  class="graph-satellite-dot"
                  class:emerging={sat.emerging}
                  class:is-selected={isSatSelected}
                  class:is-active-parent={!activeImpact && d.tier === 'active'}
                  class:is-editing-parent={isEditing}
                  class:is-impact-hit={Boolean(satImpact)}
                  class:impact-added={satImpact?.state === 'added'}
                  class:impact-modified={satImpact?.state === 'modified'}
                  class:impact-deleted={satImpact?.state === 'deleted'}
                  style:--sat-diameter={`${Math.round(sat.radius * 2)}px`}
                  aria-label={`${sat.label} sub-domain in ${d.node.label}${satImpact ? `, ${satImpact.fileCount} changed ${satImpact.fileCount === 1 ? 'file' : 'files'}, +${satImpact.additions} -${satImpact.deletions}` : `, ${sat.fileCount} ${sat.fileCount === 1 ? 'file' : 'files'}`}`}
                  title={satImpact
                    ? `${sat.label} (${sat.path}) · ${satImpact.fileCount} changed · +${satImpact.additions} -${satImpact.deletions}`
                    : `${sat.label} (${sat.path}) · ${sat.fileCount} ${sat.fileCount === 1 ? 'file' : 'files'}`}
                  onmouseenter={() => {
                    hoveredDomainKey = nodeKey;
                    hoveredSatelliteKey = satKey;
                  }}
                  onmouseleave={() => {
                    if (hoveredSatelliteKey === satKey) hoveredSatelliteKey = null;
                    if (hoveredDomainKey === nodeKey) hoveredDomainKey = null;
                  }}
                  onfocus={() => {
                    hoveredDomainKey = nodeKey;
                    hoveredSatelliteKey = satKey;
                  }}
                  onblur={() => {
                    if (hoveredSatelliteKey === satKey) hoveredSatelliteKey = null;
                    if (hoveredDomainKey === nodeKey) hoveredDomainKey = null;
                  }}
                  onclick={() => selectDomain(d.repoId, d.node.id, false, sat.id)}
                >
                  <span class="sat-core" aria-hidden="true"></span>
                </button>
                {#if showSatLabel}
                  <span
                    class="graph-sat-label"
                    class:align-left={sat.labelAlign === 'left'}
                    class:align-right={sat.labelAlign === 'right'}
                    class:align-center={sat.labelAlign === 'center'}
                    class:emerging={sat.emerging}
                    class:is-impact-added={satImpact?.state === 'added'}
                    class:is-impact-modified={satImpact?.state === 'modified'}
                    class:is-impact-deleted={satImpact?.state === 'deleted'}
                    class:is-strong={isSatHovered || isSatSelected || Boolean(satImpact)}
                    aria-hidden="true"
                  >
                    <span class="sat-label-text">{sat.emerging ? `+ ${sat.label}` : sat.label}</span>
                    {#if satImpact}
                      <span class="sat-label-delta">
                        {#if satImpact.additions > 0}
                          <span class="impact-add">+{satImpact.additions}</span>
                        {/if}
                        {#if satImpact.deletions > 0}
                          <span class="impact-del">-{satImpact.deletions}</span>
                        {/if}
                        {#if satImpact.additions === 0 && satImpact.deletions === 0}
                          <span>{satImpact.fileCount}f</span>
                        {/if}
                      </span>
                    {/if}
                  </span>
                {/if}
              </div>
            {/each}

            <!-- Large Domain Hub Circle + Label -->
            <div
              class="graph-hub-wrap"
              class:is-dimmed={dimmed}
              class:is-focused={hubFocused || Boolean(domainImpact)}
              style:left={`${hub.x}px`}
              style:top={`${hub.y}px`}
              style:width={`${hub.width}px`}
              style:height={`${hub.height}px`}
              data-layer={d.node.layer}
            >
              <button
                type="button"
                class="graph-hub-node"
                class:tier-active={!activeImpact && d.tier === 'active'}
                class:tier-owned={!activeImpact && d.tier === 'owned'}
                class:tier-neighbor={!activeImpact && d.tier === 'neighbor'}
                class:tier-dormant={!activeImpact && d.tier === 'dormant'}
                class:is-editing={isEditing}
                class:is-overlap={!activeImpact && act.overlapRisk}
                class:is-impact-mode={Boolean(activeImpact)}
                class:is-impact-added={domainImpact?.state === 'added'}
                class:is-impact-modified={domainImpact?.state === 'modified'}
                class:is-impact-deleted={domainImpact?.state === 'deleted'}
                class:is-selected={isSelected}
                class:is-hovered-thread={hasHoveredBot}
                class:is-dimmed={dimmed}
                style:--node-heat={act.heat}
                aria-pressed={isSelected}
                aria-label={domainImpact
                  ? `${d.node.label} domain in ${d.repoName}, ${formatImpactStatusLabel(domainImpact.state)}: ${domainImpact.fileCount} changed ${domainImpact.fileCount === 1 ? 'file' : 'files'}, +${domainImpact.additions} additions, -${domainImpact.deletions} deletions`
                  : `${d.node.label} domain in ${d.repoName}, ${d.node.file_count} files${d.node.submodules.length > 0 ? `, ${d.node.submodules.length} sub-domains` : ''}${act.stationedTaskIds.length > 0 ? `, ${act.stationedTaskIds.length} active threads` : ''}${act.overlapRisk ? ', overlap risk' : ''}`}
                onmouseenter={() => (hoveredDomainKey = nodeKey)}
                onmouseleave={() => {
                  if (hoveredDomainKey === nodeKey) hoveredDomainKey = null;
                }}
                onfocus={() => (hoveredDomainKey = nodeKey)}
                onblur={() => {
                  if (hoveredDomainKey === nodeKey) hoveredDomainKey = null;
                }}
                onclick={() => selectDomain(d.repoId, d.node.id)}
              >
                {#if domainImpact}
                  <span class="hub-impact-halo" aria-hidden="true"></span>
                {:else if act.heat > 0.15}
                  <span class="hub-heat-halo" aria-hidden="true"></span>
                {/if}
                <span class="hub-layer-code">
                  {domainImpact?.state === 'added' ? 'NEW' : layerShort(d.node.layer)}
                </span>
                {#if domainImpact}
                  <span class="hub-stat is-impact">
                    {domainImpact.state === 'added'
                      ? `+${domainImpact.fileCount}f`
                      : domainImpact.state === 'deleted'
                        ? `-${domainImpact.fileCount}f`
                        : `${domainImpact.fileCount}f`}
                  </span>
                {:else if act.overlapRisk}
                  <span class="hub-stat is-overlap" title="Parallel overlap risk">
                    <AlertTriangle size={10} aria-hidden="true" />
                  </span>
                {:else if act.edits > 0 || act.reads > 0}
                  <span class="hub-stat is-live">
                    {act.edits > 0 ? `${act.edits}E` : `${act.reads}R`}
                  </span>
                {:else}
                  <span class="hub-stat">{d.node.file_count}f</span>
                {/if}
              </button>

              <div
                class="graph-hub-caption"
                class:is-focused={hubFocused || Boolean(domainImpact)}
                class:is-dimmed={dimmed}
              >
                <span class="graph-hub-name" title={d.node.label}>{d.node.label}</span>
                {#if !activeImpact && act.emergingSubmodules.length > 0}
                  <span class="graph-hub-new-tag">+{act.emergingSubmodules.length}</span>
                {/if}
              </div>

              {#if domainImpact}
                <div
                  class="graph-hub-impact-pill"
                  class:added={domainImpact.state === 'added'}
                  class:modified={domainImpact.state === 'modified'}
                  class:deleted={domainImpact.state === 'deleted'}
                  aria-hidden="true"
                >
                  {#if domainImpact.additions > 0}
                    <span class="impact-add">+{domainImpact.additions}</span>
                  {/if}
                  {#if domainImpact.deletions > 0}
                    <span class="impact-del">-{domainImpact.deletions}</span>
                  {/if}
                  {#if domainImpact.additions === 0 && domainImpact.deletions === 0}
                    <span>{domainImpact.fileCount}f</span>
                  {/if}
                </div>
              {/if}

              {#if stationedIdentities.length > 0}
                <div class="stationed-crew-cluster graph-crew">
                  {#each stationedIdentities as crew (crew.taskId)}
                    <button
                      type="button"
                      class="stationed-bot"
                      class:hovered={hoveredTaskId === crew.taskId}
                      style:--bot-accent={crew.identity.accent}
                      aria-label={`${crew.identity.botName} working on ${crew.task?.title ?? 'thread'} in ${d.node.label}`}
                      title={`${crew.identity.botName}: ${crew.task?.title ?? 'Open thread activity'} (Shift+Click to attach)`}
                      onmouseenter={() => onHoverThread?.(crew.taskId, 'canvas')}
                      onmouseleave={() => {
                        if (hoveredTaskId === crew.taskId) onHoverThread?.(null, 'canvas');
                      }}
                      onfocus={() => onHoverThread?.(crew.taskId, 'canvas')}
                      onblur={() => {
                        if (hoveredTaskId === crew.taskId) onHoverThread?.(null, 'canvas');
                      }}
                      onmousedown={(e) => {
                        if (e.shiftKey) e.preventDefault();
                      }}
                      onclick={(e) => {
                        e.stopPropagation();
                        if (e.shiftKey && onAttachThread) {
                          e.preventDefault();
                          onAttachThread(crew.taskId);
                          return;
                        }
                        onOpenThread(crew.taskId);
                      }}
                    >
                      {@render crewSprite(crew.identity)}
                      <span class="stationed-bot-tip" aria-hidden="true">
                        {crew.identity.botName}
                      </span>
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
          {/each}
        {:else if boardLayout}
          <!-- Subtle Architectural Layer Column Labels -->
          {#each boardLayout.columnLabels as col (col.id)}
            <div
              class="layer-col-label"
              class:is-isolated-hidden={boardIsolation.active &&
                !boardIsolation.visibleColumnLabelIds.has(col.id)}
              style:left={`${col.x}px`}
              style:top={`${col.y}px`}
              aria-hidden="true"
            >
              {col.label}
            </div>
          {/each}

          <!-- Neural Synaptic Links & Cross-Repo Bridges -->
          <svg
            class="synapse-svg"
            viewBox={`0 0 ${boardLayout.width} ${boardLayout.height}`}
            width={boardLayout.width}
            height={boardLayout.height}
            aria-hidden="true"
          >
            {#each boardLayout.edges as edge (edge.id)}
              {@const highlighted = isEdgeHighlighted(edge)}
              {@const dimmed = isEdgeDimmed(edge)}
              {@const edgeHidden =
                boardIsolation.active && !boardIsolation.visibleEdgeIds.has(edge.id)}
              {@const isEdit = edge.activityKind === 'edit'}
              {#if edge.synapseState === 'firing' || edge.overlapRisk}
                <path
                  class="edge-glow"
                  class:is-read={!isEdit && !edge.overlapRisk}
                  class:is-edit={isEdit && !edge.overlapRisk}
                  class:is-overlap={edge.overlapRisk}
                  class:dimmed={dimmed}
                  class:is-isolated-hidden={edgeHidden}
                  d={edge.path}
                />
              {/if}

              <path
                class="domain-edge"
                class:warm={edge.synapseState === 'warm'}
                class:firing={edge.synapseState === 'firing'}
                class:is-read={edge.activityKind === 'read'}
                class:is-edit={isEdit}
                class:is-overlap={edge.overlapRisk}
                class:data-flow={edge.kind === 'data_flow'}
                class:transient={Boolean(edge.transient)}
                class:highlighted={highlighted}
                class:dimmed={dimmed}
                class:is-isolated-hidden={edgeHidden}
                d={edge.path}
              />
            {/each}

            {#each boardLayout.bridges as bridge (bridge.id)}
              {@const bridgeHidden =
                boardIsolation.active && !boardIsolation.visibleBridgeIds.has(bridge.id)}
              {@const bridgeFocus =
                focusAnchorKey !== null &&
                (`${bridge.fromRepoId}::${bridge.fromDomainId}` === focusAnchorKey ||
                  `${bridge.toRepoId}::${bridge.toDomainId}` === focusAnchorKey)}
              {@const bridgeDimmed =
                (focusAnchorKey !== null && !bridgeFocus) ||
                (hoveredTaskId !== null &&
                  (hoveredTaskSource === 'canvas' || !boardIsolationEnabled) &&
                  !bridge.active)}
              {#if bridge.active}
                <path
                  class="edge-glow is-read"
                  class:dimmed={bridgeDimmed}
                  class:is-isolated-hidden={bridgeHidden}
                  d={bridge.path}
                />
              {/if}
              <path
                class="domain-edge bridge"
                class:firing={bridge.active}
                class:highlighted={bridgeFocus}
                class:dimmed={bridgeDimmed}
                class:is-isolated-hidden={bridgeHidden}
                d={bridge.path}
              />
            {/each}

            <g class="edge-pulses">
              {#each boardLayout.edges as edge (edge.id)}
                {#if edge.synapseState === 'firing'}
                  {@const isEdit = edge.activityKind === 'edit'}
                  <path
                    class="edge-pulse"
                    class:is-read={!isEdit && !edge.overlapRisk}
                    class:is-edit={isEdit && !edge.overlapRisk}
                    class:is-overlap={edge.overlapRisk}
                    class:dimmed={isEdgeDimmed(edge)}
                    class:is-isolated-hidden={boardIsolation.active &&
                      !boardIsolation.visibleEdgeIds.has(edge.id)}
                    d={edge.path}
                  />
                {/if}
              {/each}
              {#each boardLayout.bridges.filter((b) => b.active) as bridge (bridge.id)}
                {@const bridgeFocus =
                  `${bridge.fromRepoId}::${bridge.fromDomainId}` === focusAnchorKey ||
                  `${bridge.toRepoId}::${bridge.toDomainId}` === focusAnchorKey}
                <path
                  class="edge-pulse is-bridge"
                  class:dimmed={focusAnchorKey !== null && !bridgeFocus}
                  class:is-isolated-hidden={boardIsolation.active &&
                    !boardIsolation.visibleBridgeIds.has(bridge.id)}
                  d={bridge.path}
                />
              {/each}
            </g>
          </svg>

          <!-- Anchored, Stationary Domain Nodes -->
          {#each boardLayout.nodes as item (`${item.view.repoId}::${item.view.node.id}`)}
            {@const d = item.view}
            {@const act = d.activity}
            {@const nodeKey = `${d.repoId}::${d.node.id}`}
            {@const domainImpact = domainImpactFor(d.repoId, d.node.id)}
            {@const isSelected =
              selectedDomainRef?.repoId === d.repoId && selectedDomainRef?.domainId === d.node.id}
            {@const hasHoveredBot =
              !activeImpact &&
              hoveredTaskId !== null &&
              (act.stationedTaskIds.includes(hoveredTaskId) ||
                act.touchedByTaskIds.includes(hoveredTaskId))}
            {@const isIsolatedHidden =
              boardIsolation.active && !boardIsolation.visibleDomainKeys.has(nodeKey)}
            {@const isIsolatedEdited =
              boardIsolation.active && boardIsolation.editedDomainKeys.has(nodeKey)}
            {@const dimmed = isNodeDimmed(item)}
            {@const stationedIdentities = activeImpact ? [] : resolveStationedCrew(act.stationedTaskIds)}
            {@const bars = heatSparkBars(act.heat)}
            {@const isEditing = !activeImpact && act.edits > 0}
            <div
              class="domain-node-wrap"
              class:is-isolated-hidden={isIsolatedHidden}
              aria-hidden={isIsolatedHidden || undefined}
              style:left={`${item.x}px`}
              style:top={`${item.y}px`}
              style:width={`${item.width}px`}
            >
              <button
                type="button"
                class="domain-node"
                style:height={`${item.height}px`}
                tabindex={isIsolatedHidden ? -1 : undefined}
                class:tier-active={!activeImpact && d.tier === 'active'}
                class:tier-owned={!activeImpact && d.tier === 'owned'}
                class:tier-neighbor={!activeImpact && d.tier === 'neighbor'}
                class:tier-dormant={!activeImpact && d.tier === 'dormant'}
                class:is-editing={isEditing}
                class:is-overlap={!activeImpact && act.overlapRisk}
                class:is-impact-added={domainImpact?.state === 'added'}
                class:is-impact-modified={domainImpact?.state === 'modified'}
                class:is-impact-deleted={domainImpact?.state === 'deleted'}
                class:is-selected={isSelected}
                class:is-hovered-thread={hasHoveredBot}
                class:is-isolated-edited={isIsolatedEdited}
                class:is-dimmed={dimmed}
                style:--node-heat={act.heat}
                aria-pressed={isSelected}
                aria-label={domainImpact
                  ? `${d.node.label} in ${d.repoName}, ${domainImpact.fileCount} changed files, +${domainImpact.additions} -${domainImpact.deletions}`
                  : `${d.node.label} in ${d.repoName}${act.stationedTaskIds.length > 0 ? `, ${act.stationedTaskIds.length} active threads` : ''}${act.overlapRisk ? ', overlap risk' : ''}`}
                onmouseenter={() => (hoveredDomainKey = nodeKey)}
                onmouseleave={() => {
                  if (hoveredDomainKey === nodeKey) hoveredDomainKey = null;
                }}
                onclick={() => selectDomain(d.repoId, d.node.id)}
              >
                {#if item.hasLeftEdge}
                  <span class="port-dot left" aria-hidden="true"></span>
                {/if}
                {#if item.hasRightEdge}
                  <span class="port-dot right" aria-hidden="true"></span>
                {/if}

                {#if !activeImpact && act.heat > 0.15}
                  <span class="node-heat-glow" aria-hidden="true"></span>
                {/if}

                <div class="node-top-row">
                  <span class="node-layer-tag">
                    {domainImpact?.state === 'added' ? 'NEW' : layerShort(d.node.layer)}
                  </span>
                  {#if domainImpact}
                    <span class="node-metrics">
                      {#if domainImpact.additions > 0}
                        <span class="impact-add">+{domainImpact.additions}</span>
                      {/if}
                      {#if domainImpact.deletions > 0}
                        <span class="impact-del">-{domainImpact.deletions}</span>
                      {/if}
                    </span>
                  {:else if act.overlapRisk}
                    <span class="node-overlap-tag" title="Parallel threads touching this domain">
                      <AlertTriangle size={9} aria-hidden="true" />
                      <span>Overlap</span>
                    </span>
                  {:else if act.opsPerMin > 0}
                    <span class="node-spark" aria-hidden="true">
                      {#each bars as h, idx (idx)}
                        <span class="spark-bar" style:height={`${Math.round(h * 10)}px`}></span>
                      {/each}
                    </span>
                  {:else if d.node.personal_commits_30d > 0}
                    <span class="node-cadence-tag" title="Your commits in the last 30 days">
                      {d.node.personal_commits_30d}/30d
                    </span>
                  {/if}
                </div>

                <div class="node-label" title={d.node.label}>{d.node.label}</div>

                <div class="node-foot-row">
                  {#if domainImpact}
                    <span class="node-metrics">
                      <span>{domainImpact.fileCount}f changed</span>
                    </span>
                    <span class="node-impact-tag" class:added={domainImpact.state === 'added'} class:deleted={domainImpact.state === 'deleted'}>
                      {formatImpactStatusLabel(domainImpact.state)}
                    </span>
                  {:else if act.reads > 0 || act.edits > 0}
                    <span class="node-metrics">
                      {#if act.edits > 0}
                        <span class="metric-edit">{act.edits}E</span>
                      {/if}
                      {#if act.reads > 0}
                        <span class="metric-read">{act.reads}R</span>
                      {/if}
                    </span>
                  {:else if act.stationedTaskIds.length > 0}
                    <span class="node-metrics active-only">Active</span>
                  {:else}
                    <span class="node-files-count">{d.node.file_count} files</span>
                  {/if}

                  {#if !domainImpact && act.emergingSubmodules.length > 0}
                    <span
                      class="emerging-inline-pill"
                      title={`Adding ${act.emergingSubmodules.map((e) => e.label).join(', ')}`}
                    >
                      <Plus size={8} aria-hidden="true" />
                      <span>{act.emergingSubmodules.length} new</span>
                    </span>
                  {:else if !domainImpact && d.node.submodules.length > 0}
                    <span class="node-sub-count">{d.node.submodules.length} sub</span>
                  {/if}
                </div>
              </button>

              <!-- Calm Stationed Crew Robots (Grounded, No Bobbing) -->
              {#if stationedIdentities.length > 0}
                <div class="stationed-crew-cluster">
                  {#each stationedIdentities as crew (crew.taskId)}
                    <button
                      type="button"
                      class="stationed-bot"
                      tabindex={isIsolatedHidden ? -1 : undefined}
                      class:hovered={hoveredTaskId === crew.taskId}
                      class:is-secondary-bot={boardIsolation.active &&
                        hoveredTaskId !== crew.taskId}
                      style:--bot-accent={crew.identity.accent}
                      aria-label={`${crew.identity.botName} working on ${crew.task?.title ?? 'thread'} in ${d.node.label}`}
                      title={`${crew.identity.botName}: ${crew.task?.title ?? 'Open thread activity'} (Shift+Click to attach)`}
                      onmouseenter={() => onHoverThread?.(crew.taskId, 'canvas')}
                      onmouseleave={() => {
                        if (hoveredTaskId === crew.taskId) onHoverThread?.(null, 'canvas');
                      }}
                      onfocus={() => onHoverThread?.(crew.taskId, 'canvas')}
                      onblur={() => {
                        if (hoveredTaskId === crew.taskId) onHoverThread?.(null, 'canvas');
                      }}
                      onmousedown={(e) => {
                        if (e.shiftKey) e.preventDefault();
                      }}
                      onclick={(e) => {
                        e.stopPropagation();
                        if (e.shiftKey && onAttachThread) {
                          e.preventDefault();
                          onAttachThread(crew.taskId);
                          return;
                        }
                        onOpenThread(crew.taskId);
                      }}
                    >
                      {@render crewSprite(crew.identity)}
                      <span class="stationed-bot-tip" aria-hidden="true">
                        {crew.identity.botName}
                      </span>
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
          {/each}
        {/if}
      </div>
    {/if}
  </div>

  <!-- Floating Top Toolbar (Aligned beside OrchestratorView's ← Chats pill) -->
  {#if !isEmbeddedImpact && !toolbarHidden}
  <div class="net-toolbar" class:quiet={effectiveViewMode === 'orbit25light'}>
    <div class="net-toolbar-left">
      <div
        class="net-status-pill"
        class:live={(isOrbitView ? runningTasks.length > 0 : model.totalActiveThreads > 0) &&
          !(boardIsolationEnabled && hoveredTask)}
        class:forging={forging && !(boardIsolationEnabled && hoveredTask)}
        class:impact={Boolean(activeImpact) && !isOrbitView}
        class:isolating={boardIsolationEnabled && hoveredTask !== null && boardIsolation.active}
        class:isolating-edit={boardIsolationEnabled &&
          hoveredTask !== null &&
          boardIsolation.active &&
          boardIsolation.mode === 'edited'}
        class:isolating-empty={boardIsolationEnabled &&
          hoveredTask !== null &&
          !boardIsolation.active}
      >
        {#if boardIsolationEnabled && hoveredTask}
          {@const isoCount = boardIsolation.visibleDomainKeys.size}
          <span class="isolation-dot" aria-hidden="true"></span>
          {#if boardIsolation.active && boardIsolation.mode === 'edited'}
            <span>
              Showing {isoCount} edited {isoCount === 1 ? 'domain' : 'domains'}
            </span>
          {:else if boardIsolation.active && boardIsolation.mode === 'touched_fallback'}
            <span>
              Showing {isoCount} active {isoCount === 1 ? 'domain' : 'domains'}
            </span>
          {:else}
            <span>No edited domains in view</span>
          {/if}
          <span class="isolation-sep" aria-hidden="true">·</span>
          <span class="isolation-thread-name" title={hoveredTask.title}>
            {hoveredTask.title}
          </span>
        {:else if forging}
          <span class="roger-badge">{@render rogerMicroIcon()}</span>
          <span>Roger dispatching…</span>
        {:else if isOrbitView}
          {#if runningTasks.length > 0}
            <span class="live-dot" aria-hidden="true"></span>
            <span>{runningTasks.length} active · {orbitLabel}</span>
          {:else}
            <span class="roger-badge">{@render rogerMicroIcon()}</span>
            <span>Roger standing by · {orbitLabel}</span>
          {/if}
        {:else if activeImpact}
          <span class="impact-dot" aria-hidden="true"></span>
          <span>Change Impact · {activeImpact.repoName}</span>
        {:else if model.totalActiveThreads > 0}
          <span class="live-dot" aria-hidden="true"></span>
          <span>
            {model.totalActiveThreads} active ·
            {model.frames.length === 1 ? 'Single repo' : `Joint · ${model.frames.length} repos`}
          </span>
        {:else}
          <span class="roger-badge">{@render rogerMicroIcon()}</span>
          <span>
            Resting map
            {#if model.frames.length > 0}
              · {model.frames.length} {model.frames.length === 1 ? 'repo' : 'repos'}
            {/if}
          </span>
        {/if}
      </div>

      {#if !isOrbitView && !activeImpact && model.totalOverlapDomains > 0}
        <button
          type="button"
          class="overlap-alert-pill"
          onclick={jumpToFirstOverlap}
          title="Two or more threads are touching the same domain boundary"
        >
          <AlertTriangle size={11} aria-hidden="true" />
          <span>
            {model.totalOverlapDomains} overlap {model.totalOverlapDomains === 1 ? 'risk' : 'risks'}
          </span>
        </button>
      {/if}

      {#if !isOrbitView && impactEligibleTasks.length > 0}
        <div class="impact-picker-wrap" bind:this={impactPickerWrapEl}>
          <button
            type="button"
            class="tool-pill impact-trigger"
            class:active={Boolean(selectedImpactTaskId) || impactPickerOpen}
            aria-expanded={impactPickerOpen}
            aria-haspopup="dialog"
            title="Inspect which domains and sub-domains a thread's changes touch"
            onclick={() => (impactPickerOpen = !impactPickerOpen)}
          >
            <GitCompare size={11} aria-hidden="true" />
            <span>
              {#if activeImpact}
                Impact · {activeImpact.touchedDomainIds.length}d
              {:else if isImpactDiffLoading}
                Loading impact…
              {:else}
                Change Impact
              {/if}
            </span>
            <ChevronDown size={11} aria-hidden="true" />
          </button>

          {#if impactPickerOpen}
            <div class="impact-popover" role="dialog" aria-label="Select a change to visualize">
              <header class="index-pop-head">
                <div>
                  <h3>Change Impact</h3>
                  <p>Highlight touched domains &amp; blast radius</p>
                </div>
                {#if selectedImpactTaskId}
                  <button
                    type="button"
                    class="reindex-all-btn"
                    onclick={clearMainCanvasImpact}
                  >
                    <span>Live Activity</span>
                  </button>
                {/if}
              </header>
              <div class="index-pop-list">
                {#each impactEligibleTasks as cand (cand.id)}
                  {@const isActiveCand = selectedImpactTaskId === cand.id}
                  <button
                    type="button"
                    class="impact-pop-row"
                    class:active={isActiveCand}
                    onclick={() => activateMainCanvasImpact(cand.id)}
                  >
                    <span
                      class="impact-pop-dot"
                      class:review={isReviewableTaskStatus(cand.status) && !cand.acknowledged_at}
                      class:running={cand.status === 'running' || cand.status === 'shipping'}
                      aria-hidden="true"
                    ></span>
                    <span class="impact-pop-copy">
                      <span class="impact-pop-title">{cand.title}</span>
                      <span class="impact-pop-sub">
                        {isReviewableTaskStatus(cand.status) && !cand.acknowledged_at ? 'Review · ' : ''}
                        {cand.branch || 'worktree'}
                      </span>
                    </span>
                  </button>
                {/each}
              </div>
            </div>
          {/if}
        </div>
      {/if}

      {#if !isOrbitView && indexes.length > 1}
        <div class="repo-filter-group" role="group" aria-label="Repository view filter">
          <button
            type="button"
            class="filter-chip"
            class:active={activeRepoFilter === 'auto'}
            aria-pressed={activeRepoFilter === 'auto'}
            onclick={() => selectRepoFilter('auto')}
          >
            Auto
          </button>
          {#each indexes.slice(0, 4) as idx (idx.project_id)}
            {@const hasActive = model.frames.some(
              (f) => f.index.project_id === idx.project_id && f.isActive
            )}
            <button
              type="button"
              class="filter-chip"
              class:active={activeRepoFilter === idx.project_id}
              aria-pressed={activeRepoFilter === idx.project_id}
              onclick={() => selectRepoFilter(idx.project_id)}
            >
              {#if hasActive}
                <span class="chip-live-dot" aria-hidden="true"></span>
              {/if}
              <span>{idx.repo_name}</span>
            </button>
          {/each}
          <button
            type="button"
            class="filter-chip"
            class:active={activeRepoFilter === 'all'}
            aria-pressed={activeRepoFilter === 'all'}
            onclick={() => selectRepoFilter('all')}
          >
            All ({indexes.length})
          </button>
        </div>
      {/if}
    </div>

    <div class="net-toolbar-right">
      <button
        type="button"
        class="tool-pill"
        class:active={isPlain}
        aria-pressed={isPlain}
        title="Hide robots, background art, glows and idle animation"
        onclick={() => onTogglePlain?.()}
      >
        <EyeOff size={11} aria-hidden="true" />
        <span>Plain</span>
      </button>

      <div class="view-mode-segmented" role="group" aria-label="Canvas view mode">
        <button
          type="button"
          class="view-mode-btn"
          class:active={viewMode === 'board'}
          aria-pressed={viewMode === 'board'}
          title="Structured architectural layer board"
          onclick={() => setViewMode('board')}
        >
          <LayoutGrid size={11} aria-hidden="true" />
          <span>Board</span>
        </button>
        <button
          type="button"
          class="view-mode-btn"
          class:active={viewMode === 'graph'}
          aria-pressed={viewMode === 'graph'}
          title="Obsidian-style architecture graph with orbital sub-domains"
          onclick={() => setViewMode('graph')}
        >
          <Share2 size={11} aria-hidden="true" />
          <span>Graph</span>
        </button>
        <button
          type="button"
          class="view-mode-btn"
          class:active={isOrbitView}
          aria-pressed={isOrbitView}
          title="Roger and the crew, in the orbit style you picked"
          onclick={() => {
            if (!isOrbitView) setViewMode(orbitStyle);
          }}
        >
          <Orbit size={11} aria-hidden="true" />
          <span>Orbit</span>
        </button>
      </div>

      {#if isOrbitView}
        <OrbitStyleMenu value={orbitStyle} onChange={setViewMode} />
      {/if}

      {#if !isOrbitView && indexes.length > 0 && !activeImpact}
        <button
          type="button"
          class="tool-pill"
          class:active={smartFocus}
          aria-pressed={smartFocus}
          title="Dim untouched domains in place while keeping active, owned, and 1-hop neighbors crisp"
          onclick={() => (smartFocus = !smartFocus)}
        >
          <Sparkles size={11} aria-hidden="true" />
          <span>{smartFocus ? 'Smart Focus' : 'All Domains'}</span>
        </button>
      {/if}

      <div class="index-popover-wrap" bind:this={indexPopoverWrapEl}>
        <button
          type="button"
          class="tool-pill"
          class:active={indexPopoverOpen}
          aria-expanded={indexPopoverOpen}
          aria-haspopup="dialog"
          onclick={() => (indexPopoverOpen = !indexPopoverOpen)}
        >
          {#if indexesLoading}
            <Spinner size={10} />
          {:else}
            <Database size={11} aria-hidden="true" />
          {/if}
          <span>
            Indexed · {indexes.length} {indexes.length === 1 ? 'repo' : 'repos'}
          </span>
          <ChevronDown size={11} aria-hidden="true" />
        </button>

        {#if indexPopoverOpen}
          <div class="index-popover" role="dialog" aria-label="Indexed repositories">
            <header class="index-pop-head">
              <div>
                <h3>Internal Repo Context</h3>
                <p>Cached domain boundaries & architecture summaries</p>
              </div>
              {#if onReindexAll && indexes.length > 0}
                <button
                  type="button"
                  class="reindex-all-btn"
                  disabled={indexesLoading}
                  onclick={() => onReindexAll?.()}
                >
                  <RefreshCw size={11} class={indexesLoading ? 'spin-icon' : ''} aria-hidden="true" />
                  <span>Re-index all</span>
                </button>
              {/if}
            </header>

            {#if indexes.length === 0}
              <p class="index-pop-empty">
                No indexed repositories yet. Add a project from the launcher to build its domain map automatically.
              </p>
            {:else}
              <div class="index-pop-list">
                {#each indexes as idx (idx.project_id)}
                  {@const busy = Boolean(reindexingProjectIds[idx.project_id])}
                  {@const refining = Boolean(refiningProjectIds[idx.project_id])}
                  <div class="index-pop-row">
                    <div class="index-pop-main">
                      <div class="index-pop-name-row">
                        <span class="index-pop-name">{idx.repo_name}</span>
                        <span class="index-pop-hash">#{idx.structural_hash}</span>
                        {#if idx.source === 'config'}
                          <span class="index-pop-badge">.roger</span>
                        {:else if idx.source === 'ai_refined'}
                          <span class="index-pop-badge">AI</span>
                        {/if}
                      </div>
                      <p class="index-pop-meta">
                        {#if idx.is_monorepo && (idx.apps?.length ?? 0) > 1}
                          {idx.apps?.length} apps ·
                        {/if}
                        {idx.domains.length} domains · {idx.total_files} files · {formatRelativeIndexed(idx.indexed_at)}
                      </p>
                    </div>
                    <div class="index-pop-actions">
                      {#if onRefineProject}
                        <button
                          type="button"
                          class="reindex-row-btn"
                          disabled={busy || refining}
                          aria-label={`AI refine ${idx.repo_name}`}
                          title="Refine domain labels, layers & summaries with AI"
                          onclick={() => onRefineProject?.(idx.project_id)}
                        >
                          {#if refining}
                            <Spinner size={10} />
                          {:else}
                            <Sparkles size={11} aria-hidden="true" />
                          {/if}
                        </button>
                      {/if}
                      {#if onReindexProject}
                        <button
                          type="button"
                          class="reindex-row-btn"
                          disabled={busy || refining}
                          aria-label={`Re-index ${idx.repo_name}`}
                          title="Re-scan repository structure and git ownership"
                          onclick={() => onReindexProject?.(idx.project_id)}
                        >
                          <RefreshCw size={11} class={busy ? 'spin-icon' : ''} aria-hidden="true" />
                        </button>
                      {/if}
                    </div>
                  </div>
                {/each}
              </div>
            {/if}
          </div>
        {/if}
      </div>
    </div>
  </div>
  {/if}

  <!-- Floating Change Impact Summary Strip -->
  {#if !isOrbitView && (activeImpact || isImpactDiffLoading || impactDiffError)}
    <div class="impact-summary-strip" class:is-embedded={isEmbeddedImpact} role="status" aria-live="polite">
      {#if activeImpact}
        <div class="impact-strip-left">
          <span class="impact-mode-badge">Change Impact</span>
          <span class="impact-branch-chip" title={activeImpact.branch || activeImpact.title}>
            <GitBranch size={11} aria-hidden="true" />
            <span>{activeImpact.branch || activeImpact.title}</span>
          </span>
          <span class="impact-strip-metrics">
            <span>{activeImpact.touchedDomainIds.length} of {activeImpact.totalDomains} domains</span>
            <span aria-hidden="true">·</span>
            <span>{activeImpact.totalFiles} {activeImpact.totalFiles === 1 ? 'file' : 'files'}</span>
            <span aria-hidden="true">·</span>
            <span class="impact-add">+{activeImpact.totalAdditions}</span>
            <span class="impact-del">-{activeImpact.totalDeletions}</span>
          </span>
          {#if activeImpact.unmappedFiles.length > 0 && onInspectDiff && activeImpact.taskId}
            {@const unmappedTaskId = activeImpact.taskId}
            {@const unmappedPaths = activeImpact.unmappedFiles.map((f) => f.path)}
            <button
              type="button"
              class="impact-unmapped-chip"
              title="Files outside indexed domain globs — click to open in Diff"
              onclick={() =>
                onInspectDiff?.({
                  taskId: unmappedTaskId,
                  paths: unmappedPaths,
                  focusPath: unmappedPaths[0] ?? null,
                  label: 'Other repo files'
                })}
            >
              +{activeImpact.unmappedFiles.length} other
            </button>
          {/if}
        </div>
        <div class="impact-strip-right">
          <button
            type="button"
            class="impact-mini-btn"
            title="Fit camera to touched domains"
            onclick={focusImpactDomains}
          >
            <Crosshair size={11} aria-hidden="true" />
            <span>Fit Impact</span>
          </button>
          {#if onInspectDiff && activeImpact.taskId}
            {@const diffTaskId = activeImpact.taskId}
            <button
              type="button"
              class="impact-mini-btn"
              title="Open full diff for this change"
              onclick={() => onInspectDiff?.({ taskId: diffTaskId, paths: null, focusPath: null, label: null })}
            >
              <GitCompare size={11} aria-hidden="true" />
              <span>Open Diff</span>
            </button>
          {/if}
          {#if !isEmbeddedImpact}
            <button
              type="button"
              class="impact-mini-btn"
              aria-label="Exit Change Impact mode"
              title="Return to live activity"
              onclick={clearMainCanvasImpact}
            >
              <X size={11} aria-hidden="true" />
              <span>Exit</span>
            </button>
          {/if}
        </div>
      {:else if isImpactDiffLoading}
        <div class="impact-strip-left">
          <Spinner size={11} />
          <span class="impact-strip-metrics">Loading diff for change impact…</span>
        </div>
      {:else if impactDiffError}
        <div class="impact-strip-left">
          <AlertTriangle size={12} aria-hidden="true" />
          <span class="impact-strip-metrics">{impactDiffError}</span>
        </div>
        <div class="impact-strip-right">
          <button type="button" class="impact-mini-btn" onclick={clearMainCanvasImpact}>
            <X size={11} aria-hidden="true" />
            <span>Close</span>
          </button>
        </div>
      {/if}
    </div>
  {/if}

  <!-- Floating Frameless Repo Metadata Caption (Single-Repo Canvas) -->
  {#if !isOrbitView && !activeImpact && singleFrame}
    {@const reindexing = Boolean(reindexingProjectIds[singleFrame.index.project_id])}
    {@const refining = Boolean(refiningProjectIds[singleFrame.index.project_id])}
    <div class="floating-repo-caption" aria-label={`${singleFrame.index.repo_name} overview`}>
      {#if selectedAppNode}
        <button
          type="button"
          class="caption-back-btn"
          title="Return to all monorepo apps"
          onclick={() => selectAppFilter('all')}
        >
          <ArrowLeft size={11} aria-hidden="true" />
          <span>{singleFrame.index.repo_name}</span>
        </button>
        <span class="caption-sep" aria-hidden="true">/</span>
        <span class="caption-name">{selectedAppNode.label}</span>
        {#if selectedAppNode.runtime}
          <span class="zone-runtime-chip">{selectedAppNode.runtime}</span>
        {/if}
      {:else}
        <FolderGit2 size={13} class="repo-icon" aria-hidden="true" />
        <span class="caption-name">{singleFrame.index.repo_name}</span>
      {/if}
      <span class="repo-count-chip">
        {#if !selectedAppNode && monorepoApps.length > 1}
          {monorepoApps.length} apps · {singleFrame.allDomains.length} domains
        {:else if smartFocus && singleFrame.dormantDomains.length > 0}
          {singleFrame.visibleDomains.length} focused · {singleFrame.allDomains.length} total
        {:else}
          {singleFrame.allDomains.length} {singleFrame.allDomains.length === 1 ? 'domain' : 'domains'}
        {/if}
      </span>
      {#if selectedAppNode?.summary}
        <span class="caption-summary" title={selectedAppNode.summary}>
          {selectedAppNode.summary}
        </span>
      {:else if singleFrame.index.architecture_summary}
        <span class="caption-summary" title={singleFrame.index.architecture_summary}>
          {singleFrame.index.architecture_summary}
        </span>
      {/if}
      {#if singleFrame.isActive}
        <span class="repo-live-badge">
          <span class="live-dot" aria-hidden="true"></span>
          <span>{singleFrame.activeTaskIds.length} working</span>
        </span>
        {#if singleFrame.totalReads > 0 || singleFrame.totalEdits > 0}
          <span class="repo-ops-meta">
            {singleFrame.totalReads}R · {singleFrame.totalEdits}E
          </span>
        {/if}
      {:else}
        <span class="repo-resting-badge">Resting</span>
      {/if}
      {#if reindexing || refining}
        <Spinner size={10} />
      {/if}
    </div>

    <!-- Monorepo App Focus Pills (Spatial App Zones <-> Single App Full-Bleed) -->
    {#if monorepoApps.length > 1}
      <div class="monorepo-app-bar" role="group" aria-label={`${singleFrame.index.repo_name} app filter`}>
        <button
          type="button"
          class="app-filter-chip"
          class:active={localAppFilter === 'all'}
          aria-pressed={localAppFilter === 'all'}
          onclick={() => selectAppFilter('all')}
        >
          <span>All Apps</span>
        </button>
        {#each monorepoApps as app (app.id)}
          {@const count = appDomainCounts[app.id] ?? 0}
          {@const appActive = activeAppIds.has(app.id)}
          <button
            type="button"
            class="app-filter-chip"
            class:active={localAppFilter === app.id}
            class:is-secondary={!app.primary}
            aria-pressed={localAppFilter === app.id}
            title={app.summary || app.root_path}
            onclick={() => selectAppFilter(app.id)}
          >
            {#if appActive}
              <span class="chip-live-dot" aria-hidden="true"></span>
            {/if}
            <span>{app.label}</span>
            {#if count > 0}
              <span class="app-chip-count">{count}</span>
            {/if}
          </button>
        {/each}
      </div>
    {/if}
  {/if}

  <!-- Subtle Synaptic Link Activity Legend, Change Impact Legend, or Graph Layer Legend -->
  {#if !isOrbitView && model.frames.length > 0 && !selectedDomainView}
    {#if activeImpact}
      <div
        class="impact-legend"
        class:lifted={bottomLift}
        class:pill-raised={bottomLeftPill}
        class:dock-shifted={leftDockInset > 0}
        class:is-embedded={isEmbeddedImpact}
        style:--left-dock-inset={`${leftDockInset}px`}
        aria-hidden="true"
      >
        <span class="legend-item">
          <span class="impact-leg-dot add"></span>
          <span>Added</span>
        </span>
        <span class="legend-item">
          <span class="impact-leg-dot mod"></span>
          <span>Modified</span>
        </span>
        <span class="legend-item">
          <span class="impact-leg-dot del"></span>
          <span>Deleted</span>
        </span>
        <span class="legend-item">
          <span class="impact-leg-dot dim"></span>
          <span>Untouched</span>
        </span>
      </div>
    {:else if hasActiveSynapses}
      <div class="synapse-legend" aria-hidden="true">
        <span class="legend-item">
          <span class="legend-line is-read"></span>
          <span>Reading flow</span>
        </span>
        <span class="legend-item">
          <span class="legend-line is-edit"></span>
          <span>Editing flow</span>
        </span>
      </div>
    {:else if effectiveViewMode === 'graph' && graphLayerLegend.length > 1}
      <div class="graph-layer-legend" role="group" aria-label="Architecture layer legend">
        {#each graphLayerLegend as item (item.layer)}
          <button
            type="button"
            class="layer-legend-chip"
            class:active={hoveredLayer === item.layer}
            data-layer={item.layer}
            aria-pressed={hoveredLayer === item.layer}
            title={`Highlight ${item.label} domains`}
            onmouseenter={() => (hoveredLayer = item.layer)}
            onmouseleave={() => {
              if (hoveredLayer === item.layer) hoveredLayer = null;
            }}
            onclick={() => (hoveredLayer = hoveredLayer === item.layer ? null : item.layer)}
          >
            <span class="layer-legend-dot" aria-hidden="true"></span>
            <span>{item.label}</span>
          </button>
        {/each}
      </div>
    {/if}
  {/if}

  <!-- Floating Zoom & Fit Controls (Bottom-Left above Settings) -->
  {#if !isOrbitView && model.frames.length > 0}
    <div
      class="zoom-controls"
      class:lifted={bottomLift}
      class:pill-raised={bottomLeftPill}
      class:dock-shifted={leftDockInset > 0}
      style:--left-dock-inset={`${leftDockInset}px`}
      class:is-embedded={isEmbeddedImpact}
      role="toolbar"
      aria-label="Canvas zoom controls"
    >
      <button
        type="button"
        class="zc-btn"
        title="Zoom out (-)"
        aria-label="Zoom out"
        disabled={uiScale <= MIN_ZOOM + 0.01}
        onclick={() => zoomBy(1 / 1.22, undefined, undefined, true)}
      >
        <Minus size={12} aria-hidden="true" />
      </button>

      <button
        type="button"
        class="zc-btn zc-pct"
        title="Reset to 100% (1)"
        aria-label={`Zoom ${zoomPercent}%, click to reset to 100%`}
        onclick={() => zoomToActual()}
      >
        {zoomPercent}%
      </button>

      <button
        type="button"
        class="zc-btn"
        title="Zoom in (+)"
        aria-label="Zoom in"
        disabled={uiScale >= MAX_ZOOM - 0.01}
        onclick={() => zoomBy(1.22, undefined, undefined, true)}
      >
        <Plus size={12} aria-hidden="true" />
      </button>

      <span class="zc-sep" aria-hidden="true"></span>

      <button
        type="button"
        class="zc-btn zc-fit"
        title="Fit all domains to view (0)"
        aria-label="Fit canvas to view"
        onclick={() => {
          cancelHoverCameraRestore();
          userInteracted = false;
          fitToView(true);
        }}
      >
        <Scan size={11} aria-hidden="true" />
        <span>Fit</span>
      </button>

      {#if activeImpact}
        <span class="zc-sep" aria-hidden="true"></span>
        <button
          type="button"
          class="zc-btn zc-fit"
          title="Center camera on changed domains"
          aria-label="Focus changed domains"
          onclick={focusImpactDomains}
        >
          <Crosshair size={11} aria-hidden="true" />
          <span>Impact</span>
        </button>
      {:else if hasActiveNodes}
        <span class="zc-sep" aria-hidden="true"></span>
        <button
          type="button"
          class="zc-btn zc-fit"
          title="Center camera on active domains"
          aria-label="Focus active domains"
          onclick={focusActiveDomains}
        >
          <Crosshair size={11} aria-hidden="true" />
          <span>Active</span>
        </button>
      {/if}
    </div>
  {/if}

  <!-- Floating Domain Inspector Drawer (Translucent Glass, Non-Shifting) -->
  {#if !isOrbitView && selectedDomainView && selectedFrame}
    {@const d = selectedDomainView}
    {@const act = d.activity}
    {@const impact = selectedDomainImpact}
    {@const subImpact = selectedSubmoduleImpact}
    {@const impactFiles = subImpact ? subImpact.files : (impact?.files ?? [])}
    {@const impactScopeLabel = subImpact ? `${d.node.label} · ${subImpact.label}` : d.node.label}
    {@const affectedSubs = impact ? Object.values(impact.submodules) : []}
    {@const connectedViews = d.connectedDomainIds
      .map((cid) => selectedFrame.allDomains.find((cand) => cand.node.id === cid))
      .filter((v): v is RepoDomainView => Boolean(v))}
    <aside
      class="domain-inspector"
      class:is-embedded={isEmbeddedImpact}
      aria-label={`${d.node.label} domain inspector`}
    >
      <header class="insp-head">
        <div class="insp-title-wrap">
          <div class="insp-kicker">
            <span class="insp-repo-pill">
              {d.appLabel ? `${d.repoName} · ${d.appLabel}` : d.repoName}
            </span>
            <span class="insp-layer-pill">{LAYER_LABELS[d.node.layer] ?? d.node.layer}</span>
            {#if impact}
              <span
                class="insp-impact-pill"
                class:added={impact.state === 'added'}
                class:modified={impact.state === 'modified'}
                class:deleted={impact.state === 'deleted'}
              >
                {formatImpactStatusLabel(impact.state)}
              </span>
            {/if}
          </div>
          <h3>{d.node.label}</h3>
        </div>
        <button
          type="button"
          class="insp-close-btn"
          aria-label="Close domain inspector"
          onclick={() => {
            selectedDomainRef = null;
            selectedSubmoduleId = null;
          }}
        >
          <X size={13} aria-hidden="true" />
        </button>
      </header>

      <div class="insp-body">
        {#if activeImpact}
          {#if impact}
            <section class="insp-section">
              <h4>Change Impact</h4>
              <div class="insp-meta-grid">
                <div class="meta-cell">
                  <span class="meta-label">Files</span>
                  <span class="meta-val">{impact.fileCount}</span>
                </div>
                <div class="meta-cell">
                  <span class="meta-label">Added</span>
                  <span class="meta-val impact-add">+{impact.additions}</span>
                </div>
                <div class="meta-cell">
                  <span class="meta-label">Removed</span>
                  <span class="meta-val impact-del">-{impact.deletions}</span>
                </div>
              </div>
              {#if subImpact}
                <div class="insp-sub-filter-row">
                  <span class="insp-sub-filter-chip">
                    Sub-domain: <strong>{subImpact.label}</strong>
                  </span>
                  <button
                    type="button"
                    class="insp-sub-clear-btn"
                    onclick={() => (selectedSubmoduleId = null)}
                  >
                    Show all
                  </button>
                </div>
              {/if}
            </section>

            <section class="insp-section">
              <h4>Changed Files ({impactFiles.length})</h4>
              <div class="insp-impact-file-list">
                {#each impactFiles as f (f.path)}
                  {@const code = diffFileShortStatus(f.status)}
                  {@const dir = fileDirHint(f.path)}
                  <button
                    type="button"
                    class="insp-impact-file-row"
                    title={`Jump to ${f.path} in Diff`}
                    onclick={() => {
                      if (activeImpact?.taskId && onInspectDiff) {
                        onInspectDiff({
                          taskId: activeImpact.taskId,
                          paths: null,
                          focusPath: f.path,
                          label: null
                        });
                      }
                    }}
                  >
                    <span class="impact-file-status" data-status={code}>
                      {#if code === 'A'}
                        <FilePlus2 size={10} aria-hidden="true" />
                      {:else if code === 'D'}
                        <FileMinus2 size={10} aria-hidden="true" />
                      {:else}
                        <span>{code}</span>
                      {/if}
                    </span>
                    <span class="impact-file-copy">
                      <span class="impact-file-name">{fileBaseName(f.path)}</span>
                      {#if dir}
                        <span class="impact-file-dir">{dir}</span>
                      {/if}
                    </span>
                    <span class="impact-file-delta">
                      {#if f.additions > 0}<span class="impact-add">+{f.additions}</span>{/if}
                      {#if f.deletions > 0}<span class="impact-del">-{f.deletions}</span>{/if}
                    </span>
                  </button>
                {/each}
              </div>
              {#if onInspectDiff && activeImpact.taskId && impactFiles.length > 0}
                {@const filterTaskId = activeImpact.taskId}
                {@const filterPaths = impactFiles.map((f: GitDiffFile) => f.path)}
                <button
                  type="button"
                  class="insp-filter-diff-btn"
                  onclick={() =>
                    onInspectDiff?.({
                      taskId: filterTaskId,
                      paths: filterPaths,
                      focusPath: filterPaths[0] ?? null,
                      label: impactScopeLabel
                    })}
                >
                  <GitCompare size={12} aria-hidden="true" />
                  <span>Filter Diff to {impactScopeLabel} ({impactFiles.length})</span>
                </button>
              {/if}
            </section>

            {#if affectedSubs.length > 0}
              <section class="insp-section">
                <h4>Affected Sub-modules</h4>
                <div class="insp-chip-wrap">
                  {#each affectedSubs as sub (sub.submoduleId)}
                    <button
                      type="button"
                      class="sub-chip sub-chip-btn"
                      class:is-highlighted={selectedSubmoduleId === sub.submoduleId}
                      class:is-emerging={sub.emerging}
                      onclick={() =>
                        (selectedSubmoduleId =
                          selectedSubmoduleId === sub.submoduleId ? null : sub.submoduleId)}
                    >
                      <Layers size={10} aria-hidden="true" />
                      <span>{sub.emerging ? `+ ${sub.label}` : sub.label}</span>
                      <span class="sub-chip-count">{sub.fileCount}f</span>
                    </button>
                  {/each}
                </div>
              </section>
            {/if}
          {:else}
            <div class="insp-untouched-note" role="status">
              0 files changed in this domain for the selected change.
            </div>
          {/if}
        {:else if act.overlapRisk}
          <div class="insp-overlap-banner" role="status">
            <AlertTriangle size={13} class="overlap-icon" aria-hidden="true" />
            <div class="overlap-copy">
              <strong>Parallel overlap risk</strong>
              <p>
                {act.overlapTaskIds.length} threads are touching this domain boundary at once. Inspect activity to coordinate before merging.
              </p>
            </div>
          </div>
        {/if}

        <section class="insp-section">
          <h4>Architecture Context</h4>
          <p class="insp-summary">{d.node.summary}</p>
          <div class="insp-meta-grid">
            <div class="meta-cell">
              <span class="meta-label">Files</span>
              <span class="meta-val">{d.node.file_count}</span>
            </div>
            <div class="meta-cell">
              <span class="meta-label">Your cadence</span>
              <span class="meta-val">
                <GitCommitHorizontal size={11} aria-hidden="true" />
                <span>{d.node.personal_commits_30d} / 30d</span>
              </span>
            </div>
            <div class="meta-cell">
              <span class="meta-label">Relevance</span>
              <span class="meta-val capitalize">{d.tier}</span>
            </div>
          </div>
          {#if d.node.globs.length > 0}
            <div class="insp-globs">
              {#each d.node.globs.slice(0, 3) as g (g)}
                <code class="glob-chip">{g}</code>
              {/each}
            </div>
          {/if}
        </section>

        {#if act.touchedByTaskIds.length > 0 || act.reads > 0 || act.edits > 0}
          <section class="insp-section">
            <h4>Live Work Frequency</h4>
            <div class="insp-meta-grid">
              <div class="meta-cell">
                <span class="meta-label">Reads</span>
                <span class="meta-val">{act.reads}</span>
              </div>
              <div class="meta-cell">
                <span class="meta-label">Edits</span>
                <span class="meta-val accent-edit">{act.edits}</span>
              </div>
              <div class="meta-cell">
                <span class="meta-label">Files hit</span>
                <span class="meta-val">{act.touchedFiles.length}</span>
              </div>
            </div>

            {#if act.touchedByTaskIds.length > 0}
              <div class="insp-thread-list">
                {#each act.touchedByTaskIds as tid (tid)}
                  {@const task = taskById[tid]}
                  {@const identity = identities[tid]}
                  {#if task}
                    <button
                      type="button"
                      class="insp-thread-row"
                      title={`${task.title} — Click to inspect · Shift+Click to attach`}
                      onmouseenter={() => onHoverThread?.(tid, 'inspector')}
                      onmouseleave={() => {
                        if (hoveredTaskId === tid) onHoverThread?.(null, 'inspector');
                      }}
                      onmousedown={(e) => {
                        if (e.shiftKey) e.preventDefault();
                      }}
                      onclick={(e) => {
                        if (e.shiftKey && onAttachThread) {
                          e.preventDefault();
                          e.stopPropagation();
                          onAttachThread(tid);
                          return;
                        }
                        onOpenThread(tid);
                      }}
                    >
                      <span class="insp-thread-bot">
                        {#if identity}
                          {@render crewSprite(identity)}
                        {/if}
                      </span>
                      <span class="insp-thread-info">
                        <span class="insp-thread-title">{task.title}</span>
                        <span class="insp-thread-sub">
                          {stripStatusRefs(
                            liveActivityByTask[tid]?.activity || task.current_activity || ''
                          ) || describeThreadStatus(task).label}
                        </span>
                      </span>
                      <ArrowUpRight size={12} class="insp-jump-icon" aria-hidden="true" />
                    </button>
                  {/if}
                {/each}
              </div>
            {/if}

            {#if act.touchedFiles.length > 0}
              <div class="insp-file-list">
                {#each act.touchedFiles.slice(0, 6) as fp (fp)}
                  <div class="insp-file-row">
                    <FileCode2 size={11} aria-hidden="true" />
                    <span title={fp}>{fp}</span>
                  </div>
                {/each}
              </div>
            {/if}
          </section>
        {/if}

        {#if act.emergingSubmodules.length > 0}
          <section class="insp-section">
            <h4>Adding Under This Domain</h4>
            <div class="insp-emerging-list">
              {#each act.emergingSubmodules as em (em.id)}
                <div class="insp-emerging-row">
                  <div class="insp-emerging-head">
                    <span class="insp-emerging-badge">
                      <Plus size={10} aria-hidden="true" />
                      <span>{em.label}</span>
                    </span>
                    <span class="insp-emerging-status">
                      Adding · {em.fileCount} {em.fileCount === 1 ? 'file' : 'files'}
                    </span>
                  </div>
                  <div class="insp-emerging-path" title={em.path}>{em.path}</div>
                </div>
              {/each}
            </div>
          </section>
        {/if}

        {#if d.node.entry_points.length > 0}
          <section class="insp-section">
            <h4>Key Entry Points</h4>
            <div class="insp-file-list">
              {#each d.node.entry_points as ep (ep)}
                <div class="insp-file-row">
                  <FileCode2 size={11} aria-hidden="true" />
                  <span title={ep}>{ep}</span>
                </div>
              {/each}
            </div>
          </section>
        {/if}

        {#if d.node.contracts && d.node.contracts.length > 0}
          <section class="insp-section">
            <h4>Data Contracts</h4>
            <div class="insp-file-list">
              {#each d.node.contracts as contract (contract)}
                <div class="insp-file-row">
                  <span class="insp-contract-dot" aria-hidden="true"></span>
                  <span title={contract}>{contract}</span>
                </div>
              {/each}
            </div>
          </section>
        {/if}

        {#if d.node.submodules.length > 0}
          <section class="insp-section">
            <h4>Sub-modules</h4>
            <div class="insp-chip-wrap">
              {#each d.node.submodules as sub (sub.id)}
                <span
                  class="sub-chip"
                  class:is-highlighted={selectedSubmoduleId === sub.id}
                  title={sub.path}
                >
                  <Layers size={10} aria-hidden="true" />
                  <span>{sub.label}</span>
                  <span class="sub-chip-count">{sub.file_count}</span>
                </span>
              {/each}
            </div>
          </section>
        {/if}

        {#if connectedViews.length > 0}
          <section class="insp-section">
            <h4>Connected Domains</h4>
            <div class="insp-chip-wrap">
              {#each connectedViews as conn (conn.node.id)}
                {@const isConnChanged = Boolean(activeImpact && domainImpactFor(conn.repoId, conn.node.id))}
                <button
                  type="button"
                  class="conn-chip"
                  class:is-cochanged={isConnChanged}
                  onclick={() => selectDomain(selectedFrame.index.project_id, conn.node.id, true)}
                >
                  {#if isConnChanged}
                    <span class="conn-impact-dot" aria-hidden="true"></span>
                  {/if}
                  <span>{conn.node.label}</span>
                  <ArrowUpRight size={10} aria-hidden="true" />
                </button>
              {/each}
            </div>
          </section>
        {/if}
      </div>
    </aside>
  {/if}
</section>

<style>
  .repo-network-root {
    position: relative;
    width: 100%;
    height: 100%;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }

  /* ── Full-Bleed Interactive Dot-Grid Canvas ── */
  .net-canvas-viewport {
    position: absolute;
    inset: 0;
    overflow: hidden;
    contain: strict;
    user-select: none;
    touch-action: none;
    outline: none;
  }

  .net-dot-grid {
    position: absolute;
    inset: -48px;
    pointer-events: none;
    background-image: radial-gradient(rgba(255, 255, 255, 0.058) 1px, transparent 1px);
    background-size: 24px 24px;
    will-change: transform;
  }

  :global(:root[data-theme='light']) .net-dot-grid {
    background-image: radial-gradient(rgba(0, 0, 0, 0.075) 1px, transparent 1px);
  }

  .net-canvas-viewport.pannable {
    cursor: grab;
  }

  .net-canvas-viewport.dragging {
    cursor: grabbing;
  }

  .net-canvas-viewport:focus-visible {
    box-shadow: inset 0 0 0 2px var(--focus-ring);
  }

  .net-canvas-world {
    position: absolute;
    top: 0;
    left: 0;
    transform-origin: 0 0;
    contain: layout style;
    will-change: transform;
  }

  .net-canvas-world.smooth {
    transition: transform 240ms var(--ease-out);
  }

  /* Active gesture fast-path: pure GPU transform compositing */
  .net-canvas-viewport:global(.is-interacting) .net-canvas-world * {
    pointer-events: none !important;
    transition: none !important;
  }

  .net-canvas-viewport:global(.is-interacting) .edge-pulse,
  .net-canvas-viewport:global(.is-interacting) .live-dot {
    animation-play-state: paused;
  }

  /* Overview LOD (<55% zoom): hide non-focused satellites, spokes & dashed orbit rings */
  .net-canvas-world:global(.lod-overview) .graph-satellite-wrap:not(.is-focused),
  .net-canvas-world:global(.lod-overview) .graph-orbit-ring:not(.focused),
  .net-canvas-world:global(.lod-overview) .graph-sat-spoke:not(.focused) {
    display: none;
  }

  /* ── Spatial Multi-Repo Zones ── */
  .repo-zone {
    position: absolute;
    border-radius: 16px;
    border: 1px dashed var(--border-subtle);
    background: color-mix(in srgb, var(--bg-surface) 22%, transparent);
    contain: layout style;
    pointer-events: none;
    transition:
      opacity var(--dur-base) var(--ease-out),
      border-color var(--dur-base) var(--ease-out),
      background-color var(--dur-base) var(--ease-out);
  }

  .repo-zone.is-isolated-hidden {
    opacity: 0;
    pointer-events: none;
  }

  .repo-zone.is-isolated-hidden .repo-zone-label {
    pointer-events: none;
  }

  .repo-zone.is-active {
    border-color: var(--accent-border);
    background: color-mix(in srgb, var(--accent-color) 4%, transparent);
  }

  .repo-zone.has-overlap {
    border-color: var(--warning-border);
  }

  .repo-zone-label {
    position: absolute;
    top: -15px;
    left: 14px;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 10px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: color-mix(in srgb, var(--bg-elevated) 92%, var(--bg-surface));
    color: var(--text-strong);
    font-size: var(--text-xs);
    font-weight: 600;
    cursor: pointer;
    pointer-events: auto;
    transition:
      left var(--dur-base) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .repo-zone-label:hover {
    border-color: var(--accent-border);
    background: var(--bg-elevated);
  }

  :global(.zone-repo-icon) {
    color: var(--text-muted);
    flex: 0 0 auto;
  }

  .zone-repo-name {
    white-space: nowrap;
  }

  .zone-repo-count {
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-weight: 500;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .repo-zone.is-secondary-app {
    background: color-mix(in srgb, var(--bg-surface) 14%, transparent);
    border-style: dotted;
  }

  .zone-runtime-chip {
    font-family: var(--font-mono);
    font-size: 9px;
    font-weight: 500;
    padding: 1px 5px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .zone-working-chip {
    font-size: 9.5px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--success-soft);
    border: 1px solid var(--success-border);
    color: var(--success);
    white-space: nowrap;
  }

  /* ── Subtle Architectural Layer Column Headers ── */
  .layer-col-label {
    position: absolute;
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-muted);
    opacity: 0.56;
    pointer-events: none;
    white-space: nowrap;
    transition: opacity var(--dur-base) var(--ease-out);
  }

  .layer-col-label.is-isolated-hidden {
    opacity: 0;
  }

  /* ── Neural Synaptic SVG Layer ── */
  .synapse-svg {
    position: absolute;
    inset: 0;
    overflow: visible;
    pointer-events: none;
  }

  .domain-edge {
    fill: none;
    stroke: var(--border-medium);
    stroke-width: 1.15;
    opacity: 0.42;
    transition:
      stroke var(--dur-base) var(--ease-out),
      opacity var(--dur-base) var(--ease-out),
      stroke-width var(--dur-base) var(--ease-out);
  }

  .domain-edge.data-flow {
    stroke-dasharray: 3 4;
  }

  .domain-edge.transient {
    stroke-dasharray: 4 4;
  }

  .domain-edge.bridge {
    stroke: var(--accent-text);
    stroke-width: 1.3;
    stroke-dasharray: 5 5;
    opacity: 0.42;
  }

  .domain-edge.warm {
    stroke: var(--accent-text);
    stroke-width: 1.35;
    opacity: 0.46;
  }

  .domain-edge.warm.is-edit {
    stroke: var(--roger-amber);
    opacity: 0.5;
  }

  .domain-edge.firing {
    stroke-width: 1.7;
    opacity: 0.82;
  }

  .domain-edge.firing.is-read,
  .domain-edge.bridge.firing {
    stroke: var(--accent-text);
  }

  .domain-edge.firing.is-edit {
    stroke: var(--roger-amber);
  }

  .domain-edge.is-overlap {
    stroke: var(--warning);
    stroke-width: 1.85;
    opacity: 0.88;
  }

  .domain-edge.highlighted {
    stroke: var(--accent-text);
    stroke-width: 2;
    opacity: 1;
  }

  .domain-edge.dimmed {
    opacity: 0.08;
  }

  .edge-glow {
    fill: none;
    stroke-linecap: round;
    opacity: 0.18;
    transition: opacity var(--dur-base) var(--ease-out);
  }

  .edge-glow.is-read {
    stroke: var(--accent-color);
    stroke-width: 7;
  }

  .edge-glow.is-edit {
    stroke: var(--roger-amber);
    stroke-width: 7.5;
  }

  .edge-glow.is-overlap {
    stroke: var(--warning);
    stroke-width: 7.5;
  }

  .edge-glow.dimmed {
    opacity: 0.04;
  }

  .edge-pulses {
    will-change: transform;
  }

  .edge-pulse {
    fill: none;
    stroke-linecap: round;
    stroke-dasharray: 14 142;
    animation: synapse-flow 2.8s linear infinite;
    transition: opacity var(--dur-base) var(--ease-out);
  }

  .edge-pulse.is-read {
    stroke: color-mix(in srgb, var(--accent-text) 78%, white);
    stroke-width: 2.2;
  }

  .edge-pulse.is-edit {
    stroke: color-mix(in srgb, var(--roger-amber) 76%, white);
    stroke-width: 2.3;
    animation-duration: 2.3s;
  }

  .edge-pulse.is-overlap {
    stroke: var(--warning);
    stroke-width: 2.3;
    animation-duration: 2.1s;
  }

  .edge-pulse.is-bridge {
    stroke: var(--accent-text);
    stroke-width: 2;
    animation-duration: 3.4s;
  }

  .edge-pulse.dimmed {
    opacity: 0.08;
  }

  .net-canvas-world.is-board-isolated .domain-edge.is-isolated-hidden,
  .net-canvas-world.is-board-isolated .edge-glow.is-isolated-hidden,
  .net-canvas-world.is-board-isolated .edge-pulse.is-isolated-hidden {
    opacity: 0;
    pointer-events: none;
  }

  @keyframes synapse-flow {
    from {
      stroke-dashoffset: 156;
    }
    to {
      stroke-dashoffset: 0;
    }
  }

  /* ── Grounded, Stationary Domain Nodes ── */
  .domain-node-wrap {
    position: absolute;
    contain: layout style;
    transition: opacity var(--dur-base) var(--ease-out);
  }

  .domain-node-wrap.is-isolated-hidden {
    opacity: 0;
    pointer-events: none;
  }

  .domain-node-wrap.is-isolated-hidden button {
    pointer-events: none;
  }

  .domain-node {
    position: relative;
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    padding: 8px 10px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: color-mix(in srgb, var(--bg-surface) 78%, var(--bg-chat));
    text-align: left;
    overflow: visible;
    cursor: pointer;
    transition:
      opacity var(--dur-base) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out),
      box-shadow var(--dur-base) var(--ease-out);
  }

  .domain-node:hover {
    border-color: var(--border-strong);
    background: var(--bg-surface-hover);
    z-index: 6;
  }

  .domain-node:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .domain-node.tier-owned {
    border-color: var(--border-medium);
  }

  .domain-node.tier-active {
    border-color: var(--accent-border);
    background: color-mix(in srgb, var(--accent-color) 10%, var(--bg-chat));
    box-shadow: 0 8px 22px -14px color-mix(in srgb, var(--accent-color) 65%, transparent);
  }

  .domain-node.tier-active.is-editing {
    border-color: color-mix(in srgb, var(--roger-amber) 48%, transparent);
    background: color-mix(in srgb, var(--roger-amber) 10%, var(--bg-chat));
    box-shadow: 0 8px 22px -14px color-mix(in srgb, var(--roger-amber) 60%, transparent);
  }

  .domain-node.is-overlap {
    border-color: var(--warning-border);
    background: color-mix(in srgb, var(--warning) 11%, var(--bg-chat));
    box-shadow: 0 8px 22px -14px color-mix(in srgb, var(--warning) 55%, transparent);
  }

  .domain-node.is-selected {
    border-color: var(--focus-ring);
    box-shadow: 0 0 0 1px var(--focus-ring);
    z-index: 8;
  }

  .domain-node.is-hovered-thread {
    border-color: var(--accent-text);
  }

  .domain-node.is-isolated-edited {
    border-color: color-mix(in srgb, var(--roger-amber) 68%, transparent);
    box-shadow: 0 10px 26px -14px color-mix(in srgb, var(--roger-amber) 65%, transparent);
  }

  .stationed-bot.is-secondary-bot {
    opacity: 0.45;
  }

  .domain-node.is-dimmed {
    opacity: 0.28;
  }

  .domain-node.is-dimmed:hover {
    opacity: 0.88;
  }

  .port-dot {
    position: absolute;
    top: 50%;
    width: 5px;
    height: 5px;
    margin-top: -2.5px;
    border-radius: 50%;
    background: var(--border-medium);
    pointer-events: none;
    transition:
      background-color var(--dur-base) var(--ease-out),
      box-shadow var(--dur-base) var(--ease-out);
  }

  .port-dot.left {
    left: -3px;
  }

  .port-dot.right {
    right: -3px;
  }

  .domain-node.tier-active .port-dot {
    background: var(--accent-text);
    box-shadow: 0 0 6px var(--accent-text);
  }

  .domain-node.tier-active.is-editing .port-dot {
    background: var(--roger-amber);
    box-shadow: 0 0 6px var(--roger-amber);
  }

  .domain-node.is-overlap .port-dot {
    background: var(--warning);
    box-shadow: 0 0 6px var(--warning);
  }

  .node-heat-glow {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    pointer-events: none;
    background: radial-gradient(
      circle at 82% 24%,
      color-mix(in srgb, var(--accent-color) calc(var(--node-heat, 0) * 26%), transparent),
      transparent 72%
    );
  }

  .domain-node.is-editing .node-heat-glow {
    background: radial-gradient(
      circle at 82% 24%,
      color-mix(in srgb, var(--roger-amber) calc(var(--node-heat, 0) * 28%), transparent),
      transparent 72%
    );
  }

  .domain-node.is-overlap .node-heat-glow {
    background: radial-gradient(
      circle at 82% 24%,
      rgba(212, 167, 44, 0.24),
      transparent 72%
    );
  }

  .node-top-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 4px;
    position: relative;
    z-index: 1;
  }

  .node-layer-tag {
    font-family: var(--font-mono);
    font-size: 9px;
    letter-spacing: 0.04em;
    color: var(--text-muted);
  }

  .node-overlap-tag {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 1px 5px;
    border-radius: 999px;
    background: var(--warning-soft);
    color: var(--warning);
    font-size: 9.5px;
    font-weight: 600;
  }

  .node-cadence-tag {
    font-family: var(--font-mono);
    font-size: 9.5px;
    color: var(--text-muted);
  }

  .node-spark {
    display: inline-flex;
    align-items: flex-end;
    gap: 1.5px;
    height: 10px;
  }

  .spark-bar {
    width: 2px;
    border-radius: 1px;
    background: var(--accent-text);
  }

  .domain-node.is-editing .spark-bar {
    background: var(--roger-amber);
  }

  .node-label {
    position: relative;
    z-index: 1;
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .node-foot-row {
    position: relative;
    z-index: 1;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: 10px;
    color: var(--text-muted);
  }

  .node-metrics {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-family: var(--font-mono);
  }

  .metric-edit {
    color: var(--roger-amber);
    font-weight: 600;
  }

  .metric-read {
    color: var(--accent-text);
  }

  .node-metrics.active-only {
    color: var(--success);
  }

  .emerging-inline-pill {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 0 5px;
    height: 15px;
    border-radius: 999px;
    border: 1px dashed var(--success-border);
    background: var(--success-soft);
    color: var(--success);
    font-family: var(--font-mono);
    font-size: 9px;
    font-weight: 600;
    white-space: nowrap;
  }

  /* ── Calm Stationed Crew Robots (Grounded) ── */
  .stationed-crew-cluster {
    position: absolute;
    top: -10px;
    right: -6px;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    z-index: 4;
  }

  .stationed-bot {
    position: relative;
    width: 24px;
    height: 24px;
    padding: 3px;
    border-radius: 7px;
    border: 1px solid color-mix(in srgb, var(--bot-accent) 60%, transparent);
    background: var(--bg-chat);
    box-shadow: 0 3px 10px rgba(0, 0, 0, 0.35);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition:
      border-color var(--dur-fast) var(--ease-out),
      box-shadow var(--dur-fast) var(--ease-out);
  }

  .stationed-bot:hover,
  .stationed-bot.hovered {
    border-color: var(--bot-accent);
    box-shadow: 0 0 0 1px color-mix(in srgb, var(--bot-accent) 45%, transparent), 0 4px 12px rgba(0, 0, 0, 0.4);
    z-index: 6;
  }

  .stationed-bot svg {
    width: 100%;
    height: 100%;
    display: block;
  }

  .stationed-bot-tip {
    position: absolute;
    bottom: calc(100% + 4px);
    left: 50%;
    transform: translateX(-50%);
    padding: 2px 6px;
    border-radius: 4px;
    border: 1px solid var(--border-medium);
    background: var(--bg-elevated);
    color: var(--text-strong);
    font-size: 9.5px;
    font-weight: 500;
    white-space: nowrap;
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .stationed-bot:hover .stationed-bot-tip,
  .stationed-bot.hovered .stationed-bot-tip {
    opacity: 1;
  }

  /* ── Floating Top Toolbar ── */
  .net-toolbar {
    position: absolute;
    top: 12px;
    left: 104px;
    right: 16px;
    z-index: 18;
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    pointer-events: none;
  }

  .net-toolbar.quiet .net-toolbar-left {
    visibility: hidden;
  }

  .net-toolbar.quiet .view-mode-segmented,
  .net-toolbar.quiet .tool-pill:not(:hover, .active),
  .net-toolbar.quiet :global(.style-btn:not(:hover, .open)) {
    border-color: transparent;
    background: transparent;
    color: var(--text-muted);
  }

  .net-toolbar-left,
  .net-toolbar-right {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    pointer-events: auto;
  }

  .net-status-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--glass-pill-bg);
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .net-status-pill.live {
    color: var(--text-primary);
    border-color: var(--border-medium);
  }

  .net-status-pill.forging {
    border-color: rgba(217, 155, 82, 0.42);
    color: var(--text-primary);
  }

  .net-status-pill.isolating {
    border-color: var(--accent-border);
    color: var(--text-primary);
  }

  .net-status-pill.isolating-edit {
    border-color: color-mix(in srgb, var(--roger-amber) 50%, transparent);
  }

  .net-status-pill.isolating-empty {
    border-color: var(--border-medium);
    color: var(--text-secondary);
  }

  .isolation-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent-text);
    flex: 0 0 auto;
  }

  .net-status-pill.isolating-edit .isolation-dot {
    background: var(--roger-amber);
  }

  .net-status-pill.isolating-empty .isolation-dot {
    background: var(--text-muted);
  }

  .isolation-sep {
    color: var(--text-muted);
    flex: 0 0 auto;
  }

  .isolation-thread-name {
    max-width: 180px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-secondary);
  }

  .roger-badge {
    display: inline-flex;
    width: 16px;
    height: 16px;
    flex: 0 0 auto;
  }

  .roger-micro-svg {
    width: 100%;
    height: 100%;
    display: block;
  }

  .live-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--success);
    flex: 0 0 auto;
    animation: net-pulse 1.8s var(--ease-in-out) infinite;
  }

  .chip-live-dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--success);
    flex: 0 0 auto;
  }

  @keyframes net-pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.35;
    }
  }

  .overlap-alert-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 28px;
    padding: 0 10px;
    border-radius: 999px;
    border: 1px solid var(--warning-border);
    background: color-mix(in srgb, var(--warning) 14%, var(--bg-surface));
    color: var(--warning);
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .overlap-alert-pill:hover {
    background: color-mix(in srgb, var(--warning) 20%, var(--bg-surface));
  }

  .repo-filter-group {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--glass-pill-bg);
  }

  .filter-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 22px;
    padding: 0 9px;
    border-radius: 999px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .filter-chip:hover {
    color: var(--text-primary);
  }

  .filter-chip.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .tool-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 28px;
    padding: 0 10px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--glass-pill-bg);
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .tool-pill:hover {
    background: var(--glass-pill-hover);
    border-color: var(--border-medium);
    color: var(--text-primary);
  }

  .tool-pill.active {
    border-color: var(--accent-border);
    background: color-mix(in srgb, var(--accent-color) 18%, var(--glass-pill-bg));
    color: var(--accent-text);
  }

  /* ── Floating Repo Metadata Caption (Single-Repo Canvas) ── */
  .floating-repo-caption {
    position: absolute;
    top: 48px;
    left: 18px;
    z-index: 16;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    max-width: calc(100% - 360px);
    padding: 5px 11px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--glass-pill-bg);
    pointer-events: auto;
  }

  :global(.repo-icon) {
    color: var(--text-muted);
    flex: 0 0 auto;
  }

  .caption-back-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 6px;
    border-radius: var(--radius-sm);
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .caption-back-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .caption-sep {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .monorepo-app-bar {
    position: absolute;
    top: 86px;
    left: 18px;
    z-index: 15;
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    max-width: calc(100% - 360px);
    padding: 3px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--glass-pill-bg);
    pointer-events: auto;
  }

  .app-filter-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 22px;
    padding: 0 9px;
    border-radius: 999px;
    border: 1px solid transparent;
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .app-filter-chip:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .app-filter-chip.active {
    border-color: var(--accent-border);
    background: color-mix(in srgb, var(--accent-color) 18%, var(--glass-pill-bg));
    color: var(--accent-text);
  }

  .app-filter-chip.is-secondary:not(.active) {
    color: var(--text-muted);
  }

  .app-chip-count {
    font-family: var(--font-mono);
    font-size: 9px;
    opacity: 0.72;
  }

  .index-pop-actions {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: 0 0 auto;
  }

  .caption-name {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-strong);
    white-space: nowrap;
  }

  .repo-count-chip {
    font-family: var(--font-mono);
    font-size: 10px;
    padding: 1px 6px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    color: var(--text-muted);
    white-space: nowrap;
    flex: 0 0 auto;
  }

  .caption-summary {
    font-size: var(--text-xs);
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }

  .repo-live-badge {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 7px;
    border-radius: 999px;
    border: 1px solid var(--success-border);
    background: var(--success-soft);
    color: var(--success);
    font-size: var(--text-2xs);
    font-weight: 500;
    white-space: nowrap;
    flex: 0 0 auto;
  }

  .repo-resting-badge {
    padding: 2px 7px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 500;
    white-space: nowrap;
    flex: 0 0 auto;
  }

  .repo-ops-meta {
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--text-secondary);
    white-space: nowrap;
    flex: 0 0 auto;
  }

  /* ── Subtle Synaptic Activity Legend ── */
  .synapse-legend {
    position: absolute;
    top: 50px;
    right: 16px;
    z-index: 16;
    display: inline-flex;
    align-items: center;
    gap: 10px;
    padding: 4px 10px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--glass-pill-bg);
    font-size: var(--text-2xs);
    color: var(--text-muted);
    pointer-events: none;
  }

  .legend-item {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .legend-line {
    width: 14px;
    height: 2px;
    border-radius: 2px;
  }

  .legend-line.is-read {
    background: var(--accent-text);
    box-shadow: 0 0 6px var(--accent-text);
  }

  .legend-line.is-edit {
    background: var(--roger-amber);
    box-shadow: 0 0 6px var(--roger-amber);
  }

  /* ── Floating Zoom & Fit Controls (Bottom-Left above Settings) ── */
  .zoom-controls {
    position: absolute;
    left: 16px;
    bottom: 52px;
    z-index: 20;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 3px 4px;
    border-radius: 999px;
    border: 1px solid var(--border-medium);
    background: var(--glass-pill-bg);
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.28);
    transition: bottom var(--dur-base) var(--ease-out);
  }

  .zoom-controls.lifted {
    bottom: 122px;
  }

  .zc-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    height: 24px;
    min-width: 24px;
    padding: 0 6px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .zc-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .zc-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .zc-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .zc-pct {
    min-width: 42px;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    color: var(--text-primary);
  }

  .zc-fit {
    padding: 0 8px;
  }

  .zc-sep {
    width: 1px;
    height: 12px;
    margin: 0 2px;
    background: var(--border-subtle);
  }

  /* ── Indexed Repos Popover ── */
  .index-popover-wrap {
    position: relative;
  }

  .index-popover {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    width: 320px;
    max-width: calc(100vw - 32px);
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-medium);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-pop);
    z-index: 40;
    overflow: hidden;
  }

  .index-pop-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .index-pop-head h3 {
    margin: 0;
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-strong);
  }

  .index-pop-head p {
    margin: 2px 0 0;
    font-size: var(--text-2xs);
    color: var(--text-muted);
  }

  .reindex-all-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 500;
    white-space: nowrap;
    flex-shrink: 0;
    cursor: pointer;
  }

  .reindex-all-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .index-pop-empty {
    margin: 0;
    padding: 14px 12px;
    font-size: var(--text-xs);
    color: var(--text-muted);
  }

  .index-pop-list {
    max-height: 260px;
    overflow-y: auto;
    padding: 4px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .index-pop-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 7px 8px;
    border-radius: var(--radius-sm);
  }

  .index-pop-row:hover {
    background: var(--bg-surface-hover);
  }

  .index-pop-main {
    min-width: 0;
    flex: 1;
  }

  .index-pop-name-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .index-pop-name {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .index-pop-hash {
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--text-muted);
  }

  .index-pop-badge {
    font-size: 9.5px;
    padding: 1px 5px;
    border-radius: 999px;
    border: 1px solid var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .index-pop-meta {
    margin: 2px 0 0;
    font-size: var(--text-2xs);
    color: var(--text-muted);
  }

  .reindex-row-btn {
    width: 24px;
    height: 24px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    cursor: pointer;
  }

  .reindex-row-btn:hover:not(:disabled) {
    background: var(--bg-surface-active);
    color: var(--text-primary);
  }

  :global(.spin-icon) {
    animation: net-spin 0.9s linear infinite;
  }

  @keyframes net-spin {
    to {
      transform: rotate(360deg);
    }
  }

  /* ── Empty / Loading States ── */
  .net-empty-state {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
    gap: 8px;
    padding: 24px;
  }

  .empty-roger-hub {
    width: 44px;
    height: 44px;
    padding: 5px;
    border-radius: 12px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
  }

  .net-empty-state h2 {
    margin: 4px 0 0;
    font-size: var(--text-md);
    font-weight: 600;
    color: var(--text-strong);
  }

  .empty-sub {
    margin: 0;
    max-width: 380px;
    font-size: var(--text-sm);
    color: var(--text-secondary);
  }

  .empty-action-btn {
    margin-top: 6px;
    height: 28px;
    padding: 0 12px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
  }

  .empty-action-btn:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
  }

  /* ── Floating Domain Inspector Drawer ── */
  .domain-inspector {
    position: absolute;
    top: 48px;
    right: 16px;
    width: 308px;
    max-width: calc(100% - 32px);
    max-height: calc(100% - 172px);
    z-index: 24;
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-medium);
    background: var(--bg-surface);
    box-shadow: var(--shadow-pop);
    overflow: hidden;
  }

  .insp-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
    padding: 12px 12px 10px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .insp-title-wrap {
    min-width: 0;
  }

  .insp-kicker {
    display: flex;
    align-items: center;
    gap: 5px;
    margin-bottom: 4px;
  }

  .insp-repo-pill,
  .insp-layer-pill {
    font-size: 10px;
    padding: 1px 6px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-secondary);
  }

  .insp-head h3 {
    margin: 0;
    font-size: var(--text-md);
    font-weight: 600;
    color: var(--text-strong);
  }

  .insp-close-btn {
    width: 24px;
    height: 24px;
    border-radius: var(--radius-sm);
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
  }

  .insp-close-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .insp-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .insp-overlap-banner {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 8px 10px;
    border-radius: var(--radius-md);
    border: 1px solid var(--warning-border);
    background: var(--warning-soft);
    color: var(--warning);
  }

  :global(.overlap-icon) {
    flex: 0 0 auto;
    margin-top: 2px;
  }

  .overlap-copy strong {
    display: block;
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .overlap-copy p {
    margin: 2px 0 0;
    font-size: var(--text-2xs);
    color: var(--text-primary);
  }

  .insp-section {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .insp-section h4 {
    margin: 0;
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .insp-summary {
    margin: 0;
    font-size: var(--text-xs);
    line-height: 1.45;
    color: var(--text-primary);
  }

  .insp-meta-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 6px;
  }

  .meta-cell {
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .meta-label {
    font-size: 9.5px;
    color: var(--text-muted);
  }

  .meta-val {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-strong);
  }

  .meta-val.capitalize {
    text-transform: capitalize;
  }

  .meta-val.accent-edit {
    color: var(--roger-amber);
  }

  .insp-globs {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .glob-chip {
    font-family: var(--font-mono);
    font-size: 10px;
    padding: 2px 6px;
    border-radius: 4px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-secondary);
  }

  .insp-thread-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .insp-thread-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    text-align: left;
    cursor: pointer;
    transition:
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .insp-thread-row:hover {
    border-color: var(--accent-border);
    background: var(--bg-surface-hover);
  }

  .insp-thread-bot {
    width: 18px;
    height: 18px;
    flex: 0 0 auto;
    display: inline-flex;
  }

  .insp-thread-bot svg {
    width: 16px;
    height: 16px;
    margin: auto;
  }

  .insp-thread-info {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
  }

  .insp-thread-title {
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .insp-thread-sub {
    font-size: 10px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  :global(.insp-jump-icon) {
    color: var(--text-muted);
    flex: 0 0 auto;
  }

  .insp-file-list {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .insp-file-row {
    display: flex;
    align-items: center;
    gap: 6px;
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: var(--text-secondary);
    min-width: 0;
  }

  .insp-file-row span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .insp-contract-dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--accent-text);
    flex: 0 0 auto;
  }

  .insp-emerging-list {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .insp-emerging-row {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    border: 1px dashed var(--success-border);
    background: color-mix(in srgb, var(--success) 7%, var(--bg-chat));
  }

  .insp-emerging-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .insp-emerging-badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--success);
  }

  .insp-emerging-status {
    font-family: var(--font-mono);
    font-size: 9.5px;
    color: var(--text-muted);
  }

  .insp-emerging-path {
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .insp-chip-wrap {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .sub-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 7px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
  }

  .sub-chip.is-highlighted {
    border-color: var(--accent-border);
    background: var(--accent-soft);
    color: var(--text-strong);
  }

  /* ── Segmented Board | Graph Toggle (Next to Smart Focus) ── */
  .view-mode-segmented {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    height: 28px;
    padding: 2px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--glass-pill-bg);
  }

  .view-mode-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 22px;
    padding: 0 9px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .view-mode-btn:hover {
    color: var(--text-primary);
  }

  .view-mode-btn.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .view-mode-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  /* ── Obsidian-Style Architecture Graph View ── */
  [data-layer='ui'] {
    --layer-ink: var(--accent-text);
  }

  [data-layer='api'] {
    --layer-ink: var(--skill-blue);
  }

  [data-layer='core'] {
    --layer-ink: var(--roger-amber);
  }

  [data-layer='data'] {
    --layer-ink: var(--merged);
  }

  [data-layer='infra'] {
    --layer-ink: var(--success);
  }

  [data-layer='tools'] {
    --layer-ink: var(--brand-claude-text);
  }

  [data-layer='docs'] {
    --layer-ink: var(--text-secondary);
  }

  .graph-orbit-ring {
    fill: none;
    stroke: color-mix(in srgb, var(--text-muted) 42%, transparent);
    stroke-width: 1;
    stroke-dasharray: 2 5;
    opacity: 0.32;
    transition:
      opacity var(--dur-base) var(--ease-out),
      stroke var(--dur-base) var(--ease-out);
  }

  .graph-orbit-ring.focused {
    stroke: color-mix(in srgb, var(--text-secondary) 65%, transparent);
    opacity: 0.62;
  }

  .graph-orbit-ring.dimmed {
    opacity: 0.06;
  }

  .domain-edge.graph-arc {
    stroke: color-mix(in srgb, var(--text-muted) 56%, transparent);
    stroke-width: 1.2;
    opacity: 0.44;
  }

  .domain-edge.graph-arc.warm {
    stroke: var(--accent-text);
    stroke-width: 1.45;
    opacity: 0.56;
  }

  .domain-edge.graph-arc.warm.is-edit {
    stroke: var(--roger-amber);
    opacity: 0.6;
  }

  .domain-edge.graph-arc.firing {
    stroke-width: 1.85;
    opacity: 0.88;
  }

  .domain-edge.graph-arc.firing.is-read,
  .domain-edge.graph-arc.bridge.firing {
    stroke: var(--accent-text);
  }

  .domain-edge.graph-arc.firing.is-edit {
    stroke: var(--roger-amber);
  }

  .domain-edge.graph-arc.is-overlap {
    stroke: var(--warning);
    stroke-width: 1.9;
    opacity: 0.92;
  }

  .domain-edge.graph-arc.highlighted {
    stroke: var(--accent-text);
    stroke-width: 2.05;
    opacity: 0.96;
  }

  .domain-edge.graph-arc.dimmed {
    opacity: 0.08;
  }

  .graph-sat-spoke {
    fill: none;
    stroke: color-mix(in srgb, var(--text-muted) 54%, transparent);
    stroke-width: 1.05;
    opacity: 0.54;
    transition:
      stroke var(--dur-base) var(--ease-out),
      opacity var(--dur-base) var(--ease-out);
  }

  .graph-sat-spoke.focused {
    stroke: color-mix(in srgb, var(--text-primary) 72%, transparent);
    opacity: 0.84;
  }

  .graph-sat-spoke.emerging {
    stroke: var(--success);
    stroke-dasharray: 2 3;
    opacity: 0.82;
  }

  .graph-sat-spoke.dimmed {
    opacity: 0.08;
  }

  .graph-edge-label {
    position: absolute;
    transform: translate(-50%, -50%);
    z-index: 9;
    padding: 1px 6px;
    border-radius: 999px;
    border: 1px solid var(--border-medium);
    background: var(--bg-elevated);
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: 9.5px;
    line-height: 1.35;
    white-space: nowrap;
    pointer-events: none;
  }

  .graph-hub-wrap {
    position: absolute;
    contain: layout style;
    z-index: 4;
  }

  .graph-hub-wrap.is-focused {
    z-index: 10;
  }

  .graph-hub-node {
    position: relative;
    width: 100%;
    height: 100%;
    padding: 0;
    border-radius: 50%;
    border: 1.5px solid color-mix(in srgb, var(--layer-ink, var(--border-medium)) 48%, var(--border-subtle));
    background: color-mix(in srgb, var(--layer-ink, var(--accent-color)) 11%, var(--bg-surface));
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 1px;
    cursor: pointer;
    transition:
      opacity var(--dur-base) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out),
      box-shadow var(--dur-base) var(--ease-out),
      transform var(--dur-fast) var(--ease-out);
  }

  .graph-hub-node:hover {
    border-color: var(--layer-ink, var(--border-strong));
    background: color-mix(in srgb, var(--layer-ink, var(--accent-color)) 19%, var(--bg-surface-hover));
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--layer-ink, var(--accent-color)) 16%, transparent);
    transform: scale(1.04);
  }

  .graph-hub-node:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 3px;
  }

  .graph-hub-node.tier-owned {
    border-color: color-mix(in srgb, var(--layer-ink, var(--border-strong)) 64%, var(--border-subtle));
  }

  .graph-hub-node.tier-active {
    border-color: var(--accent-text);
    background: color-mix(in srgb, var(--accent-color) 18%, var(--bg-surface));
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--accent-color) 18%, transparent);
  }

  .graph-hub-node.tier-active.is-editing {
    border-color: var(--roger-amber);
    background: color-mix(in srgb, var(--roger-amber) 18%, var(--bg-surface));
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--roger-amber) 18%, transparent);
  }

  .graph-hub-node.is-overlap {
    border-color: var(--warning);
    background: color-mix(in srgb, var(--warning) 18%, var(--bg-surface));
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--warning) 20%, transparent);
  }

  .graph-hub-node.is-selected {
    border-color: var(--focus-ring);
    box-shadow: 0 0 0 2px var(--focus-ring), 0 0 0 6px color-mix(in srgb, var(--focus-ring) 18%, transparent);
  }

  .graph-hub-node.is-hovered-thread {
    border-color: var(--accent-text);
  }

  .graph-hub-node.is-dimmed {
    opacity: 0.22;
  }

  .graph-hub-node.is-dimmed:hover {
    opacity: 0.9;
  }

  .hub-heat-halo {
    position: absolute;
    inset: -5px;
    border-radius: 50%;
    pointer-events: none;
    background: radial-gradient(
      circle,
      color-mix(in srgb, var(--accent-color) calc(var(--node-heat, 0) * 28%), transparent),
      transparent 72%
    );
  }

  .graph-hub-node.is-editing .hub-heat-halo {
    background: radial-gradient(
      circle,
      color-mix(in srgb, var(--roger-amber) calc(var(--node-heat, 0) * 30%), transparent),
      transparent 72%
    );
  }

  .hub-layer-code {
    position: relative;
    z-index: 1;
    font-family: var(--font-mono);
    font-size: 8.5px;
    font-weight: 600;
    letter-spacing: 0.05em;
    line-height: 1.1;
    color: var(--layer-ink, var(--text-muted));
  }

  .hub-stat {
    position: relative;
    z-index: 1;
    font-family: var(--font-mono);
    font-size: 9.5px;
    line-height: 1.1;
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
  }

  .hub-stat.is-live {
    color: var(--text-strong);
    font-weight: 600;
  }

  .hub-stat.is-overlap {
    color: var(--warning);
  }

  .graph-hub-caption {
    position: absolute;
    top: calc(100% + 7px);
    left: 50%;
    transform: translateX(-50%);
    display: inline-flex;
    align-items: center;
    gap: 4px;
    max-width: 158px;
    padding: 1px 7px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: color-mix(in srgb, var(--bg-chat) 82%, transparent);
    pointer-events: none;
    transition:
      opacity var(--dur-base) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .graph-hub-caption.is-focused {
    border-color: var(--border-medium);
    background: var(--bg-elevated);
  }

  .graph-hub-caption.is-dimmed {
    opacity: 0.24;
  }

  .graph-hub-name {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .graph-hub-new-tag {
    font-family: var(--font-mono);
    font-size: 9px;
    font-weight: 600;
    color: var(--success);
    flex: 0 0 auto;
  }

  .stationed-crew-cluster.graph-crew {
    top: -8px;
    right: -8px;
  }

  /* ── Orbital Sub-Domain Satellites ── */
  .graph-satellite-wrap {
    position: absolute;
    transform: translate(-50%, -50%);
    contain: layout style;
    z-index: 5;
    transition: opacity var(--dur-base) var(--ease-out);
  }

  .graph-satellite-wrap.is-focused {
    z-index: 12;
  }

  .graph-satellite-wrap.is-dimmed {
    opacity: 0.2;
  }

  .graph-satellite-dot {
    width: 20px;
    height: 20px;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: transparent;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
  }

  .graph-satellite-dot:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .sat-core {
    width: var(--sat-diameter, 11px);
    height: var(--sat-diameter, 11px);
    border-radius: 50%;
    border: 1.25px solid color-mix(in srgb, var(--layer-ink, var(--border-strong)) 62%, var(--border-subtle));
    background: color-mix(in srgb, var(--layer-ink, var(--accent-color)) 26%, var(--bg-surface));
    transition:
      transform var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out),
      box-shadow var(--dur-fast) var(--ease-out);
  }

  .graph-satellite-dot.is-active-parent .sat-core {
    border-color: var(--accent-text);
    background: color-mix(in srgb, var(--accent-color) 32%, var(--bg-surface));
  }

  .graph-satellite-dot.is-editing-parent .sat-core {
    border-color: var(--roger-amber);
    background: color-mix(in srgb, var(--roger-amber) 32%, var(--bg-surface));
  }

  .graph-satellite-dot.emerging .sat-core {
    border: 1.25px dashed var(--success);
    background: var(--success-soft);
  }

  .graph-satellite-dot:hover .sat-core,
  .graph-satellite-dot.is-selected .sat-core {
    transform: scale(1.25);
    border-color: var(--layer-ink, var(--accent-text));
    background: color-mix(in srgb, var(--layer-ink, var(--accent-color)) 48%, var(--bg-surface));
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--layer-ink, var(--accent-color)) 20%, transparent);
  }

  .graph-sat-label {
    position: absolute;
    pointer-events: none;
    white-space: nowrap;
    max-width: 132px;
    overflow: hidden;
    text-overflow: ellipsis;
    padding: 1px 6px;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: color-mix(in srgb, var(--glass-pill-bg) 94%, transparent);
    color: var(--text-secondary);
    font-size: 10px;
    font-weight: 500;
    line-height: 1.35;
  }

  .graph-sat-label.is-strong {
    color: var(--text-strong);
    border-color: var(--border-medium);
    background: var(--bg-elevated);
  }

  .graph-sat-label.emerging {
    color: var(--success);
    border-color: var(--success-border);
  }

  .graph-sat-label.align-left {
    left: calc(100% + 2px);
    top: 50%;
    transform: translateY(-50%);
  }

  .graph-sat-label.align-right {
    right: calc(100% + 2px);
    top: 50%;
    transform: translateY(-50%);
  }

  .graph-sat-label.align-center {
    bottom: calc(100% + 2px);
    left: 50%;
    transform: translateX(-50%);
  }

  /* ── Compact Floating Architecture Layer Legend (Graph View) ── */
  .graph-layer-legend {
    position: absolute;
    top: 50px;
    right: 16px;
    z-index: 16;
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 2px;
    padding: 3px 4px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--glass-pill-bg);
  }

  .layer-legend-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 20px;
    padding: 0 7px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .layer-legend-chip:hover,
  .layer-legend-chip.active {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .layer-legend-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--layer-ink, var(--accent-text));
    flex: 0 0 auto;
  }

  .sub-chip-count {
    font-family: var(--font-mono);
    color: var(--text-muted);
  }

  .conn-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 8px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
  }

  .conn-chip:hover {
    border-color: var(--accent-border);
    color: var(--text-strong);
  }

  .conn-chip.is-cochanged {
    border-color: color-mix(in srgb, var(--roger-amber) 48%, var(--border-subtle));
    color: var(--text-primary);
  }

  .conn-impact-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--roger-amber);
    flex: 0 0 auto;
  }

  /* ── Orbit (Legacy Generic Robot) Tab Stage ── */
  .orbit-tab-stage {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 56px 16px 88px;
    overflow: hidden;
  }

  .repo-network-root.is-orbit-mode .net-dot-grid {
    opacity: 0.42;
  }

  /* ── Change Impact Visuals (Graph, Board, Summary Strip, Legend & Drawer) ── */
  .impact-add {
    color: var(--success);
    font-weight: 600;
  }

  .impact-del {
    color: var(--danger);
    font-weight: 600;
  }

  .impact-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--roger-amber);
    flex: 0 0 auto;
  }

  .net-status-pill.impact {
    border-color: color-mix(in srgb, var(--roger-amber) 45%, var(--border-subtle));
    color: var(--text-strong);
  }

  .impact-picker-wrap {
    position: relative;
  }

  .tool-pill.impact-trigger.active {
    border-color: color-mix(in srgb, var(--roger-amber) 48%, transparent);
    background: color-mix(in srgb, var(--roger-amber) 14%, var(--glass-pill-bg));
    color: var(--roger-amber);
  }

  .impact-popover {
    position: absolute;
    top: calc(100% + 6px);
    left: 0;
    width: 310px;
    max-width: calc(100vw - 32px);
    border-radius: var(--radius-lg);
    border: 1px solid var(--border-medium);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-pop);
    z-index: 40;
    overflow: hidden;
  }

  .impact-pop-row {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 9px;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    text-align: left;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .impact-pop-row:hover {
    background: var(--bg-surface-hover);
  }

  .impact-pop-row.active {
    background: color-mix(in srgb, var(--roger-amber) 12%, var(--bg-surface));
    border-color: color-mix(in srgb, var(--roger-amber) 42%, transparent);
  }

  .impact-pop-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-muted);
    flex: 0 0 auto;
  }

  .impact-pop-dot.review {
    background: var(--roger-amber);
  }

  .impact-pop-dot.running {
    background: var(--success);
  }

  .impact-pop-copy {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .impact-pop-title {
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .impact-pop-sub {
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .impact-summary-strip {
    position: absolute;
    top: 48px;
    left: 16px;
    right: 16px;
    z-index: 17;
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
    padding: 7px 11px;
    border-radius: var(--radius-md);
    border: 1px solid color-mix(in srgb, var(--roger-amber) 36%, var(--border-subtle));
    background: var(--bg-elevated);
    pointer-events: auto;
  }

  .impact-summary-strip.is-embedded {
    top: 12px;
  }

  .impact-strip-left,
  .impact-strip-right {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    min-width: 0;
  }

  .impact-mode-badge {
    padding: 2px 7px;
    border-radius: 6px;
    border: 1px solid color-mix(in srgb, var(--roger-amber) 42%, transparent);
    background: color-mix(in srgb, var(--roger-amber) 14%, transparent);
    color: var(--roger-amber);
    font-size: 10.5px;
    font-weight: 600;
    white-space: nowrap;
  }

  .impact-branch-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 500;
    color: var(--text-strong);
    max-width: 280px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .impact-strip-metrics {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .impact-unmapped-chip {
    height: 20px;
    padding: 0 7px;
    border-radius: 999px;
    border: 1px solid var(--border-medium);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: 10px;
    cursor: pointer;
  }

  .impact-unmapped-chip:hover {
    border-color: var(--accent-border);
    color: var(--text-strong);
  }

  .impact-mini-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .impact-mini-btn:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .impact-legend {
    position: absolute;
    left: 16px;
    bottom: 92px;
    z-index: 16;
    display: inline-flex;
    align-items: center;
    gap: 11px;
    padding: 5px 10px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--glass-pill-bg);
    font-size: var(--text-2xs);
    color: var(--text-muted);
    pointer-events: none;
  }

  .zoom-controls.pill-raised {
    bottom: 88px;
  }

  .zoom-controls.lifted.pill-raised {
    bottom: 158px;
  }

  .impact-legend.pill-raised {
    bottom: 128px;
  }

  .impact-legend.lifted.pill-raised {
    bottom: 198px;
  }

  /* Beside an open side pane these also have to clear the centred launcher. */
  .zoom-controls.dock-shifted {
    left: calc(16px + var(--left-dock-inset));
    bottom: 122px;
  }

  .impact-legend.dock-shifted {
    left: calc(16px + var(--left-dock-inset));
    bottom: 162px;
  }

  .impact-legend.is-embedded {
    bottom: 52px;
  }

  .zoom-controls.is-embedded {
    bottom: 14px;
  }

  .domain-inspector.is-embedded {
    top: 58px;
    max-height: calc(100% - 76px);
  }

  .impact-leg-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: 0 0 auto;
  }

  .impact-leg-dot.add {
    background: var(--success);
  }

  .impact-leg-dot.mod {
    background: var(--roger-amber);
  }

  .impact-leg-dot.del {
    background: var(--danger);
  }

  .impact-leg-dot.dim {
    background: var(--text-muted);
    opacity: 0.35;
  }

  /* Graph node & edge Change Impact states */
  .repo-zone.is-impact-dimmed {
    opacity: 0.32;
  }

  .graph-orbit-ring.impact-added {
    stroke: color-mix(in srgb, var(--success) 48%, transparent);
    opacity: 0.65;
  }

  .graph-orbit-ring.impact-modified {
    stroke: color-mix(in srgb, var(--roger-amber) 48%, transparent);
    opacity: 0.65;
  }

  .graph-orbit-ring.impact-deleted {
    stroke: color-mix(in srgb, var(--danger) 48%, transparent);
    opacity: 0.65;
  }

  .edge-glow.is-impact {
    stroke: var(--roger-amber);
    stroke-width: 7;
  }

  .domain-edge.graph-arc.is-impact-cochanged {
    stroke: var(--roger-amber);
    stroke-width: 2;
    opacity: 0.92;
  }

  .domain-edge.graph-arc.is-impact-onehop {
    stroke: var(--accent-text);
    stroke-width: 1.3;
    stroke-dasharray: 3 4;
    opacity: 0.42;
  }

  .edge-pulse.is-impact {
    stroke: color-mix(in srgb, var(--roger-amber) 82%, white);
    stroke-width: 2.2;
    animation-duration: 2.2s;
  }

  .graph-edge-label.is-impact {
    border-color: color-mix(in srgb, var(--roger-amber) 48%, transparent);
    color: var(--roger-amber);
  }

  .graph-hub-node.is-impact-added {
    border-color: var(--success);
    border-width: 2px;
    background: color-mix(in srgb, var(--success) 16%, var(--bg-surface));
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--success) 18%, transparent);
  }

  .graph-hub-node.is-impact-modified {
    border-color: var(--roger-amber);
    border-width: 2px;
    background: color-mix(in srgb, var(--roger-amber) 16%, var(--bg-surface));
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--roger-amber) 18%, transparent);
  }

  .graph-hub-node.is-impact-deleted {
    border-color: var(--danger);
    border-width: 2px;
    background: color-mix(in srgb, var(--danger) 16%, var(--bg-surface));
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--danger) 18%, transparent);
  }

  .hub-impact-halo {
    position: absolute;
    inset: -6px;
    border-radius: 50%;
    pointer-events: none;
    background: radial-gradient(
      circle,
      color-mix(in srgb, var(--roger-amber) 24%, transparent),
      transparent 72%
    );
  }

  .graph-hub-node.is-impact-added .hub-impact-halo {
    background: radial-gradient(
      circle,
      color-mix(in srgb, var(--success) 26%, transparent),
      transparent 72%
    );
  }

  .graph-hub-node.is-impact-deleted .hub-impact-halo {
    background: radial-gradient(
      circle,
      color-mix(in srgb, var(--danger) 26%, transparent),
      transparent 72%
    );
  }

  .hub-stat.is-impact {
    color: var(--text-strong);
    font-weight: 700;
  }

  .graph-hub-impact-pill {
    position: absolute;
    top: calc(100% + 29px);
    left: 50%;
    transform: translateX(-50%);
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 1px 7px;
    border-radius: 999px;
    border: 1px solid color-mix(in srgb, var(--roger-amber) 42%, var(--border-subtle));
    background: var(--bg-elevated);
    font-family: var(--font-mono);
    font-size: 9.5px;
    line-height: 1.35;
    white-space: nowrap;
    pointer-events: none;
  }

  .graph-hub-impact-pill.added {
    border-color: color-mix(in srgb, var(--success) 48%, var(--border-subtle));
  }

  .graph-hub-impact-pill.deleted {
    border-color: color-mix(in srgb, var(--danger) 48%, var(--border-subtle));
  }

  .graph-sat-spoke.impact-added {
    stroke: var(--success);
    opacity: 0.85;
  }

  .graph-sat-spoke.impact-modified {
    stroke: var(--roger-amber);
    opacity: 0.85;
  }

  .graph-sat-spoke.impact-deleted {
    stroke: var(--danger);
    opacity: 0.85;
  }

  .graph-sat-spoke.is-impact-quiet {
    opacity: 0.16;
  }

  .graph-satellite-wrap.is-impact-quiet {
    opacity: 0.28;
  }

  .graph-satellite-dot.is-impact-hit.impact-added .sat-core {
    border-color: var(--success);
    background: color-mix(in srgb, var(--success) 45%, var(--bg-surface));
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--success) 20%, transparent);
  }

  .graph-satellite-dot.is-impact-hit.impact-modified .sat-core {
    border-color: var(--roger-amber);
    background: color-mix(in srgb, var(--roger-amber) 45%, var(--bg-surface));
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--roger-amber) 20%, transparent);
  }

  .graph-satellite-dot.is-impact-hit.impact-deleted .sat-core {
    border-color: var(--danger);
    background: color-mix(in srgb, var(--danger) 45%, var(--bg-surface));
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--danger) 20%, transparent);
  }

  .graph-sat-label {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 196px;
  }

  .sat-label-text {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sat-label-delta {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-family: var(--font-mono);
    font-size: 9px;
    flex: 0 0 auto;
  }

  .graph-sat-label.is-impact-added {
    border-color: color-mix(in srgb, var(--success) 48%, var(--border-subtle));
  }

  .graph-sat-label.is-impact-modified {
    border-color: color-mix(in srgb, var(--roger-amber) 48%, var(--border-subtle));
  }

  .graph-sat-label.is-impact-deleted {
    border-color: color-mix(in srgb, var(--danger) 48%, var(--border-subtle));
  }

  /* Board node Change Impact states */
  .domain-node.is-impact-added {
    border-color: color-mix(in srgb, var(--success) 55%, transparent);
    background: color-mix(in srgb, var(--success) 10%, var(--bg-chat));
  }

  .domain-node.is-impact-modified {
    border-color: color-mix(in srgb, var(--roger-amber) 55%, transparent);
    background: color-mix(in srgb, var(--roger-amber) 10%, var(--bg-chat));
  }

  .domain-node.is-impact-deleted {
    border-color: color-mix(in srgb, var(--danger) 55%, transparent);
    background: color-mix(in srgb, var(--danger) 10%, var(--bg-chat));
  }

  .node-impact-tag {
    font-family: var(--font-mono);
    font-size: 9px;
    font-weight: 600;
    color: var(--roger-amber);
  }

  .node-impact-tag.added {
    color: var(--success);
  }

  .node-impact-tag.deleted {
    color: var(--danger);
  }

  /* Drawer Change Impact styles */
  .insp-impact-pill {
    font-size: 9.5px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 999px;
    border: 1px solid color-mix(in srgb, var(--roger-amber) 45%, transparent);
    background: color-mix(in srgb, var(--roger-amber) 15%, transparent);
    color: var(--roger-amber);
  }

  .insp-impact-pill.added {
    border-color: color-mix(in srgb, var(--success) 45%, transparent);
    background: color-mix(in srgb, var(--success) 15%, transparent);
    color: var(--success);
  }

  .insp-impact-pill.deleted {
    border-color: color-mix(in srgb, var(--danger) 45%, transparent);
    background: color-mix(in srgb, var(--danger) 15%, transparent);
    color: var(--danger);
  }

  .insp-sub-filter-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 5px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--accent-border);
    background: color-mix(in srgb, var(--accent-soft) 55%, var(--bg-chat));
    font-size: var(--text-2xs);
  }

  .insp-sub-filter-chip {
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .insp-sub-filter-chip strong {
    color: var(--text-strong);
  }

  .insp-sub-clear-btn {
    border: none;
    background: transparent;
    color: var(--accent-text);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    flex: 0 0 auto;
  }

  .insp-impact-file-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .insp-impact-file-row {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-primary);
    text-align: left;
    cursor: pointer;
    transition:
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .insp-impact-file-row:hover {
    border-color: var(--accent-border);
    background: var(--bg-surface-hover);
  }

  .impact-file-status {
    width: 16px;
    height: 16px;
    border-radius: 4px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-weight: 700;
    flex: 0 0 auto;
    background: color-mix(in srgb, var(--roger-amber) 18%, transparent);
    color: var(--roger-amber);
  }

  .impact-file-status[data-status='A'] {
    background: color-mix(in srgb, var(--success) 18%, transparent);
    color: var(--success);
  }

  .impact-file-status[data-status='D'] {
    background: color-mix(in srgb, var(--danger) 18%, transparent);
    color: var(--danger);
  }

  .impact-file-copy {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
  }

  .impact-file-name {
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-weight: 500;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .impact-file-dir {
    font-family: var(--font-mono);
    font-size: 9.5px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .impact-file-delta {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-family: var(--font-mono);
    font-size: 10px;
    flex: 0 0 auto;
  }

  .insp-filter-diff-btn {
    width: 100%;
    height: 30px;
    margin-top: 4px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .insp-filter-diff-btn:hover {
    background: color-mix(in srgb, var(--accent-color) 24%, transparent);
    color: var(--text-strong);
  }

  .sub-chip-btn {
    cursor: pointer;
  }

  .sub-chip-btn.is-emerging {
    border-style: dashed;
    border-color: var(--success-border);
    color: var(--success);
  }

  .insp-untouched-note {
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  @media (max-width: 960px) {
    .synapse-legend,
    .graph-layer-legend {
      display: none;
    }
    .floating-repo-caption {
      max-width: calc(100% - 36px);
    }
    .caption-summary {
      display: none;
    }
  }

  @media (max-width: 720px) {
    .net-toolbar {
      top: 46px;
      left: 16px;
    }
    .floating-repo-caption {
      top: 84px;
      left: 16px;
    }
    .domain-inspector {
      top: auto;
      left: 16px;
      right: 16px;
      bottom: 84px;
      width: auto;
      max-height: 46%;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .edge-pulse {
      animation: none;
      stroke-dasharray: none;
      opacity: 0.45;
    }
    .live-dot,
    :global(.spin-icon) {
      animation: none;
    }
    .net-canvas-world.smooth {
      transition: none;
    }
    .repo-zone,
    .repo-zone-label,
    .layer-col-label,
    .domain-node-wrap {
      transition: none;
    }
  }
</style>
