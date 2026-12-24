<script lang="ts">
  import {
    AlertTriangle,
    ChevronDown,
    ExternalLink,
    GitBranch,
    Layers,
    Link2,
    RefreshCw
  } from 'lucide-svelte';
  import type {
    ComputeSnapshot,
    TicketBatchSpawnItem,
    TicketWaveCandidate,
    TicketWaveResponse
  } from '../../types';
  import Button from '../ui/Button.svelte';
  import IconButton from '../ui/IconButton.svelte';
  import Spinner from '../ui/Spinner.svelte';
  import Switch from '../ui/Switch.svelte';

  let {
    wave,
    loading,
    spawning,
    compute,
    autopilot,
    onRefresh,
    onToggleAutopilot,
    onSpawn,
    onDismiss
  }: {
    wave: TicketWaveResponse | null;
    loading: boolean;
    spawning: boolean;
    compute: ComputeSnapshot | null;
    autopilot: boolean;
    onRefresh: () => void;
    onToggleAutopilot: () => void;
    onSpawn: (items: TicketBatchSpawnItem[], serializeRelated: boolean) => Promise<void>;
    onDismiss: () => void;
  } = $props();

  const uid = $props.id();
  const titleId = `${uid}-title`;
  const autopilotLabelId = `${uid}-autopilot-label`;
  const serializeId = `${uid}-serialize-related`;

  let selectedIds = $state<Set<string>>(new Set());
  let allowExtraIds = $state<Set<string>>(new Set());
  let serializeRelated = $state(true);
  let lastWaveSignature = '';

  const readyItems = $derived(
    (wave?.candidates ?? [])
      .filter((c) => c.readiness === 'ready')
      .toSorted((a, b) => a.priority - b.priority || b.unblock_count - a.unblock_count)
  );

  const stagedItems = $derived(
    (wave?.candidates ?? [])
      .filter((c) => c.readiness === 'staged')
      .toSorted((a, b) => a.wave - b.wave || a.priority - b.priority)
  );

  const blockedItems = $derived(
    (wave?.candidates ?? []).filter((c) => c.readiness === 'blocked_in_linear')
  );

  const heldItems = $derived((wave?.candidates ?? []).filter((c) => c.readiness === 'held'));

  const availableSlots = $derived(
    compute ? Math.max(0, compute.max_concurrent_tasks - compute.active_tasks) : 4
  );

  const slotsLabel = $derived(
    compute ? `${compute.active_tasks}/${compute.max_concurrent_tasks} slots` : '— slots'
  );

  $effect(() => {
    const candidates = wave?.candidates ?? [];
    const sig = `${wave?.fetched_at ?? ''}:${candidates.map((c) => `${c.identifier}:${c.readiness}`).join(',')}`;
    if (sig === lastWaveSignature) return;
    lastWaveSignature = sig;
    const preselectLimit = availableSlots > 0 ? Math.min(availableSlots, 4) : Math.min(readyItems.length, 4);
    selectedIds = new Set(readyItems.slice(0, preselectLimit).map((c) => c.identifier));
    allowExtraIds = new Set();
  });

  const selectedReadyCount = $derived(
    readyItems.filter((c) => selectedIds.has(c.identifier)).length
  );
  const selectedStagedCount = $derived(
    stagedItems.filter((c) => selectedIds.has(c.identifier)).length
  );
  const selectedHeldCount = $derived(
    heldItems.filter((c) => allowExtraIds.has(c.identifier)).length
  );
  const totalSelectedCount = $derived(selectedReadyCount + selectedStagedCount + selectedHeldCount);

  const primaryLabel = $derived(
    totalSelectedCount === 0
      ? 'Select tickets'
      : totalSelectedCount === 1
        ? 'Queue 1 ticket'
        : `Queue ${totalSelectedCount} tickets`
  );

  function toggleSelected(identifier: string) {
    const next = new Set(selectedIds);
    if (next.has(identifier)) next.delete(identifier);
    else next.add(identifier);
    selectedIds = next;
  }

  function toggleAllowExtra(identifier: string) {
    const next = new Set(allowExtraIds);
    if (next.has(identifier)) next.delete(identifier);
    else next.add(identifier);
    allowExtraIds = next;
  }

  function buildSpawnItems(): TicketBatchSpawnItem[] {
    const items: TicketBatchSpawnItem[] = [];
    const pushItem = (candidate: TicketWaveCandidate, allowMultiple = false) => {
      items.push({
        identifier: candidate.identifier,
        project_id: candidate.target_project_id,
        ...(allowMultiple ? { allow_multiple: true } : {})
      });
    };
    for (const c of readyItems) {
      if (selectedIds.has(c.identifier)) pushItem(c);
    }
    for (const c of stagedItems) {
      if (selectedIds.has(c.identifier)) pushItem(c);
    }
    for (const c of heldItems) {
      if (allowExtraIds.has(c.identifier)) pushItem(c, true);
    }
    return items;
  }

  async function handleSpawn() {
    if (spawning || totalSelectedCount === 0) return;
    const items = buildSpawnItems();
    if (items.length === 0) return;
    await onSpawn(items, serializeRelated);
  }

  function priorityTone(priority: number): string {
    if (priority === 1) return 'urgent';
    if (priority === 2) return 'high';
    return 'normal';
  }
