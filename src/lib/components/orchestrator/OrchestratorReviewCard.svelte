<script lang="ts">
  import { stripStatusRefs } from '../../markdown';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import { tick, untrack } from 'svelte';
  import {
    Activity,
    AlertTriangle,
    Archive,
    ArrowRight,
    Check,
    Copy,
    Flag,
    GitBranch,
    GitCommitHorizontal,
    GitMerge,
    Layers,
    MessageSquare,
    RefreshCw,
    Server,
    Sparkles,
    Upload,
    X
  } from 'lucide-svelte';
  import { api, extractMergeBlocker } from '../../api';
  import {
    describeMergeBlocker,
    formatMergeBlockedToast,
    formatMergeSuccessToast
  } from '../../mergeRecovery';
  import { formatCompactTaskModelLabel, formatTaskModelLabel } from '../../models';
  import { curateCardArtifacts } from '../../orchestratorArtifacts';
  import {
    assignedIssueKey,
    assignmentKey,
    findAssignmentHolder,
    internalTicketId,
    isAutoFixTask
  } from '../../orchestratorAssignments';
  import { isReadOnlyAuditTask } from '../../orchestratorPlanCard';
  import { describeTaskLoopBadge } from '../../orchestratorThreadsHud';
  import { withStandingInNote } from '../../providerLimits';
  import { computeRepoChangeImpact, type DomainChangeImpact } from '../../repoChangeImpact';
  import { resolveTaskRepoId } from '../../repoDomainNetwork';
  import { store } from '../../stores/app.svelte';
  import { HoldRequest } from '../../stores/holdRequest.svelte';
  import { isThreadUnblocked } from '../../threadBlocking';
  import { formatThreadStatusLabel } from '../../threadContext';
  import {
    orchestratorStore,
    type OrchestratorInspectorTarget
  } from '../../stores/orchestrator.svelte';
  import {
    buildReadOnlyFollowupSpawnPayloads,
    classifyReviewCardDiffState,
    computeDiffSizeStats,
    formatReviewOutcome,
    hasPendingMergePushError,
    hasUntrackedCodeChanges,
    isNoDiffReviewCard,
    isReadOnlyReviewCard,
    resolveNoDiffFollowupButton,
    resolveReadOnlyPrimaryAction,
    reviewGuideRecommendationTooltip,
    shouldRecommendReviewGuide,
    shouldShowReviewDiffPills,
    suggestedActionKindLabel,
    type DiffSizeStats,
    type OutcomeTextRun,
    type ReviewCardDiffProbeStatus
  } from '../../orchestratorReviewMeta';
  import type {
    AfterResolve,
    GitDiffResponse,
    MergeBlockerInfo,
    MergeStrategy,
    OrchArtifact,
    OrchTask,
    Project,
    RepoDomainNode,
    ResolvedRunTarget
  } from '../../types';
  import {
    buildTaskRunCacheKey,
    isTaskRunEligible,
    needsRunConfirmation,
    shouldShowRunStripBelowBar
  } from '../../taskRunHelpers';
  import { Badge, Banner, Button, ConfirmBar, Spinner } from '../ui';
  import { writeClipboard } from '../message/clipboard';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import AutonomyToggle from './AutonomyToggle.svelte';
  import HoldBar from './HoldBar.svelte';
  import InlineArtifactStage from './InlineArtifactStage.svelte';
  import LinearRelationsStrip from './LinearRelationsStrip.svelte';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';
  import TaskRunStrip from './TaskRunStrip.svelte';
  import UnblockedStrip from './UnblockedStrip.svelte';
  import { provideFileThread } from './fileThread';

  interface Props {
    task: OrchTask;
    artifacts: OrchArtifact[];
    deckIndex?: number;
    deckTotal?: number;
    modKey?: string;
    onExpandArtifact?: (target: OrchestratorInspectorTarget) => void;
    onOpenAllArtifacts?: (taskId: string) => void;
    onOpenLogs?: (taskId: string) => void;
    onFlagWrongModel?: (task: OrchTask) => void;
    onWideChange?: (wide: boolean) => void;
  }

  let {
    task,
    artifacts = [],
    deckIndex = 0,
    deckTotal = 1,
    modKey = '⌘',
    onExpandArtifact,
    onOpenAllArtifacts,
    onOpenLogs,
    onFlagWrongModel,
    onWideChange
  }: Props = $props();

  provideFileThread(() => task.id);

  let steerDraft = $state('');
  let selectedActionIds = $state<string[]>([]);
  let startedActionIds = $state<string[]>([]);
  let startErrors = $state<Record<string, string>>({});
  let hasFollowupExtras = $state(false);
  let followupUploading = $state(false);
  let busy = $state(false);
  let busyAction = $state<
    | 'merge'
    | 'stash_and_merge'
    | 'commit_wip_and_merge'
    | 'resolve_merge'
    | 'resolve_review'
    | 'rebase_in_thread'
    | 'check_again'
    | 'dismiss_blocker'
    | 'retry_push'
    | 'dismiss_push'
    | 'accept'
    | 'done'
    | 'close_unmerged'
    | 'delete'
    | 'ship_now'
    | 'followup'
    | 'spawn'
    | null
  >(null);
  let isWide = $state(false);
  let showFullSummary = $state(false);
  let diffProbe = $state<{
    key: string;
    status: ReviewCardDiffProbeStatus;
    diff: GitDiffResponse | null;
  } | null>(null);
  let diffProbeSeq = 0;
  let showAllBlockerFiles = $state(false);
  let approveAfterCheck = $state(false);
  let confirmingClose = $state(false);
  let fixingManually = $state(false);
  let runConfirmTarget = $state<ResolvedRunTarget | null>(null);
  let runStarting = $state(false);
  let runStartError = $state<string | null>(null);
  let recoveryActionsEl = $state<HTMLElement | null>(null);
  let followupInputRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();
  const hold = new HoldRequest(
    () => task,
    () => steerDraft
  );
  // A merged card only waits for its push, which holding would not change.
  const holding = $derived(hold.active && !hasPendingMergePushError(task));

  const mergeBlocker = $derived<MergeBlockerInfo | null>(task.merge_blocker ?? null);

  // Compared after an await instead of the `task` prop, which the deck has moved to another card
  // by then, or which throws once the deck is empty.
  let lastTaskId: string | null = null;
  $effect(() => {
    const id = task.id;
    if (id === lastTaskId) return;
    lastTaskId = id;
    untrack(() => {
      hold.reset();
      steerDraft = '';
      selectedActionIds = [];
      startedActionIds = [];
      startErrors = {};
      hasFollowupExtras = false;
      followupUploading = false;
      busy = false;
      busyAction = null;
      isWide = false;
      showFullSummary = false;
      diffProbeSeq++;
      diffProbe = null;
      showAllBlockerFiles = false;
      approveAfterCheck = false;
      confirmingClose = false;
      fixingManually = false;
      runConfirmTarget = null;
      runStarting = false;
      runStartError = null;
    });
  });

  const titleId = $derived(`orch-rev-title-${task.id}`);
  const inputId = $derived(`orch-rev-steer-${task.id}`);
  const followupDraftKey = $derived(`orch-rev:${task.id}`);
  const project = $derived(
    task.project_id ? (store.projects.find((p) => p.id === task.project_id) ?? null) : null
  );
  const projectName = $derived(project?.name ?? null);
  const curated = $derived(curateCardArtifacts({ taskArtifacts: artifacts }));
  const isAuditCard = $derived(isReadOnlyAuditTask(task, artifacts));
  const isPushFailedCard = $derived(hasPendingMergePushError(task));
  const hasNoWorktree = $derived(
    isReadOnlyReviewCard(task, artifacts, project ? project.default_use_worktree : true)
  );
  const isUntrackedCard = $derived(
    hasUntrackedCodeChanges(task, project ? project.default_use_worktree : true)
  );
  const suggestedActions = $derived(task.suggested_actions ?? []);
  const hasRepo = $derived(Boolean(task.project_id || task.branch || task.worktree_path));
  const isWorktree = $derived(Boolean(task.worktree_path && task.branch));
  const shouldProbeDiff = $derived(
    hasRepo && !hasNoWorktree && !isPushFailedCard && !isUntrackedCard
  );
  const taskDiffKey = $derived(
    shouldProbeDiff ? `${task.id}|${task.updated_at}|${task.worktree_path ?? ''}` : null
  );

  function probeTaskDiff(taskId: string, cacheKey: string) {
    const probeSeq = ++diffProbeSeq;
    diffProbe = { key: cacheKey, status: 'loading', diff: null };
    void api
      .getOrchestratorTaskDiff(taskId)
      .then((diff) => {
        if (probeSeq !== diffProbeSeq) return;
        diffProbe = { key: cacheKey, status: 'loaded', diff };
      })
      .catch(() => {
        if (probeSeq !== diffProbeSeq) return;
        diffProbe = { key: cacheKey, status: 'error', diff: null };
      });
  }

  $effect(() => {
    const cacheKey = taskDiffKey;
    const taskId = shouldProbeDiff ? task.id : null;
    if (!taskId || !cacheKey) return;
    if (untrack(() => diffProbe?.key === cacheKey)) return;
    untrack(() => {
      probeTaskDiff(taskId, cacheKey);
    });
  });

  const currentDiffStatus = $derived<ReviewCardDiffProbeStatus>(
    taskDiffKey && diffProbe?.key === taskDiffKey ? diffProbe.status : 'idle'
  );
  const currentDiffResponse = $derived<GitDiffResponse | null>(
    taskDiffKey && diffProbe?.key === taskDiffKey ? diffProbe.diff : null
  );
  const diffState = $derived(
    classifyReviewCardDiffState({
      shouldProbe: shouldProbeDiff,
      status: currentDiffStatus,
      diff: currentDiffResponse
    })
  );
  // Searches and audits get a worktree like every thread, so an unchanged one is still read-only.
  const isReadOnlyCard = $derived(
    hasNoWorktree || (suggestedActions.length > 0 && isNoDiffReviewCard(diffState))
  );
  const isNoDiffCard = $derived(!isReadOnlyCard && isNoDiffReviewCard(diffState));
  const isCheckingDiff = $derived(!isReadOnlyCard && diffState === 'checking');
  const diffStats = $derived<DiffSizeStats | null>(computeDiffSizeStats(currentDiffResponse));
  const touchedDomains = $derived.by(() => {
    const diff = currentDiffResponse;
    if (!diff?.available || !diff.files?.length) return [];
    const indexes = orchestratorStore.repoIndexes;
    if (indexes.length === 0) return [];
    const repoId = resolveTaskRepoId(task, indexes);
    if (!repoId) return [];
    const index = indexes.find((idx) => idx.project_id === repoId);
    if (!index) return [];
    const impact = computeRepoChangeImpact({
      index,
      diff,
      taskId: task.id,
      title: task.title,
      branch: task.branch
    });
    const nodeById = new Map(index.domains.map((d) => [d.id, d]));
    return impact.touchedDomainIds
      .map((id) => {
        const node = nodeById.get(id);
        const domImpact = impact.byDomain[id];
        return node && domImpact ? { node, impact: domImpact } : null;
      })
      .filter((entry): entry is { node: RepoDomainNode; impact: DomainChangeImpact } => entry !== null)
      .sort(
        (a, b) =>
          b.impact.fileCount - a.impact.fileCount || a.node.label.localeCompare(b.node.label)
      );
  });
  const visibleTouchedDomains = $derived(touchedDomains.slice(0, 5));
  const hiddenTouchedDomainCount = $derived(
    Math.max(0, touchedDomains.length - visibleTouchedDomains.length)
  );
  function domainPillTitle(node: RepoDomainNode, domImpact: DomainChangeImpact): string {
    const parts = [
      `${node.label} (${domImpact.fileCount} ${domImpact.fileCount === 1 ? 'file' : 'files'})`
    ];
    if (node.summary) parts.push(node.summary);
    if (node.contracts?.length) parts.push(`Contracts: ${node.contracts.join(', ')}`);
    parts.push('Click to filter diff to this domain');
    return parts.join('\n');
  }
  const showRepoDiffPills = $derived(
    shouldShowReviewDiffPills({
      hasRepo: hasRepo && !isUntrackedCard,
      isReadOnlyCard,
      diffState
    })
  );
  const showCloseUnmergedButton = $derived(
    !isReadOnlyCard && !isNoDiffCard && !isCheckingDiff && !isPushFailedCard && isWorktree
  );
  const showShipNowButton = $derived(task.status === 'testing' && isWorktree);
  const targetBaseBranch = $derived(task.base_branch?.trim() || 'main');
  const hasInputContent = $derived(steerDraft.trim().length > 0 || hasFollowupExtras);
  const noDiffFollowup = $derived(
    resolveNoDiffFollowupButton({ hasInputContent, busyAction })
  );
  const issueKey = $derived(assignedIssueKey(task));
  const internalId = $derived(internalTicketId(task, store.projectPrefixById));
  const loopBadge = $derived(describeTaskLoopBadge(task));
  const pickerRows = $derived(
    suggestedActions.map((action) => ({
      action,
      holder: findAssignmentHolder(orchestratorStore.tasks, assignmentKey(task.id, action)),
      started: startedActionIds.includes(action.id)
    }))
  );
  const startableActions = $derived(
    pickerRows.filter((row) => !row.holder && !row.started).map((row) => row.action)
  );
  const selectedActions = $derived(
    startableActions.filter((action) => selectedActionIds.includes(action.id))
  );
  const hasFindings = $derived(Boolean(task.latest_summary?.trim()) || artifacts.length > 0);
  const readOnlyPrimary = $derived(
    resolveReadOnlyPrimaryAction({
      selectedActions,
      hasSuggestedActions: suggestedActions.length > 0,
      hasInputContent,
      hasFindings,
      busyAction,
      uploading: followupUploading,
      modKey
    })
  );
  const primaryLabel = $derived(
    isReadOnlyCard
      ? readOnlyPrimary.label
      : isNoDiffCard
        ? busyAction === 'accept'
          ? 'Accepting…'
          : 'Accept'
        : isWorktree
            ? busyAction === 'merge'
              ? 'Merging…'
              : targetBaseBranch.length <= 16
                ? `Merge to ${targetBaseBranch}`
                : 'Merge & Done'
            : 'Approve & Done'
  );
  const readOnlyPlaceholder = $derived(
    selectedActions.length > 1
      ? `Optional extra direction for all ${selectedActions.length} threads…`
      : selectedActions.length === 1
        ? 'Optional extra direction for this thread…'
        : suggestedActions.length > 0
          ? 'Describe something else to start, or ask a follow-up…'
          : 'Optional direction for the Plan thread, or ask a follow-up in this thread…'
  );
  const canAskFollowup = $derived(!busy && !followupUploading && hasInputContent);

  const hasStage = $derived(curated.visible.length > 0 || showRepoDiffPills);
  const cachedRunTargets = $derived(orchestratorStore.taskRunTargets[task.id] ?? null);
  const runTargets = $derived(cachedRunTargets?.targets ?? []);
  const activeRun = $derived(orchestratorStore.taskTestRuns[task.id] ?? null);
  const runEligible = $derived(
    isTaskRunEligible({
      hasRepo,
      isPushFailedCard,
      isUntrackedCard,
      isReadOnlyCard,
      runTargetCount: Math.max(runTargets.length, task.run_targets?.length ?? 0)
    })
  );
  const runTargetsCacheKey = $derived(
    runEligible ? buildTaskRunCacheKey(task, project?.updated_at) : null
  );
  const showInlineRunPill = $derived(
    hasStage &&
      runEligible &&
      runTargets.length > 0 &&
      !runConfirmTarget &&
      !runStarting &&
      !activeRun &&
      !runStartError
  );
  const showRunStripBelow = $derived(
    runEligible &&
      shouldShowRunStripBelowBar({
        confirming: Boolean(runConfirmTarget),
        starting: runStarting,
        hasActiveRun: Boolean(activeRun),
        hasStartError: Boolean(runStartError),
        hasOtherPills: hasStage,
        hasTargets: runTargets.length > 0
      })
  );

  $effect(() => {
    const cacheKey = runTargetsCacheKey;
    const taskId = runEligible ? task.id : null;
    if (!taskId || !cacheKey) return;
    untrack(() => {
      void orchestratorStore.loadTaskRunTargets(taskId, cacheKey);
    });
  });

  function applySavedProject(saved: Project) {
    const exists = store.projects.some((p) => p.id === saved.id);
    store.projects = exists
      ? store.projects.map((p) => (p.id === saved.id ? saved : p))
      : [...store.projects, saved].sort((a, b) => a.name.localeCompare(b.name));
  }

  async function executeStartRun(opts: {
    target: ResolvedRunTarget;
    command: string;
    remember: boolean;
  }) {
    if (runStarting) return;
    const targetTask = task;
    runStarting = true;
    runStartError = null;
    try {
      const res = await orchestratorStore.startTaskTestRun(targetTask.id, {
        target_id: opts.target.id,
        command: opts.command,
        label: opts.target.label,
        cwd_rel: opts.target.cwd_rel,
        url: opts.target.url,
        source: opts.target.source,
        remember_for_project: opts.remember
      });
      if (lastTaskId === targetTask.id) runConfirmTarget = null;
      if (res.saved_project) applySavedProject(res.saved_project);
    } catch (e: unknown) {
      if (lastTaskId === targetTask.id) {
        runStartError = e instanceof Error ? e.message : 'Failed to start run command';
      }
    } finally {
      if (lastTaskId === targetTask.id) runStarting = false;
    }
  }

  function handleTriggerRunTarget(target: ResolvedRunTarget) {
    runStartError = null;
    if (needsRunConfirmation(target)) {
      runConfirmTarget = target;
      return;
    }
    void executeStartRun({ target, command: target.command, remember: false });
  }

  async function handleRestartRun() {
    if (!activeRun || runStarting) return;
    const targetTask = task;
    runStarting = true;
    runStartError = null;
    try {
      const res = await orchestratorStore.startTaskTestRun(targetTask.id, {
        target_id: activeRun.target_id,
        command: activeRun.command,
        label: activeRun.label,
        cwd_rel: activeRun.cwd_rel,
        url: activeRun.detected_url,
        source: activeRun.source
      });
      if (res.saved_project) applySavedProject(res.saved_project);
    } catch (e: unknown) {
      if (lastTaskId === targetTask.id) {
        runStartError = e instanceof Error ? e.message : 'Failed to restart run command';
      }
    } finally {
      if (lastTaskId === targetTask.id) runStarting = false;
    }
  }

  async function handleStopRun() {
    if (!activeRun) return;
    try {
      await orchestratorStore.stopTaskTestRun(task.id, activeRun.id);
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to stop test run');
    }
  }

  function handleOpenRunLogs() {
    onExpandArtifact?.({ kind: 'run', taskId: task.id });
  }

  const soleArtifact = $derived(curated.visible.length === 1 ? curated.visible[0] : null);
  const outcome = $derived(formatReviewOutcome(task.latest_summary, task.goal));
  const recommendReviewGuide = $derived(shouldRecommendReviewGuide(diffStats));
  const reviewGuideHint = $derived(reviewGuideRecommendationTooltip(diffStats));
  const blockerView = $derived(
    mergeBlocker ? describeMergeBlocker(mergeBlocker, targetBaseBranch) : null
  );
  const visibleBlockerFiles = $derived.by(() => {
    if (!blockerView) return [];
    return showAllBlockerFiles ? blockerView.files : blockerView.files.slice(0, 5);
  });
  const extraBlockerFilesCount = $derived.by(() => {
    if (!blockerView) return 0;
    return Math.max(0, blockerView.totalFiles - visibleBlockerFiles.length);
  });

  const hasConflicts = $derived(Boolean(blockerView?.canResolveConflicts));

  $effect(() => {
    onWideChange?.(hasStage && isWide);
  });

  $effect(() => {
    if (!hasConflicts) fixingManually = false;
  });

  const mergeCheckKey = $derived(
    isWorktree && !isReadOnlyCard && !isNoDiffCard && !isCheckingDiff && !isPushFailedCard
      ? `${task.id}|${task.updated_at}|${orchestratorStore.completedMerges}`
      : null
  );

  // The merge does its own check, so a failed early look only means the choices show up later.
  $effect(() => {
    if (!mergeCheckKey) return;
    const id = untrack(() => task.id);
    orchestratorStore
      .checkTaskMerge(id)
      .catch((e: unknown) => console.warn(`Could not check ${id} for merge conflicts`, e));
  });

  function finishAction(taskId: string) {
    if (lastTaskId !== taskId) return;
    busy = false;
    busyAction = null;
  }

  async function dismissBlocker() {
    if (busy) return;
    const target = task;
    busy = true;
    busyAction = 'dismiss_blocker';
    try {
      await orchestratorStore.cancelQueuedMerge(target.id);
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to dismiss');
    } finally {
      finishAction(target.id);
    }
  }

  async function checkAgain() {
    if (busy) return;
    const target = task;
    const base = mergeBlocker?.base_branch?.trim() || targetBaseBranch;
    busy = true;
    busyAction = 'check_again';
    try {
      const checked = await orchestratorStore.checkTaskMerge(target.id, true);
      if (checked.merge_blocker) {
        store.showToast(describeMergeBlocker(checked.merge_blocker, base).title);
      } else {
        store.showToast(`No conflicts with ${base} now`, { variant: 'success' });
      }
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to check for conflicts');
    } finally {
      finishAction(target.id);
    }
    await tick();
    if (lastTaskId === target.id && document.activeElement === document.body) focusInput();
  }

  async function showManualFix(manual: boolean) {
    fixingManually = manual;
    await tick();
    recoveryActionsEl?.querySelector('button')?.focus();
  }

  async function copyWorktreePath() {
    const path = task.worktree_path;
    if (path && (await writeClipboard(path))) store.showToast('Copied worktree path');
  }

  async function runMerge(
    strategy: MergeStrategy = 'default',
    shipNow = false,
    afterResolve?: AfterResolve
  ) {
    if (busy) return;
    const target = task;
    busy = true;
    busyAction = afterResolve
      ? `resolve_${afterResolve}`
      : shipNow
        ? 'ship_now'
        : strategy === 'default'
          ? 'merge'
          : strategy;
    const blockerBase = mergeBlocker?.base_branch?.trim() || targetBaseBranch;
    try {
      const options =
        strategy === 'default'
          ? shipNow
            ? { ship_now: true }
            : undefined
          : strategy === 'rebase_in_thread'
            ? {
                strategy,
                after_resolve: afterResolve,
                conflict_files: (mergeBlocker?.files ?? []).map((f) => f.path)
              }
            : { strategy };
      const res = await orchestratorStore.mergeTask(target.id, options);
      const notice = formatMergeSuccessToast(stripStatusRefs(target.title), res, blockerBase);
      if (!res.queued && !res.merging && !res.rebased_in_thread) {
        store.showMergeSuccessToast(target.id, notice);
      } else {
        store.showToast(notice.message, {
          variant: notice.variant,
          autoFix: false,
          ...(notice.durationMs ? { durationMs: notice.durationMs } : {})
        });
      }
    } catch (e: unknown) {
      const structured = extractMergeBlocker(e);
      if (structured) orchestratorStore.setMergeBlocker(target.id, structured);
      const message = e instanceof Error ? e.message : 'Failed to merge worktree';
      store.showMergeBlockedToast(
        target.id,
        formatMergeBlockedToast(stripStatusRefs(target.title), message, structured, blockerBase)
      );
    } finally {
      finishAction(target.id);
    }
  }

  function hasTextSelection(): boolean {
    if (typeof window === 'undefined') return false;
    const sel = window.getSelection();
    return Boolean(sel && !sel.isCollapsed && sel.toString().trim().length > 0);
  }

  function toggleAction(actionId: string) {
    if (hasTextSelection()) return;
    selectedActionIds = selectedActionIds.includes(actionId)
      ? selectedActionIds.filter((id) => id !== actionId)
      : [...selectedActionIds, actionId];
  }

  async function launchReadOnlyPrimary() {
    if (busy || followupUploading) return;
    const payload = followupInputRef?.getPayload();
    if (payload?.uploading) return;
    const spawnBodies = buildReadOnlyFollowupSpawnPayloads({
      selectedActions,
      inputText: payload ? payload.text : steerDraft.trim(),
      rawDraftText: steerDraft,
      attachments: payload?.attachments ?? [],
      findingsTitle: hasFindings && suggestedActions.length === 0 ? task.title : null
    });
    if (spawnBodies.length === 0) {
      followupInputRef?.focus();
      store.showToast(
        suggestedActions.length > 0
          ? `Select items or describe a next step, or press ${modKey}2 if you’re done`
          : `Describe a next step above to start a Plan thread, or press ${modKey}2 if you’re done`
      );
      return;
    }
    const source = task;
    busy = true;
    busyAction = 'spawn';
    startErrors = {};
    const { started, failed } = await orchestratorStore.spawnFollowupTasks(source.id, spawnBodies);

    if (failed.length === 0) {
      store.showToast(
        started.length === 1
          ? `Started thread: “${stripStatusRefs(started[0].title)}”`
          : `Started ${started.length} threads`,
        { variant: 'success' }
      );
    } else {
      store.showErrorToast(
        spawnBodies.length === 1
          ? failed[0].error
          : `Started ${started.length} of ${spawnBodies.length} threads. ${failed.length} failed to start.`,
        { autoFix: false }
      );
    }

    // The deck reuses this component, so the user may have moved to another card meanwhile.
    if (task.id === source.id) {
      const failedIds = failed.flatMap(({ payload: p }) => (p.action_id ? [p.action_id] : []));
      startedActionIds = [
        ...startedActionIds,
        ...spawnBodies.flatMap((b) =>
          b.action_id && !failedIds.includes(b.action_id) ? [b.action_id] : []
        )
      ];
      startErrors = Object.fromEntries(
        failed.flatMap(({ payload: p, error }) => (p.action_id ? [[p.action_id, error]] : []))
      );
      if (failed.length === 0) {
        steerDraft = '';
        followupInputRef?.clearExtras();
      }
    }
    if (failed.length === 0) {
      await closeCard(source);
    }
    if (task.id === source.id) {
      busy = false;
      busyAction = null;
    }
  }

  // Closing is saved on the server so the item this thread holds is released.
  async function closeCard(target: OrchTask): Promise<boolean> {
    try {
      await orchestratorStore.acceptTask(target.id);
      return true;
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : `Failed to close “${stripStatusRefs(target.title)}”`);
      return false;
    }
  }

  async function closeCardWithToast(message: string, action: 'accept' | 'done') {
    const target = task;
    busy = true;
    busyAction = action;
    if (await closeCard(target)) {
      store.showToast(message, action === 'accept' ? { variant: 'success' } : undefined);
    }
    if (task.id === target.id) {
      busy = false;
      busyAction = null;
    }
  }

  async function runAcceptNoDiff() {
    if (busy) return;
    const target = task;
    busy = true;
    busyAction = 'accept';
    try {
      await orchestratorStore.acceptTask(target.id);
      store.showToast(`Accepted “${stripStatusRefs(target.title)}”`, { variant: 'success' });
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to accept thread');
      if (taskDiffKey) {
        probeTaskDiff(target.id, taskDiffKey);
      }
    } finally {
      finishAction(target.id);
    }
  }

  function handleNoDiffFollowupClick() {
    if (busy || followupUploading) return;
    if (hasInputContent) {
      void sendFollowup();
    } else {
      followupInputRef?.focus();
    }
  }

  async function dismissPushFailure() {
    if (busy) return;
    const target = task;
    busy = true;
    busyAction = 'dismiss_push';
    try {
      await orchestratorStore.acceptTask(target.id);
      store.showToast(
        `Dismissed “${stripStatusRefs(target.title)}” — local merge stays on ${targetBaseBranch}`
      );
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to dismiss push warning');
    } finally {
      finishAction(target.id);
    }
  }

  // The button stays live while the change check runs, so an early press waits instead of being lost.
  $effect(() => {
    if (!approveAfterCheck || isCheckingDiff) return;
    untrack(() => {
      approveAfterCheck = false;
      // A card that turns out read-only has a different primary action than the one pressed.
      if (!isReadOnlyCard) void approvePrimary();
    });
  });

  async function holdCard() {
    const target = task;
    if ((await hold.hold()) && lastTaskId === target.id) steerDraft = '';
  }

  export async function approvePrimary() {
    if (busy) return;
    if (holding) {
      await holdCard();
      return;
    }
    if (isCheckingDiff) {
      approveAfterCheck = true;
      return;
    }
    if (isPushFailedCard) {
      await runMerge('retry_push');
      return;
    }
    if (isReadOnlyCard) {
      await launchReadOnlyPrimary();
      return;
    }
    if (isNoDiffCard) {
      await runAcceptNoDiff();
      return;
    }
    if (hasConflicts) {
      await (fixingManually ? checkAgain() : runMerge('rebase_in_thread', false, 'merge'));
      return;
    }
    if (isWorktree) {
      await runMerge('default');
      return;
    }
    await closeCardWithToast(`Approved “${stripStatusRefs(task.title)}”`, 'accept');
  }

  async function acknowledgeMissingWorktree() {
    if (busy) return;
    await closeCardWithToast(`Dismissed “${stripStatusRefs(task.title)}” from review deck`, 'accept');
  }

  export async function closeSecondary() {
    if (busy || isPushFailedCard || isNoDiffCard || isCheckingDiff) return;
    if (isReadOnlyCard) {
      await closeCardWithToast(`Moved “${task.title}” to History`, 'done');
      return;
    }
    if (isWorktree) confirmingClose = true;
  }

  async function deleteThread() {
    if (busy) return;
    const target = task;
    busy = true;
    busyAction = 'delete';
    try {
      await orchestratorStore.deleteTask(target.id);
      store.showToast(`Deleted “${target.title}” and its branch`);
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to delete thread');
    } finally {
      if (lastTaskId === target.id) confirmingClose = false;
      finishAction(target.id);
    }
  }

  async function closeWithoutMerging() {
    if (busy) return;
    const target = task;
    busy = true;
    busyAction = 'close_unmerged';
    try {
      await orchestratorStore.acceptTask(target.id, { close_unmerged: true });
      store.showToast(`Closed “${stripStatusRefs(target.title)}” — branch and worktree kept`);
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : `Failed to close “${stripStatusRefs(target.title)}”`);
    } finally {
      if (task.id === target.id) {
        busy = false;
        busyAction = null;
        confirmingClose = false;
      }
    }
  }

  export function insertQuote(quotedText: string, sourceLabel?: string | null) {
    followupInputRef?.insertQuote(quotedText, sourceLabel ?? task.title);
  }

  export function focusInput() {
    followupInputRef?.focus();
  }

  function handleFollowupSubmit() {
    if (holding) {
      void holdCard();
      return;
    }
    sendNote();
  }

  function sendNote() {
    if (isReadOnlyCard) {
      if (!hasInputContent) return;
      void launchReadOnlyPrimary();
      return;
    }
    void sendFollowup();
  }

  async function sendFollowup() {
    if (busy) return;
    const payload = followupInputRef?.getPayload();
    if (payload?.uploading) return;
    const content = payload ? payload.text : steerDraft.trim();
    const attachments = payload?.attachments ?? [];
    if (!content && attachments.length === 0) return;
    const target = task;
    busy = true;
    busyAction = 'followup';
    try {
      await orchestratorStore.sendTaskFollowup(target.id, content, attachments);
      steerDraft = '';
      followupInputRef?.clearExtras();
      store.showToast(`Resumed “${stripStatusRefs(target.title)}” in background`, { variant: 'success' });
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to send follow-up', {
        autoFix: false
      });
    } finally {
      finishAction(target.id);
    }
  }
  async function handleToggleAutonomy(next: boolean) {
    try {
      await orchestratorStore.setTaskAutonomy(task.id, next ? 'full' : 'off');
    } catch (err: unknown) {
      store.showErrorToast(
        err instanceof Error ? err.message : 'Failed to update autonomous mode',
        { autoFix: false }
      );
    }
  }
