<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import { ArrowUpRight, Check, Film, GitCompare, ListChecks, Loader2, RotateCcw, Share2 } from 'lucide-svelte';
  import { api } from '../../api';
  import { reviewHunkCount } from '../../changeGuide';
  import {
    computeDiffSizeStats,
    reviewGuideRecommendationTooltip,
    shouldRecommendReviewGuide
  } from '../../orchestratorReviewMeta';
  import {
    orchestratorStore,
    type OrchestratorInspectorTarget
  } from '../../stores/orchestrator.svelte';
  import type { GitDiffResponse, OrchArtifact, OrchTask, PlanExplainerStatusState } from '../../types';
  import { artifactDisplayIcon, artifactKindLabel } from './helpers';

  interface Props {
    task: OrchTask | null;
    artifacts: OrchArtifact[];
    resetKey?: string | null;
    hiddenArtifactCount?: number;
    includeDiffAndGuide?: boolean;
    externalDiff?: GitDiffResponse | null;
    skipDiffProbe?: boolean;
    recommendReviewGuide?: boolean;
    reviewGuideHint?: string | null;
    explainerStatus?: PlanExplainerStatusState | null;
    onRetryExplainer?: () => void;
    maxHeight?: number;
    diagramHeight?: string;
    onExpand?: (target: OrchestratorInspectorTarget) => void;
    onOpenAllArtifacts?: () => void;
    onDiffLoaded?: (diff: GitDiffResponse) => void;
    onVisualStageChange?: (wide: boolean) => void;
    leadingAction?: Snippet;
  }

  let {
    task,
    artifacts = [],
    resetKey,
    hiddenArtifactCount = 0,
    includeDiffAndGuide = false,
    externalDiff = null,
    skipDiffProbe = false,
    recommendReviewGuide,
    reviewGuideHint,
    explainerStatus = null,
    onRetryExplainer,
    onExpand,
    onOpenAllArtifacts,
    onDiffLoaded,
    onVisualStageChange,
    leadingAction
  }: Props = $props();

  let cachedDiff = $state<{ key: string; diff: GitDiffResponse } | null>(null);
  let diffProbeSeq = 0;

  const effectiveResetKey = $derived(resetKey !== undefined ? resetKey : (task?.id ?? null));
  const taskDiffKey = $derived(task ? `${task.id}|${task.updated_at}` : null);

  let lastResetKey: string | null | undefined = undefined;
  $effect(() => {
    const key = effectiveResetKey;
    if (lastResetKey === undefined) {
      lastResetKey = key;
      return;
    }
    if (key === lastResetKey) return;
    lastResetKey = key;
    untrack(() => {
      diffProbeSeq++;
      cachedDiff = null;
    });
  });

  // Artifacts open edge-to-edge full-screen directly; keep cards calm and never thrash card width.
  $effect(() => {
    onVisualStageChange?.(false);
  });

  // Probe diff stats once per task update so the Diff pill's +N -M stat, footer counts,
  // and recommended Review guide outline populate immediately before clicking.
  // Skipped when the parent card already probes diff directly (`skipDiffProbe`).
  $effect(() => {
    if (skipDiffProbe) return;
    const taskId = includeDiffAndGuide && task ? task.id : null;
    const cacheKey = includeDiffAndGuide ? taskDiffKey : null;
    if (!taskId || !cacheKey) return;
    if (untrack(() => cachedDiff?.key === cacheKey)) return;
    const probeSeq = ++diffProbeSeq;
    void api
      .getOrchestratorTaskDiff(taskId)
      .then((diff) => {
        if (probeSeq !== diffProbeSeq) return;
        cachedDiff = { key: cacheKey, diff };
        onDiffLoaded?.(diff);
      })
      .catch(() => {
        // Ignore background probe failures; opening the full-screen Diff view surfaces errors.
      });
  });

  let guideCount = $state<{ key: string; count: number } | null>(null);
  const reviewCount = $derived(
    guideCount && guideCount.key === taskDiffKey ? guideCount.count : null
  );

  // Reads a saved guide only, so the pill can carry the same "to review" count it opens.
  $effect(() => {
    const taskId = includeDiffAndGuide && task ? task.id : null;
    const key = taskDiffKey;
    void orchestratorStore.reviewGuideRevision;
    if (!taskId || !key) return;
    let cancelled = false;
    void api
      .getOrchestratorTaskGuide(taskId)
      .then((guide) => {
        if (cancelled || !guide.available) return;
        const settled =
          guide.review.state !== 'not_generated' && guide.review.state !== 'pending';
        guideCount = settled ? { key, count: reviewHunkCount(guide.review) } : null;
      })
      .catch(() => {
        // The count is a hint; opening the guide surfaces the failure.
      });
    return () => {
      cancelled = true;
    };
  });

  const autoDiffStats = $derived(
    externalDiff
      ? computeDiffSizeStats(externalDiff)
      : cachedDiff && taskDiffKey && cachedDiff.key === taskDiffKey
        ? computeDiffSizeStats(cachedDiff.diff)
        : null
  );
  const isReviewGuideRecommended = $derived(
    recommendReviewGuide ?? shouldRecommendReviewGuide(autoDiffStats)
  );
  const effectiveReviewGuideHint = $derived(
    reviewGuideHint ?? reviewGuideRecommendationTooltip(autoDiffStats)
  );
  const hasExplainerVideo = $derived(
    artifacts.some((art) => art.kind === 'video' || art.metadata?.ref === 'plan-explainer')
  );
  const showExplainerPill = $derived(
    Boolean(
      !hasExplainerVideo &&
        explainerStatus &&
        (explainerStatus.status === 'queued' ||
          explainerStatus.status === 'generating' ||
          explainerStatus.status === 'failed')
    )
  );
  const hasAnyPill = $derived(
    Boolean(leadingAction) || artifacts.length > 0 || showExplainerPill || (includeDiffAndGuide && Boolean(task))
  );

  function openReviewGuide(taskId: string) {
    orchestratorStore.reviewGuideRequest = taskId;
    onExpand?.({ kind: 'guide', taskId });
  }

  function openArtifactFullscreen(art: OrchArtifact) {
    if (art.kind === 'diff' && task) {
      onExpand?.({ kind: 'diff', taskId: task.id });
      return;
    }
    if (art.kind === 'review_guide' && task) {
      openReviewGuide(task.id);
      return;
    }
    onExpand?.({ kind: 'artifact', artifactId: art.id });
  }
