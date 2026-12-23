<script lang="ts" generics="T extends string">
  import type { SegmentedOption } from './types';

  interface Props {
    options: SegmentedOption<T>[];
    value: T;
    onChange: (value: T) => void;
    ariaLabel?: string;
    ariaLabelledBy?: string;
    ariaDescribedBy?: string;
    size?: 'xs' | 'sm' | 'md';
    fill?: boolean;
    /** `radiogroup` for single-choice settings (arrows select); `group` for toolbar toggles (arrows only move focus). */
    role?: 'radiogroup' | 'group';
  }

  let {
    options,
    value,
    onChange,
    ariaLabel,
    ariaLabelledBy,
    ariaDescribedBy,
    size = 'sm',
    fill = false,
    role = 'radiogroup'
  }: Props = $props();

  const buttons: (HTMLButtonElement | null)[] = $state([]);
  let focusIndex = $state<number | null>(null);

  const selectedIndex = $derived(options.findIndex((o) => o.value === value));

  const tabStopIndex = $derived.by(() => {
    if (focusIndex !== null && options[focusIndex] && !options[focusIndex].disabled) return focusIndex;
    if (selectedIndex !== -1 && !options[selectedIndex].disabled) return selectedIndex;
    return options.findIndex((o) => !o.disabled);
  });

  function nextEnabled(from: number, step: 1 | -1): number {
    const n = options.length;
    for (let i = 1; i <= n; i++) {
      const idx = (from + step * i + n) % n;
      if (!options[idx].disabled) return idx;
    }
    return from;
  }

  function handleKeydown(e: KeyboardEvent, index: number) {
    let target: number | null = null;
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') target = nextEnabled(index, 1);
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') target = nextEnabled(index, -1);
    else if (e.key === 'Home') target = nextEnabled(options.length - 1, 1);
    else if (e.key === 'End') target = nextEnabled(0, -1);
    if (target === null) return;
    e.preventDefault();
    buttons[target]?.focus();
    if (role === 'radiogroup' && options[target].value !== value) onChange(options[target].value);
  }

  function handleFocusOut(e: FocusEvent & { currentTarget: HTMLDivElement }) {
    const next = e.relatedTarget;
    if (!(next instanceof Node) || !e.currentTarget.contains(next)) focusIndex = null;
  }

  function select(option: SegmentedOption<T>) {
    if (option.disabled) return;
    if (option.value !== value) onChange(option.value);
  }
</script>

<div
  class={['ui-segmented', `ui-segmented-${size}`, { fill }]}
  {role}
  aria-label={ariaLabelledBy ? undefined : ariaLabel}
  aria-labelledby={ariaLabelledBy}
  aria-describedby={ariaDescribedBy}
  onfocusout={handleFocusOut}
>
  {#each options as option, index (option.value)}
    {@const checked = option.value === value}
    <button
      bind:this={buttons[index]}
      type="button"
      class="ui-segment"
      class:checked
      role={role === 'radiogroup' ? 'radio' : undefined}
      aria-checked={role === 'radiogroup' ? checked : undefined}
      aria-pressed={role === 'group' ? checked : undefined}
      aria-label={option.ariaLabel}
      tabindex={index === tabStopIndex ? 0 : -1}
      title={option.title}
      disabled={option.disabled}
      onclick={() => select(option)}
      onkeydown={(e) => handleKeydown(e, index)}
      onfocus={() => (focusIndex = index)}
    >
      {#if option.swatch}
        <span class="ui-segment-swatch" style:background={option.swatch} aria-hidden="true"></span>
      {/if}
      {#if option.icon}
        <span class="ui-segment-icon" aria-hidden="true">{@render option.icon()}</span>
      {/if}
      <span class="ui-segment-label">{option.label}</span>
      {#if option.badge !== undefined && option.badge !== ''}
        <span class="ui-segment-badge">{option.badge}</span>
      {/if}
    </button>
  {/each}
</div>

<style>
  .ui-segmented {
    display: inline-flex;
    align-items: stretch;
    max-width: 100%;
    padding: 2px;
    gap: 2px;
    border: none;
    border-radius: 9px;
    background: var(--bg-track);
  }

  .ui-segmented.fill {
    display: flex;
    width: 100%;
  }

  .ui-segmented-xs {
    border-radius: 7px;
  }

  .ui-segmented-md {
    border-radius: 10px;
  }

  .ui-segment {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    min-width: 0;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--text-secondary);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out, ease),
      color var(--dur-fast) var(--ease-out, ease),
      box-shadow var(--dur-fast) var(--ease-out, ease);
  }

  .ui-segmented.fill .ui-segment {
    flex: 1;
  }

  .ui-segmented-xs .ui-segment {
    height: 22px;
    padding: 0 8px;
    gap: 4px;
    border-radius: 5px;
    font-size: var(--text-xs);
  }

  .ui-segmented-sm .ui-segment {
    height: 26px;
    padding: 0 10px;
    border-radius: 7px;
    font-size: var(--text-sm);
  }

  .ui-segmented-md .ui-segment {
    height: 30px;
    padding: 0 12px;
    gap: 6px;
    border-radius: 8px;
    font-size: var(--text-base);
  }

  .ui-segment:hover:not(:disabled) {
    color: var(--text-primary);
  }

  .ui-segment.checked {
    background: var(--bg-track-active);
    color: var(--text-strong);
    box-shadow: var(--shadow-track-active);
  }

  .ui-segment:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .ui-segment:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .ui-segment-icon {
    display: inline-flex;
    flex: none;
  }

  .ui-segment-label {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .ui-segment-swatch {
    width: 10px;
    height: 10px;
    flex: none;
    border-radius: 50%;
    border: 1px solid var(--border-medium);
  }

  .ui-segment-badge {
    min-width: 16px;
    padding: 0 4px;
    border-radius: 999px;
    background: var(--bg-selected);
    color: var(--text-muted);
    font-size: var(--text-2xs);
    line-height: 14px;
    font-variant-numeric: tabular-nums;
    text-align: center;
  }

  .ui-segment.checked .ui-segment-badge {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  @media (prefers-reduced-motion: reduce) {
    .ui-segment {
      transition: none;
    }
  }
</style>
