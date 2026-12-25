<script lang="ts">
  import { RefreshCw } from 'lucide-svelte';
  import type {
    ProviderUsageSummary,
    UsagePacing,
    UsageProviderId,
    UsageTone,
    UsageWindowSplit
  } from '../../providerUsage';
  import BrandLogo from '../BrandLogo.svelte';
  import Button from '../ui/Button.svelte';
  import Popover from '../ui/Popover.svelte';

  let {
    items,
    claudeLoading,
    antigravityLoading,
    onRefresh,
    onOpenSettings
  }: {
    items: ProviderUsageSummary[];
    claudeLoading: boolean;
    antigravityLoading: boolean;
    onRefresh: (id: UsageProviderId) => void;
    onOpenSettings: () => void;
  } = $props();

  const uid = $props.id();
  const popoverId = `${uid}-usage-popover`;

  let activeId = $state<UsageProviderId | null>(null);
  let chipEls = $state<Partial<Record<UsageProviderId, HTMLButtonElement | null>>>({});

  const activeItem = $derived(activeId ? (items.find((item) => item.id === activeId) ?? null) : null);
  const activeAnchorEl = $derived(activeId ? (chipEls[activeId] ?? null) : null);
  const activeLoading = $derived(
    activeId === 'claude' ? claudeLoading : activeId === 'antigravity' ? antigravityLoading : false
  );

  $effect(() => {
    if (activeId && !items.some((item) => item.id === activeId)) {
      activeId = null;
    }
  });

  function toggleProvider(id: UsageProviderId) {
    activeId = activeId === id ? null : id;
  }

  function closePopover(restoreFocus = false) {
    const prevId = activeId;
    activeId = null;
    if (restoreFocus && prevId) {
      chipEls[prevId]?.focus();
    }
  }

  function handleRefreshClick() {
    if (!activeItem || activeLoading) return;
    onRefresh(activeItem.id);
  }

  function handleOpenSettings() {
    activeId = null;
    onOpenSettings();
  }

  function chipValueText(item: ProviderUsageSummary): string {
    if (item.state === 'ready' && item.headlinePct !== null) return `${item.headlinePct}%`;
    if (item.state === 'loading') return '…';
    return '—';
  }

  function chipAriaLabel(item: ProviderUsageSummary): string {
    if (item.state === 'ready' && item.windows.length > 0) {
      return `${item.label} usage: ${item.windows.map((w) => `${w.label} ${w.pct}% left`).join(', ')}`;
    }
    if (item.state === 'loading') return `${item.label} usage: checking`;
    if (item.state === 'error') return `${item.label} usage: unavailable`;
    return `${item.label} usage: not synced yet`;
  }

  function splitTitle(split: UsageWindowSplit): string {
    if (split.pacing) return `${split.label}: ${split.pacing.summary}`;
    return `${split.label}: ${split.pct}% left`;
  }

  function chipTitle(item: ProviderUsageSummary): string {
    if (item.state === 'ready' && item.windows.length > 0) {
      const parts = item.windows.map((w) =>
        w.pacing ? `${w.label} ${w.pacing.summary}` : `${w.label} ${w.pct}% left`
      );
      return `${item.label} usage: ${parts.join(' · ')}`;
    }
    return chipAriaLabel(item);
  }
</script>

