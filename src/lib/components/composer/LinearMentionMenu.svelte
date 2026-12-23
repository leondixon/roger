<script lang="ts">
  import { RefreshCw, Settings, Ticket } from 'lucide-svelte';
  import { Badge, Button, IconButton, Popover, Spinner } from '../ui';
  import LinearIssuePreviewCard from '../LinearIssuePreviewCard.svelte';
  import {
    issueCode,
    issueStateText,
    issueToPreviewData
  } from '../../linearMentions';
  import { store } from '../../stores/app.svelte';
  import type { LinearIssue } from '../../types';

  interface Props {
    open: boolean;
    anchorEl: HTMLElement | null;
    /** Matches the composer shell so the menu + preview span the full input width. */
    width: number;
    id: string;
    popoverKey: string;
    issues: LinearIssue[];
    query: string;
    loading: boolean;
    searching?: boolean;
    error: string | null;
    needsSetup: boolean;
    selectedIndex: number;
    optionId: (idx: number) => string;
    onSelect: (issue: LinearIssue) => void;
    onHighlight: (idx: number) => void;
    onRefresh: () => void;
    onDismiss: () => void;
  }

  let {
    open,
    anchorEl,
    width,
    id,
    popoverKey,
    issues,
    query,
    loading,
    searching = false,
    error,
    needsSetup,
    selectedIndex,
    optionId,
    onSelect,
    onHighlight,
    onRefresh,
    onDismiss
  }: Props = $props();

  let panelEl = $state<HTMLDivElement | null>(null);

  const activeIssue = $derived(issues[selectedIndex] ?? issues[0] ?? null);
  const activePreview = $derived(activeIssue ? issueToPreviewData(activeIssue) : null);
  const stacked = $derived(width > 0 && width < 520);

  $effect(() => {
    if (!open || !panelEl) return;
    panelEl
      .querySelector<HTMLElement>(`#${optionId(selectedIndex)}`)
      ?.scrollIntoView({ block: 'nearest' });
  });

  function openLinearSettings() {
    onDismiss();
    store.openSettings('integrations');
  }
</script>

<Popover
  {open}
  {anchorEl}
  {id}
  {popoverKey}
  onClose={onDismiss}
  placement="top"
  offset={8}
  role="listbox"
  ariaLabel="Linear issues"
  autofocus={false}
  minWidth={`${width}px`}
  maxWidth={`${width}px`}
  bind:panelEl
