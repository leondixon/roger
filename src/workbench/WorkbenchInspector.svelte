<script lang="ts">
  import { ChevronDown, ChevronRight, Trash2, X } from 'lucide-svelte';
  import type { WorkbenchLogEntry } from './types';

  type FilterKind = 'all' | 'api' | 'ws' | 'action';

  interface Props {
    entries: readonly WorkbenchLogEntry[];
    onClear: () => void;
    onClose: () => void;
  }

  let { entries, onClear, onClose }: Props = $props();

  let filter = $state<FilterKind>('all');
  let expandedId = $state<number | null>(null);

  const FILTERS: ReadonlyArray<{ id: FilterKind; label: string }> = [
    { id: 'all', label: 'All' },
    { id: 'api', label: 'API' },
    { id: 'ws', label: 'WS' },
    { id: 'action', label: 'Actions' }
  ];

  let filteredEntries = $derived.by(() => {
    if (filter === 'all') return entries;
    return entries.filter((entry) => entry.kind === filter);
  });

  function formatTime(ts: number): string {
    const d = new Date(ts);
    const pad = (n: number, len = 2) => String(n).padStart(len, '0');
    return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
  }

  function formatDetail(detail: unknown): string {
    try {
      return JSON.stringify(detail, null, 2);
    } catch {
      return String(detail);
    }
  }

  function toggleRow(id: number) {
    expandedId = expandedId === id ? null : id;
  }

  function statusClass(status: number | null | undefined): string {
    if (typeof status !== 'number') return 'neutral';
    if (status >= 200 && status < 300) return 'ok';
    if (status >= 400) return 'err';
    return 'warn';
  }
</script>

