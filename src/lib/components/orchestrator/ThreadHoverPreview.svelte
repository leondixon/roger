<script lang="ts">
  import { onDestroy, type Snippet } from 'svelte';
  import {
    AlertTriangle,
    ArrowUpRight,
    FileText,
    FolderGit2,
    GitBranch,
    GitMerge
  } from 'lucide-svelte';
  import { computeFloatingPosition } from '../../floating';
  import { registerEscapeLayer } from '../../escapeStack';
  import { listenOutsideClick } from '../../outsideClick';
  import { isLiveTaskStatus } from '../../orchestratorActivity';
  import { CREW_BOT_DEFS } from '../../orchestratorCrew';
  import {
    extractThreadPreviewFromContextItem,
    type ThreadPreviewData
  } from '../../threadContext';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type { AttachedContextItem } from '../../types';
  import { Badge } from '../ui';

  interface Props {
    item: AttachedContextItem;
    onOpenThread?: (taskId: string) => void;
    trigger: Snippet<
      [
        {
          preview: ThreadPreviewData;
          open: boolean;
          onmouseenter: () => void;
          onmouseleave: () => void;
          onfocus: () => void;
          onblur: (e: FocusEvent) => void;
          onclick: (e: MouseEvent) => void;
        }
      ]
    >;
  }

  let { item, onOpenThread, trigger }: Props = $props();

  const uid = $props.id();
  const layerKey = `thread-preview-${uid}`;

  let anchorEl = $state<HTMLSpanElement | null>(null);
  let panelEl = $state<HTMLDivElement | null>(null);
  let open = $state(false);
  let left = $state(0);
  let top = $state<number | null>(null);
  let bottom = $state<number | null>(null);
  let maxHeight = $state<number | null>(null);

  let openTimer: ReturnType<typeof setTimeout> | null = null;
  let closeTimer: ReturnType<typeof setTimeout> | null = null;

  const liveTask = $derived(orchestratorStore.taskById[item.ref_id] ?? null);
  const liveProjectName = $derived(
    liveTask?.project_id
      ? (store.projects.find((p) => p.id === liveTask.project_id)?.name ?? null)
      : null
  );
  const livePendingDecisions = $derived(
    liveTask
      ? orchestratorStore.pendingDecisions.filter((d) => d.task_id === liveTask.id).length
      : undefined
  );
  const liveArtifactCount = $derived(
    liveTask ? (orchestratorStore.artifactGroupsByTask[liveTask.id]?.length ?? 0) : undefined
  );
  const liveActivity = $derived(
    liveTask
      ? (orchestratorStore.liveActivity[liveTask.id]?.activity || liveTask.current_activity || null)
      : undefined
  );

  const preview = $derived(
    extractThreadPreviewFromContextItem(item, {
      task: liveTask,
      projectName: liveProjectName,
      pendingDecisions: livePendingDecisions,
      artifactCount: liveArtifactCount,
      liveActivity
    })
  );

  const bodyCopy = $derived.by((): { kind: 'live' | 'error' | 'summary' | 'empty'; text: string } => {
    const showsActivity =
      isLiveTaskStatus(preview.status) ||
      preview.status === 'queued' ||
      preview.status === 'ready_to_ship';
    if (showsActivity && preview.liveActivity) {
      return { kind: 'live', text: preview.liveActivity };
    }
    if (preview.status === 'failed' && preview.error) {
      return { kind: 'error', text: preview.error };
    }
    if (preview.latestSummary) {
      return { kind: 'summary', text: preview.latestSummary };
    }
    if (preview.liveActivity) {
      return { kind: 'live', text: preview.liveActivity };
    }
    if (preview.goal) {
      return { kind: 'summary', text: preview.goal };
    }
    return { kind: 'empty', text: 'No activity summary yet.' };
  });

  function badgeTone(): 'neutral' | 'accent' | 'success' | 'warning' | 'danger' {
    switch (preview.statusTone) {
      case 'live':
        return preview.mergeQueued ? 'accent' : 'success';
      case 'warn':
        return 'warning';
      case 'done':
        return 'success';
      case 'fail':
        return 'danger';
      default:
        return 'neutral';
    }
  }

  function clearTimers() {
    if (openTimer) {
      clearTimeout(openTimer);
      openTimer = null;
    }
    if (closeTimer) {
      clearTimeout(closeTimer);
      closeTimer = null;
    }
  }

  function scheduleOpen() {
    if (closeTimer) {
      clearTimeout(closeTimer);
      closeTimer = null;
    }
    if (open || openTimer) return;
    openTimer = setTimeout(() => {
      openTimer = null;
      open = true;
    }, 130);
  }

  function scheduleClose() {
    if (openTimer) {
      clearTimeout(openTimer);
      openTimer = null;
    }
    if (!open || closeTimer) return;
    closeTimer = setTimeout(() => {
      closeTimer = null;
      open = false;
    }, 140);
  }

  function openNow() {
    clearTimers();
    open = true;
  }

  function closeNow() {
    clearTimers();
    open = false;
  }

  function handleFocusOut(e: FocusEvent) {
    const next = e.relatedTarget as Node | null;
    if (next && (anchorEl?.contains(next) || panelEl?.contains(next))) return;
    scheduleClose();
  }

  function openInspector() {
    closeNow();
    if (!preview.taskId) return;
    if (onOpenThread) {
      onOpenThread(preview.taskId);
    } else {
      orchestratorStore.openTaskInspector(preview.taskId, 'activity');
    }
  }

  function handleTriggerClick(e: MouseEvent) {
    e.preventDefault();
    e.stopPropagation();
    openInspector();
  }

  function updatePosition() {
    if (!anchorEl || !panelEl) return;
    const rect = anchorEl.getBoundingClientRect();
    const pos = computeFloatingPosition(
      rect,
      { width: panelEl.offsetWidth || 320, height: panelEl.scrollHeight || 168 },
      { placement: 'top', align: 'start', offset: 8, padding: 8 }
    );
    left = pos.left;
    maxHeight = pos.maxHeight;
    if (pos.placement === 'top') {
      top = null;
      bottom = Math.max(8, Math.round(window.innerHeight - rect.top + 8));
    } else {
      top = pos.top;
      bottom = null;
    }
  }

  $effect(() => {
    if (!open) return;
    return registerEscapeLayer(layerKey, () => {
      closeNow();
      return true;
    });
  });

  $effect(() => {
    if (!open) return;
    return listenOutsideClick(
      () => [panelEl, anchorEl],
      () => closeNow()
    );
  });

  $effect(() => {
    if (!open || !anchorEl || !panelEl) return;
    updatePosition();
    const onRelayout = () => updatePosition();
    window.addEventListener('resize', onRelayout);
    window.addEventListener('scroll', onRelayout, true);
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(onRelayout) : null;
    ro?.observe(panelEl);
    ro?.observe(anchorEl);
    return () => {
      window.removeEventListener('resize', onRelayout);
      window.removeEventListener('scroll', onRelayout, true);
      ro?.disconnect();
    };
  });

  onDestroy(clearTimers);
