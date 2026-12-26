<script lang="ts">
  import { Cpu, Pause, Play, Server, Settings2 } from 'lucide-svelte';
  import type { ComputeSnapshot, PerformanceStripStyle, WorkerNodeView } from '../../types';
  import Popover from '../ui/Popover.svelte';
  import Switch from '../ui/Switch.svelte';

  let {
    snapshot,
    styleMode,
    autoPauseEnabled = true,
    autopilot,
    workers = [],
    onToggleQueuePaused,
    onToggleAutoPause,
    onToggleAutopilot,
    onChangeStyle,
    onOpenSettings,
    onOpenWorkersSettings
  }: {
    snapshot: ComputeSnapshot | null;
    styleMode: PerformanceStripStyle;
    autoPauseEnabled?: boolean;
    autopilot: boolean;
    workers?: WorkerNodeView[];
    onToggleQueuePaused: () => void;
    onToggleAutoPause?: () => void;
    onToggleAutopilot: () => void;
    onChangeStyle: (style: PerformanceStripStyle) => void;
    onOpenSettings: () => void;
    onOpenWorkersSettings?: () => void;
  } = $props();

  const uid = $props.id();
  const popoverId = `${uid}-perf-popover`;
  const pauseLabelId = `${uid}-pause-label`;
  const autoPauseLabelId = `${uid}-auto-pause-label`;
  const autopilotLabelId = `${uid}-autopilot-label`;
  const styleLabelId = `${uid}-style-label`;

  let open = $state(false);
  let anchorEl = $state<HTMLButtonElement | null>(null);

  type MetricTone = 'ok' | 'warning' | 'danger' | 'muted';

  interface MetricRow {
    key: 'cpu' | 'gpu' | 'ram';
    label: string;
    pct: number | null;
    cap: number;
    resumePct: number;
    detail: string | null;
    tone: MetricTone;
  }

  function clampPct(value: number): number {
    if (!Number.isFinite(value)) return 0;
    return Math.max(0, Math.min(100, Math.round(value)));
  }

  function metricTone(pct: number | null, cap: number, capsEnabled: boolean): MetricTone {
    if (pct === null) return 'muted';
    if (!capsEnabled) {
      if (pct >= 90) return 'danger';
      if (pct >= 75) return 'warning';
      return 'ok';
    }
    if (pct >= cap) return 'danger';
    if (pct >= Math.max(0, cap - 10)) return 'warning';
    return 'ok';
  }

  function formatPct(pct: number | null): string {
    return pct === null ? '—' : `${clampPct(pct)}%`;
  }

  function formatGb(gb: number): string {
    return gb >= 10 ? `${gb.toFixed(0)}` : `${gb.toFixed(1)}`;
  }

  const metrics = $derived.by<MetricRow[]>(() => {
    const capsEnabled = snapshot?.caps_enabled ?? true;
    const cpuPct = snapshot ? clampPct(snapshot.cpu_pct) : null;
    const gpuPct = snapshot && snapshot.gpu_pct !== null ? clampPct(snapshot.gpu_pct) : null;
    const ramPct = snapshot ? clampPct(snapshot.ram_pct) : null;
    const maxCpu = clampPct(snapshot?.max_cpu_pct ?? 90);
    const maxGpu = clampPct(snapshot?.max_gpu_pct ?? 85);
    const maxRam = clampPct(snapshot?.max_ram_pct ?? 85);
    const gpuDetail =
      snapshot?.gpu_memory_used_mb !== null && snapshot?.gpu_memory_used_mb !== undefined
        ? `${Math.round(snapshot.gpu_memory_used_mb)} MB VRAM`
        : gpuPct === null
          ? 'Unavailable'
          : null;
    const ramDetail = snapshot
      ? `${formatGb(snapshot.ram_used_gb)}/${formatGb(snapshot.ram_total_gb)} GB`
      : null;

    return [
      {
        key: 'cpu',
        label: 'CPU',
        pct: cpuPct,
        cap: maxCpu,
        resumePct: Math.max(0, maxCpu - 10),
        detail: null,
        tone: metricTone(cpuPct, maxCpu, capsEnabled)
      },
      {
        key: 'gpu',
        label: 'GPU',
        pct: gpuPct,
        cap: maxGpu,
        resumePct: Math.max(0, maxGpu - 10),
        detail: gpuDetail,
        tone: metricTone(gpuPct, maxGpu, capsEnabled)
      },
      {
        key: 'ram',
        label: 'RAM',
        pct: ramPct,
        cap: maxRam,
        resumePct: Math.max(0, maxRam - 10),
        detail: ramDetail,
        tone: metricTone(ramPct, maxRam, capsEnabled)
      }
    ];
  });

  const slotsText = $derived(
    snapshot ? `${snapshot.active_tasks}/${snapshot.max_concurrent_tasks}` : '—'
  );

  const capsEnabled = $derived(snapshot?.caps_enabled ?? true);
  const autoPaused = $derived(snapshot?.auto_paused_tasks ?? 0);
  const nonPausedQueued = $derived(Math.max(0, (snapshot?.queued_tasks ?? 0) - autoPaused));
  const isPaused = $derived(Boolean(snapshot?.queue_paused || snapshot?.throttled || autoPaused > 0));

  const badgeText = $derived.by(() => {
    if (!snapshot) return 'Sampling…';
    if (snapshot.queue_paused) return 'Paused';
    if (snapshot.throttled) {
      if (snapshot.throttle_reason) return `Paused · ${snapshot.throttle_reason}`;
      const hot = metrics.find((m) => m.tone === 'danger');
      return hot && hot.pct !== null ? `Paused · ${hot.label} ${hot.pct}%` : 'Paused';
    }
    if (autoPaused > 0) return `Paused (${autoPaused})`;
    return `${slotsText} slots`;
  });

  const compactPillText = $derived.by(() => {
    if (!snapshot) return '—';
    if (snapshot.queue_paused || snapshot.throttled) return 'Paused';
    if (autoPaused > 0) return `Paused (${autoPaused})`;
    return slotsText;
  });

  const workerSummary = $derived.by(() => {
    if (workers.length === 0) return null;
    let onlineCount = 0;
    let activeRemote = 0;
    let maxRemote = 0;
    for (const w of workers) {
      if (w.status === 'online' || w.status === 'degraded') onlineCount += 1;
      activeRemote += w.telemetry.active_slots;
      maxRemote += w.telemetry.max_slots;
    }
    return {
      onlineCount,
      activeRemote,
      maxRemote,
      label: `${onlineCount} online · ${activeRemote}/${maxRemote} remote`
    };
  });

  const ariaSummary = $derived.by(() => {
    const parts = metrics.map((m) => `${m.label} ${formatPct(m.pct)}`);
    return `Performance: ${parts.join(', ')}, ${badgeText}`;
  });

  function togglePopover() {
    open = !open;
  }

  function closePopover(restoreFocus = false) {
    open = false;
    if (restoreFocus) anchorEl?.focus();
  }

  function handleOpenSettings() {
    open = false;
    onOpenSettings();
  }