</script>

<article class="deck-card ticket-wave-card" aria-labelledby={titleId}>
  <header class="card-head">
    <div class="card-head-left">
      <span class="kind-badge">
        <span class="kind-dot" aria-hidden="true"></span>
        <span>Ticket Manager</span>
      </span>
      <span class="slots-badge" class:full={Boolean(compute && availableSlots === 0)}>
        {slotsLabel}
      </span>
    </div>

    <div class="card-head-right">
      <span class="autopilot-wrap">
        <span id={autopilotLabelId} class="autopilot-label">Auto-pilot</span>
        <Switch
          size="sm"
          labelledBy={autopilotLabelId}
          checked={autopilot}
          onChange={() => onToggleAutopilot()}
        />
      </span>
      <IconButton
        ariaLabel="Refresh suggested Linear waves"
        size="xs"
        variant="ghost"
        disabled={loading}
        onclick={onRefresh}
      >
        <span class:spin={loading} class="refresh-icon">
          <RefreshCw size={12} aria-hidden="true" />
        </span>
      </IconButton>
    </div>
  </header>

  <div class="card-body">
    <div class="title-block">
      <h2 id={titleId} class="card-title">Suggested Linear wave</h2>
      {#if wave?.truncated}
        <span class="truncated-note">Showing top issues (list truncated)</span>
      {/if}
    </div>

    {#if wave?.error}
      <div class="state-banner error" role="alert">
        <AlertTriangle size={13} aria-hidden="true" />
        <span>{wave.error}</span>
      </div>
    {/if}

    {#if loading && !wave}
      <div class="empty-state" aria-live="polite">
        <Spinner size={14} />
        <span>Analyzing Linear dependencies and open threads…</span>
      </div>
    {:else if wave && !wave.configured}
      <div class="empty-state">
        <span>Connect Linear in Settings to generate suggested ticket waves.</span>
      </div>
    {:else if wave && wave.candidates.length === 0}
      <div class="empty-state">
        <span>No open Linear tickets available to queue right now.</span>
      </div>
    {:else if wave}
      <section class="wave-group" aria-label="Wave 0 ready now">
        <div class="wave-group-head">
          <h3>Wave 0 · Ready now</h3>
          <span class="group-count">{readyItems.length}</span>
        </div>
        {#if readyItems.length === 0}
          <p class="group-empty">No unblocked tickets ready to start immediately.</p>
        {:else}
          <ul class="ticket-list">
            {#each readyItems as item (item.identifier)}
              {@const checked = selectedIds.has(item.identifier)}
              <li class="ticket-row" class:selected={checked}>
                <label class="ticket-check-label">
                  <input
                    type="checkbox"
                    {checked}
                    disabled={spawning}
                    onchange={() => toggleSelected(item.identifier)}
                  />
                  <span class="ticket-main">
                    <span class="ticket-top">
                      <span class="ticket-key">{item.identifier}</span>
                      <span class="ticket-title">{item.title}</span>
                    </span>
                    <span class="ticket-meta">
                      {#if item.priority_label && item.priority > 0 && item.priority <= 4}
                        <span class="pill priority {priorityTone(item.priority)}">
                          {item.priority_label}
                        </span>
                      {/if}
                      {#if item.target_project_name}
                        <span class="pill repo">
                          <GitBranch size={9} aria-hidden="true" />
                          {item.target_project_name}
                        </span>
                      {/if}
                      {#if item.unblock_count > 0}
                        <span class="pill unblock">
                          unblocks {item.unblock_count}
                        </span>
                      {/if}
                      {#if item.related_cluster_id}
                        <span class="pill related">
                          <Link2 size={9} aria-hidden="true" />
                          related
                        </span>
                      {/if}
                      {#if item.cycle_warning}
                        <span class="pill warning">
                          <AlertTriangle size={9} aria-hidden="true" />
                          cycle
                        </span>
                      {/if}
                    </span>
                  </span>
                </label>
                {#if item.url}
                  <a
                    class="ticket-ext"
                    href={item.url}
                    target="_blank"
                    rel="noreferrer"
                    aria-label={`Open ${item.identifier} in Linear`}
                    title={`Open ${item.identifier} in Linear`}
                  >
                    <ExternalLink size={12} aria-hidden="true" />
                  </a>
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      {#if stagedItems.length > 0}
        <section class="wave-group" aria-label="Wave 1 and later auto-chained">
          <div class="wave-group-head">
            <h3>Wave 1+ · Auto-chained</h3>
            <span class="group-count">{stagedItems.length}</span>
          </div>
          <ul class="ticket-list">
            {#each stagedItems as item (item.identifier)}
              {@const checked = selectedIds.has(item.identifier)}
              <li class="ticket-row" class:selected={checked}>
                <label class="ticket-check-label">
                  <input
                    type="checkbox"
                    {checked}
                    disabled={spawning}
                    onchange={() => toggleSelected(item.identifier)}
                  />
                  <span class="ticket-main">
                    <span class="ticket-top">
                      <span class="wave-num">W{item.wave}</span>
                      <span class="ticket-key">{item.identifier}</span>
                      <span class="ticket-title">{item.title}</span>
                    </span>
                    <span class="ticket-meta">
                      {#if item.blocked_by_keys.length > 0}
                        <span class="pill waits">
                          waits for {item.blocked_by_keys.join(', ')}
                        </span>
                      {/if}
                      {#if item.related_cluster_id}
                        <span class="pill related">
                          <Link2 size={9} aria-hidden="true" />
                          related
                        </span>
                      {/if}
                      {#if item.target_project_name}
                        <span class="pill repo">
                          <GitBranch size={9} aria-hidden="true" />
                          {item.target_project_name}
                        </span>
                      {/if}
                      {#if item.cycle_warning}
                        <span class="pill warning">
                          <AlertTriangle size={9} aria-hidden="true" />
                          cycle
                        </span>
                      {/if}
                    </span>
                  </span>
                </label>
                {#if item.url}
                  <a
                    class="ticket-ext"
                    href={item.url}
                    target="_blank"
                    rel="noreferrer"
                    aria-label={`Open ${item.identifier} in Linear`}
                    title={`Open ${item.identifier} in Linear`}
                  >
                    <ExternalLink size={12} aria-hidden="true" />
                  </a>
                {/if}
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      {#if blockedItems.length > 0}
        <details class="muted-group">
          <summary class="muted-summary">
            <span class="chevron" aria-hidden="true"><ChevronDown size={12} /></span>
            <span>Blocked in Linear</span>
            <span class="group-count">{blockedItems.length}</span>
          </summary>
          <ul class="muted-list">
            {#each blockedItems as item (item.identifier)}
              <li class="muted-row">
                <span class="ticket-key">{item.identifier}</span>
                <span class="muted-title">{item.title}</span>
                {#if item.blocked_by_keys.length > 0}
                  <span class="pill waits">blocked by {item.blocked_by_keys.join(', ')}</span>
                {/if}
              </li>
            {/each}
          </ul>
        </details>
      {/if}

      {#if heldItems.length > 0}
        <details class="muted-group" open={selectedHeldCount > 0}>
          <summary class="muted-summary">
            <span class="chevron" aria-hidden="true"><ChevronDown size={12} /></span>
            <span>Held by open threads</span>
            <span class="group-count">{heldItems.length}</span>
          </summary>
          <ul class="muted-list">
            {#each heldItems as item (item.identifier)}
              {@const extraChecked = allowExtraIds.has(item.identifier)}
              <li class="held-row" class:selected={extraChecked}>
                <div class="held-info">
                  <span class="ticket-top">
                    <span class="ticket-key">{item.identifier}</span>
                    <span class="muted-title">{item.title}</span>
                  </span>
                  <span class="held-sub">
                    {item.active_thread_ids.length} open
                    {item.active_thread_ids.length === 1 ? 'thread' : 'threads'}
                  </span>
                </div>
                <label class="extra-toggle">
                  <input
                    type="checkbox"
                    checked={extraChecked}
                    disabled={spawning}
                    onchange={() => toggleAllowExtra(item.identifier)}
                  />
                  <span>Allow extra thread</span>
                </label>
              </li>
            {/each}
          </ul>
        </details>
      {/if}

      <label class="serialize-row" for={serializeId}>
        <input
          id={serializeId}
          type="checkbox"
          bind:checked={serializeRelated}
          disabled={spawning}
        />
        <Layers size={12} aria-hidden="true" />
        <span>Serialize related tickets in same repo</span>
      </label>
    {/if}
  </div>

  <footer class="card-foot">
    <Button size="sm" variant="secondary" disabled={spawning} onclick={onDismiss}>
      Dismiss
    </Button>
    <Button
      size="sm"
      variant="primary"
      loading={spawning}
      disabled={totalSelectedCount === 0 || spawning}
      onclick={() => void handleSpawn()}
    >
      {primaryLabel}
    </Button>
  </footer>
</article>

<style>
  .deck-card {
    position: relative;
    z-index: 2;
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    width: 100%;
    min-height: 0;
    max-height: 100%;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    box-shadow: var(--shadow-pop);
    overflow: hidden;
  }

  .card-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 20px;
    border-bottom: 1px solid var(--border-subtle);
    font-size: var(--text-xs);
  }

  .card-head-left,
  .card-head-right {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .kind-badge {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text-primary);
    font-weight: 600;
    letter-spacing: 0.01em;
    white-space: nowrap;
  }

  .kind-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--roger-amber);
  }

  .slots-badge {
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--bg-surface-active);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .slots-badge.full {
    background: var(--warning-soft);
    color: var(--warning);
  }

  .autopilot-wrap {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .autopilot-label {
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
  }

  .refresh-icon {
    display: inline-flex;
  }

  .refresh-icon.spin {
    animation: spin var(--dur-spin) linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .card-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 14px 20px 16px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .card-body > * {
    flex: 0 0 auto;
  }

  .title-block {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .card-title {
    margin: 0;
    color: var(--text-strong);
    font-size: var(--text-lg);
    font-weight: 600;
  }

  .truncated-note {
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .state-banner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    border-radius: var(--radius-md);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .state-banner.error {
    background: var(--danger-soft);
    border: 1px solid var(--danger-border);
    color: var(--danger);
  }

  .empty-state {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 20px 12px;
    border: 1px dashed var(--border-medium);
    border-radius: var(--radius-md);
    color: var(--text-muted);
    font-size: var(--text-sm);
    text-align: center;
  }

  .wave-group {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .wave-group-head {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .wave-group-head h3 {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.01em;
  }

  .group-count {
    padding: 0 5px;
    border-radius: 999px;
    background: var(--bg-surface-active);
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    line-height: 16px;
  }

  .group-empty {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .ticket-list,
  .muted-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .ticket-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
    padding: 7px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--bg-chat) 55%, transparent);
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .ticket-row:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
  }

  .ticket-row.selected,
  .held-row.selected {
    border-color: var(--accent-border);
    background: var(--accent-soft);
  }

  .ticket-check-label {
    flex: 1 1 auto;
    display: flex;
    align-items: flex-start;
    gap: 8px;
    min-width: 0;
    cursor: pointer;
  }

  .ticket-check-label input[type='checkbox'],
  .extra-toggle input[type='checkbox'],
  .serialize-row input[type='checkbox'] {
    margin: 2px 0 0;
    accent-color: var(--accent-color);
    cursor: pointer;
    flex: none;
  }

  .ticket-main {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .ticket-top {
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
    flex-wrap: wrap;
  }

  .wave-num {
    color: var(--accent-text);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    font-weight: 600;
  }

  .ticket-key {
    flex: none;
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .ticket-title {
    color: var(--text-primary);
    font-size: var(--text-sm);
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .ticket-meta {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .pill {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--bg-surface-active);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 500;
    line-height: 1.4;
    white-space: nowrap;
  }

  .pill.priority.urgent {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .pill.priority.high {
    background: var(--warning-soft);
    color: var(--warning);
  }

  .pill.unblock {
    background: var(--success-soft);
    color: var(--success);
  }

  .pill.related {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .pill.waits {
    color: var(--text-muted);
    font-family: var(--font-mono);
  }

  .pill.warning {
    background: var(--warning-soft);
    color: var(--warning);
  }

  .ticket-ext {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    border-radius: var(--radius-sm);
    color: var(--text-muted);
    text-decoration: none;
  }

  .ticket-ext:hover {
    background: var(--bg-surface-active);
    color: var(--text-primary);
  }

  .ticket-ext:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .muted-group {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--bg-chat) 35%, transparent);
    overflow: hidden;
  }

  .muted-summary {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 7px 10px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    list-style: none;
    user-select: none;
  }

  .muted-summary::-webkit-details-marker {
    display: none;
  }

  .muted-summary .chevron {
    display: inline-flex;
    transition: transform var(--dur-fast) var(--ease-out);
  }

  .muted-group:not([open]) .muted-summary .chevron {
    transform: rotate(-90deg);
  }

  .muted-group .muted-list {
    padding: 0 8px 8px;
  }

  .muted-row,
  .held-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 5px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
  }

  .muted-row {
    justify-content: flex-start;
    flex-wrap: wrap;
    opacity: 0.85;
  }

  .muted-title {
    color: var(--text-secondary);
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }

  .held-info {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .held-sub {
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .extra-toggle {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
  }

  .serialize-row {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    align-self: flex-start;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .serialize-row input[type='checkbox'] {
    margin: 0;
  }

  .card-foot {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 10px 20px;
    border-top: 1px solid var(--border-subtle);
  }

  @media (prefers-reduced-motion: reduce) {
    .refresh-icon.spin {
      animation: none;
    }

    .ticket-row,
    .muted-summary .chevron {
      transition: none;
    }
  }
</style>