</script>

<span bind:this={anchorEl} class="thp-anchor">
  {@render trigger({
    preview,
    open,
    onmouseenter: scheduleOpen,
    onmouseleave: scheduleClose,
    onfocus: openNow,
    onblur: handleFocusOut,
    onclick: handleTriggerClick
  })}
<!-- No whitespace before the block: it would end up in the text around the trigger. -->
</span>{#if open}
  <div
    bind:this={panelEl}
    class="thp-popover"
    role="dialog"
    aria-label={`Thread ${preview.title} preview`}
    tabindex="-1"
    style:--thread-accent={preview.accent}
    style:left="{left}px"
    style:top={top === null ? undefined : `${top}px`}
    style:bottom={bottom === null ? undefined : `${bottom}px`}
    style:max-height={maxHeight === null ? undefined : `${maxHeight}px`}
    onmouseenter={openNow}
    onmouseleave={scheduleClose}
    onfocusout={handleFocusOut}
  >
    <div class="thp-card">
      <div class="thp-meta">
        {#if preview.botId && preview.palette}
          {@const def = CREW_BOT_DEFS[preview.botId]}
          <span class="thp-bot-badge" aria-hidden="true">
            <svg viewBox="0 0 16 16" shape-rendering="crispEdges">
              {#each def.rects as rect, i (i)}
                <rect
                  x={rect.x}
                  y={rect.y}
                  width={rect.width}
                  height={rect.height}
                  fill={preview.palette[rect.ink]}
                />
              {/each}
            </svg>
          </span>
        {:else}
          <span
            class="thp-status-dot"
            class:live={preview.statusTone === 'live'}
            aria-hidden="true"
          ></span>
        {/if}

        <Badge size="xs" pill tone={badgeTone()}>
          {#if preview.mergeQueued}
            <GitMerge size={9} aria-hidden="true" />
          {/if}
          <span>{preview.statusLabel}</span>
        </Badge>

        {#if preview.botName}
          <span class="thp-bot-tag">{preview.botName}</span>
        {/if}

        {#if preview.pendingDecisions > 0}
          <Badge size="xs" variant="outline" tone="warning">
            <AlertTriangle size={9} aria-hidden="true" />
            <span>
              {preview.pendingDecisions}
              {preview.pendingDecisions === 1 ? 'decision' : 'decisions'}
            </span>
          </Badge>
        {/if}
      </div>

      <div class="thp-title" title={preview.title}>{preview.title}</div>

      {#if preview.projectName || preview.branch}
        <div class="thp-repo-row">
          {#if preview.projectName}
            <span class="thp-meta-chip" title={`Repository: ${preview.projectName}`}>
              <FolderGit2 size={11} aria-hidden="true" />
              <span>{preview.projectName}</span>
            </span>
          {/if}
          {#if preview.branch}
            <span class="thp-meta-chip mono" title={`Branch: ${preview.branch}`}>
              <GitBranch size={11} aria-hidden="true" />
              <span>{preview.branch}</span>
            </span>
          {/if}
        </div>
      {/if}

      <p
        class="thp-body"
        class:is-live={bodyCopy.kind === 'live'}
        class:is-error={bodyCopy.kind === 'error'}
        class:is-empty={bodyCopy.kind === 'empty'}
      >
        {#if bodyCopy.kind === 'live'}
          <span class="thp-live-dot" aria-hidden="true"></span>
        {/if}
        <span>{bodyCopy.text}</span>
      </p>

      <div class="thp-footer">
        {#if preview.artifactCount > 0}
          <span class="thp-foot-meta">
            <FileText size={10} aria-hidden="true" />
            <span>
              {preview.artifactCount}
              {preview.artifactCount === 1 ? 'artifact' : 'artifacts'}
            </span>
          </span>
        {:else}
          <span class="thp-foot-hint">
            {preview.existsLive || !orchestratorStore.loaded
              ? 'Click chip to inspect'
              : 'Thread removed'}
          </span>
        {/if}

        {#if preview.existsLive || !orchestratorStore.loaded}
          <button type="button" class="thp-open-btn" onclick={openInspector}>
            <span>Inspect</span>
            <ArrowUpRight size={11} aria-hidden="true" />
          </button>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .thp-anchor {
    display: inline-flex;
    align-items: center;
    min-width: 0;
    max-width: 100%;
  }

  .thp-popover {
    position: fixed;
    z-index: var(--z-popover);
    width: 320px;
    max-width: calc(100vw - 16px);
    padding: 10px 12px;
    overflow-y: auto;
    overscroll-behavior: contain;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-pop);
    color: var(--text-primary);
    outline: none;
    animation: thp-pop-in var(--dur-fast) var(--ease-out);
  }

  .thp-card {
    display: flex;
    flex-direction: column;
    gap: 7px;
    min-width: 0;
  }

  .thp-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    min-width: 0;
  }

  .thp-bot-badge {
    width: 22px;
    height: 22px;
    flex: 0 0 22px;
    border-radius: 50%;
    background: #151619;
    border: 1px solid color-mix(in srgb, var(--thread-accent) 72%, transparent);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .thp-bot-badge svg {
    width: 16px;
    height: 16px;
    display: block;
  }

  .thp-status-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--thread-accent);
  }

  .thp-status-dot.live {
    box-shadow: 0 0 6px var(--thread-accent);
    animation: thp-pulse 1.8s var(--ease-in-out) infinite;
  }

  .thp-bot-tag {
    padding: 1px 5px;
    border-radius: 3px;
    border: 1px solid color-mix(in srgb, var(--thread-accent) 52%, transparent);
    background: color-mix(in srgb, var(--thread-accent) 14%, var(--bg-surface));
    color: var(--thread-accent);
    font-family: var(--font-mono);
    font-size: 9px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    line-height: 1.3;
  }

  .thp-title {
    font-size: 13px;
    font-weight: 600;
    color: var(--text-strong);
    line-height: 1.35;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    word-break: break-word;
  }

  .thp-repo-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    min-width: 0;
  }

  .thp-meta-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 11px;
    color: var(--text-secondary);
    min-width: 0;
    max-width: 100%;
  }

  .thp-meta-chip.mono {
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: var(--text-muted);
  }

  .thp-meta-chip span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .thp-body {
    margin: 0;
    display: flex;
    align-items: flex-start;
    gap: 6px;
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-secondary);
    word-break: break-word;
    max-height: 100px;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  .thp-body.is-live {
    color: var(--text-primary);
  }

  .thp-body.is-error {
    color: var(--danger);
  }

  .thp-body.is-empty {
    color: var(--text-muted);
    font-style: italic;
  }

  .thp-live-dot {
    width: 6px;
    height: 6px;
    margin-top: 6px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--thread-accent);
    animation: thp-pulse 1.6s var(--ease-in-out) infinite;
  }

  .thp-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 6px;
    border-top: 1px solid var(--border-subtle);
  }

  .thp-foot-meta,
  .thp-foot-hint {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 11px;
    color: var(--text-muted);
  }

  .thp-open-btn {
    margin-left: auto;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 2px 7px;
    border-radius: 6px;
    border: none;
    background: var(--bg-surface);
    color: var(--accent-text);
    font-size: 11px;
    font-weight: 500;
    font-family: inherit;
    cursor: pointer;
    transition: background var(--dur-fast) var(--ease-out);
  }

  .thp-open-btn:hover {
    background: var(--bg-surface-hover);
  }

  .thp-open-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  @keyframes thp-pop-in {
    from {
      opacity: 0;
      transform: translateY(2px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  @keyframes thp-pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.35;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .thp-popover,
    .thp-status-dot.live,
    .thp-live-dot {
      animation: none;
    }
  }
</style>