>
  <!-- Keyboard stays in the textarea (combobox); swallowing mousedown keeps focus there on click. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="mention-menu" onmousedown={(e) => e.preventDefault()}>
    <div class="mention-header">
      <span class="mention-title">
        <Ticket size={12} aria-hidden="true" />
        <span>Linear issues</span>
      </span>
      <div class="mention-header-right">
        <span class="mention-count">
          {#if loading}
            Loading…
          {:else if searching}
            Searching…
          {:else if !needsSetup && !error}
            {issues.length} {issues.length === 1 ? 'issue' : 'issues'}
          {/if}
        </span>
        {#if !needsSetup}
          <IconButton
            size="xs"
            ariaLabel="Refresh Linear issues"
            title="Refresh Linear issues"
            disabled={loading || searching}
            onclick={onRefresh}
          >
            <RefreshCw size={11} aria-hidden="true" />
          </IconButton>
        {/if}
      </div>
    </div>

    {#if needsSetup}
      <div class="mention-state" role="status">
        <p class="mention-state-title">Linear is not connected yet</p>
        <p class="mention-state-sub">
          Add your Linear API key in Settings to mention and attach issues with @.
        </p>
        <div class="mention-state-actions">
          <Button variant="primary" size="xs" onclick={openLinearSettings}>
            <Settings size={12} aria-hidden="true" />
            <span>Connect Linear</span>
          </Button>
        </div>
      </div>
    {:else if error && issues.length === 0}
      <div class="mention-state" role="status">
        <p class="mention-state-title">Couldn't load Linear issues</p>
        <p class="mention-state-sub">{error}</p>
        <div class="mention-state-actions">
          <Button variant="primary" size="xs" onclick={onRefresh} disabled={loading}>
            Retry
          </Button>
          <Button size="xs" onclick={openLinearSettings}>
            <Settings size={12} aria-hidden="true" />
            <span>Check API Key</span>
          </Button>
        </div>
      </div>
    {:else if (loading || searching) && issues.length === 0}
      <div class="mention-empty" role="status">
        <Spinner size={12} />
        <span>
          {#if query.trim()}
            Searching Linear for "@{query.trim()}"…
          {:else}
            Loading Linear issues…
          {/if}
        </span>
      </div>
    {:else if issues.length === 0}
      <div class="mention-empty" role="status">
        {#if query}
          No matching Linear issues for "@{query}"
        {:else}
          No Linear issues found
        {/if}
      </div>
    {:else}
      <div class="mention-body" class:stacked>
        <div class="mention-list">
          {#each issues as issue, idx (issue.id)}
            {@const code = issueCode(issue)}
            {@const state = issueStateText(issue)}
            <button
              type="button"
              id={optionId(idx)}
              class="mention-item"
              class:selected={idx === selectedIndex}
              role="option"
              tabindex="-1"
              aria-selected={idx === selectedIndex}
              onmouseenter={() => onHighlight(idx)}
              onclick={() => onSelect(issue)}
            >
              <span class="mention-item-code">{code}</span>
              <span class="mention-item-title">{issue.title}</span>
              {#if state}
                <Badge size="xs" pill class="mention-item-status">{state}</Badge>
              {/if}
            </button>
          {/each}
        </div>

        {#if activePreview}
          <div class="mention-preview" aria-label={`Preview of ${activePreview.code}`}>
            <LinearIssuePreviewCard
              preview={activePreview}
              compact={stacked}
            />
            <div class="mention-preview-hint">Enter or click to mention &amp; attach</div>
          </div>
        {/if}
      </div>
    {/if}
  </div>
</Popover>

<style>
  .mention-menu {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .mention-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 4px 8px 6px;
    border-bottom: 1px solid var(--border-subtle);
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .mention-title {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-weight: 500;
    color: var(--text-secondary);
  }

  .mention-header-right {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .mention-count {
    font-size: 11px;
    color: var(--text-muted);
  }

  .mention-body {
    display: grid;
    grid-template-columns: minmax(0, 1.15fr) minmax(0, 0.95fr);
    min-height: 0;
  }

  .mention-body.stacked {
    grid-template-columns: minmax(0, 1fr);
  }

  .mention-list {
    max-height: 270px;
    overflow-y: auto;
    padding: 4px 2px 2px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .mention-body.stacked .mention-list {
    max-height: 170px;
  }

  .mention-item {
    width: 100%;
    border: none;
    background: transparent;
    color: var(--text-primary);
    text-align: left;
    padding: 6px 8px;
    border-radius: 8px;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    transition: background var(--motion-fast, 120ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
  }

  .mention-item:hover,
  .mention-item.selected {
    background: var(--bg-surface-hover);
  }

  .mention-item-code {
    font-family: var(--font-mono);
    font-size: 11.5px;
    font-weight: 600;
    color: var(--accent-text);
    white-space: nowrap;
    flex-shrink: 0;
  }

  .mention-item-title {
    font-size: 12.5px;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
    flex: 1;
  }

  .mention-item :global(.mention-item-status) {
    flex-shrink: 0;
  }

  .mention-preview {
    padding: 10px 11px;
    border-left: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 8px;
    min-width: 0;
    max-height: 270px;
    overflow-y: auto;
  }

  .mention-body.stacked .mention-preview {
    border-left: none;
    border-top: 1px solid var(--border-subtle);
    padding: 8px 10px;
    max-height: 150px;
  }

  .mention-preview-hint {
    font-size: 11px;
    color: var(--text-muted);
  }

  .mention-empty {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 14px 8px;
    font-size: 12.5px;
    color: var(--text-muted);
    text-align: center;
  }

  .mention-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 5px;
    padding: 14px 12px;
    text-align: center;
  }

  .mention-state-title {
    margin: 0;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-strong);
  }

  .mention-state-sub {
    margin: 0;
    font-size: 12px;
    color: var(--text-secondary);
    max-width: 340px;
    line-height: 1.4;
  }

  .mention-state-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 4px;
  }
</style>