<section class="wb-inspector" aria-label="Workbench event inspector">
  <div class="wb-inspector-head">
    <div class="wb-inspector-filters" role="group" aria-label="Filter events">
      {#each FILTERS as item (item.id)}
        <button
          type="button"
          class="wb-filter-pill"
          class:active={filter === item.id}
          aria-pressed={filter === item.id}
          onclick={() => (filter = item.id)}
        >
          {item.label}
        </button>
      {/each}
    </div>

    <div class="wb-inspector-actions">
      <span class="wb-inspector-count">{filteredEntries.length} event{filteredEntries.length === 1 ? '' : 's'}</span>
      <button
        type="button"
        class="wb-head-btn"
        onclick={onClear}
        disabled={entries.length === 0}
        aria-label="Clear event log"
        title="Clear event log"
      >
        <Trash2 size={13} />
        <span>Clear</span>
      </button>
      <button
        type="button"
        class="wb-head-icon-btn"
        onclick={onClose}
        aria-label="Close inspector"
        title="Close inspector"
      >
        <X size={14} />
      </button>
    </div>
  </div>

  <div class="wb-log-list" role="log" aria-live="polite">
    {#if filteredEntries.length === 0}
      <div class="wb-log-empty">No events captured yet.</div>
    {:else}
      {#each filteredEntries as entry (entry.id)}
        {@const hasDetail = entry.detail !== undefined}
        {@const isExpanded = expandedId === entry.id}
        <div class="wb-log-item">
          {#if hasDetail}
            <button
              type="button"
              class="wb-log-row expandable"
              aria-expanded={isExpanded}
              onclick={() => toggleRow(entry.id)}
            >
              <span class="wb-log-chevron" aria-hidden="true">
                {#if isExpanded}
                  <ChevronDown size={12} />
                {:else}
                  <ChevronRight size={12} />
                {/if}
              </span>
              <span class="wb-log-ts">{formatTime(entry.ts)}</span>
              <span class="wb-kind-badge kind-{entry.kind}">{entry.kind}</span>
              <span class="wb-log-summary">{entry.summary}</span>
              <span class="wb-log-meta">
                {#if entry.status !== undefined && entry.status !== null}
                  <span class="wb-status-chip {statusClass(entry.status)}">{entry.status}</span>
                {/if}
                {#if typeof entry.durationMs === 'number'}
                  <span class="wb-duration">{entry.durationMs}ms</span>
                {/if}
              </span>
            </button>
          {:else}
            <div class="wb-log-row">
              <span class="wb-log-chevron-spacer" aria-hidden="true"></span>
              <span class="wb-log-ts">{formatTime(entry.ts)}</span>
              <span class="wb-kind-badge kind-{entry.kind}">{entry.kind}</span>
              <span class="wb-log-summary">{entry.summary}</span>
              <span class="wb-log-meta">
                {#if entry.status !== undefined && entry.status !== null}
                  <span class="wb-status-chip {statusClass(entry.status)}">{entry.status}</span>
                {/if}
                {#if typeof entry.durationMs === 'number'}
                  <span class="wb-duration">{entry.durationMs}ms</span>
                {/if}
              </span>
            </div>
          {/if}

          {#if hasDetail && isExpanded}
            <pre class="wb-log-detail">{formatDetail(entry.detail)}</pre>
          {/if}
        </div>
      {/each}
    {/if}
  </div>
</section>

<style>
  .wb-inspector {
    display: flex;
    flex-direction: column;
    height: 220px;
    min-height: 140px;
    max-height: 45vh;
    background: var(--bg-sidebar);
    border-top: 1px solid var(--border-subtle);
    flex-shrink: 0;
  }

  .wb-inspector-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 12px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .wb-inspector-filters,
  .wb-inspector-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .wb-filter-pill {
    border: 1px solid var(--border-subtle);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    padding: 3px 9px;
    border-radius: 999px;
    cursor: pointer;
  }

  .wb-filter-pill:hover {
    color: var(--text-primary);
    background: var(--bg-surface-hover);
  }

  .wb-filter-pill.active {
    background: var(--accent-soft);
    border-color: var(--accent-border);
    color: var(--accent-text);
    font-weight: 500;
  }

  .wb-inspector-count {
    font-size: var(--text-xs);
    color: var(--text-muted);
    margin-right: 4px;
    font-variant-numeric: tabular-nums;
  }

  .wb-head-btn,
  .wb-head-icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    height: 24px;
    padding: 0 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .wb-head-icon-btn {
    width: 24px;
    padding: 0;
  }

  .wb-head-btn:hover:not(:disabled),
  .wb-head-icon-btn:hover {
    color: var(--text-primary);
    background: var(--bg-surface-hover);
  }

  .wb-head-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .wb-log-list {
    flex: 1;
    overflow-y: auto;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .wb-log-empty {
    padding: 20px 14px;
    color: var(--text-muted);
    font-family: var(--font-sans);
    font-size: var(--text-sm);
  }

  .wb-log-item {
    border-bottom: 1px solid var(--border-subtle);
  }

  .wb-log-row {
    width: 100%;
    display: grid;
    grid-template-columns: 16px 86px 56px minmax(0, 1fr) auto;
    align-items: center;
    gap: 8px;
    padding: 5px 12px;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
  }

  .wb-log-row.expandable {
    cursor: pointer;
  }

  .wb-log-row.expandable:hover {
    background: var(--sidebar-row-hover);
  }

  .wb-log-chevron,
  .wb-log-chevron-spacer {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 14px;
    color: var(--text-muted);
  }

  .wb-log-ts {
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .wb-kind-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 1px 5px;
    border-radius: 4px;
    font-size: var(--text-2xs);
    text-transform: uppercase;
    letter-spacing: 0.03em;
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    background: var(--bg-surface);
  }

  .wb-kind-badge.kind-api {
    color: var(--skill-blue);
    background: var(--skill-blue-bg);
    border-color: var(--skill-blue-border);
  }

  .wb-kind-badge.kind-ws {
    color: var(--merged);
    background: var(--merged-soft);
  }

  .wb-kind-badge.kind-action {
    color: var(--accent-text);
    background: var(--accent-soft);
    border-color: var(--accent-border);
  }

  .wb-kind-badge.kind-system {
    color: var(--warning);
    background: var(--warning-soft);
    border-color: var(--warning-border);
  }

  .wb-log-summary {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wb-log-meta {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-variant-numeric: tabular-nums;
  }

  .wb-status-chip {
    padding: 1px 5px;
    border-radius: 4px;
    font-size: var(--text-2xs);
  }

  .wb-status-chip.ok {
    color: var(--success);
    background: var(--success-soft);
  }

  .wb-status-chip.warn {
    color: var(--warning);
    background: var(--warning-soft);
  }

  .wb-status-chip.err {
    color: var(--danger);
    background: var(--danger-soft);
  }

  .wb-duration {
    color: var(--text-muted);
  }

  .wb-log-detail {
    margin: 0;
    padding: 8px 14px 10px 36px;
    background: var(--bg-chat);
    border-top: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    overflow-x: auto;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .wb-filter-pill:focus-visible,
  .wb-head-btn:focus-visible,
  .wb-head-icon-btn:focus-visible,
  .wb-log-row:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }
</style>
