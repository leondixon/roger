<script lang="ts">
  import { stripStatusRefs } from '../../markdownInline';
  import type {
    OrchPlanChangePoint,
    OrchPlanChangeSection,
    OrchPlanChangeSummaryLoad
  } from '../../types';
  import IssueLinkedText from '../IssueLinkedText.svelte';

  interface Props {
    load: OrchPlanChangeSummaryLoad;
    changes: readonly OrchPlanChangeSection[];
    previousVersion: number;
    onRetry: () => void;
  }

  let { load, changes, previousVersion, onRetry }: Props = $props();

  const KIND_LABELS: Record<OrchPlanChangePoint['kind'], string> = {
    added: 'Added',
    changed: 'Changed',
    removed: 'Removed'
  };
  const STATUS_KINDS: Record<OrchPlanChangeSection['status'], OrchPlanChangePoint['kind']> = {
    added: 'added',
    updated: 'changed',
    removed: 'removed'
  };

  const fallbackGroups = $derived(
    Object.values(STATUS_KINDS)
      .map((kind) => ({
        kind,
        sections: changes.filter((c) => STATUS_KINDS[c.status] === kind)
      }))
      .filter((group) => group.sections.length > 0)
  );
</script>

<div class="change-summary selectable" role="region" aria-label="AI summary of changes">
  {#if load.status === 'ready'}
    <h3 class="summary-headline">{load.summary.headline}</h3>
    <ul class="summary-list">
      {#each load.summary.points as point, index (index)}
        <li class="summary-row">
          <span class="summary-kind">{KIND_LABELS[point.kind]}</span>
          <span class="summary-text">{point.text}</span>
        </li>
      {/each}
    </ul>
    {#if load.summary.omitted_sections.length > 0}
      <p class="summary-note">
        Not covered, too long to include: {stripStatusRefs(load.summary.omitted_sections.join(' · '))}
      </p>
    {/if}
  {:else if load.status === 'failed' || load.status === 'no_model'}
    <p class="summary-note" role="status">
      {load.status === 'no_model'
        ? 'No AI model is set up for summaries.'
        : "Couldn't write the summary."} These sections changed:
    </p>
    <ul class="summary-list">
      {#each fallbackGroups as group (group.kind)}
        <li class="summary-row">
          <span class="summary-kind">{KIND_LABELS[group.kind]}</span>
          <ul class="summary-headings">
            {#each group.sections as change, index (index)}
              <li><IssueLinkedText text={change.section} /></li>
            {/each}
          </ul>
        </li>
      {/each}
    </ul>
    <button type="button" class="summary-retry" onclick={onRetry}>Retry</button>
  {:else}
    <div class="summary-loading" role="status">
      <p class="summary-note">Summarising what changed since v{previousVersion}…</p>
      <span class="skeleton-line" aria-hidden="true"></span>
      <span class="skeleton-line" aria-hidden="true"></span>
      <span class="skeleton-line" aria-hidden="true"></span>
    </div>
  {/if}
</div>

<style>
  .change-summary {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .summary-headline {
    margin: 0;
    color: var(--text-strong);
    font-size: var(--text-md);
    font-weight: 600;
    line-height: 1.4;
  }

  .summary-list,
  .summary-headings {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .summary-list {
    gap: 8px;
  }

  .summary-headings {
    gap: 2px;
  }

  .summary-row {
    display: grid;
    grid-template-columns: 66px minmax(0, 1fr);
    align-items: baseline;
    gap: 8px;
    color: var(--text-primary);
    font-size: var(--text-ui);
    line-height: 1.6;
  }

  .summary-kind {
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .summary-note {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    line-height: 1.5;
  }

  .summary-retry {
    align-self: flex-start;
    padding: 3px 8px;
    border: none;
    border-radius: var(--radius-sm);
    background: var(--bg-surface-active);
    color: var(--text-strong);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
  }

  .summary-retry:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .summary-loading {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .skeleton-line {
    height: 10px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface-active);
    animation: skeleton-breathe 1.6s ease-in-out infinite;
  }

  .skeleton-line:nth-of-type(1) {
    width: 82%;
  }

  .skeleton-line:nth-of-type(2) {
    width: 94%;
  }

  .skeleton-line:nth-of-type(3) {
    width: 64%;
  }

  @keyframes skeleton-breathe {
    50% {
      opacity: 0.45;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .skeleton-line {
      animation: none;
    }
  }
</style>
