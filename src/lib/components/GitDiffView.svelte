<script module lang="ts">
  // Shared across instances so the choice follows the user between Changes, handoff and chat diffs.
  let wrapLinesPref = $state(false);
</script>

<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte';
  import {
    AlertTriangle,
    ChevronDown,
    ChevronRight,
    Copy,
    Check,
    FileCode2,
    ChevronsDownUp,
    ChevronsUpDown,
    WrapText
  } from 'lucide-svelte';
  import { computeDiffStatBlocks, parseUnifiedDiff, type ParsedDiffFile } from '../diff';
  import { scrollBehavior } from '../stickToBottom';
  import {
    DIFF_TIER_FILTERS,
    filterParsedFilesByTier,
    parsedFileKey,
    tierLabel,
    type DiffTierFilter
  } from '../changeGuide';
  import { store } from '../stores/app.svelte';
  import { filterByTurnFiles } from '../turnDiffFilter';
  import DiffFileBody from './DiffFileBody.svelte';
  import { SegmentedControl } from './ui';
  import type { SegmentedOption } from './ui';
  import type { ChangeGuideFile, GitDiffFile } from '../types';

  const TIER_FILTER_OPTIONS: SegmentedOption<DiffTierFilter>[] = DIFF_TIER_FILTERS.map((o) => ({
    value: o.id,
    label: o.label,
    title: o.hint
  }));

  interface Props {
    rawDiff: string;
    files?: GitDiffFile[];
    compact?: boolean;
    maxHeight?: string;
    reviewable?: boolean;
    /** Guide classification per path; enables tier filter and low-priority muting. */
    fileMeta?: Record<string, ChangeGuideFile>;
    /** Externally owned reviewed state (e.g. persisted guide state). */
    reviewedPaths?: Set<string>;
    onToggleReviewed?: (path: string) => void;
    /** Path to expand, scroll to and focus; the parent should clear it in `onFocusHandled`. */
    focusFilePath?: string | null;
    onFocusHandled?: () => void;
    /** Backend cut the raw diff at its size limit; files past the cut render a notice. */
    truncated?: boolean;
    /** Only render files matching these paths (e.g. the files one chat turn touched). */
    pathFilter?: string[] | null;
  }

  // Mounting hundreds of highlighted tables at once stalls the drawer; past this many files,
  // only the first few open by default and the rest wait for Expand / Expand all.
  const LARGE_DIFF_FILE_COUNT = 15;
  const LARGE_DIFF_EAGER_COUNT = 8;

  let {
    rawDiff,
    files = [],
    compact = false,
    maxHeight = '',
    reviewable = false,
    fileMeta,
    reviewedPaths,
    onToggleReviewed,
    focusFilePath = null,
    onFocusHandled,
    truncated = false,
    pathFilter = null
  }: Props = $props();

  const allParsedFiles = $derived(parseUnifiedDiff(rawDiff, files, { truncated }));
  const parsedFiles = $derived(
    pathFilter
      ? filterByTurnFiles(allParsedFiles, pathFilter, (f) => [f.newPath, f.oldPath, f.displayPath])
      : allParsedFiles
  );
  const isLargeDiff = $derived(parsedFiles.length > LARGE_DIFF_FILE_COUNT);
  const fileOrder = $derived(new Map(parsedFiles.map((f, i) => [f.id, i])));
  const hasMeta = $derived(Boolean(fileMeta) && Object.keys(fileMeta ?? {}).length > 0);
  const showReviewToggle = $derived(reviewable || Boolean(onToggleReviewed));

  let tierFilter = $state<DiffTierFilter>('all');
  let rootEl = $state<HTMLDivElement | null>(null);
  let toolbarEl = $state<HTMLDivElement | null>(null);

  let collapsedIds = $state<Record<string, boolean>>({});
  let reviewedKeys = $state<Record<string, boolean>>({});
  let copiedPath = $state<string | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | null = null;
  let toolbarHeight = $state(0);
  let scrollPadTop = $state(0);
  let toolbarStuck = $state(false);

  const uid = $props.id();
  const jumpSelectId = `gh-jump-${uid}`;
  const isBounded = $derived(Boolean(maxHeight));
  const showToolbar = $derived(showReviewToggle || isLargeDiff);
  const rootStyle = $derived(
    [
      maxHeight ? `max-height: ${maxHeight};` : '',
      !isBounded && showToolbar ? `--gh-sticky-top: ${toolbarHeight}px;` : '',
      !isBounded && scrollPadTop > 0 ? `--gh-scroll-pad-top: ${scrollPadTop}px;` : ''
    ]
      .filter(Boolean)
      .join(' ') || undefined
  );

  function findVerticalScrollParent(el: HTMLElement | null): HTMLElement | null {
    let parent = el?.parentElement ?? null;
    while (parent) {
      const overflowY = getComputedStyle(parent).overflowY;
      if (overflowY === 'auto' || overflowY === 'scroll' || overflowY === 'overlay') {
        return parent;
      }
      parent = parent.parentElement;
    }
    return null;
  }

  $effect(() => {
    const root = rootEl;
    const toolbar = toolbarEl;
    if (isBounded || !root || typeof window === 'undefined') {
      scrollPadTop = 0;
      toolbarStuck = false;
      return;
    }

    const scrollParent = findVerticalScrollParent(root);

    const updateStuck = () => {
      if (!scrollParent || !toolbar) {
        toolbarStuck = false;
        return;
      }
      const spRect = scrollParent.getBoundingClientRect();
      const tbRect = toolbar.getBoundingClientRect();
      toolbarStuck =
        scrollParent.scrollTop > 0 && tbRect.top <= spRect.top + scrollParent.clientTop + 1;
    };

    const updateMetrics = () => {
      if (toolbar) {
        const h = toolbar.getBoundingClientRect().height;
        toolbarHeight = h > 0 ? Math.floor(h) : 0;
      } else {
        toolbarHeight = 0;
      }
      if (scrollParent) {
        const rawPad = Number.parseFloat(getComputedStyle(scrollParent).paddingTop) || 0;
        scrollPadTop = rawPad > 0 ? Math.ceil(rawPad) : 0;
      } else {
        scrollPadTop = 0;
      }
      updateStuck();
    };

    updateMetrics();

    scrollParent?.addEventListener('scroll', updateStuck, { passive: true });
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(updateMetrics) : null;
    if (ro) {
      if (toolbar) ro.observe(toolbar);
      if (scrollParent) ro.observe(scrollParent);
    }

    return () => {
      scrollParent?.removeEventListener('scroll', updateStuck);
      ro?.disconnect();
    };
  });

  onDestroy(() => {
    if (copyTimer) clearTimeout(copyTimer);
  });

  function bodyId(file: ParsedDiffFile): string {
    return `${uid}-${file.id}-body`;
  }

  const reviewedCount = $derived(parsedFiles.filter((f) => isReviewed(f)).length);
  const allCollapsed = $derived(
    parsedFiles.length > 0 && parsedFiles.every((f) => isCollapsed(f))
  );
  const allExpanded = $derived(parsedFiles.every((f) => !isCollapsed(f)));

  function setAllCollapsed(collapsed: boolean) {
    collapsedIds = Object.fromEntries(parsedFiles.map((f) => [f.id, collapsed]));
  }

  function fileToggleEl(fileId: string): HTMLButtonElement | null {
    const card = rootEl?.querySelector<HTMLElement>(`[data-diff-file-id="${CSS.escape(fileId)}"]`);
    return card?.querySelector<HTMLButtonElement>('.gh-file-toggle') ?? null;
  }

  function focusFile(fileId: string) {
    const toggle = fileToggleEl(fileId);
    if (!toggle) return;
    toggle.closest('.gh-file-card')?.scrollIntoView({ block: 'start', behavior: scrollBehavior(true) });
    toggle.focus({ preventScroll: true });
  }

  async function jumpToFile(e: Event & { currentTarget: HTMLSelectElement }) {
    const select = e.currentTarget;
    const fileId = select.value;
    // Snap back to the placeholder so picking the same file again still fires `change`.
    select.value = '';
    if (!fileId) return;
    const file = parsedFiles.find((f) => f.id === fileId);
    if (file && isCollapsed(file)) toggleFile(file);
    await tick();
    focusFile(fileId);
  }

  function currentFileIndex(): number {
    const active = document.activeElement;
    if (!(active instanceof Element)) return -1;
    const id = active.closest<HTMLElement>('[data-diff-file-id]')?.dataset.diffFileId;
    return id ? visibleFiles.findIndex((f) => f.id === id) : -1;
  }

  function isTypingTarget(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    if (target.isContentEditable) return true;
    if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return true;
    return target instanceof HTMLInputElement && target.type !== 'checkbox';
  }

  function handleRootKeydown(e: KeyboardEvent) {
    if (!reviewable || visibleFiles.length === 0) return;
    if (e.key !== 'j' && e.key !== 'k') return;
    if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey || e.defaultPrevented) return;
    if (isTypingTarget(e.target)) return;
    e.preventDefault();
    const current = currentFileIndex();
    const next =
      e.key === 'j'
        ? Math.min(visibleFiles.length - 1, current + 1)
        : Math.max(0, current === -1 ? 0 : current - 1);
    focusFile(visibleFiles[next].id);
  }

  const reviewedSet = $derived(
    reviewedPaths ??
      new Set(
        Object.entries(reviewedKeys)
          .filter(([, v]) => v)
          .map(([k]) => k)
      )
  );

  const visibleFiles = $derived(
    hasMeta && fileMeta
      ? filterParsedFilesByTier(parsedFiles, fileMeta, tierFilter, reviewedSet)
      : parsedFiles
  );
  const hiddenCount = $derived(parsedFiles.length - visibleFiles.length);

  function metaFor(file: ParsedDiffFile): ChangeGuideFile | undefined {
    if (!fileMeta) return undefined;
    return fileMeta[parsedFileKey(file)] ?? fileMeta[file.oldPath];
  }

  function isReviewed(file: ParsedDiffFile): boolean {
    return reviewedSet.has(parsedFileKey(file));
  }

  function toggleReviewed(file: ParsedDiffFile) {
    const key = parsedFileKey(file);
    const nextReviewed = !isReviewed(file);
    if (onToggleReviewed) {
      onToggleReviewed(key);
    } else {
      reviewedKeys = { ...reviewedKeys, [key]: nextReviewed };
    }
    collapsedIds = { ...collapsedIds, [file.id]: nextReviewed };
  }

  function defaultCollapsed(file: ParsedDiffFile): boolean {
    const meta = metaFor(file);
    if (meta?.tier === 'low_priority') return true;
    if (meta?.tier === 'skim' && isReviewed(file)) return true;
    return isLargeDiff && (fileOrder.get(file.id) ?? 0) >= LARGE_DIFF_EAGER_COUNT;
  }

  function isCollapsed(file: ParsedDiffFile): boolean {
    return collapsedIds[file.id] ?? defaultCollapsed(file);
  }

  function toggleFile(file: ParsedDiffFile) {
    collapsedIds = { ...collapsedIds, [file.id]: !isCollapsed(file) };
  }

  $effect(() => {
    const path = focusFilePath;
    if (!path) return;
    const target = parsedFiles.find((f) => f.newPath === path || f.oldPath === path || f.displayPath === path);
    if (!target) return;
    untrack(() => {
      if (!visibleFiles.includes(target)) tierFilter = 'all';
      collapsedIds = { ...collapsedIds, [target.id]: false };
      // One-shot request: once consumed, later re-parses (e.g. a Reviewed toggle) must not re-expand or re-scroll.
      onFocusHandled?.();
    });
    void tick().then(() => {
      const card = rootEl?.querySelector<HTMLElement>(`[data-diff-file-id="${CSS.escape(target.id)}"]`);
      card?.scrollIntoView({ block: 'start', behavior: scrollBehavior(true) });
      card?.querySelector<HTMLButtonElement>('.gh-file-toggle')?.focus({ preventScroll: true });
    });
  });

  function splitDirAndName(file: ParsedDiffFile): { dir: string; name: string } {
    // Renames display as "old → new"; the header leads with the destination's name.
    const path = file.isDeleted ? file.oldPath : file.newPath || file.displayPath;
    const idx = path.lastIndexOf('/');
    if (idx === -1) return { dir: '', name: path };
    return {
      dir: path.slice(0, idx),
      name: path.slice(idx + 1)
    };
  }

  function statusBadge(file: ParsedDiffFile): { label: string; kind: string } | null {
    if (file.status === '??' || file.status === '?') {
      return { label: 'Untracked', kind: 'add' };
    }
    if (file.isNew || file.status === 'A') {
      return { label: 'Added', kind: 'add' };
    }
    if (file.isDeleted || file.status === 'D') {
      return { label: 'Deleted', kind: 'del' };
    }
    if (file.isRenamed || file.status === 'R') {
      return { label: 'Renamed', kind: 'ren' };
    }
    return null;
  }

  async function copyFilePath(path: string, event: MouseEvent) {
    event.stopPropagation();
    try {
      await navigator.clipboard.writeText(path);
      copiedPath = path;
      if (copyTimer) clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        copiedPath = null;
      }, 1400);
    } catch (e) {
      const reason = e instanceof Error && e.message ? `: ${e.message}` : '';
      store.showToast(`Couldn't copy path${reason}`, { variant: 'error' });
    }
  }