</script>

<section class="dock-perf-section" class:compact={styleMode === 'compact'} aria-label="Performance">
  {#if styleMode === 'chips'}
    <div class="dock-perf-head">
      <h2>Performance</h2>
      <span class="perf-status-badge" class:paused={isPaused}>
        {#if isPaused}
          <Pause size={9} aria-hidden="true" />
        {/if}
        <span>{badgeText}</span>
      </span>
    </div>

    <button
      bind:this={anchorEl}
      type="button"
      class="perf-chip-trigger"
      class:open
      aria-label={ariaSummary}
      aria-expanded={open}
      aria-controls={open ? popoverId : undefined}
      title={ariaSummary}
      onclick={togglePopover}
    >
      <span class="perf-grid">
        {#each metrics as metric (metric.key)}
          <span class="perf-chip">
            <span class="perf-chip-top">
              <span class="perf-chip-label">{metric.label}</span>
              <span class="perf-chip-val {metric.tone}">{formatPct(metric.pct)}</span>
            </span>
            <span class="perf-track" aria-hidden="true">
              <span
                class="perf-fill {metric.tone}"
                style:width="{metric.pct ?? 0}%"
              ></span>
              <span
                class="perf-cap-tick"
                class:dim={!snapshot?.caps_enabled}
                style:left="{metric.cap}%"
              ></span>
            </span>
          </span>
        {/each}
      </span>
    </button>

    {#if workerSummary}
      <button
        type="button"
        class="perf-workers-pill"
        aria-label={`Worker nodes: ${workerSummary.label}`}
        title={`Worker nodes: ${workerSummary.label}`}
        onclick={togglePopover}
      >
        <span
          class="perf-dot"
          class:ok={workerSummary.onlineCount > 0}
          aria-hidden="true"
        ></span>
        <Server size={10} aria-hidden="true" />
        <span class="perf-workers-text">{workerSummary.label}</span>
      </button>
    {/if}
  {:else}
    <button
      bind:this={anchorEl}
      type="button"
      class="perf-compact-btn"
      class:open
      aria-label={ariaSummary}
      aria-expanded={open}
      aria-controls={open ? popoverId : undefined}
      title={ariaSummary}
      onclick={togglePopover}
    >
      <span class="perf-compact-metrics">
        {#each metrics as metric, idx (metric.key)}
          {#if idx > 0}
            <span class="perf-sep" aria-hidden="true">·</span>
          {/if}
          <span class="perf-compact-item">
            <span class="perf-dot {metric.tone}" aria-hidden="true"></span>
            <span class="perf-compact-label">{metric.label}</span>
            <span class="perf-compact-val {metric.tone}">{formatPct(metric.pct)}</span>
          </span>
        {/each}
      </span>
      <span class="perf-compact-pill" class:paused={isPaused}>{compactPillText}</span>
    </button>
    {#if workerSummary}
      <button
        type="button"
        class="perf-workers-pill"
        aria-label={`Worker nodes: ${workerSummary.label}`}
        title={`Worker nodes: ${workerSummary.label}`}
        onclick={togglePopover}
      >
        <span
          class="perf-dot"
          class:ok={workerSummary.onlineCount > 0}
          aria-hidden="true"
        ></span>
        <Server size={10} aria-hidden="true" />
        <span class="perf-workers-text">{workerSummary.label}</span>
      </button>
    {/if}
  {/if}
</section>

<Popover
  id={popoverId}
  {open}
  {anchorEl}
  popoverKey="orch-compute-strip"
  placement="top"
  align="end"
  role="dialog"
  ariaLabel="Performance and compute caps"
  minWidth="268px"
  maxWidth="300px"
  onClose={closePopover}
>
  <div class="perf-pop">
    <div class="perf-pop-head">
      <span class="perf-pop-title">
        <Cpu size={13} aria-hidden="true" />
        <span>Performance</span>
      </span>
      <span class="perf-pop-slots" class:paused={isPaused}>
        {#if snapshot}
          {snapshot.active_tasks}/{snapshot.max_concurrent_tasks} active
          {#if nonPausedQueued > 0}
            · {nonPausedQueued} queued
          {/if}
          {#if autoPaused > 0}
            · {autoPaused} paused
          {/if}
        {:else}
          Sampling…
        {/if}
      </span>
    </div>

    {#if snapshot?.queue_paused || snapshot?.throttled || autoPaused > 0}
      <div class="perf-pop-banner" role="status">
        <Pause size={11} aria-hidden="true" />
        <span>
          {#if snapshot?.queue_paused}
            Compute queue paused manually.
          {:else if snapshot?.throttled}
            {#if snapshot.throttle_reason}
              Throttled: {snapshot.throttle_reason}.
            {:else}
              Throttled by compute cap.
            {/if}
          {/if}
          {#if autoPaused > 0}
            {snapshot?.queue_paused || snapshot?.throttled ? ' ' : ''}{autoPaused}
            {autoPaused === 1 ? 'thread' : 'threads'} paused for compute — resumes automatically when load cools.
          {/if}
        </span>
      </div>
    {/if}

    <div class="perf-pop-metrics">
      {#each metrics as metric (metric.key)}
        <div class="perf-pop-row">
          <div class="perf-pop-row-head">
            <span class="perf-pop-name">
              <span>{metric.label}</span>
              {#if metric.detail}
                <span class="perf-pop-detail">{metric.detail}</span>
              {/if}
            </span>
            <span class="perf-pop-val {metric.tone}">
              {formatPct(metric.pct)}
              <span class="perf-pop-cap">/ {metric.cap}%</span>
            </span>
          </div>
          <span class="perf-track pop" aria-hidden="true">
            <span
              class="perf-fill {metric.tone}"
              style:width="{metric.pct ?? 0}%"
            ></span>
            <span
              class="perf-cap-tick"
              class:dim={!snapshot?.caps_enabled}
              style:left="{metric.cap}%"
            ></span>
          </span>
          <span class="perf-pop-sub">
            {#if snapshot?.caps_enabled}
              Cap {metric.cap}% · Resume &lt; {metric.resumePct}%
            {:else}
              Caps disabled (marker at {metric.cap}%)
            {/if}
          </span>
        </div>
      {/each}
    </div>

    {#if workers.length > 0}
      <div class="perf-pop-workers">
        <div class="perf-pop-workers-head">
          <span class="perf-pop-workers-title">
            <Server size={11} aria-hidden="true" />
            <span>Workers</span>
          </span>
          {#if onOpenWorkersSettings}
            <button
              type="button"
              class="perf-pop-link"
              onclick={() => {
                open = false;
                onOpenWorkersSettings?.();
              }}
            >
              Manage
            </button>
          {/if}
        </div>
        <div class="perf-worker-list">
          {#each workers as worker (worker.id)}
            <div class="perf-worker-row">
              <span class="perf-worker-name">
                <span
                  class="perf-dot"
                  class:ok={worker.status === 'online'}
                  class:warning={worker.status === 'degraded' || worker.status === 'draining'}
                  class:danger={worker.status === 'offline'}
                  aria-hidden="true"
                ></span>
                <span class="perf-worker-label">{worker.name}</span>
              </span>
              <span class="perf-worker-stats">
                {worker.telemetry.active_slots}/{worker.telemetry.max_slots} · {clampPct(worker.telemetry.cpu_pct)}%/{clampPct(worker.telemetry.ram_pct)}%
              </span>
            </div>
          {/each}
        </div>
      </div>
    {/if}

    <div class="perf-pop-controls">
      <div class="perf-pop-control">
        <span id={styleLabelId} class="perf-pop-control-label">Display style</span>
        <div class="perf-style-toggle" role="group" aria-labelledby={styleLabelId}>
          <button
            type="button"
            class="perf-style-btn"
            class:active={styleMode === 'chips'}
            aria-pressed={styleMode === 'chips'}
            onclick={() => onChangeStyle('chips')}
          >
            3-Chip
          </button>
          <button
            type="button"
            class="perf-style-btn"
            class:active={styleMode === 'compact'}
            aria-pressed={styleMode === 'compact'}
            onclick={() => onChangeStyle('compact')}
          >
            Compact
          </button>
        </div>
      </div>

      <div class="perf-pop-control">
        <span id={pauseLabelId} class="perf-pop-control-label">
          {#if snapshot?.queue_paused}
            <Play size={11} aria-hidden="true" />
          {:else}
            <Pause size={11} aria-hidden="true" />
          {/if}
          <span>Pause compute queue</span>
        </span>
        <Switch
          size="sm"
          labelledBy={pauseLabelId}
          checked={snapshot?.queue_paused ?? false}
          onChange={() => onToggleQueuePaused()}
        />
      </div>

      <div class="perf-pop-control">
        <span id={autoPauseLabelId} class="perf-pop-control-label">Auto-pause running threads</span>
        <Switch
          size="sm"
          labelledBy={autoPauseLabelId}
          checked={autoPauseEnabled}
          disabled={!capsEnabled}
          onChange={() => onToggleAutoPause?.()}
        />
      </div>

      <div class="perf-pop-control">
        <span id={autopilotLabelId} class="perf-pop-control-label">Auto-pilot</span>
        <Switch
          size="sm"
          labelledBy={autopilotLabelId}
          checked={autopilot}
          onChange={() => onToggleAutopilot()}
        />
      </div>
    </div>

    <div class="perf-pop-foot">
      <span>
        {#if snapshot}
          {snapshot.caps_enabled ? 'Caps active' : 'Caps off'}
        {:else}
          Waiting for telemetry
        {/if}
      </span>
      <button type="button" class="perf-pop-link" onclick={handleOpenSettings}>
        <Settings2 size={11} aria-hidden="true" />
        <span>Settings</span>
      </button>
    </div>
  </div>
</Popover>

<style>
  .dock-perf-section {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 4px 3px 6px;
  }

  .dock-perf-section.compact {
    padding: 2px 3px 6px;
  }

  :global(.threads-dock.expanded) .dock-perf-section,
  :global(.threads-dock.overlay) .dock-perf-section {
    padding: 6px 8px 8px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .dock-perf-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 0 4px;
  }

  .dock-perf-head h2 {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
    letter-spacing: 0.01em;
    transition: color var(--dur-fast) var(--ease-out);
  }

  :global(.threads-dock:hover) .dock-perf-head h2,
  :global(.threads-dock:focus-within) .dock-perf-head h2,
  :global(.threads-dock.expanded) .dock-perf-head h2,
  :global(.threads-dock.overlay) .dock-perf-head h2 {
    color: var(--text-secondary);
  }

  .perf-status-badge {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    min-width: 0;
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .perf-status-badge.paused {
    color: var(--warning);
  }

  .perf-chip-trigger {
    display: block;
    width: 100%;
    padding: 0;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .perf-chip-trigger:focus-visible,
  .perf-compact-btn:focus-visible,
  .perf-style-btn:focus-visible,
  .perf-pop-link:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .perf-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 5px;
  }

  .perf-chip {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
    padding: 5px 6px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--bg-surface) 78%, transparent);
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .perf-chip-trigger:hover .perf-chip,
  .perf-chip-trigger.open .perf-chip {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
  }

  .perf-chip-top {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 3px;
    min-width: 0;
  }

  .perf-chip-label {
    color: var(--text-muted);
    font-size: 9.5px;
    font-weight: 500;
    line-height: 1.15;
    letter-spacing: 0.02em;
  }

  .perf-chip-val,
  .perf-compact-val,
  .perf-pop-val {
    flex: 0 0 auto;
    color: var(--text-primary);
    font-size: 10.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    line-height: 1.15;
    white-space: nowrap;
  }

  .perf-chip-val.warning,
  .perf-compact-val.warning,
  .perf-pop-val.warning {
    color: var(--warning);
  }

  .perf-chip-val.danger,
  .perf-compact-val.danger,
  .perf-pop-val.danger {
    color: var(--danger);
  }

  .perf-chip-val.muted,
  .perf-compact-val.muted,
  .perf-pop-val.muted {
    color: var(--text-muted);
    font-weight: 500;
  }

  .perf-track {
    position: relative;
    display: block;
    width: 100%;
    height: 3px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--text-primary) 10%, transparent);
    overflow: visible;
  }

  .perf-track.pop {
    height: 4px;
  }

  .perf-fill {
    display: block;
    height: 100%;
    border-radius: 999px;
    transition: width var(--dur-base) var(--ease-out);
  }

  .perf-fill.ok {
    background: var(--success);
  }

  .perf-fill.warning {
    background: var(--warning);
  }

  .perf-fill.danger {
    background: var(--danger);
  }

  .perf-fill.muted {
    background: transparent;
  }

  .perf-cap-tick {
    position: absolute;
    top: -1px;
    bottom: -1px;
    width: 1.5px;
    border-radius: 1px;
    background: var(--text-secondary);
    transform: translateX(-50%);
    pointer-events: none;
  }

  .perf-cap-tick.dim {
    opacity: 0.4;
  }

  .perf-compact-btn {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    width: 100%;
    min-width: 0;
    padding: 5px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--bg-surface) 78%, transparent);
    color: var(--text-secondary);
    font: inherit;
    font-size: 10px;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .perf-compact-btn:hover,
  .perf-compact-btn.open {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
  }

  .perf-compact-metrics {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
  }

  .perf-compact-item {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    min-width: 0;
  }

  .perf-compact-label {
    color: var(--text-muted);
    font-size: 9.5px;
    font-weight: 500;
  }

  .perf-compact-val {
    font-size: 10px;
  }

  .perf-sep {
    color: var(--text-muted);
    font-size: 9px;
  }

  .perf-dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    flex: none;
    background: var(--text-muted);
  }

  .perf-dot.ok {
    background: var(--success);
  }

  .perf-dot.warning {
    background: var(--warning);
  }

  .perf-dot.danger {
    background: var(--danger);
  }

  .perf-compact-pill {
    flex: none;
    padding: 1px 5px;
    border-radius: 999px;
    background: var(--bg-surface-active);
    color: var(--text-secondary);
    font-size: 9.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    line-height: 1.3;
  }

  .perf-compact-pill.paused {
    background: var(--warning-soft);
    color: var(--warning);
  }

  .perf-pop {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 6px;
  }

  .perf-pop-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .perf-pop-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text-strong);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .perf-pop-slots {
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .perf-pop-slots.paused {
    color: var(--warning);
  }

  .perf-pop-banner {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 8px;
    border: 1px solid var(--warning-border);
    border-radius: var(--radius-sm);
    background: var(--warning-soft);
    color: var(--warning);
    font-size: var(--text-xs);
    line-height: 1.3;
  }

  .perf-pop-metrics {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .perf-pop-row {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .perf-pop-row-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .perf-pop-name {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .perf-pop-detail {
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 400;
    font-variant-numeric: tabular-nums;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .perf-pop-cap {
    color: var(--text-muted);
    font-weight: 400;
  }

  .perf-pop-sub {
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
  }

  .perf-workers-pill {
    display: flex;
    align-items: center;
    gap: 5px;
    width: 100%;
    padding: 4px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--bg-surface) 78%, transparent);
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }

  .perf-workers-pill:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-primary);
  }

  .perf-workers-pill:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .perf-workers-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .perf-pop-workers {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding-top: 8px;
    border-top: 1px solid var(--border-subtle);
  }

  .perf-pop-workers-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .perf-pop-workers-title {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .perf-worker-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .perf-worker-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
  }

  .perf-worker-name {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    color: var(--text-primary);
    font-weight: 500;
  }

  .perf-worker-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .perf-worker-stats {
    flex: none;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .perf-pop-controls {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--border-subtle);
  }

  .perf-pop-control {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .perf-pop-control-label {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .perf-style-toggle {
    display: inline-flex;
    padding: 2px;
    border-radius: var(--radius-sm);
    background: var(--bg-track);
    border: 1px solid var(--border-subtle);
  }

  .perf-style-btn {
    padding: 2px 7px;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .perf-style-btn:hover {
    color: var(--text-primary);
  }

  .perf-style-btn.active {
    background: var(--bg-track-active);
    color: var(--text-strong);
    box-shadow: var(--shadow-track-active);
  }

  .perf-pop-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 6px;
    border-top: 1px solid var(--border-subtle);
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .perf-pop-link {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
  }

  .perf-pop-link:hover {
    color: var(--text-primary);
  }

  @media (prefers-reduced-motion: reduce) {
    .perf-chip,
    .perf-fill,
    .perf-compact-btn,
    .perf-style-btn {
      transition: none;
    }
  }
</style>
