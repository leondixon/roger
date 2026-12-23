<script lang="ts">
  import { tick } from 'svelte';
  import { AlertTriangle, ChevronDown, ChevronRight, CircleCheck, RefreshCw } from 'lucide-svelte';
  import { scrollBehavior } from '../stickToBottom';
  import {
    REVIEW_LEVEL_LABELS,
    buildReviewLayout,
    formatCount,
    isHunkReviewed,
    splitPath,
    stepIndex,
    toggleReviewedHunk,
    type GuideDisplayOptions
  } from '../changeGuide';
  import ReviewHunkCard from './ReviewHunkCard.svelte';
  import { Button } from './ui';
  import type { ChangeGuideResponse, ReviewHunk } from '../types';

  interface Props {
    guide: ChangeGuideResponse;
    reviewed: Set<string>;
    options: GuideDisplayOptions;
    onSetReviewed: (reviewed: string[]) => void;
    onOpenInDiff: (path: string) => void;
    /** Set when a background refresh failed; the last good guide stays on screen, marked stale. */
    refreshError?: string | null;
    onRetry?: () => void;
    onRetryRanking?: () => void;
    onGenerate?: () => void;
    generating?: boolean;
  }

  let {
    guide,
    reviewed,
    options,
    onSetReviewed,
    onOpenInDiff,
    refreshError = null,
    onRetry,
    onRetryRanking,
    onGenerate,
    generating = false
  }: Props = $props();

  let rootEl = $state<HTMLDivElement | null>(null);
  // Keyed by hunk or section, so what the reader opened survives live refreshes.
  let openOverrides = $state<Record<string, boolean>>({});
  let focusedKey = $state<string | null>(null);

  const layout = $derived(buildReviewLayout(guide.review));
  const reviewedCount = $derived(layout.toReview.filter((h) => isHunkReviewed(reviewed, h)).length);
  const reviewTotal = $derived(layout.toReview.length);
  const navKeys = $derived(
    layout.toReview.filter((h) => !isHidden(h)).map((hunk) => hunk.key)
  );
  const scopeLine = $derived(
    guide.scope === 'branch' && guide.base_ref
      ? `${guide.branch ?? 'HEAD'} ← ${guide.base_ref}`
      : `${guide.branch ?? 'working tree'} · uncommitted`
  );

  // Delegated listeners: the region is a landmark, not a control, but owns j/k/v navigation.
  $effect(() => {
    const root = rootEl;
    if (!root) return;
    root.addEventListener('keydown', handleKeydown);
    root.addEventListener('focusin', handleFocusIn);
    return () => {
      root.removeEventListener('keydown', handleKeydown);
      root.removeEventListener('focusin', handleFocusIn);
    };
  });

  function isHidden(hunk: ReviewHunk): boolean {
    return options.hideReviewed && isHunkReviewed(reviewed, hunk);
  }

  function isOpen(key: string, fallback: boolean): boolean {
    return openOverrides[key] ?? fallback;
  }

  function setOpen(key: string, open: boolean) {
    openOverrides = { ...openOverrides, [key]: open };
  }

  function toggleReviewed(hunk: ReviewHunk) {
    const next = !isHunkReviewed(reviewed, hunk);
    onSetReviewed(toggleReviewedHunk([...reviewed], hunk, guide.review.hunks));
    setOpen(hunk.key, !next);
  }

  async function focusHunk(key: string) {
    focusedKey = key;
    await tick();
    const card = rootEl?.querySelector<HTMLElement>(`[data-hunk-key="${CSS.escape(key)}"]`);
    card?.scrollIntoView({ block: 'nearest', behavior: scrollBehavior(true) });
    card?.querySelector<HTMLElement>('[data-guide-focus]')?.focus({ preventScroll: true });
  }

  function handleFocusIn(e: FocusEvent) {
    const target = e.target instanceof HTMLElement ? e.target : null;
    const key = target?.closest<HTMLElement>('[data-hunk-key]')?.dataset.hunkKey;
    if (key) focusedKey = key;
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const target = e.target instanceof HTMLElement ? e.target : null;
    if (target?.closest('textarea, [contenteditable="true"], input:not([type="checkbox"])')) return;

    // Arrow keys stay native so the guide scrolls; j/k move between changes.
    const current = focusedKey ? navKeys.indexOf(focusedKey) : -1;
    if (e.key === 'j' || e.key === 'k') {
      const next = stepIndex(current, e.key === 'j' ? 1 : -1, navKeys.length);
      if (next < 0) return;
      e.preventDefault();
      void focusHunk(navKeys[next]);
      return;
    }
    if (e.key === 'v' && focusedKey) {
      const hunk = layout.toReview.find((h) => h.key === focusedKey);
      if (!hunk) return;
      e.preventDefault();
      const wasReviewed = isHunkReviewed(reviewed, hunk);
      // Resolve the hand-off target before toggling: with "Hide reviewed" on, the toggle
      // drops this change from navKeys and current + 1 would then skip one.
      const nextKey = !wasReviewed && current >= 0 ? (navKeys[current + 1] ?? null) : null;
      toggleReviewed(hunk);
      if (nextKey) void focusHunk(nextKey);
    }
  }