</script>

{#if hasAnyPill}
  <div class="artifact-pill-bar" role="group" aria-label="Open card artifacts full-screen">
    {#if leadingAction}
      {@render leadingAction()}
    {/if}
    {#each artifacts as art (art.id)}
      {@const Icon = artifactDisplayIcon(art)}
      {@const scriptOk = orchestratorStore.artifactScriptExitCodes[art.id] === 0}
      <button
        type="button"
        class="artifact-pill"
        class:script-ok={scriptOk}
        title={scriptOk
          ? `Script exited 0 — click to inspect ${art.title}`
          : `Open ${artifactKindLabel(art.kind).toLowerCase()} full-screen: ${art.title}`}
        onclick={() => openArtifactFullscreen(art)}
      >
        <Icon size={12} aria-hidden="true" />
        <span class="artifact-pill-label">{art.title}</span>
        {#if scriptOk}
          <span class="artifact-pill-done" aria-label="Exited 0">
            <Check size={10} aria-hidden="true" />
          </span>
        {/if}
        <ArrowUpRight size={11} class="artifact-pill-open" aria-hidden="true" />
      </button>
    {/each}

    {#if showExplainerPill && explainerStatus}
      {#if explainerStatus.status === 'queued'}
        <span
          class="artifact-pill artifact-pill-status"
          role="status"
          title={explainerStatus.reason ?? 'Waiting for GPU/CPU capacity'}
        >
          <Film size={12} aria-hidden="true" />
          <span class="artifact-pill-label">Explainer queued</span>
        </span>
      {:else if explainerStatus.status === 'generating'}
        <span
          class="artifact-pill artifact-pill-status"
          role="status"
          title={explainerStatus.reason ?? 'Rendering plan explainer video'}
        >
          <Loader2 size={12} class="spin" aria-hidden="true" />
          <span class="artifact-pill-label">Generating explainer…</span>
        </span>
      {:else if explainerStatus.status === 'failed'}
        <button
          type="button"
          class="artifact-pill artifact-pill-retry"
          title={explainerStatus.reason ?? 'Explainer generation failed — click to retry'}
          onclick={() => onRetryExplainer?.()}
        >
          <RotateCcw size={11} aria-hidden="true" />
          <span class="artifact-pill-label">Retry explainer</span>
        </button>
      {/if}
    {/if}

    {#if includeDiffAndGuide && task}
      <button
        type="button"
        class="artifact-pill artifact-pill-diff"
        title="Open Diff full-screen"
        onclick={() => onExpand?.({ kind: 'diff', taskId: task.id })}
      >
        <GitCompare size={12} aria-hidden="true" />
        <span class="artifact-pill-label">Diff</span>
        {#if autoDiffStats}
          <span
            class="artifact-pill-stat"
            aria-label={`${autoDiffStats.additions} additions, ${autoDiffStats.deletions} deletions`}
          >
            <span class="stat-add">+{autoDiffStats.additions}</span>
            <span class="stat-del">-{autoDiffStats.deletions}</span>
          </span>
        {/if}
        <ArrowUpRight size={11} class="artifact-pill-open" aria-hidden="true" />
      </button>

      <button
        type="button"
        class="artifact-pill"
        title="Open Change Impact graph full-screen"
        onclick={() => onExpand?.({ kind: 'impact', taskId: task.id })}
      >
        <Share2 size={12} aria-hidden="true" />
        <span class="artifact-pill-label">Impact</span>
        <ArrowUpRight size={11} class="artifact-pill-open" aria-hidden="true" />
      </button>

      <button
        type="button"
        class="artifact-pill"
        class:recommended={isReviewGuideRecommended}
        title={isReviewGuideRecommended && effectiveReviewGuideHint
          ? `${effectiveReviewGuideHint} — open full-screen`
          : 'Open Review guide full-screen'}
        onclick={() => openReviewGuide(task.id)}
      >
        <ListChecks size={12} aria-hidden="true" />
        <span class="artifact-pill-label">Review guide</span>
        {#if reviewCount !== null}
          <span
            class="artifact-pill-stat"
            aria-label={`${reviewCount} ${reviewCount === 1 ? 'change' : 'changes'} to review`}
          >
            {reviewCount}
          </span>
        {/if}
        <ArrowUpRight size={11} class="artifact-pill-open" aria-hidden="true" />
      </button>
    {/if}

    {#if hiddenArtifactCount > 0 && onOpenAllArtifacts}
      <button
        type="button"
        class="artifact-more-btn"
        title={`Show ${hiddenArtifactCount} older ${hiddenArtifactCount === 1 ? 'artifact' : 'artifacts'} in full-screen viewer`}
        onclick={onOpenAllArtifacts}
      >
        +{hiddenArtifactCount} older
      </button>
    {/if}
  </div>
{/if}

<style>
  .artifact-pill-bar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .artifact-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: 0 0 auto;
    max-width: 280px;
    padding: 4px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .artifact-pill.artifact-pill-diff {
    max-width: none;
  }

  .artifact-pill-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .artifact-pill :global(.artifact-pill-open) {
    flex: 0 0 auto;
    color: var(--text-muted);
    opacity: 0.8;
    transition:
      color var(--dur-fast) var(--ease-out),
      opacity var(--dur-fast) var(--ease-out);
  }

  .artifact-pill:hover {
    border-color: var(--accent-border);
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .artifact-pill:hover :global(.artifact-pill-open) {
    color: var(--accent-text);
    opacity: 1;
  }

  .artifact-pill.recommended {
    border-color: var(--accent-border);
    background: color-mix(in srgb, var(--accent-soft) 55%, transparent);
    color: var(--accent-text);
  }

  .artifact-pill.recommended:hover {
    border-color: var(--accent-color);
    background: var(--accent-soft);
    color: var(--text-strong);
  }

  .artifact-pill.script-ok {
    border-color: var(--success-border);
    background: var(--success-soft);
  }

  .artifact-pill.artifact-pill-status {
    color: var(--text-muted);
    background: color-mix(in srgb, var(--bg-surface-hover) 45%, transparent);
    cursor: default;
  }

  .artifact-pill.artifact-pill-status:hover {
    border-color: var(--border-subtle);
    background: color-mix(in srgb, var(--bg-surface-hover) 45%, transparent);
    color: var(--text-muted);
  }

  .artifact-pill.artifact-pill-status :global(.spin) {
    flex: 0 0 auto;
    animation: explainer-spin 1s linear infinite;
  }

  .artifact-pill.artifact-pill-retry {
    color: var(--text-muted);
  }

  .artifact-pill.artifact-pill-retry:hover {
    border-color: var(--border-medium);
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  @keyframes explainer-spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .artifact-pill.artifact-pill-status :global(.spin) {
      animation: none;
    }
  }

  .artifact-pill-done {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--success);
    flex: 0 0 auto;
  }

  .artifact-pill-stat {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    flex: 0 0 auto;
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    font-weight: 500;
    line-height: 1;
  }

  .artifact-pill-stat .stat-add {
    color: var(--success);
  }

  .artifact-pill-stat .stat-del {
    color: var(--danger);
  }

  .artifact-pill:focus-visible,
  .artifact-more-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .artifact-more-btn {
    display: inline-flex;
    align-items: center;
    flex: 0 0 auto;
    padding: 4px 8px;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .artifact-more-btn:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-primary);
  }
</style>
