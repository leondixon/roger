<script lang="ts">
  import { ExternalLink, Moon, PanelBottom, RotateCcw, Sun } from 'lucide-svelte';
  import Spinner from '../lib/components/ui/Spinner.svelte';
  import {
    WORKBENCH_ACCENTS,
    type WorkbenchAccent,
    type WorkbenchTheme
  } from './types';

  interface Props {
    storyName: string;
    category: string;
    variants: readonly string[];
    activeVariant: string;
    theme: WorkbenchTheme;
    accent: WorkbenchAccent;
    width: number | null;
    wsConnected: boolean;
    reseeding: boolean;
    inspectorOpen: boolean;
    logCount: number;
    isolatedUrl: string;
    onSelectVariant: (variant: string) => void;
    onToggleTheme: () => void;
    onSelectAccent: (accent: WorkbenchAccent) => void;
    onSelectWidth: (width: number | null) => void;
    onReseed: () => void;
    onToggleInspector: () => void;
  }

  const VIEWPORT_PRESETS: ReadonlyArray<{ label: string; value: number | null }> = [
    { label: '420px', value: 420 },
    { label: '640px', value: 640 },
    { label: '960px', value: 960 },
    { label: '1280px', value: 1280 },
    { label: 'Fluid', value: null }
  ];

  let {
    storyName,
    category,
    variants,
    activeVariant,
    theme,
    accent,
    width,
    wsConnected,
    reseeding,
    inspectorOpen,
    logCount,
    isolatedUrl,
    onSelectVariant,
    onToggleTheme,
    onSelectAccent,
    onSelectWidth,
    onReseed,
    onToggleInspector
  }: Props = $props();

  function handleAccentChange(event: Event) {
    const target = event.currentTarget as HTMLSelectElement;
    const match = WORKBENCH_ACCENTS.find((item) => item === target.value);
    if (match) onSelectAccent(match);
  }

  function handleVariantSelect(event: Event) {
    const target = event.currentTarget as HTMLSelectElement;
    onSelectVariant(target.value);
  }
  const showCategory = $derived(Boolean(category && !storyName.includes('/')));
</script>