</script>

{#snippet followupComposer()}
  <OrchestratorFollowupInput
    bind:this={followupInputRef}
    id={inputId}
    draftKey={followupDraftKey}
    bind:value={steerDraft}
    flat={true}
    ariaLabel={isReadOnlyCard
      ? `Direction for a new Plan thread or follow-up on ${stripStatusRefs(task.title)}`
      : `Follow up on ${stripStatusRefs(task.title)}`}
    placeholder={isPushFailedCard
      ? 'Tell the agent what to do about the failed push, paste an image, or quote text above…'
      : isReadOnlyCard
        ? readOnlyPlaceholder
        : isNoDiffCard
          ? 'Run another test, ask a follow-up, paste an image, or quote text above…'
          : 'Anything to add? Ask for tweaks, paste an image, or quote text above…'}
    disabled={busy || hold.busy}
    busy={busy || hold.busy}
    sendLabel={holding ? 'Hold card' : isReadOnlyCard ? readOnlyPrimary.label : 'Send follow-up'}
    onSubmit={handleFollowupSubmit}
    onExtrasChange={(info) => {
      hasFollowupExtras = info.hasExtras;
      followupUploading = info.uploading;
    }}
  />
{/snippet}

<article
  class="deck-card"
  class:wide={hasStage && isWide}
  aria-labelledby={titleId}
  data-autofix-task={task.id}
  data-autofix-artifact={soleArtifact?.id}
  data-autofix-artifact-kind={soleArtifact?.kind}
  data-autofix-artifact-path={soleArtifact?.path}
>
  <header class="card-head">
    <div class="card-head-left">
      {#if isPushFailedCard}
        <span class="kind-label audit">
          <span class="kind-dot amber" aria-hidden="true"></span>
          Push failed
        </span>
      {:else if isReadOnlyCard}
        <span class="kind-label audit">
          <span class="kind-dot amber" aria-hidden="true"></span>
          {isAuditCard ? 'Audit' : 'Research'}
        </span>
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item">Read-only</span>
      {:else}
        <span class="kind-label review">
          <span class="kind-dot accent" aria-hidden="true"></span>
          Review
        </span>
      {/if}
      {#if isAutoFixTask(task)}
        <Badge size="xs" tone="accent">Auto-fix</Badge>
      {/if}
      {#if loopBadge}
        <Badge size="xs" tone={loopBadge.tone} title={loopBadge.detail}>{loopBadge.label}</Badge>
      {/if}
      {#if issueKey}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item issue-key" title={`This thread is assigned ${issueKey}`}><IssueLinkedText text={issueKey} /></span>
      {:else if internalId}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item internal-ticket-key" title="Internal ticket">{internalId}</span>
      {/if}
      {#if task.branch && !isNoDiffCard && !isReadOnlyCard}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item mono">
          <GitBranch size={11} aria-hidden="true" />
          {task.branch}
        </span>
      {:else if projectName}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item">{projectName}</span>
      {/if}
      {#if task.node_name}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item" title={`Runs on ${task.node_name}`}>
          <Server size={11} aria-hidden="true" />
          {task.node_name}
        </span>
      {/if}
      {#if task.model}
        {@const modelLabel = formatTaskModelLabel(task.model, store.providerModels) || task.model}
        <span class="meta-sep" aria-hidden="true">·</span>
        {#if onFlagWrongModel}
          {@const flagged = orchestratorStore.flaggedTaskIds.has(task.id)}
          <button
            type="button"
            class="meta-model-flag"
            class:flagged
            title={withStandingInNote(
              flagged
                ? `${modelLabel} — Model flagged (click to submit another note)`
                : `${modelLabel} — Click to flag wrong model`,
              task,
              store.providerModels
            )}
            aria-label={`Flag wrong model (${modelLabel})`}
            onclick={() => onFlagWrongModel(task)}
          >
            <span>{modelLabel}</span>
            <Flag size={10} class="meta-flag-icon" aria-hidden="true" />
          </button>
        {:else}
          <span
            class="meta-item"
            title={withStandingInNote(formatCompactTaskModelLabel(task.model, store.providerModels)?.fullLabel ?? task.model, task, store.providerModels)}
          >
            {modelLabel}
          </span>
        {/if}
      {/if}
    </div>
    <div class="card-head-right">
      {#if task && task.status !== 'cancelled' && !task.merged_at && !task.acknowledged_at}
        <AutonomyToggle
          enabled={task.autonomy_mode === 'full'}
          busy={orchestratorStore.isTaskAutonomyBusy(task.id)}
          taskTitle={task.title}
          onToggle={handleToggleAutonomy}
        />
      {/if}
      <span class="deck-pos">{deckIndex + 1} / {deckTotal}</span>
    </div>
  </header>

  <LinearRelationsStrip issueKey={issueKey} />

  {#if isThreadUnblocked(task)}
    <UnblockedStrip {task} />
  {/if}

  <div class="card-body">
    {#snippet renderRuns(runs: OutcomeTextRun[])}
      {#each runs as run, rIdx (`${rIdx}-${run.code ? 'c' : run.bold ? 'b' : 't'}-${run.text}`)}
        {#if run.code}<code class="outcome-code">{run.text}</code>{:else if run.bold}<strong class="outcome-bold"><IssueLinkedText text={run.text} status /></strong>{:else}<IssueLinkedText text={run.text} status />{/if}
      {/each}
    {/snippet}

    <div class="card-copy">
      <h2 id={titleId} class="card-title selectable"><IssueLinkedText text={task.title} /></h2>
      {#if visibleTouchedDomains.length > 0}
        <div class="review-domain-strip" role="group" aria-label="Touched domains">
          {#each visibleTouchedDomains as { node, impact: domImpact } (node.id)}
            <button
              type="button"
              class="review-domain-pill"
              title={domainPillTitle(node, domImpact)}
              onclick={() =>
                onExpandArtifact?.({
                  kind: 'diff',
                  taskId: task.id,
                  pathFilter: domImpact.files.map((f) => f.path),
                  filterLabel: node.label
                })}
            >
              <span class="review-domain-dot" data-layer={node.layer} aria-hidden="true"></span>
              <span class="review-domain-label">{node.label}</span>
              <span class="review-domain-count" aria-hidden="true">{domImpact.fileCount}</span>
            </button>
          {/each}
          {#if hiddenTouchedDomainCount > 0}
            <button
              type="button"
              class="review-domain-pill review-domain-pill-more"
              title={`View all ${touchedDomains.length} touched domains in Change Impact`}
              onclick={() => onExpandArtifact?.({ kind: 'impact', taskId: task.id })}
            >
              +{hiddenTouchedDomainCount}
            </button>
          {/if}
        </div>
      {/if}
      {#if showFullSummary && outcome.raw}
        <p class="card-summary card-summary-raw selectable">{stripStatusRefs(outcome.raw)}</p>
      {:else}
        {#each outcome.blocks as block, bIdx (`block-${bIdx}-${block.kind}`)}
          {#if block.kind === 'heading'}
            <h3 class="outcome-heading selectable">{@render renderRuns(block.runs)}</h3>
          {:else if block.kind === 'paragraph'}
            <p class="card-summary selectable">{@render renderRuns(block.runs)}</p>
          {:else if block.kind === 'list'}
            <ul class="outcome-list selectable">
              {#each block.items as runs, idx (`bullet-${bIdx}-${idx}`)}
                <li class="outcome-item">{@render renderRuns(runs)}</li>
              {/each}
            </ul>
          {:else if block.kind === 'table'}
            <MessageMarkdown content={block.markdown} messageId={`review-table:${task.id}:${bIdx}`} />
          {:else if block.kind === 'callout'}
            <div class="outcome-md-block">
              <MessageMarkdown content={block.markdown} messageId={`review-callout:${task.id}:${bIdx}`} />
            </div>
          {:else if block.kind === 'code'}
            <div class="outcome-md-block">
              <MessageMarkdown content={block.markdown} messageId={`review-code:${task.id}:${bIdx}`} />
            </div>
          {/if}
        {/each}
      {/if}
      {#if outcome.truncated}
        <button
          type="button"
          class="summary-toggle"
          aria-expanded={showFullSummary}
          onclick={() => (showFullSummary = !showFullSummary)}
        >
          {showFullSummary ? 'Show formatted note' : 'Show raw note'}
        </button>
      {/if}
    </div>

    {#if hasStage}
      <InlineArtifactStage
        {task}
        resetKey={task.id}
        artifacts={curated.visible}
        hiddenArtifactCount={curated.hiddenCount}
        includeDiffAndGuide={showRepoDiffPills}
        externalDiff={currentDiffResponse}
        skipDiffProbe={true}
        {recommendReviewGuide}
        {reviewGuideHint}
        maxHeight={320}
        diagramHeight="clamp(360px, 52vh, 540px)"
        onExpand={onExpandArtifact}
        onOpenAllArtifacts={onOpenAllArtifacts ? () => onOpenAllArtifacts?.(task.id) : undefined}
        onVisualStageChange={(wide) => (isWide = wide)}
      >
        {#snippet leadingAction()}
          {#if showInlineRunPill}
            <TaskRunStrip
              variant="pill"
              {task}
              targets={runTargets}
              {activeRun}
              starting={runStarting}
              startError={runStartError}
              confirmTarget={runConfirmTarget}
              onTriggerTarget={handleTriggerRunTarget}
              onConfirmRun={(opts) => void executeStartRun(opts)}
              onCancelConfirm={() => (runConfirmTarget = null)}
              onOpenLogs={handleOpenRunLogs}
              onRestart={() => void handleRestartRun()}
              onStop={() => void handleStopRun()}
              onDismiss={() => orchestratorStore.dismissTaskTestRun(task.id)}
              onDismissError={() => (runStartError = null)}
            />
          {/if}
        {/snippet}
      </InlineArtifactStage>
    {/if}

    {#if showRunStripBelow}
      <TaskRunStrip
        variant="strip"
        {task}
        targets={runTargets}
        {activeRun}
        starting={runStarting}
        startError={runStartError}
        confirmTarget={runConfirmTarget}
        onTriggerTarget={handleTriggerRunTarget}
        onConfirmRun={(opts) => void executeStartRun(opts)}
        onCancelConfirm={() => (runConfirmTarget = null)}
        onOpenLogs={handleOpenRunLogs}
        onRestart={() => void handleRestartRun()}
        onStop={() => void handleStopRun()}
        onDismiss={() => orchestratorStore.dismissTaskTestRun(task.id)}
        onDismissError={() => (runStartError = null)}
      />
    {/if}

    {#if isReadOnlyCard && suggestedActions.length > 0}
      <section class="audit-next-steps" aria-label="Pick work to start">
        <div class="next-steps-head">
          <span class="next-steps-title">
            <Sparkles size={12} aria-hidden="true" />
            Pick work to start
          </span>
          {#if startableActions.length > 0}
            <span class="next-steps-tools">
              <span class="next-steps-hint" aria-live="polite">
                {selectedActions.length > 0
                  ? `${selectedActions.length} of ${startableActions.length} selected`
                  : 'Select one or more'}
              </span>
              {#if selectedActions.length < startableActions.length}
                <button
                  type="button"
                  class="picker-link"
                  disabled={busy}
                  onclick={() => (selectedActionIds = startableActions.map((a) => a.id))}
                >
                  Select all
                </button>
              {/if}
              {#if selectedActions.length > 0}
                <button
                  type="button"
                  class="picker-link"
                  disabled={busy}
                  onclick={() => (selectedActionIds = [])}
                >
                  Clear
                </button>
              {/if}
            </span>
          {/if}
        </div>

        <div class="suggested-list" role="group" aria-label="Work to start">
          {#each pickerRows as { action, holder, started } (action.id)}
            {#if started}
              <div class="suggested-row held">
                <span class="check-box started" aria-hidden="true"><Check size={12} /></span>
                <span class="suggested-row-copy selectable">
                  <span class="suggested-row-top">
                    <span class="suggested-row-label"><IssueLinkedText text={action.label} status interactive={false} /></span>
                    <span class="suggested-row-kind started">Started</span>
                  </span>
                  {#if action.description}
                    <span class="suggested-row-desc"><IssueLinkedText text={action.description} status interactive={false} /></span>
                  {/if}
                </span>
              </div>
            {:else if holder}
              <div class="suggested-row held">
                <span class="check-box locked" aria-hidden="true"></span>
                <span class="suggested-row-copy selectable">
                  <span class="suggested-row-top">
                    <span class="suggested-row-label"><IssueLinkedText text={action.label} status interactive={false} /></span>
                    <span class="suggested-row-kind">Assigned</span>
                  </span>
                  <span class="suggested-row-desc">
                    Being worked on in “{stripStatusRefs(holder.title)}”.
                    <button
                      type="button"
                      class="picker-link"
                      aria-label={`Open thread ${stripStatusRefs(holder.title)}`}
                      onclick={() => onOpenLogs?.(holder.id)}
                    >
                      Open thread
                    </button>
                  </span>
                </span>
              </div>
            {:else}
              {@const selected = selectedActionIds.includes(action.id)}
              <button
                type="button"
                role="checkbox"
                aria-checked={selected}
                class="suggested-row"
                class:selected
                disabled={busy}
                onclick={() => toggleAction(action.id)}
              >
                <span class="check-box" aria-hidden="true">
                  {#if selected}<Check size={11} strokeWidth={3} />{/if}
                </span>
                <span class="suggested-row-copy selectable">
                  <span class="suggested-row-top">
                    <span class="suggested-row-label"><IssueLinkedText text={action.label} status interactive={false} /></span>
                    <span class="suggested-row-kind">{suggestedActionKindLabel(action)}</span>
                  </span>
                  {#if action.description}
                    <span class="suggested-row-desc"><IssueLinkedText text={action.description} status interactive={false} /></span>
                  {/if}
                  {#if startErrors[action.id]}
                    <span class="suggested-row-error">{startErrors[action.id]}</span>
                  {/if}
                </span>
              </button>
            {/if}
          {/each}
        </div>
      </section>
    {/if}

    {#if task.status === 'ready_to_ship' && task.current_activity}
      <Banner tone="warning" compact>{stripStatusRefs(task.current_activity)}</Banner>
    {/if}

    {#if !isPushFailedCard}
      {@render followupComposer()}
    {/if}

    <div class="status-meta">
      {#if isPushFailedCard}
        <span class="status-ok">✓ Merged locally into {targetBaseBranch}</span>
        <span aria-hidden="true">·</span>
        <span>Push to origin/{targetBaseBranch} pending</span>
      {:else}
        {#if task.status === 'testing'}
          <span class="status-testing">
            <Spinner size={10} />
            {formatThreadStatusLabel(task.status)}
          </span>
        {:else if hasConflicts}
          <span class="status-conflict">Conflicts with {targetBaseBranch}</span>
        {:else if task.status === 'ready_to_ship'}
          <span class="status-ready">{formatThreadStatusLabel(task.status)}</span>
        {:else}
          <span class="status-ok">✓ {formatThreadStatusLabel(task.status)}</span>
        {/if}
        {#if projectName}
          <span aria-hidden="true">·</span>
          <span>{projectName}</span>
        {/if}
        {#if isUntrackedCard}
          <span aria-hidden="true">·</span>
          <span>No worktree recorded, so any branch needs merging by hand</span>
        {:else if isNoDiffCard}
          <span aria-hidden="true">·</span>
          <span>No repo changes</span>
        {:else if diffStats}
          <span aria-hidden="true">·</span>
          <span class="diff-stat">
            <span class="add">+{diffStats.additions}</span>
            <span class="del">-{diffStats.deletions}</span>
            <span class="files">· {diffStats.files} {diffStats.files === 1 ? 'file' : 'files'}</span>
          </span>
        {/if}
      {/if}
      {#if curated.totalCount > 0}
        <span aria-hidden="true">·</span>
        <span>
          {#if curated.hiddenCount > 0}
            {curated.visible.length} of {curated.totalCount} artifacts shown
          {:else}
            {curated.totalCount} {curated.totalCount === 1 ? 'artifact' : 'artifacts'}
          {/if}
        </span>
      {/if}
    </div>
  </div>

  {#if isPushFailedCard}
    <section
      class="merge-recovery-bar"
      role="alert"
      data-no-autofix
      aria-live="polite"
    >
      <div class="recovery-top">
        <div class="recovery-heading">
          <AlertTriangle size={14} class="recovery-icon" aria-hidden="true" />
          <div class="recovery-copy">
            <div class="recovery-title">
              Merged locally into {targetBaseBranch} — push to origin failed
            </div>
            <p class="recovery-detail push-output selectable">{task.merge_push_error}</p>
          </div>
        </div>
      </div>

      <div class="recovery-actions">
        <Button
          size="sm"
          variant="primary"
          disabled={busy && busyAction !== 'retry_push'}
          loading={busyAction === 'retry_push'}
          title={`Retry pushing ${targetBaseBranch} to origin/${targetBaseBranch}`}
          onclick={() => void runMerge('retry_push')}
        >
          <Upload size={12} aria-hidden="true" />
          {busyAction === 'retry_push' ? 'Retrying push…' : 'Retry push'}
        </Button>

        <Button
          size="sm"
          variant="ghost"
          disabled={busy && busyAction !== 'dismiss_push'}
          loading={busyAction === 'dismiss_push'}
          title="Close this card and push manually later"
          onclick={() => void dismissPushFailure()}
        >
          {busyAction === 'dismiss_push' ? 'Dismissing…' : 'Dismiss'}
        </Button>
      </div>

      <p class="recovery-hint">
        Your merged commits are already on local '{targetBaseBranch}' and the worktree was cleaned up. A message starts a new worktree from '{targetBaseBranch}'. Roger never force-pushes.
      </p>
    </section>
    <div class="push-followup">
      {@render followupComposer()}
    </div>
  {:else if blockerView}
    <section
      class="merge-recovery-bar"
      class:danger={blockerView.tone === 'danger'}
      role="alert"
      data-no-autofix
      aria-live="polite"
    >
      <div class="recovery-top">
        <div class="recovery-heading">
          <AlertTriangle size={14} class="recovery-icon" aria-hidden="true" />
          <div class="recovery-copy">
            <div class="recovery-title">{blockerView.title}</div>
            <p class="recovery-detail">{blockerView.detail}</p>
          </div>
        </div>
        {#if blockerView.canDismiss}
          <button
            type="button"
            class="recovery-close"
            aria-label="Dismiss merge recovery options"
            disabled={busy}
            onclick={() => void dismissBlocker()}
          >
            <X size={13} aria-hidden="true" />
          </button>
        {/if}
      </div>

      {#if visibleBlockerFiles.length > 0}
        <div class="recovery-files" aria-label="Affected files">
          {#each visibleBlockerFiles as file (file.path)}
            <span class="recovery-file-chip" title={`${file.status} ${file.path}`}>
              <span class="recovery-file-status">{file.status}</span>
              <span class="recovery-file-path">{file.path}</span>
            </span>
          {/each}
          {#if extraBlockerFilesCount > 0}
            {#if !showAllBlockerFiles && blockerView.files.length > visibleBlockerFiles.length}
              <button
                type="button"
                class="recovery-file-more"
                onclick={() => (showAllBlockerFiles = true)}
              >
                +{extraBlockerFilesCount} more
              </button>
            {:else}
              <span class="recovery-file-more static">+{extraBlockerFilesCount} more</span>
            {/if}
          {/if}
        </div>
      {/if}

      {#if fixingManually && task.worktree_path}
        <div class="recovery-manual">
          <p class="recovery-detail">
            Run <code class="outcome-code">git rebase {mergeBlocker?.base_branch || targetBaseBranch}</code>
            in this worktree, fix the conflicts and commit.
          </p>
          <p class="recovery-path selectable">{task.worktree_path}</p>
        </div>
      {/if}

      <div class="recovery-actions" bind:this={recoveryActionsEl}>
        {#if blockerView.canResolveConflicts && fixingManually}
          <Button
            size="sm"
            variant="primary"
            disabled={busy && busyAction !== 'check_again'}
            loading={busyAction === 'check_again'}
            onclick={() => void checkAgain()}
          >
            <RefreshCw size={12} aria-hidden="true" />
            {busyAction === 'check_again' ? 'Checking…' : 'Check again'}
            <kbd class="card-kbd on-primary">{modKey}1</kbd>
          </Button>
          <Button size="sm" variant="secondary" onclick={() => void copyWorktreePath()}>
            <Copy size={12} aria-hidden="true" />
            Copy path
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={busy}
            onclick={() => void showManualFix(false)}
          >
            Back
          </Button>
        {:else if blockerView.canResolveConflicts}
          <Button
            size="sm"
            variant="primary"
            disabled={busy && busyAction !== 'resolve_merge'}
            loading={busyAction === 'resolve_merge'}
            onclick={() => void runMerge('rebase_in_thread', false, 'merge')}
          >
            <Sparkles size={12} aria-hidden="true" />
            {busyAction === 'resolve_merge' ? 'Sending to agent…' : 'Resolve & merge'}
            <kbd class="card-kbd on-primary">{modKey}1</kbd>
          </Button>
          <Button
            size="sm"
            variant="secondary"
            disabled={busy && busyAction !== 'resolve_review'}
            loading={busyAction === 'resolve_review'}
            onclick={() => void runMerge('rebase_in_thread', false, 'review')}
          >
            {busyAction === 'resolve_review' ? 'Sending to agent…' : 'Resolve, then review'}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={busy}
            onclick={() => void showManualFix(true)}
          >
            I’ll fix it myself
          </Button>
        {/if}

        {#if blockerView.canStashAndMerge}
          <Button
            size="sm"
            variant="primary"
            disabled={busy && busyAction !== 'stash_and_merge'}
            loading={busyAction === 'stash_and_merge'}
            title="Temporarily stash uncommitted changes (including untracked files), merge this branch, then pop the stash back"
            onclick={() => void runMerge('stash_and_merge')}
          >
            <Archive size={12} aria-hidden="true" />
            {busyAction === 'stash_and_merge' ? 'Stashing & merging…' : 'Stash & Merge'}
          </Button>
        {/if}

        {#if blockerView.canCommitWipAndMerge}
          <Button
            size="sm"
            variant="secondary"
            disabled={busy && busyAction !== 'commit_wip_and_merge'}
            loading={busyAction === 'commit_wip_and_merge'}
            title="Commit your local uncommitted changes on the primary checkout as a WIP commit, then merge this branch"
            onclick={() => void runMerge('commit_wip_and_merge')}
          >
            <GitCommitHorizontal size={12} aria-hidden="true" />
            {busyAction === 'commit_wip_and_merge'
              ? 'Committing WIP & merging…'
              : 'Commit WIP & Merge'}
          </Button>
        {/if}

        {#if blockerView.canApproveMissingWorktree}
          <Button
            size="sm"
            variant="secondary"
            disabled={busy}
            onclick={() => void acknowledgeMissingWorktree()}
          >
            <Check size={12} aria-hidden="true" />
            Dismiss from deck
          </Button>
        {/if}

        {#if blockerView.canRetry}
          <Button
            size="sm"
            variant="ghost"
            disabled={busy && busyAction !== 'merge'}
            loading={busyAction === 'merge'}
            title="Re-check primary checkout and try merging again"
            onclick={() => void runMerge('default')}
          >
            <RefreshCw size={12} aria-hidden="true" />
            Retry
          </Button>
        {/if}

        {#if blockerView.canDismiss}
          <Button size="sm" variant="ghost" disabled={busy} onclick={() => void dismissBlocker()}>
            Cancel
          </Button>
        {/if}
      </div>

      {#if blockerView.hint && !fixingManually}
        <p class="recovery-hint">{blockerView.hint}</p>
      {/if}
    </section>
  {/if}

  {#if holding}
    <HoldBar {hold} />
  {/if}

  {#if confirmingClose}
    <div class="close-confirm">
      <ConfirmBar
        tone="accent"
        message="Close without merging?"
        description={`Nothing is merged into ${targetBaseBranch}. Keep the branch to come back to it later, or delete everything to remove the thread, its artifacts, worktree and branch for good.`}
        altLabel="Delete everything"
        onAlt={() => void deleteThread()}
        altBusy={busyAction === 'delete'}
        confirmLabel="Close, keep branch"
        busy={busyAction === 'close_unmerged'}
        onConfirm={() => void closeWithoutMerging()}
        onCancel={() => (confirmingClose = false)}
      />
    </div>
  {/if}

  <footer class="card-foot">
    <div class="foot-group">
      {#if isPushFailedCard}
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          title="Close this card and push manually later"
          onclick={() => void dismissPushFailure()}
        >
          {busyAction === 'dismiss_push' ? 'Dismissing…' : 'Dismiss'}
        </Button>
      {:else if isReadOnlyCard}
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          title="Start nothing — close this card and keep the thread in History"
          onclick={() => void closeSecondary()}
        >
          {busyAction === 'done' ? 'Closing…' : 'Done'}
          <kbd class="card-kbd">{modKey}2</kbd>
        </Button>
      {:else if showCloseUnmergedButton}
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          title="Close without merging, then keep or delete the branch"
          onclick={() => void closeSecondary()}
        >
          Close
          <kbd class="card-kbd">{modKey}2</kbd>
        </Button>
      {/if}
      <Button size="sm" variant="ghost" disabled={busy} onclick={() => onOpenLogs?.(task.id)}>
        <Activity size={12} aria-hidden="true" />
        Activity
      </Button>
      {#if curated.totalCount > 0 && onOpenAllArtifacts}
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          title="Inspect every artifact produced by this thread"
          onclick={() => onOpenAllArtifacts?.(task.id)}
        >
          <Layers size={12} aria-hidden="true" />
          All artifacts ({curated.totalCount})
        </Button>
      {/if}
    </div>
    <div class="foot-group">
      {#if holding}
        <Button
          size="sm"
          variant="secondary"
          loading={busy}
          disabled={busy || hold.busy || followupUploading}
          title="Send this to the agent instead of holding the card"
          onclick={sendNote}
        >
          Send as a note
        </Button>
        <Button
          size="sm"
          variant="primary"
          loading={hold.busy}
          disabled={busy || hold.busy}
          onclick={() => void holdCard()}
        >
          Hold card
          <kbd class="card-kbd on-primary">{modKey}1</kbd>
        </Button>
      {:else if isPushFailedCard}
        <Button
          size="sm"
          variant="primary"
          loading={busy && busyAction === 'retry_push'}
          disabled={busy}
          title={`Retry pushing ${targetBaseBranch} to origin/${targetBaseBranch}`}
          onclick={() => void approvePrimary()}
        >
          <Upload size={13} aria-hidden="true" />
          {busyAction === 'retry_push' ? 'Retrying push…' : 'Retry push'}
          <kbd class="card-kbd on-primary">{modKey}1</kbd>
        </Button>
      {:else if isReadOnlyCard}
        <Button
          size="sm"
          variant="secondary"
          loading={busy && busyAction === 'followup'}
          disabled={!canAskFollowup}
          title={hasInputContent
            ? 'Send your question or tweaks to continue this audit thread'
            : 'Type a question or attach context above to ask a follow-up in this thread'}
          onclick={() => void sendFollowup()}
        >
          <MessageSquare size={12} aria-hidden="true" />
          {busyAction === 'followup' ? 'Sending…' : 'Ask follow-up'}
        </Button>
        <Button
          size="sm"
          variant="primary"
          loading={busy && busyAction === 'spawn'}
          disabled={!readOnlyPrimary.enabled}
          title={readOnlyPrimary.tooltip}
          onclick={() => void approvePrimary()}
        >
          <ArrowRight size={13} aria-hidden="true" />
          {primaryLabel}
          <kbd class="card-kbd on-primary">{modKey}1</kbd>
        </Button>
      {:else if isNoDiffCard}
        <Button
          size="sm"
          variant="secondary"
          active={hasInputContent}
          loading={busy && busyAction === 'followup'}
          disabled={busy || followupUploading}
          title={noDiffFollowup.tooltip}
          onclick={handleNoDiffFollowupClick}
        >
          <MessageSquare size={12} aria-hidden="true" />
          {noDiffFollowup.label}
        </Button>
        <Button
          size="sm"
          variant="primary"
          loading={busy && busyAction === 'accept'}
          disabled={busy}
          title={isWorktree
            ? 'Accept outcome, move thread to History, and clean up the unused empty worktree'
            : 'Accept outcome and move thread to History'}
          onclick={() => void approvePrimary()}
        >
          <Check size={13} aria-hidden="true" />
          {primaryLabel}
          <kbd class="card-kbd on-primary">{modKey}1</kbd>
        </Button>
      {:else if !hasConflicts}
        {#if showShipNowButton}
          <Button
            size="sm"
            variant="secondary"
            loading={busyAction === 'ship_now'}
            disabled={busy || approveAfterCheck}
            title={`Stop the final checks and merge into ${targetBaseBranch} now`}
            onclick={() => void runMerge('default', true)}
          >
            Ship now
          </Button>
        {/if}
        <Button
          size="sm"
          variant="primary"
          loading={approveAfterCheck}
          disabled={busy || approveAfterCheck}
          title={isWorktree
            ? `Merge ${task.branch} into ${targetBaseBranch} and clean up worktree`
            : 'Approve and dismiss from deck'}
          onclick={() => void approvePrimary()}
        >
          {#if isWorktree}
            <GitMerge size={13} aria-hidden="true" />
          {:else}
            <Check size={13} aria-hidden="true" />
          {/if}
          {primaryLabel}
          <kbd class="card-kbd on-primary">{modKey}1</kbd>
        </Button>
      {/if}
    </div>
  </footer>
</article>

<style>
  .deck-card {
    display: flex;
    flex-direction: column;
    width: 100%;
    max-height: calc(100vh - 230px);
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    box-shadow: 0 2px 14px rgba(0, 0, 0, 0.16);
    overflow: hidden;
  }

  .deck-card.wide {
    max-height: calc(100vh - 172px);
  }

  .card-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 11px 22px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .card-head-left {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
    min-width: 0;
    font-size: var(--text-xs);
  }

  .status-testing {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .status-ready {
    color: var(--warning);
    font-weight: 500;
  }

  .status-conflict {
    color: var(--danger);
    font-weight: 500;
  }

  .close-confirm {
    flex: 0 0 auto;
    padding: 0 22px 11px;
  }

  section + .close-confirm {
    padding-top: 11px;
  }

  .kind-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .kind-label.review {
    color: var(--accent-text);
  }

  .kind-label.audit {
    color: var(--warning);
  }

  .kind-dot.accent {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent-text);
  }

  .kind-dot.amber {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--warning);
  }

  .meta-sep {
    color: var(--border-medium);
    user-select: none;
  }

  .meta-item {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    white-space: nowrap;
  }

  .meta-item.issue-key {
    color: var(--text-primary);
    font-weight: 600;
  }

  .meta-item.internal-ticket-key {
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }

  .meta-item.mono {
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .meta-model-flag {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    margin: -1px -4px;
    border: 1px solid transparent;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .meta-model-flag :global(.meta-flag-icon) {
    opacity: 0.45;
    transition:
      opacity var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .meta-model-flag:hover,
  .meta-model-flag:focus-visible {
    border-color: var(--border-subtle);
    background: var(--bg-surface-hover);
    color: var(--text-primary);
    outline: none;
  }

  .meta-model-flag:focus-visible {
    box-shadow: 0 0 0 2px var(--focus-ring);
  }

  .meta-model-flag:hover :global(.meta-flag-icon),
  .meta-model-flag:focus-visible :global(.meta-flag-icon),
  .meta-model-flag.flagged :global(.meta-flag-icon) {
    opacity: 1;
    color: var(--roger-amber);
  }

  .meta-model-flag.flagged {
    color: var(--roger-amber);
  }

  .card-head-right {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .deck-pos {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .card-body {
    flex: 1;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    padding: 20px 22px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .card-copy {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .card-title {
    margin: 0;
    color: var(--text-strong);
    font-size: 17px;
    font-weight: 600;
    letter-spacing: -0.018em;
    line-height: 1.32;
  }

  .card-summary {
    margin: 0;
    color: var(--text-primary);
    font-size: var(--text-ui);
    line-height: 1.55;
    overflow-wrap: break-word;
  }

  .card-summary-raw {
    white-space: pre-line;
  }

  .outcome-heading {
    margin: 6px 0 0;
    color: var(--text-strong);
    font-size: var(--text-sm);
    font-weight: 600;
    line-height: 1.4;
    overflow-wrap: break-word;
  }

  .outcome-heading:first-of-type {
    margin-top: 2px;
  }

  .outcome-bold {
    color: var(--text-strong);
    font-weight: 600;
  }

  .outcome-list {
    margin: 2px 0 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .outcome-item {
    position: relative;
    padding-left: 14px;
    color: var(--text-primary);
    font-size: var(--text-ui);
    line-height: 1.55;
    overflow-wrap: break-word;
  }

  .outcome-item::before {
    content: '';
    position: absolute;
    left: 2px;
    top: 0.62em;
    width: 4.5px;
    height: 4.5px;
    border-radius: 50%;
    background: var(--text-secondary);
  }

  .outcome-code {
    font-family: var(--font-mono);
    font-size: 0.9em;
    padding: 1px 5px;
    border-radius: 5px;
    background: var(--bg-selected);
    border: 1px solid var(--border-subtle);
    color: var(--text-strong);
  }

  .outcome-md-block {
    margin: 4px 0;
  }

  .review-domain-strip {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
    margin: 2px 0;
  }

  .review-domain-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    line-height: 1.4;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .review-domain-pill:hover,
  .review-domain-pill:focus-visible {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
    outline: none;
  }

  .review-domain-pill:focus-visible {
    box-shadow: 0 0 0 2px var(--focus-ring);
  }

  .review-domain-pill-more {
    color: var(--text-muted);
    font-family: var(--font-mono);
  }

  .review-domain-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--text-muted);
    flex: 0 0 auto;
  }

  .review-domain-dot[data-layer='ui'] {
    background: var(--accent-text);
  }

  .review-domain-dot[data-layer='api'] {
    background: var(--skill-blue);
  }

  .review-domain-dot[data-layer='core'] {
    background: var(--roger-amber);
  }

  .review-domain-dot[data-layer='data'] {
    background: var(--merged);
  }

  .review-domain-dot[data-layer='infra'] {
    background: var(--success);
  }

  .review-domain-dot[data-layer='tools'] {
    background: var(--brand-claude-text);
  }

  .review-domain-dot[data-layer='docs'] {
    background: var(--text-secondary);
  }

  .review-domain-label {
    max-width: 180px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .review-domain-count {
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
  }

  .summary-toggle {
    align-self: flex-start;
    margin-top: 2px;
    padding: 0;
    border: none;
    background: none;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    cursor: pointer;
    transition: color var(--dur-fast) var(--ease-out);
  }

  .summary-toggle:hover {
    color: var(--text-primary);
  }

  .status-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .status-ok {
    color: var(--success);
    font-weight: 500;
  }

  .diff-stat {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-family: var(--font-mono);
  }

  .diff-stat .add {
    color: var(--success);
  }

  .diff-stat .del {
    color: var(--danger);
  }

  .merge-recovery-bar {
    display: flex;
    flex-direction: column;
    gap: 9px;
    padding: 12px 18px;
    border-top: 1px solid var(--warning-border);
    background: var(--warning-soft);
  }

  .merge-recovery-bar.danger {
    border-top-color: var(--danger-border);
    background: var(--danger-soft);
  }

  .recovery-top {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
  }

  .recovery-heading {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    min-width: 0;
  }

  .recovery-heading :global(.recovery-icon) {
    flex: 0 0 auto;
    margin-top: 2px;
    color: var(--warning);
  }

  .merge-recovery-bar.danger .recovery-heading :global(.recovery-icon) {
    color: var(--danger);
  }

  .recovery-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .recovery-title {
    color: var(--text-strong);
    font-size: var(--text-sm);
    font-weight: 600;
    line-height: 1.3;
  }

  .recovery-detail {
    margin: 0;
    color: var(--text-primary);
    font-size: var(--text-xs);
    line-height: 1.45;
  }

  .push-output {
    max-height: 96px;
    overflow-y: auto;
    overflow-wrap: anywhere;
  }

  .push-followup {
    flex: 0 0 auto;
    padding: 0 22px 10px;
  }

  .recovery-close {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) ease,
      color var(--dur-fast) ease;
  }

  .recovery-close:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .recovery-close:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .recovery-manual {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding-left: 22px;
  }

  .recovery-path {
    margin: 0;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--text-secondary);
    overflow-wrap: anywhere;
  }

  .recovery-files {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    padding-left: 22px;
  }

  .recovery-file-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 260px;
    padding: 2px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    line-height: 1.35;
  }

  .recovery-file-status {
    flex: 0 0 auto;
    color: var(--warning);
    font-weight: 600;
  }

  .merge-recovery-bar.danger .recovery-file-status {
    color: var(--danger);
  }

  .recovery-file-path {
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .recovery-file-more {
    display: inline-flex;
    align-items: center;
    padding: 2px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    cursor: pointer;
  }

  .recovery-file-more:hover:not(.static) {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .recovery-file-more.static {
    cursor: default;
  }

  .recovery-actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    padding-left: 22px;
  }

  .recovery-hint {
    margin: 0;
    padding-left: 22px;
    color: var(--text-muted);
    font-size: var(--text-2xs);
    line-height: 1.4;
  }

  .card-foot {
    flex: 0 0 auto;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 11px 22px;
    border-top: 1px solid var(--border-subtle);
  }

  .foot-group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .card-kbd {
    margin-left: 5px;
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--bg-selected);
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 500;
    opacity: 0.85;
  }

  .card-kbd.on-primary {
    background: color-mix(in srgb, var(--text-on-accent) 18%, transparent);
  }

  /* Flat hairline Next Steps section for Audit cards (zero nested cards) */
  .audit-next-steps {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-top: 14px;
    border-top: 1px solid var(--border-subtle);
  }

  .next-steps-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
  }

  .next-steps-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .next-steps-hint {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .next-steps-tools {
    display: inline-flex;
    align-items: center;
    gap: 12px;
  }

  .picker-link {
    padding: 0;
    border: none;
    border-radius: 3px;
    background: transparent;
    color: var(--accent-text);
    font: inherit;
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .picker-link:hover:not(:disabled) {
    text-decoration: underline;
  }

  .picker-link:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .picker-link:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .suggested-list {
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--border-subtle);
    border-bottom: 1px solid var(--border-subtle);
    margin: 0 -22px;
  }

  .suggested-row {
    display: flex;
    align-items: flex-start;
    gap: 11px;
    width: 100%;
    padding: 11px 22px;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .suggested-row + .suggested-row {
    border-top: 1px solid var(--border-subtle);
  }

  .suggested-row:hover:not(:disabled) {
    background: var(--bg-surface-hover);
  }

  .suggested-row.selected {
    background: color-mix(in srgb, var(--accent-soft) 45%, transparent);
  }

  .suggested-row:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .suggested-row:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .suggested-row.held {
    cursor: default;
  }

  .suggested-row.held:hover {
    background: transparent;
  }

  .suggested-row.held .suggested-row-label {
    color: var(--text-secondary);
  }

  .check-box {
    width: 15px;
    height: 15px;
    margin-top: 1px;
    flex: 0 0 auto;
    border-radius: 4px;
    border: 1.5px solid var(--border-medium);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--bg-surface);
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .suggested-row.selected .check-box {
    border-color: var(--accent-text);
    background: var(--accent-text);
  }

  .check-box.locked {
    border-style: dashed;
  }

  .check-box.started {
    border-color: transparent;
    color: var(--success);
  }

  .suggested-row-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .suggested-row-top {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 8px;
  }

  .suggested-row-label {
    color: var(--text-strong);
    font-size: var(--text-sm);
    font-weight: 500;
    line-height: 1.35;
  }

  .suggested-row.selected .suggested-row-label {
    font-weight: 600;
  }

  .suggested-row-kind {
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .suggested-row.selected .suggested-row-kind {
    color: var(--accent-text);
  }

  .suggested-row-kind.started {
    color: var(--success);
  }

  .suggested-row-error {
    color: var(--danger);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .suggested-row-desc {
    color: var(--text-secondary);
    font-size: var(--text-xs);
    line-height: 1.4;
  }
</style>
