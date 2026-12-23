<script lang="ts">
  import { ChevronDown, Columns2, History, RotateCcw } from 'lucide-svelte';
  import { formatArtifactTimestamp, formatFullTimestamp } from '../../orchestratorArtifacts';
  import { listenOutsideClick } from '../../outsideClick';
  import type { OrchArtifact, OrchArtifactRevision } from '../../types';
  import { stripStatusRefs } from '../../markdownInline';

  interface Props {
    artifact: OrchArtifact;
    revisions: OrchArtifactRevision[];
    compareVersion?: number | null;
    restoring?: boolean;
    onCompare?: (version: number | null) => void;
    onRestore?: (version: number) => void;
  }

  let {
    artifact,
    revisions = [],
    compareVersion = null,
    restoring = false,
    onCompare,
    onRestore
  }: Props = $props();

  let open = $state(false);
  let containerEl = $state<HTMLDivElement | null>(null);

  const currentVersion = $derived(Math.max(1, artifact.version ?? 1));
  const authorLabel = $derived(artifact.edited_by_user ? 'You' : 'Agent');
  const sortedRevisions = $derived(
    [...revisions].sort((a, b) => b.version - a.version)
  );

  $effect(() => {
    if (!open) return;
    return listenOutsideClick(
      () => [containerEl],
      () => (open = false)
    );
  });

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && open) {
      e.stopPropagation();
      open = false;
    }
  }
</script>

<div class="rev-menu-wrap" bind:this={containerEl}>
  <button
    type="button"
    class="rev-trigger"
    class:active={open || compareVersion !== null}
    aria-haspopup="menu"
    aria-expanded={open}
    title="View revision history, compare, or restore"
    onclick={() => (open = !open)}
    onkeydown={handleKeydown}
  >
    <span class="rev-dot" class:user={artifact.edited_by_user} aria-hidden="true"></span>
    <span class="rev-text">v{currentVersion}</span>
    <span class="rev-author">{authorLabel}</span>
    <ChevronDown size={11} aria-hidden="true" />
  </button>

  {#if open}
    <div class="rev-popover" role="menu" aria-label="Artifact revisions">
      <div class="rev-pop-head">
        <History size={12} aria-hidden="true" />
        <span>Revision history</span>
        {#if compareVersion !== null && onCompare}
          <button
            type="button"
            class="rev-clear-cmp"
            onclick={() => {
              onCompare?.(null);
              open = false;
            }}
          >
            Clear diff
          </button>
        {/if}
      </div>

      <div class="rev-list">
        {#if sortedRevisions.length === 0}
          <div class="rev-empty">
            v{currentVersion} · {authorLabel}
          </div>
        {:else}
          {#each sortedRevisions as rev (rev.id)}
            {@const isCurrent = rev.version === currentVersion}
            {@const isComparing = compareVersion === rev.version}
            <div class="rev-row" class:current={isCurrent} role="none">
              <div class="rev-row-main">
                <div class="rev-row-top">
                  <span class="rev-ver">v{rev.version}</span>
                  <span class="rev-who" class:user={rev.author === 'user'}>
                    {rev.author === 'user' ? 'You' : 'Agent'}
                  </span>
                  {#if isCurrent}
                    <span class="rev-badge">Current</span>
                  {/if}
                  <time
                    class="rev-time"
                    datetime={rev.created_at}
                    title={formatFullTimestamp(rev.created_at)}
                  >
                    {formatArtifactTimestamp(rev.created_at)}
                  </time>
                </div>
                {#if rev.summary}
                  <p class="rev-summary">{stripStatusRefs(rev.summary)}</p>
                {/if}
              </div>

              {#if !isCurrent}
                <div class="rev-row-actions">
                  {#if onCompare}
                    <button
                      type="button"
                      class="rev-act"
                      class:active={isComparing}
                      role="menuitem"
                      title={`Compare v${rev.version} with v${currentVersion}`}
                      onclick={() => {
                        onCompare?.(isComparing ? null : rev.version);
                        open = false;
                      }}
                    >
                      <Columns2 size={11} aria-hidden="true" />
                      <span>{isComparing ? 'Comparing' : 'Compare'}</span>
                    </button>
                  {/if}
                  {#if onRestore}
                    <button
                      type="button"
                      class="rev-act"
                      role="menuitem"
                      disabled={restoring}
                      title={`Restore v${rev.version} as a new revision`}
                      onclick={() => {
                        onRestore?.(rev.version);
                        open = false;
                      }}
                    >
                      <RotateCcw size={11} aria-hidden="true" />
                      <span>Restore</span>
                    </button>
                  {/if}
                </div>
              {/if}
            </div>
          {/each}
        {/if}
      </div>
    </div>
  {/if}
</div>

<style>
  .rev-menu-wrap {
    position: relative;
    -webkit-app-region: no-drag;
  }

  .rev-trigger {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    white-space: nowrap;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .rev-trigger:hover,
  .rev-trigger.active {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .rev-trigger:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .rev-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent-color);
  }

  .rev-dot.user {
    background: var(--success);
  }

  .rev-text {
    font-family: var(--font-mono);
    color: var(--text-primary);
  }

  .rev-author {
    color: var(--text-muted);
  }

  .rev-popover {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    width: 280px;
    max-height: 360px;
    display: flex;
    flex-direction: column;
    background: var(--bg-elevated);
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow-pop);
    z-index: var(--z-popover);
    overflow: hidden;
  }

  .rev-pop-head {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 9px 11px;
    border-bottom: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .rev-clear-cmp {
    margin-left: auto;
    padding: 2px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--accent-text);
    font: inherit;
    font-size: var(--text-2xs);
    text-transform: none;
    letter-spacing: 0;
    cursor: pointer;
  }

  .rev-clear-cmp:hover {
    background: var(--accent-soft);
  }

  .rev-list {
    display: flex;
    flex-direction: column;
    overflow-y: auto;
    padding: 6px;
    gap: 4px;
  }

  .rev-empty {
    padding: 10px 8px;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .rev-row {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 9px;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: transparent;
  }

  .rev-row.current {
    background: var(--bg-surface);
    border-color: var(--border-subtle);
  }

  .rev-row-main {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .rev-row-top {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-xs);
  }

  .rev-ver {
    font-family: var(--font-mono);
    font-weight: 600;
    color: var(--text-strong);
  }

  .rev-who {
    color: var(--accent-text);
    font-size: var(--text-2xs);
    font-weight: 500;
  }

  .rev-who.user {
    color: var(--success);
  }

  .rev-badge {
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--bg-surface-active);
    color: var(--text-muted);
    font-size: 10px;
    font-weight: 500;
  }

  .rev-time {
    margin-left: auto;
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .rev-summary {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    line-height: 1.4;
  }

  .rev-row-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .rev-act {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
  }

  .rev-act:hover:not(:disabled),
  .rev-act.active {
    background: var(--accent-soft);
    border-color: var(--accent-border);
    color: var(--accent-text);
  }

  .rev-act:disabled {
    opacity: 0.55;
    cursor: default;
  }
</style>
