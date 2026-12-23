<script lang="ts">
  import { X } from 'lucide-svelte';
  import {
    createDesktopSampler,
    processUsage,
    watchLongTasks,
    type FrameRecorder,
    type FrameSummary,
    type LongTaskSummary,
    type ProcessSummary
  } from '../../perfMonitor';
  import type { PerfSample } from '../../types';
  import IconButton from '../ui/IconButton.svelte';

  interface Props {
    recorder: FrameRecorder;
    onClose: () => void;
  }

  let { recorder, onClose }: Props = $props();

  const REFRESH_MS = 1_000;

  let frames = $state.raw<FrameSummary | null>(null);
  let longTasks = $state.raw<LongTaskSummary>({ count: 0, longestMs: 0 });
  let renderer = $state.raw<ProcessSummary | null>(null);
  let gpu = $state.raw<ProcessSummary | null>(null);
  let software = $state.raw<string[] | null>(null);
  let restartRequired = $state(false);

  $effect(() => {
    const watcher = watchLongTasks();
    const bridge = window.rogerDesktop;
    const readDesktop = createDesktopSampler(
      bridge?.getPerfSample ? () => bridge.getPerfSample!() : undefined
    );
    let previous: PerfSample | null = null;
    let stopped = false;
    restartRequired = false;

    async function refresh() {
      if (document.hidden) return;
      const nowMs = performance.now();
      frames = recorder.summary(nowMs);
      longTasks = watcher.summary(nowMs);
      const desktop = await readDesktop();
      if (stopped) return;
      if (desktop.status === 'restart-required') {
        restartRequired = true;
        return;
      }
      if (desktop.status !== 'ok') return;
      const sample = desktop.sample;
      renderer = processUsage(previous, sample, (s) => s.renderer);
      gpu = processUsage(previous, sample, (s) => s.gpu);
      software = sample.software;
      previous = sample;
    }

    void refresh();
    const timer = setInterval(() => void refresh(), REFRESH_MS);
    return () => {
      stopped = true;
      clearInterval(timer);
      watcher.stop();
    };
  });

  function describeProcess(usage: ProcessSummary | null): string {
    if (restartRequired) return 'Restart app to enable';
    if (!usage) return 'Desktop app only';
    const cpu = usage.cpuPercent === null ? '…' : `${usage.cpuPercent.toFixed(1)}%`;
    return `${cpu} CPU · ${Math.round(usage.memoryMb)} MB`;
  }
</script>

<section class="perf-readout" aria-label="Performance">
  <header>
    <h2>Performance</h2>
    <IconButton size="xs" ariaLabel="Hide performance" title="Hide performance" onclick={onClose}>
      <X size={11} />
    </IconButton>
  </header>
  <dl>
    {#if frames}
      <dt title="How often the 2.5D orbit redraws. It is capped to save power, and runs faster while a bot flies.">Orbit</dt>
      <dd>{Math.round(frames.drawsPerSecond)} fps</dd>
      <dt title="Script time to draw one orbit frame, over the last 5 seconds">Draw time</dt>
      <dd>{frames.drawAvgMs.toFixed(1)} ms · p95 {frames.drawP95Ms.toFixed(1)} · max {frames.drawMaxMs.toFixed(1)}</dd>
      <dt title="Display frames that arrived late in the last 5 seconds">Display</dt>
      <dd>{Math.round(frames.displayHz)} Hz · {frames.lateFrames} late</dd>
    {:else}
      <dt>Orbit</dt>
      <dd>2.5D not running</dd>
    {/if}
    <dt title="Work that blocked the window for over 50 ms, in the last minute">Long tasks</dt>
    <dd>{longTasks.count === 0 ? 'None' : `${longTasks.count} · longest ${Math.round(longTasks.longestMs)} ms`}</dd>
    <dt title="This window's process. 100% CPU is one full core.">Window</dt>
    <dd>{describeProcess(renderer)}</dd>
    <dt title="The graphics process shared by all of Roger's windows. 100% CPU is one full core.">GPU process</dt>
    <dd>{describeProcess(gpu)}</dd>
    {#if software}
      <dt>Acceleration</dt>
      <dd class:warn={software.length > 0}>{software.length === 0 ? 'On' : `Off for ${software.join(', ')}`}</dd>
    {/if}
  </dl>
</section>

<style>
  .perf-readout {
    position: absolute;
    top: 88px;
    left: 18px;
    z-index: 20;
    padding: 6px 10px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--glass-pill-bg);
    font-size: var(--text-xs);
    pointer-events: none;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 3px;
    pointer-events: auto;
  }

  h2 {
    margin: 0;
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  dl {
    display: grid;
    grid-template-columns: auto minmax(200px, auto);
    gap: 3px 14px;
    margin: 0;
  }

  dt {
    color: var(--text-secondary);
    pointer-events: auto;
  }

  dd {
    margin: 0;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .warn {
    color: var(--warning);
  }
</style>