</script>

<!-- j/k bubble up from the focused file controls; this is a keyboard shortcut scope, not a widget. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  bind:this={rootEl}
  class="gh-diff-root"
  class:compact
  class:bounded={isBounded}
  style={rootStyle}
  onkeydown={handleRootKeydown}
>
  {#if hasMeta}
    <div class="gh-filter-bar">
      <SegmentedControl
        options={TIER_FILTER_OPTIONS}
        value={tierFilter}
        onChange={(v) => (tierFilter = v)}
        ariaLabel="Filter files by review priority"
        role="group"
        size="xs"
      />
      {#if hiddenCount > 0}
        <span class="gh-filter-hidden" aria-live="polite">{hiddenCount} hidden</span>
      {/if}
    </div>
    {#if visibleFiles.length === 0}
      <p class="gh-filter-empty">Nothing left to review here. Switch to <strong>All</strong> to see every file.</p>
    {/if}
  {/if}

  {#if showToolbar && visibleFiles.length > 0}
    <div
      bind:this={toolbarEl}
      class="gh-review-toolbar"
      class:stuck={toolbarStuck}
      role="group"
      aria-label="Diff review"
    >
      {#if showReviewToggle}
      <div class="gh-review-progress">
        <span class="gh-review-count" aria-hidden="true">
          {reviewedCount} / {parsedFiles.length} reviewed
        </span>
        <div
          class="gh-review-bar"
          role="progressbar"
          aria-label="Files reviewed"
          aria-valuemin={0}
          aria-valuemax={parsedFiles.length}
          aria-valuenow={reviewedCount}
          aria-valuetext={`${reviewedCount} of ${parsedFiles.length} files reviewed`}
        >
          <span
            class="gh-review-bar-fill"
            style:width={`${(reviewedCount / parsedFiles.length) * 100}%`}
          ></span>
        </div>
      </div>
      {/if}

      {#if truncated}
        <span class="gh-truncated-chip" role="status" title="The diff exceeded the 200 KB display limit">
          <AlertTriangle size={11} aria-hidden="true" />
          <span>Truncated at 200 KB</span>
        </span>
      {/if}

      <div class="gh-review-actions">
        <label for={jumpSelectId} class="sr-only">Jump to file</label>
        <select
          id={jumpSelectId}
          class="gh-jump-select"
          value=""
          onchange={(e) => void jumpToFile(e)}
          title="Jump to file (j / k for next / previous)"
        >
          <option value="" disabled>Jump to file…</option>
          {#each visibleFiles as file (file.id)}
            <option value={file.id}>
              {isReviewed(file) ? '✓ ' : ''}{file.displayPath} (+{file.additions} −{file.deletions})
            </option>
          {/each}
        </select>
        <button
          type="button"
          class="gh-tool-btn"
          onclick={() => setAllCollapsed(true)}
          disabled={allCollapsed}
          aria-label="Collapse all files"
          title="Collapse all files"
        >
          <ChevronsDownUp size={12} aria-hidden="true" />
          <span>Collapse all</span>
        </button>
        <button
          type="button"
          class="gh-tool-btn"
          onclick={() => setAllCollapsed(false)}
          disabled={allExpanded}
          aria-label="Expand all files"
          title="Expand all files"
        >
          <ChevronsUpDown size={12} aria-hidden="true" />
          <span>Expand all</span>
        </button>
        <button
          type="button"
          class="gh-tool-btn"
          aria-pressed={wrapLinesPref}
          aria-label="Wrap lines"
          onclick={() => (wrapLinesPref = !wrapLinesPref)}
          title="Wrap long lines instead of scrolling horizontally"
        >
          <WrapText size={12} aria-hidden="true" />
          <span>Wrap lines</span>
        </button>
      </div>
      {#if reviewable}
        <p class="sr-only">Press j or k to move to the next or previous file.</p>
      {/if}
    </div>
  {/if}

  <div class="gh-file-list">
  {#each visibleFiles as file (file.id)}
    {@const collapsed = isCollapsed(file)}
    {@const reviewed = showReviewToggle && isReviewed(file)}
    {@const meta = metaFor(file)}
    {@const quiet = meta?.tier === 'low_priority'}
    {@const badge = statusBadge(file)}
    {@const blocks = computeDiffStatBlocks(file.additions, file.deletions)}
    {@const parts = splitDirAndName(file)}
    <section
      class="gh-file-card"
      class:reviewed
      class:collapsed
      class:quiet
      class:skim={meta?.tier === 'skim'}
      data-diff-file-id={file.id}
      aria-label={`Diff for ${file.displayPath}`}
    >
      <header class="gh-file-header" class:collapsed>
        <button
          type="button"
          class="gh-file-toggle"
          aria-expanded={!collapsed}
          aria-controls={bodyId(file)}
          aria-label={collapsed
            ? `Expand diff for ${file.displayPath}`
            : `Collapse diff for ${file.displayPath}`}
          onclick={() => toggleFile(file)}
        >
          <span class="gh-chevron" aria-hidden="true">
            {#if collapsed}
              <ChevronRight size={13} />
            {:else}
              <ChevronDown size={13} />
            {/if}
          </span>
          <span class="gh-file-icon" aria-hidden="true">
            <FileCode2 size={13} />
          </span>
          <span class="gh-file-path selectable" title={file.displayPath}>
            <span class="gh-file-name">{parts.name}</span>
            {#if parts.dir}<span class="gh-file-dir"><bdi dir="ltr">{parts.dir}</bdi></span>{/if}
          </span>
          {#if badge}
            <span class={`gh-status-pill ${badge.kind}`}>{badge.label}</span>
          {/if}
          {#if meta && meta.tier !== 'must_review'}
            <span class="gh-tier-hint" title={meta.reason || tierLabel(meta.tier)}>
              {tierLabel(meta.tier)}{#if meta.reason}<span class="gh-tier-reason">&nbsp;· {meta.reason}</span>{/if}
            </span>
          {/if}
        </button>

        <div class="gh-file-meta">
          {#if file.additions > 0 || file.deletions > 0}
            <span class="gh-diffstat">
              <span class="sr-only">{file.additions} additions, {file.deletions} deletions</span>
              {#if file.additions > 0}
                <span class="gh-stat-add" aria-hidden="true">+{file.additions}</span>
              {/if}
              {#if file.deletions > 0}
                <span class="gh-stat-del" aria-hidden="true">−{file.deletions}</span>
              {/if}
              <span class="gh-stat-blocks" aria-hidden="true">
                {#each blocks as block}
                  <span class={`gh-stat-block ${block}`}></span>
                {/each}
              </span>
            </span>
          {/if}

          {#if showReviewToggle}
            <label
              class="gh-reviewed-toggle"
              class:checked={reviewed}
              title={reviewed ? 'Marked as reviewed' : 'Mark file as reviewed'}
            >
              <input
                type="checkbox"
                class="gh-reviewed-checkbox"
                checked={reviewed}
                onchange={() => toggleReviewed(file)}
                aria-label={`Mark ${file.displayPath} as reviewed`}
              />
              <span class="gh-reviewed-text">Reviewed</span>
            </label>
          {/if}

          <button
            type="button"
            class="gh-copy-btn"
            onclick={(e) => void copyFilePath(file.newPath || file.displayPath, e)}
            aria-label={`Copy path ${file.displayPath}`}
            title="Copy file path"
          >
            {#if copiedPath === (file.newPath || file.displayPath)}
              <Check size={12} />
            {:else}
              <Copy size={12} />
            {/if}
          </button>
        </div>
      </header>

      {#if !collapsed}
        <div id={bodyId(file)} class="gh-file-body">
          <DiffFileBody {file} {compact} wrapLines={wrapLinesPref} />
          {#if file.truncated && file.hunks.length > 0}
            <p class="gh-file-truncated">
              <AlertTriangle size={11} aria-hidden="true" />
              Diff truncated at the 200 KB limit — later lines of this file are not shown.
            </p>
          {/if}
        </div>
      {/if}
    </section>
  {/each}
  </div>
</div>

<style>
  .gh-diff-root {
    container-type: inline-size;
    container-name: ghdiff;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .gh-diff-root.bounded {
    overflow: hidden;
  }

  .gh-file-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .gh-diff-root.compact .gh-file-list {
    gap: 6px;
  }

  .gh-diff-root.bounded .gh-file-list {
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
  }

  .gh-diff-root.bounded .gh-filter-bar {
    flex-shrink: 0;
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

  .gh-truncated-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--warning-soft);
    color: var(--warning);
    font-size: 10.5px;
    font-weight: 600;
    white-space: nowrap;
  }

  .gh-file-truncated {
    display: flex;
    align-items: center;
    gap: 5px;
    margin: 0;
    padding: 6px 12px;
    border-top: 1px solid var(--warning-border);
    background: var(--warning-soft);
    color: var(--text-primary);
    font-size: 11px;
  }

  .gh-file-truncated :global(svg) {
    flex-shrink: 0;
    color: var(--warning);
  }

  .gh-diff-root.compact {
    gap: 6px;
  }

  .gh-filter-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .gh-filter-hidden {
    font-size: 11px;
    color: var(--text-muted);
  }

  .gh-filter-empty {
    margin: 8px 0;
    font-size: 12px;
    color: var(--text-muted);
    text-align: center;
  }

  /* Low-priority files read as tertiary until the reviewer reaches for them. */
  .gh-file-card.quiet {
    opacity: 0.66;
    transition: opacity 140ms ease;
  }

  .gh-file-card.skim:not(:hover):not(:focus-within) {
    opacity: 0.86;
  }

  .gh-file-card.quiet:hover,
  .gh-file-card.quiet:focus-within,
  .gh-file-card.quiet:not(.collapsed) {
    opacity: 1;
  }

  .gh-tier-hint {
    flex-shrink: 1;
    min-width: 0;
    font-size: 10.5px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .gh-tier-reason {
    color: var(--text-muted);
  }

  .gh-review-toolbar {
    position: sticky;
    top: calc(-1 * var(--gh-scroll-pad-top, 0px));
    z-index: 2;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px 10px;
    padding: 6px 8px;
    border-bottom: 1px solid transparent;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    box-shadow: 0 4px 10px -6px rgba(0, 0, 0, 0.45);
  }

  .gh-review-toolbar.stuck {
    border-radius: 0;
    border-bottom-color: var(--diff-border);
    box-shadow:
      0 -2px 0 0 var(--bg-surface),
      0 4px 10px -6px rgba(0, 0, 0, 0.45);
  }

  .gh-diff-root.bounded .gh-review-toolbar {
    position: static;
    flex-shrink: 0;
    box-shadow: none;
  }

  .gh-review-progress {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1 1 120px;
  }

  .gh-review-count {
    font-size: 11.5px;
    font-weight: 500;
    color: var(--text-secondary);
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .gh-review-bar {
    flex: 1;
    min-width: 40px;
    height: 4px;
    border-radius: 999px;
    background: var(--border-medium);
    overflow: hidden;
  }

  .gh-review-bar-fill {
    display: block;
    height: 100%;
    background: var(--success);
    border-radius: inherit;
    transition: width 160ms ease;
  }

  .gh-review-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .gh-jump-select {
    max-width: 150px;
    min-width: 0;
    height: 24px;
    padding: 0 6px;
    border-radius: var(--radius-sm);
    border: none;
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: 11px;
  }

  .gh-tool-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 7px;
    border-radius: var(--radius-sm);
    border: 1px solid transparent;
    background: transparent;
    color: var(--text-secondary);
    font-size: 11px;
    white-space: nowrap;
    cursor: pointer;
  }

  .gh-tool-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .gh-tool-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .gh-jump-select:focus-visible,
  .gh-tool-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  @media (prefers-reduced-motion: reduce) {
    .gh-review-bar-fill {
      transition: none;
    }
  }

  .gh-file-card {
    /* Clears the sticky review toolbar when jumping to a file. */
    scroll-margin-top: calc(var(--gh-sticky-top, 0px) + 8px);
    border-radius: 8px;
    background: var(--diff-bg);
    /* clip (not hidden) keeps rounded corners without becoming the sticky header's scroll container. */
    overflow: clip;
  }

  .gh-diff-root.bounded .gh-file-card {
    scroll-margin-top: 8px;
  }

  .gh-file-header {
    position: sticky;
    top: calc(var(--gh-sticky-top, 0px) - var(--gh-scroll-pad-top, 0px));
    z-index: 1;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 8px;
    background: var(--diff-header-bg);
    border-bottom: 1px solid var(--diff-border);
    min-height: 32px;
  }

  .gh-diff-root.bounded .gh-file-header {
    top: 0;
  }

  .gh-file-header.collapsed {
    border-bottom-color: transparent;
  }

  /* Sticky headers must stay opaque, so reviewed files dim their filename rather than the header. */
  .gh-file-card.reviewed .gh-file-name {
    color: var(--text-secondary);
    font-weight: 500;
  }

  .gh-file-toggle {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    flex: 1;
    text-align: left;
    color: var(--text-primary);
    border-radius: 4px;
    padding: 1px 2px;
  }

  .gh-file-toggle:hover {
    color: var(--text-strong);
  }

  .gh-file-toggle:focus-visible,
  .gh-copy-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .gh-chevron,
  .gh-file-icon {
    display: inline-flex;
    align-items: center;
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .gh-file-path {
    display: flex;
    align-items: baseline;
    gap: 6px;
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.3;
    white-space: nowrap;
    min-width: 0;
  }

  /* Filename never truncates before the directory; the directory loses its leading segments first. */
  .gh-file-name {
    flex-shrink: 0;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text-strong);
    font-weight: 600;
  }

  .gh-file-dir {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    direction: rtl;
    text-align: left;
    font-size: 10.5px;
    color: var(--text-secondary);
  }

  .gh-status-pill {
    flex-shrink: 0;
    font-size: 10px;
    font-weight: 600;
    padding: 1px 5px;
    border-radius: 999px;
    line-height: 1.3;
    letter-spacing: 0.01em;
  }

  .gh-status-pill.add {
    background: var(--success-soft);
    color: var(--success);
  }

  .gh-status-pill.del {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .gh-status-pill.ren {
    background: var(--diff-hunk-bg);
    color: var(--diff-hunk-color);
  }

  .gh-file-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .gh-diffstat {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 600;
  }

  .gh-stat-add {
    color: var(--success);
  }

  .gh-stat-del {
    color: var(--diff-del-sign);
  }

  .gh-stat-blocks {
    display: inline-flex;
    align-items: center;
    gap: 1.5px;
    margin-left: 2px;
  }

  .gh-stat-block {
    width: 6px;
    height: 6px;
    border-radius: 1.5px;
  }

  .gh-stat-block.add {
    background: var(--success);
  }

  .gh-stat-block.del {
    background: var(--diff-del-sign);
  }

  .gh-stat-block.neutral {
    background: rgba(255, 255, 255, 0.14);
  }

  .gh-reviewed-toggle {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 6px;
    border-radius: 5px;
    border: none;
    background: var(--bg-surface);
    color: var(--text-secondary);
    font-size: 11px;
    font-weight: 500;
    line-height: 1.2;
    cursor: pointer;
    user-select: none;
    transition: background 120ms ease, color 120ms ease;
  }

  .gh-reviewed-toggle:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .gh-reviewed-toggle.checked {
    background: var(--accent-soft);
    color: var(--text-strong);
  }

  .gh-reviewed-toggle:has(:focus-visible) {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .gh-reviewed-checkbox {
    margin: 0;
    width: 12px;
    height: 12px;
    accent-color: var(--accent-color);
    cursor: pointer;
  }

  .gh-copy-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    border-radius: 5px;
    color: var(--text-secondary);
    transition: background 120ms ease, color 120ms ease;
  }

  .gh-copy-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  :global(:root[data-theme='light']) .gh-stat-block.neutral {
    background: rgba(0, 0, 0, 0.12);
  }

  .gh-tool-btn[aria-pressed='true'] {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  /* Narrow drawers: drop secondary chrome so the filename and diffstat keep their room. */
  @container ghdiff (max-width: 420px) {
    .gh-stat-blocks,
    .gh-tier-hint,
    .gh-file-icon {
      display: none;
    }

    .gh-reviewed-text {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip: rect(0, 0, 0, 0);
      white-space: nowrap;
    }

    .gh-file-header {
      gap: 4px;
      padding: 4px 6px;
    }

    .gh-file-meta {
      gap: 4px;
    }

    .gh-tool-btn span {
      display: none;
    }
  }
</style>
