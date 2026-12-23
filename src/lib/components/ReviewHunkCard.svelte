<script lang="ts">
  import { ArrowUpRight, ChevronDown, ChevronRight } from 'lucide-svelte';
  import { REVIEW_LEVEL_LABELS, formatCount, parseHunkPatch, splitPath } from '../changeGuide';
  import type { ReviewHunk } from '../types';
  import DiffFileBody from './DiffFileBody.svelte';

  interface Props {
    hunk: ReviewHunk;
    open: boolean;
    /** Set where the card is not already listed under its file name. */
    showPath?: boolean;
    reviewed?: boolean;
    focused?: boolean;
    onToggleOpen: () => void;
    onToggleReviewed?: () => void;
    onOpenInDiff: (path: string) => void;
  }

  let {
    hunk,
    open,
    showPath = false,
    reviewed = false,
    focused = false,
    onToggleOpen,
    onToggleReviewed,
    onOpenInDiff
  }: Props = $props();

  const uid = $props.id();
  const parts = $derived(splitPath(hunk.path));
  const line = $derived(hunk.new_start || hunk.old_start);
  const location = $derived(line ? `Line ${line}` : 'Whole file');
  const parsed = $derived(open ? parseHunkPatch(hunk.path, hunk.patch) : null);
  const tag = $derived.by(() => {
    if (hunk.verdict === 'review') return REVIEW_LEVEL_LABELS[hunk.level];
    if (hunk.verdict === 'mechanical') return 'Mechanical';
    if (hunk.verdict === 'unranked') return 'Not ranked';
    return 'Skim';
  });
</script>

<article
  class="rh-card"
  class:reviewed
  class:focused
  data-hunk-key={hunk.key}
  aria-label={`${hunk.path}, ${location}${reviewed ? ', reviewed' : ''}`}
>
  <div class="rh-head">
    <button
      type="button"
      class="rh-toggle"
      data-guide-focus
      aria-expanded={open}
      aria-controls={`${uid}-body`}
      onclick={onToggleOpen}
    >
      <span class="rh-chevron" aria-hidden="true">
        {#if open}<ChevronDown size={13} />{:else}<ChevronRight size={13} />{/if}
      </span>
      <span class={`rh-tag ${hunk.verdict === 'review' ? `level-${hunk.level}` : ''}`}>{tag}</span>
      {#if showPath}
        <span class="rh-name">{parts.name}</span>
        <span class="rh-dir">{parts.dir}</span>
      {/if}
      <span class="rh-line">{location}</span>
    </button>
    <span class="rh-delta">
      <span class="rh-add" aria-hidden="true">+{formatCount(hunk.additions)}</span>
      <span class="rh-del" aria-hidden="true">−{formatCount(hunk.deletions)}</span>
      <span class="sr-only">{hunk.additions} additions, {hunk.deletions} deletions</span>
    </span>
    {#if onToggleReviewed}
      <label class="rh-reviewed" class:checked={reviewed} title={reviewed ? 'Reviewed' : 'Mark as reviewed (v)'}>
        <input
          type="checkbox"
          checked={reviewed}
          onchange={onToggleReviewed}
          aria-label={`Mark ${hunk.path} ${location} as reviewed`}
        />
        <span class="rh-reviewed-text">Reviewed</span>
      </label>
    {/if}
    <button
      type="button"
      class="rh-icon-btn"
      onclick={() => onOpenInDiff(hunk.path)}
      aria-label={`Open ${hunk.path} in Diff`}
      title="Open in Diff"
    >
      <ArrowUpRight size={13} />
    </button>
  </div>

  {#if hunk.reason || hunk.rule || hunk.off_task}
    <div class="rh-why">
      {#if hunk.reason}<p class="rh-reason">{hunk.reason}</p>{/if}
      {#if hunk.off_task}<p class="rh-off-task">Not part of the task: {hunk.off_task}</p>{/if}
      {#if hunk.rule}<p class="rh-rule">Always shown: {hunk.rule}</p>{/if}
    </div>
  {/if}

  {#if open}
    <div id={`${uid}-body`} class="rh-body">
      {#if parsed}
        <DiffFileBody file={parsed} compact />
      {:else}
        <p class="rh-notice">Nothing to show here — open the file in Diff.</p>
      {/if}
    </div>
  {/if}
</article>

<style>
  .rh-card {
    border: 1px solid var(--diff-border);
    border-radius: 8px;
    background: var(--diff-bg);
    overflow: hidden;
    scroll-margin-top: 12px;
  }

  .rh-card.focused {
    border-color: var(--border-medium);
  }

  .rh-card.reviewed {
    background: var(--bg-surface);
  }

  .rh-head {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 32px;
    padding: 3px 6px 3px 4px;
    background: var(--diff-header-bg);
  }

  .rh-card.reviewed .rh-head {
    background: transparent;
  }

  .rh-toggle {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px;
    border-radius: 5px;
    text-align: left;
    font-size: 12px;
  }

  .rh-toggle:focus-visible,
  .rh-icon-btn:focus-visible,
  .rh-reviewed:has(:focus-visible) {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .rh-chevron {
    display: inline-flex;
    flex-shrink: 0;
    color: var(--text-muted);
  }

  .rh-tag {
    flex-shrink: 0;
    padding: 0 6px;
    border-radius: 4px;
    background: var(--bg-surface-hover);
    font-size: 10.5px;
    font-weight: 500;
    line-height: 1.6;
    color: var(--text-secondary);
  }

  .rh-tag.level-critical {
    color: var(--danger);
    background: var(--danger-soft);
  }

  .rh-tag.level-high {
    color: var(--cg-warn);
    background: var(--cg-warn-soft);
  }

  .rh-name {
    flex-shrink: 0;
    max-width: 50%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
    color: var(--text-strong);
  }

  .rh-dir {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    color: var(--text-muted);
  }

  .rh-line {
    flex-shrink: 0;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-muted);
  }

  .rh-delta {
    display: inline-flex;
    gap: 4px;
    flex-shrink: 0;
    font-family: var(--font-mono);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }

  .rh-add {
    color: var(--cg-add);
  }

  .rh-del {
    color: var(--cg-del);
  }

  .rh-reviewed {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
    padding: 2px 6px;
    border-radius: 5px;
    background: var(--bg-surface);
    font-size: 11px;
    color: var(--text-secondary);
    cursor: pointer;
    user-select: none;
  }

  .rh-reviewed.checked {
    background: var(--accent-soft);
    color: var(--text-strong);
  }

  .rh-reviewed input {
    margin: 0;
    width: 12px;
    height: 12px;
    accent-color: var(--accent-color);
    cursor: pointer;
  }

  .rh-icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    flex-shrink: 0;
    border-radius: 5px;
    color: var(--text-muted);
  }

  .rh-icon-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .rh-why {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 6px 12px;
    border-top: 1px solid var(--diff-border);
    font-size: 12px;
    line-height: 1.5;
  }

  .rh-why p {
    margin: 0;
  }

  .rh-reason {
    color: var(--text-primary);
  }

  .rh-off-task {
    color: var(--cg-warn);
  }

  .rh-rule {
    font-size: 11px;
    color: var(--text-muted);
  }

  .rh-body {
    border-top: 1px solid var(--diff-border);
  }

  .rh-notice {
    margin: 0;
    padding: 10px 12px;
    font-size: 11.5px;
    font-style: italic;
    color: var(--text-muted);
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
  }

  @container guide (max-width: 460px) {
    .rh-reviewed-text,
    .rh-delta {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip: rect(0, 0, 0, 0);
      white-space: nowrap;
    }
  }
</style>