</script>

{#snippet collapsedList(id: string, label: string, hunks: ReviewHunk[])}
  {@const open = isOpen(id, false)}
  <div class="cg-rest">
    <button type="button" class="cg-rest-head" aria-expanded={open} onclick={() => setOpen(id, !open)}>
      <span class="cg-chevron" aria-hidden="true">
        {#if open}<ChevronDown size={13} />{:else}<ChevronRight size={13} />{/if}
      </span>
      <span>{label}</span>
    </button>
    {#if open}
      <div class="cg-rest-list">
        {#each hunks as hunk (hunk.key)}
          <ReviewHunkCard
            {hunk}
            showPath
            open={isOpen(hunk.key, false)}
            onToggleOpen={() => setOpen(hunk.key, !isOpen(hunk.key, false))}
            {onOpenInDiff}
          />
        {/each}
      </div>
    {/if}
  </div>
{/snippet}

<div
  bind:this={rootEl}
  class="cg-root"
  role="region"
  aria-label="Review guide"
  aria-keyshortcuts="j k v Enter"
>
  {#if refreshError}
    <div class="cg-stale" role="status" title={refreshError}>
      <AlertTriangle size={12} aria-hidden="true" />
      <span>Stale — couldn't refresh</span>
      {#if onRetry}
        <span class="cg-dot" aria-hidden="true">·</span>
        <button type="button" class="cg-text-btn" onclick={onRetry}>
          <RefreshCw size={11} aria-hidden="true" />
          <span>Retry</span>
        </button>
      {/if}
      <span class="sr-only">: {refreshError}</span>
    </div>
  {/if}

  {#if guide.review.state === 'not_generated'}
    <div class="cg-empty">
      {#if guide.changed_files.length === 0}
        <CircleCheck size={22} aria-hidden="true" />
        <p class="cg-empty-title">Nothing to review</p>
      {:else}
        <p class="cg-empty-title">No review guide yet</p>
        <p class="cg-empty-sub">
          {formatCount(guide.changed_files.length)}
          {guide.changed_files.length === 1 ? 'file' : 'files'} changed.
        </p>
        <Button size="sm" variant="primary" disabled={generating} onclick={() => onGenerate?.()}>
          {generating ? 'Generating…' : 'Generate review guide'}
        </Button>
      {/if}
    </div>
  {:else}
    <header class="cg-head">
      <h2 class="cg-title">{guide.title || 'Changes'}</h2>
      <div class="cg-meta">
        <span class="cg-scope">{scopeLine}</span>
        <span class="cg-pill" class:ai={guide.review.state === 'ranked'}>
          {guide.review.state === 'ranked' ? 'AI ranked' : 'Rules only'}
        </span>
        <span>{guide.review.guide_found ? "Using this repo's review guide" : 'No review guide in this repo'}</span>
      </div>

      <!-- The built-in summary counts whole files, which would contradict the change counts below. -->
      {#if guide.source === 'ai' && guide.summary}<p class="cg-summary">{guide.summary}</p>{/if}

      {#if layout.total > 0}
        <p class="cg-count">
          <strong>{formatCount(reviewTotal)}</strong>
          <span class="cg-count-total">of {formatCount(layout.total)}</span>
          <span>{layout.total === 1 ? 'change needs' : 'changes need'} review</span>
        </p>
      {/if}

      {#if reviewTotal > 0}
        <div class="cg-progress">
          <div
            class="cg-progress-track"
            role="progressbar"
            aria-label="Review progress"
            aria-valuemin={0}
            aria-valuemax={reviewTotal}
            aria-valuenow={reviewedCount}
          >
            <div class="cg-progress-fill" style:width={`${Math.round((reviewedCount / reviewTotal) * 100)}%`}></div>
          </div>
          <span class="cg-progress-label" aria-live="polite">{reviewedCount} of {reviewTotal} reviewed</span>
        </div>
      {/if}

      {#if generating || guide.review.state === 'pending'}
        <p class="cg-status" role="status">
          <RefreshCw size={12} class="cg-spin" aria-hidden="true" />
          <span>AI is still ranking. Changes caught by the built-in rules are already shown.</span>
        </p>
      {:else if guide.review.state === 'rules_only' && onRetryRanking}
        <div class="cg-status" role="status">
          <span>AI has not ranked these changes.</span>
          <button type="button" class="cg-text-btn" onclick={onRetryRanking}>Rank with AI</button>
        </div>
      {:else if guide.review.state === 'failed'}
        <div class="cg-status warn" role="status">
          <AlertTriangle size={12} aria-hidden="true" />
          <span>AI ranking failed{guide.review.error ? `: ${guide.review.error}` : ''}</span>
          {#if onRetryRanking}
            <button type="button" class="cg-text-btn" onclick={onRetryRanking}>Retry</button>
          {/if}
        </div>
      {/if}

      {#each guide.review.guide_warnings as warning (warning)}
        <p class="cg-status warn" role="note">
          <AlertTriangle size={12} aria-hidden="true" />
          <span>Review guide: {warning}</span>
        </p>
      {/each}
    </header>

    {#if layout.total === 0}
      <div class="cg-empty">
        <CircleCheck size={22} aria-hidden="true" />
        <p class="cg-empty-title">Nothing to review</p>
        <p class="cg-empty-sub">
          {guide.scope === 'branch'
            ? `No changes between ${guide.branch ?? 'this branch'} and ${guide.base_ref ?? 'its base'}.`
            : 'The working tree is clean.'}
        </p>
      </div>
    {:else}
      {#if reviewTotal === 0 && guide.review.state !== 'pending'}
        <p class="cg-status" role="status">
          <CircleCheck size={13} aria-hidden="true" />
          <span>
            Nothing stands out as needing review{layout.unranked.length > 0 ? ' among the ranked changes' : ''}.
          </span>
        </p>
      {/if}

      {#each layout.stories as view (view.story.id)}
        {@const visibleFiles = view.files
          .map((file) => ({ path: file.path, hunks: file.hunks.filter((h) => !isHidden(h)) }))
          .filter((file) => file.hunks.length > 0)}
        <section class="cg-story" aria-labelledby={`cg-${view.story.id}`}>
          <div class="cg-story-head">
            <h3 class="cg-story-title" id={`cg-${view.story.id}`}>{view.story.title}</h3>
            <span class={`cg-pill level-${view.story.level}`}>{REVIEW_LEVEL_LABELS[view.story.level]}</span>
            <span class="cg-story-count">
              <strong>{view.reviewCount}</strong> <span class="cg-count-total">of {view.total}</span>
            </span>
          </div>
          {#if view.story.summary}<p class="cg-summary">{view.story.summary}</p>{/if}

          {#if visibleFiles.length === 0}
            <p class="cg-status"><CircleCheck size={13} aria-hidden="true" /><span>All reviewed</span></p>
          {/if}
          {#each visibleFiles as file (file.path)}
            {@const parts = splitPath(file.path)}
            <div class="cg-file">
              <p class="cg-file-path">
                <span class="cg-file-name">{parts.name}</span>
                <span class="cg-file-dir">{parts.dir}</span>
              </p>
              {#each file.hunks as hunk (hunk.key)}
                {@const done = isHunkReviewed(reviewed, hunk)}
                <ReviewHunkCard
                  {hunk}
                  reviewed={done}
                  focused={focusedKey === hunk.key}
                  open={isOpen(hunk.key, !done)}
                  onToggleOpen={() => setOpen(hunk.key, !isOpen(hunk.key, !done))}
                  onToggleReviewed={() => toggleReviewed(hunk)}
                  {onOpenInDiff}
                />
              {/each}
            </div>
          {/each}

          {#if view.rest.length > 0}
            {@render collapsedList(
              `${view.story.id}:rest`,
              `${formatCount(view.rest.length)} related low-risk ${view.rest.length === 1 ? 'change' : 'changes'}`,
              view.rest
            )}
          {/if}
        </section>
      {/each}

      {#if layout.unranked.length > 0}
        {@render collapsedList(
          'unranked',
          `Not ranked yet · ${formatCount(layout.unranked.length)}`,
          layout.unranked
        )}
      {/if}

      {#if layout.more.length > 0}
        {@render collapsedList(
          'more',
          `${formatCount(layout.more.length)} more ${layout.more.length === 1 ? 'change' : 'changes'} you can skip`,
          layout.more
        )}
      {/if}

      {#if reviewTotal > 0}
        <p class="cg-keys" aria-hidden="true">
          <kbd>j</kbd><kbd>k</kbd> move · <kbd>v</kbd> reviewed · <kbd>↵</kbd> expand
        </p>
      {/if}
    {/if}
  {/if}
</div>

<style>
  .cg-root {
    --cg-warn: #d6a24a;
    --cg-warn-soft: rgba(214, 162, 74, 0.1);
    --cg-warn-border: rgba(214, 162, 74, 0.32);
    --cg-danger-soft: rgba(229, 72, 77, 0.1);
    --cg-danger-border: rgba(229, 72, 77, 0.34);
    --cg-add: #4cb782;
    --cg-del: #eb5757;
    container-type: inline-size;
    container-name: guide;
    display: flex;
    flex-direction: column;
    gap: 18px;
    color: var(--text-primary);
  }

  :global(:root[data-theme='light']) .cg-root {
    --cg-warn: #a76a00;
    --cg-warn-soft: rgba(196, 128, 0, 0.08);
    --cg-warn-border: rgba(196, 128, 0, 0.3);
    --cg-danger-soft: rgba(205, 43, 49, 0.07);
    --cg-danger-border: rgba(205, 43, 49, 0.28);
    --cg-add: #1a7f37;
    --cg-del: #cf222e;
  }

  /* Header & summary band */
  .cg-head {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .cg-title {
    margin: 0;
    font-size: 18px;
    line-height: 1.3;
    font-weight: 600;
    letter-spacing: -0.012em;
    color: var(--text-strong);
  }

  .cg-meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .cg-scope {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 100%;
  }

  .cg-pill {
    display: inline-flex;
    align-items: center;
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--bg-surface);
    font-size: 10.5px;
    font-weight: 500;
    line-height: 1.5;
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .cg-pill.ai {
    color: var(--accent-text);
    background: var(--accent-soft);
  }

  .cg-pill.level-critical {
    color: var(--danger);
    background: var(--danger-soft);
  }

  .cg-pill.level-high {
    color: var(--cg-warn);
    background: var(--cg-warn-soft);
  }

  .cg-summary {
    margin: 0;
    font-size: 13px;
    line-height: 1.55;
    color: var(--text-secondary);
  }

  .cg-count {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 5px;
    font-size: 13px;
    color: var(--text-primary);
  }

  .cg-count strong {
    font-size: 17px;
    font-weight: 600;
    color: var(--text-strong);
    font-variant-numeric: tabular-nums;
  }

  .cg-count-total {
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .cg-progress {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .cg-progress-track {
    flex: 1;
    height: 2px;
    border-radius: 2px;
    background: var(--border-medium);
    overflow: hidden;
  }

  .cg-progress-fill {
    height: 100%;
    background: var(--accent-color);
    transition: width 220ms ease;
  }

  .cg-progress-label {
    flex-shrink: 0;
    font-size: 11px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .cg-dot {
    color: var(--text-muted);
    opacity: 0.7;
  }

  .cg-status {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .cg-status.warn {
    color: var(--text-primary);
  }

  .cg-status.warn :global(svg) {
    color: var(--cg-warn);
  }

  .cg-status :global(.cg-spin) {
    animation: cg-spin 1.2s linear infinite;
  }

  @keyframes cg-spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .cg-status :global(.cg-spin) {
      animation: none;
    }
  }

  .cg-story {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-top: 16px;
    border-top: 1px solid var(--border-subtle);
  }

  .cg-story-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .cg-story-title {
    margin: 0;
    font-size: 15px;
    line-height: 1.35;
    font-weight: 600;
    color: var(--text-strong);
  }

  .cg-story-count {
    margin-left: auto;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--text-strong);
  }

  .cg-file {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }

  .cg-file-path {
    margin: 0;
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
    font-size: 12px;
  }

  .cg-file-name {
    flex-shrink: 0;
    font-weight: 600;
    color: var(--text-strong);
  }

  .cg-file-dir {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    color: var(--text-muted);
  }

  .cg-chevron {
    display: inline-flex;
    flex-shrink: 0;
    color: var(--text-muted);
  }

  .cg-rest-head {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 6px 4px;
    border-radius: 6px;
    text-align: left;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .cg-rest-head:hover {
    background: var(--bg-surface);
    color: var(--text-secondary);
  }

  .cg-rest-head:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .cg-rest-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 4px;
  }

  /* Stale & truncation notices */
  .cg-stale {
    display: flex;
    align-items: center;
    gap: 5px;
    align-self: flex-start;
    max-width: 100%;
    padding: 3px 8px;
    border-radius: 999px;
    background: var(--cg-warn-soft);
    font-size: 11px;
    color: var(--text-primary);
  }

  .cg-stale :global(svg) {
    flex-shrink: 0;
    color: var(--cg-warn);
  }

  .cg-text-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    border-radius: 5px;
    font-size: 11px;
    font-weight: 500;
    color: var(--accent-text);
    white-space: nowrap;
  }

  .cg-text-btn:hover {
    background: var(--bg-surface-hover);
  }

  .cg-text-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }

  /* Empty state */
  .cg-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 36px 16px;
    text-align: center;
    color: var(--text-muted);
  }

  .cg-empty-title {
    margin: 4px 0 0;
    font-size: 13.5px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .cg-empty-sub {
    margin: 0;
    font-size: 12px;
  }

  .cg-keys {
    margin: 0;
    font-size: 10.5px;
    color: var(--text-muted);
    text-align: center;
  }

  .cg-keys kbd {
    display: inline-block;
    min-width: 14px;
    margin: 0 1px;
    padding: 0 3px;
    border-radius: 3px;
    background: var(--bg-surface-active);
    font-family: var(--font-mono);
    font-size: 10px;
    line-height: 1.4;
  }

</style>