<header class="wb-toolbar">
  <div class="wb-toolbar-left">
    <div class="wb-breadcrumb">
      {#if showCategory}
        <span class="wb-crumb-cat">{category}</span>
        <span class="wb-crumb-sep">/</span>
      {/if}
      <span class="wb-crumb-name">{storyName || 'No story selected'}</span>
    </div>

    {#if variants.length > 0}
      <div class="wb-divider" aria-hidden="true"></div>
      {#if variants.length <= 5}
        <div class="wb-segmented" role="group" aria-label="Story variants">
          {#each variants as variant (variant)}
            <button
              type="button"
              class="wb-seg-btn"
              class:active={activeVariant === variant}
              aria-pressed={activeVariant === variant}
              onclick={() => onSelectVariant(variant)}
            >
              {variant}
            </button>
          {/each}
        </div>
      {:else}
        <select
          class="wb-select"
          aria-label="Story variant"
          value={activeVariant}
          onchange={handleVariantSelect}
        >
          {#each variants as variant (variant)}
            <option value={variant}>{variant}</option>
          {/each}
        </select>
      {/if}
    {/if}
  </div>

  <div class="wb-toolbar-right">
    <div class="wb-segmented" role="group" aria-label="Viewport width">
      {#each VIEWPORT_PRESETS as preset (preset.label)}
        <button
          type="button"
          class="wb-seg-btn"
          class:active={width === preset.value}
          aria-pressed={width === preset.value}
          onclick={() => onSelectWidth(preset.value)}
        >
          {preset.label}
        </button>
      {/each}
    </div>

    <div class="wb-divider" aria-hidden="true"></div>

    <select
      class="wb-select"
      aria-label="Accent color"
      value={accent}
      onchange={handleAccentChange}
    >
      {#each WORKBENCH_ACCENTS as item (item)}
        <option value={item}>{item}</option>
      {/each}
    </select>

    <button
      type="button"
      class="wb-icon-btn"
      aria-label={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
      title={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
      onclick={onToggleTheme}
    >
      {#if theme === 'dark'}
        <Sun size={14} />
      {:else}
        <Moon size={14} />
      {/if}
    </button>

    <span
      class="wb-ws-pill"
      class:connected={wsConnected}
      role="status"
      aria-label={wsConnected ? 'WebSocket connected' : 'WebSocket offline'}
      title={wsConnected ? 'Live backend WebSocket connected' : 'Backend WebSocket offline'}
    >
      <span class="wb-ws-dot" aria-hidden="true"></span>
      <span class="wb-ws-label">{wsConnected ? 'WS Live' : 'WS Off'}</span>
    </span>

    <button
      type="button"
      class="wb-action-btn"
      disabled={reseeding}
      onclick={onReseed}
    >
      {#if reseeding}
        <Spinner size={12} label="Reseeding sandbox" />
      {:else}
        <RotateCcw size={13} />
      {/if}
      <span>Reset Sandbox</span>
    </button>

    <a
      class="wb-action-btn wb-link-btn"
      href={isolatedUrl}
      target="_blank"
      rel="noreferrer"
      title="Open story in isolated mode"
    >
      <ExternalLink size={13} />
      <span>Open Isolated</span>
    </a>

    <button
      type="button"
      class="wb-action-btn"
      class:active={inspectorOpen}
      aria-pressed={inspectorOpen}
      onclick={onToggleInspector}
    >
      <PanelBottom size={13} />
      <span>Inspector</span>
      {#if logCount > 0}
        <span class="wb-count-badge">{logCount}</span>
      {/if}
    </button>
  </div>
</header>

<style>
  .wb-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 46px;
    padding: 6px 14px;
    background: var(--bg-sidebar);
    border-bottom: 1px solid var(--border-subtle);
    flex-wrap: wrap;
    flex-shrink: 0;
  }

  .wb-toolbar-left,
  .wb-toolbar-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    min-width: 0;
  }

  .wb-breadcrumb {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-base);
    min-width: 0;
  }

  .wb-crumb-cat {
    color: var(--text-muted);
    text-transform: capitalize;
  }

  .wb-crumb-sep {
    color: var(--text-muted);
    opacity: 0.6;
  }

  .wb-crumb-name {
    color: var(--text-strong);
    font-weight: 600;
    white-space: nowrap;
  }

  .wb-divider {
    width: 1px;
    height: 18px;
    background: var(--border-subtle);
    flex-shrink: 0;
  }

  .wb-segmented {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    background: var(--bg-track);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
  }

  .wb-seg-btn {
    border: none;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    padding: 4px 8px;
    border-radius: 4px;
    cursor: pointer;
    white-space: nowrap;
    transition: background var(--dur-fast) var(--ease-out), color var(--dur-fast) var(--ease-out);
  }

  .wb-seg-btn:hover {
    color: var(--text-primary);
    background: var(--bg-surface-hover);
  }

  .wb-seg-btn.active {
    background: var(--bg-track-active);
    color: var(--text-strong);
    box-shadow: var(--shadow-track-active);
    font-weight: 500;
  }

  .wb-select {
    height: 28px;
    padding: 0 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .wb-icon-btn,
  .wb-action-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    height: 28px;
    padding: 0 9px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    white-space: nowrap;
    transition: background var(--dur-fast) var(--ease-out), border-color var(--dur-fast) var(--ease-out);
  }

  .wb-icon-btn {
    width: 28px;
    padding: 0;
  }

  .wb-icon-btn:hover:not(:disabled),
  .wb-action-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
  }

  .wb-action-btn.active {
    background: var(--accent-soft);
    border-color: var(--accent-border);
    color: var(--accent-text);
  }

  .wb-action-btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .wb-link-btn {
    text-decoration: none;
  }

  .wb-ws-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 9px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
  }

  .wb-ws-pill.connected {
    color: var(--success);
    border-color: var(--success-border);
    background: var(--success-soft);
  }

  .wb-ws-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: currentColor;
  }

  .wb-count-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 16px;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--bg-surface-active);
    color: var(--text-primary);
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
  }

  .wb-seg-btn:focus-visible,
  .wb-select:focus-visible,
  .wb-icon-btn:focus-visible,
  .wb-action-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }
</style>