{#snippet usageTrack(
  brand: 'claude' | 'gemini',
  tone: UsageTone,
  remainingPct: number,
  pacing: UsagePacing | null
)}
  {@const overGapWidth =
    pacing && pacing.status === 'over' && pacing.expectedRemainingPct > remainingPct
      ? pacing.expectedRemainingPct - remainingPct
      : 0}
  <span class="usage-track" aria-hidden="true">
    <span class="usage-fill {brand} {tone}" style:width="{remainingPct}%"></span>
    {#if overGapWidth > 0}
      <span
        class="usage-pace-gap {tone}"
        style:left="{remainingPct}%"
        style:width="{overGapWidth}%"
      ></span>
    {/if}
    {#if pacing}
      <span
        class="usage-pace-marker"
        class:over={pacing.status === 'over'}
        style:left="{pacing.expectedRemainingPct}%"
      ></span>
    {/if}
  </span>
{/snippet}

{#if items.length > 0}
  <section class="dock-usage-section" aria-label="Usage">
    <div class="dock-usage-head">
      <h2>Usage</h2>
    </div>

    <div class="dock-usage-grid" class:single={items.length === 1}>
      {#each items as item (item.id)}
        {@const open = activeId === item.id}
        {@const label = chipAriaLabel(item)}
        {@const titleText = chipTitle(item)}
        <button
          bind:this={chipEls[item.id]}
          type="button"
          class="usage-chip"
          class:open
          aria-label={label}
          aria-expanded={open}
          aria-controls={open ? popoverId : undefined}
          title={titleText}
          onclick={() => toggleProvider(item.id)}
        >
          <span class="usage-chip-top">
            <span class="usage-chip-id">
              <BrandLogo brand={item.brand} size={11} />
              <span class="usage-chip-name">{item.label}</span>
            </span>
            {#if item.state !== 'ready' || item.windows.length === 0}
              <span class="usage-chip-val {item.tone}">{chipValueText(item)}</span>
            {/if}
          </span>
          {#if item.state === 'ready' && item.windows.length > 0}
            <span class="usage-chip-splits">
              {#each item.windows as split (split.key)}
                <span class="usage-split" data-window={split.key} title={splitTitle(split)}>
                  <span class="usage-split-head">
                    <span class="usage-split-label">{split.label}</span>
                    <span class="usage-chip-val {split.tone}">{split.pct}%</span>
                  </span>
                  {@render usageTrack(item.brand, split.tone, split.remainingPct, split.pacing)}
                </span>
              {/each}
            </span>
          {:else}
            {@render usageTrack(item.brand, item.tone, item.headlinePct ?? 0, null)}
          {/if}
        </button>
      {/each}
    </div>
  </section>

  <Popover
    id={popoverId}
    open={Boolean(activeItem)}
    anchorEl={activeAnchorEl}
    popoverKey="orch-provider-usage"
    placement="top"
    align="end"
    role="dialog"
    ariaLabel={activeItem ? `${activeItem.label} usage` : 'Provider usage'}
    minWidth="248px"
    maxWidth="280px"
    onClose={closePopover}
  >
    {#if activeItem}
      <div class="usage-pop">
        <div class="usage-pop-head">
          <span class="usage-pop-title">
            <BrandLogo brand={activeItem.brand} size={13} />
            <span>{activeItem.label} usage</span>
          </span>
          <button
            type="button"
            class="usage-pop-refresh"
            class:loading={activeLoading}
            aria-disabled={activeLoading ? 'true' : undefined}
            aria-label={`Refresh ${activeItem.label} usage`}
            onclick={handleRefreshClick}
          >
            <RefreshCw size={11} aria-hidden="true" />
            <span>{activeLoading ? 'Updating…' : 'Refresh'}</span>
          </button>
        </div>

        {#if activeItem.groups.length > 0}
          <div class="usage-pop-groups">
            {#each activeItem.groups as group (group.name)}
              <div class="usage-pop-group">
                {#if activeItem.groups.length > 1}
                  <div class="usage-pop-group-name">{group.name}</div>
                {/if}
                {#each group.buckets as bucket (bucket.id || bucket.name)}
                  <div
                    class="usage-pop-bucket"
                    title={bucket.pacing ? `${bucket.name}: ${bucket.pacing.summary}` : undefined}
                  >
                    <div class="usage-pop-bucket-row">
                      <span class="usage-pop-bucket-name">{bucket.name}</span>
                      <span class="usage-pop-bucket-val {bucket.tone}">
                        {Math.round(bucket.remainingPct)}% left
                      </span>
                    </div>
                    {@render usageTrack(activeItem.brand, bucket.tone, bucket.remainingPct, bucket.pacing)}
                    {#if bucket.resetLabel || bucket.pacing}
                      <div class="usage-pop-meta">
                        <span class="usage-pop-reset">{bucket.resetLabel ?? ''}</span>
                        {#if bucket.pacing}
                          <span
                            class="usage-pop-pace"
                            class:over={bucket.pacing.status === 'over'}
                          >
                            {bucket.pacing.shortLabel}
                          </span>
                        {/if}
                      </div>
                    {/if}
                  </div>
                {/each}
              </div>
            {/each}
          </div>
        {:else}
          <div class="usage-pop-empty" aria-live="polite">
            <p class="usage-pop-msg">{activeItem.message}</p>
            <Button variant="secondary" size="xs" onclick={handleOpenSettings}>
              Open Settings
            </Button>
          </div>
        {/if}

        <div class="usage-pop-foot">
          <span aria-live="polite">
            {activeItem.fetchedAtLabel ?? (activeLoading ? 'Checking…' : 'Not synced')}
          </span>
          {#if activeItem.groups.length > 0}
            <button type="button" class="usage-pop-link" onclick={handleOpenSettings}>
              Settings
            </button>
          {/if}
        </div>
      </div>
    {/if}
  </Popover>
{/if}

<style>
  .dock-usage-section {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 4px 3px 6px;
  }

  :global(.threads-dock.expanded) .dock-usage-section,
  :global(.threads-dock.overlay) .dock-usage-section {
    padding: 8px 8px 8px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .dock-usage-head {
    display: flex;
    align-items: center;
    padding: 0 4px;
  }

  .dock-usage-head h2 {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
    letter-spacing: 0.01em;
    transition: color var(--dur-fast) var(--ease-out);
  }

  :global(.threads-dock:hover) .dock-usage-head h2,
  :global(.threads-dock:focus-within) .dock-usage-head h2,
  :global(.threads-dock.expanded) .dock-usage-head h2,
  :global(.threads-dock.overlay) .dock-usage-head h2 {
    color: var(--text-secondary);
  }

  .dock-usage-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 6px;
  }

  .dock-usage-grid.single {
    grid-template-columns: minmax(0, 1fr);
  }

  .usage-chip {
    --usage-track-halo: var(--bg-surface);
    display: flex;
    flex-direction: column;
    justify-content: flex-start;
    gap: 5px;
    min-width: 0;
    padding: 6px 8px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--bg-surface) 78%, transparent);
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .usage-chip:hover,
  .usage-chip.open {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
  }

  .usage-chip:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .usage-chip-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 4px;
    min-width: 0;
  }

  .usage-chip-id {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }

  .usage-chip-name {
    color: var(--text-secondary);
    font-size: 10.5px;
    font-weight: 500;
    line-height: 1.2;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .usage-chip-splits {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 100%;
    min-width: 0;
  }

  .usage-split {
    display: flex;
    flex-direction: column;
    gap: 3.5px;
    min-width: 0;
  }

  .usage-split-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px;
    min-width: 0;
  }

  .usage-split-label {
    color: var(--text-muted);
    font-size: 9.5px;
    font-weight: 500;
    line-height: 1.15;
    letter-spacing: 0.01em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .usage-chip-val,
  .usage-pop-bucket-val {
    flex: 0 0 auto;
    color: var(--text-primary);
    font-size: 10.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    line-height: 1.2;
    white-space: nowrap;
  }

  .usage-chip-val.warning,
  .usage-pop-bucket-val.warning {
    color: var(--warning);
  }

  .usage-chip-val.danger,
  .usage-pop-bucket-val.danger {
    color: var(--danger);
  }

  .usage-chip-val.muted,
  .usage-pop-bucket-val.muted {
    color: var(--text-muted);
    font-weight: 500;
  }

  .usage-track {
    position: relative;
    display: block;
    width: 100%;
    height: 3px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--text-primary) 10%, transparent);
  }

  .usage-fill {
    display: block;
    height: 100%;
    border-radius: 999px;
    transition: width var(--dur-base) var(--ease-out);
  }

  .usage-pace-gap {
    position: absolute;
    top: 0;
    bottom: 0;
    border-radius: 0 999px 999px 0;
    background: color-mix(in srgb, var(--warning) 28%, transparent);
    pointer-events: none;
  }

  .usage-pace-gap.danger {
    background: color-mix(in srgb, var(--danger) 30%, transparent);
  }

  .usage-pace-marker {
    position: absolute;
    top: -2px;
    bottom: -2px;
    width: 1.5px;
    border-radius: 1px;
    background: color-mix(in srgb, var(--text-strong) 90%, transparent);
    box-shadow: 0 0 0 1px color-mix(in srgb, var(--usage-track-halo, var(--bg-surface)) 85%, transparent);
    transform: translateX(-50%);
    pointer-events: none;
    transition: left var(--dur-base) var(--ease-out);
  }

  .usage-pace-marker.over {
    background: var(--text-strong);
  }

  .usage-fill.claude {
    background: var(--brand-claude);
  }

  .usage-fill.gemini {
    background: var(--brand-gemini-gradient);
  }

  .usage-fill.warning {
    background: var(--warning);
  }

  .usage-fill.danger {
    background: var(--danger);
  }

  .usage-fill.muted {
    background: transparent;
  }

  .usage-pop {
    --usage-track-halo: var(--bg-elevated);
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 6px;
  }

  .usage-pop-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .usage-pop-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    color: var(--text-strong);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .usage-pop-refresh {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font: inherit;
    font-size: 10.5px;
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .usage-pop-refresh:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-primary);
  }

  .usage-pop-refresh.loading {
    opacity: 0.7;
    cursor: default;
  }

  .usage-pop-refresh:focus-visible,
  .usage-pop-link:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .usage-pop-groups {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .usage-pop-group {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .usage-pop-group-name {
    color: var(--text-muted);
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
  }

  .usage-pop-bucket {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .usage-pop-bucket-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .usage-pop-bucket-name {
    color: var(--text-primary);
    font-size: var(--text-xs);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .usage-pop-meta {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .usage-pop-reset {
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .usage-pop-pace {
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .usage-pop-pace.over {
    color: var(--warning);
  }

  .usage-pop-empty {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
  }

  .usage-pop-msg {
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .usage-pop-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 6px;
    border-top: 1px solid var(--border-subtle);
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .usage-pop-link {
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
  }

  .usage-pop-link:hover {
    color: var(--text-primary);
  }
</style>
