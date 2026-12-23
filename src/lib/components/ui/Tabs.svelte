<script lang="ts" generics="T extends string">
  import Badge from './Badge.svelte';
  import { tabId, tabPanelId, type BadgeTone, type TabBadgeTone, type TabItem } from './types';

  interface Props {
    tabs: TabItem<T>[];
    active: T;
    onSelect: (id: T) => void;
    ariaLabel: string;
    /** Tab buttons get `${idPrefix}-tab-${id}`; give panels `tabPanelId(idPrefix, id)`. */
    idPrefix: string;
    size?: 'xs' | 'sm' | 'md';
    compact?: boolean;
    fill?: boolean;
    scrollable?: boolean;
    /** Keep focus on the currently focused control (e.g. a search input) when clicking a tab. */
    preserveFocus?: boolean;
    /** Override `aria-controls` when every tab controls the same shared panel element. */
    controlsId?: string;
    /** Render only the tab icon (plus optional badge/dot) and keep the label screen-reader-only. */
    iconOnly?: boolean;
    variant?: 'segmented' | 'pill' | 'underline';
    el?: HTMLDivElement | null;
  }

  let {
    tabs,
    active,
    onSelect,
    ariaLabel,
    idPrefix,
    size,
    compact = false,
    fill = false,
    scrollable = false,
    preserveFocus = false,
    controlsId,
    iconOnly = false,
    variant = 'segmented',
    el = $bindable(null)
  }: Props = $props();

  const resolvedSize = $derived<'xs' | 'sm' | 'md'>(size ?? (compact ? 'xs' : 'sm'));

  const buttons: (HTMLButtonElement | null)[] = $state([]);

  const activeIndex = $derived(tabs.findIndex((t) => t.id === active));
  const tabStopIndex = $derived(activeIndex === -1 ? 0 : activeIndex);

  const BADGE_TONE: Record<TabBadgeTone, BadgeTone> = {
    neutral: 'neutral',
    accent: 'accent',
    danger: 'danger',
    live: 'success'
  };

  // Scroll only the tablist itself; scrollIntoView would also scroll every scrollable ancestor.
  $effect(() => {
    const btn = buttons[activeIndex];
    if (!scrollable || !el || !btn) return;
    const start = btn.offsetLeft;
    const end = start + btn.offsetWidth;
    if (start < el.scrollLeft) el.scrollLeft = start;
    else if (end > el.scrollLeft + el.clientWidth) el.scrollLeft = end - el.clientWidth;
  });

  function handleKeydown(e: KeyboardEvent, index: number) {
    const n = tabs.length;
    let target: number | null = null;
    if (e.key === 'ArrowRight') target = (index + 1) % n;
    else if (e.key === 'ArrowLeft') target = (index - 1 + n) % n;
    else if (e.key === 'Home') target = 0;
    else if (e.key === 'End') target = n - 1;
    if (target === null) return;
    e.preventDefault();
    buttons[target]?.focus();
    if (tabs[target].id !== active) onSelect(tabs[target].id);
  }
</script>

<div
  bind:this={el}
  class={['ui-tabs', `ui-tabs-${variant}`, `ui-tabs-${resolvedSize}`, { compact, fill, scrollable }]}
  role="tablist"
  aria-label={ariaLabel}
>
  {#each tabs as tab, index (tab.id)}
    {@const selected = tab.id === active}
    <button
      bind:this={buttons[index]}
      id={tabId(idPrefix, tab.id)}
      type="button"
      role="tab"
      class="ui-tab"
      class:selected
      aria-selected={selected}
      aria-controls={controlsId ?? (selected ? tabPanelId(idPrefix, tab.id) : undefined)}
      tabindex={index === tabStopIndex ? 0 : -1}
      title={tab.title ?? (iconOnly ? tab.label : undefined)}
      onmousedown={preserveFocus ? (e) => e.preventDefault() : undefined}
      onclick={() => {
        if (!selected) onSelect(tab.id);
      }}
      onkeydown={(e) => handleKeydown(e, index)}
    >
      {#if tab.icon}
        <span class="ui-tab-icon" aria-hidden="true">{@render tab.icon()}</span>
      {/if}
      <span class={iconOnly ? 'sr-only' : 'ui-tab-label'}>{tab.label}</span>
      {#if tab.badge !== undefined && tab.badge !== ''}
        {@const tone = tab.badgeTone ?? 'neutral'}
        <Badge size="xs" pill tone={BADGE_TONE[tone]} dot={tone === 'live'} pulse={tone === 'live'}>
          {tab.badge}
        </Badge>
      {/if}
      {#if tab.dot}
        <span class="ui-tab-dot" data-tone={tab.dotTone ?? 'accent'} aria-hidden="true"></span>
        <span class="sr-only">(updated)</span>
      {/if}
    </button>
  {/each}
</div>

<style>
  .ui-tabs {
    display: inline-flex;
    align-items: stretch;
    gap: 2px;
    max-width: 100%;
    min-width: 0;
  }

  .ui-tabs.fill {
    display: flex;
    width: 100%;
  }

  .ui-tabs.scrollable {
    position: relative;
    display: flex;
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: none;
  }

  .ui-tabs.scrollable::-webkit-scrollbar {
    display: none;
  }

  .ui-tabs-segmented {
    padding: 2px;
    border-radius: 9px;
    background: var(--bg-track);
  }

  .ui-tabs-segmented.ui-tabs-xs {
    border-radius: 7px;
  }

  .ui-tabs-segmented.ui-tabs-md {
    border-radius: 10px;
  }

  .ui-tabs-underline {
    display: flex;
    gap: 4px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .ui-tab {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    flex: none;
    min-width: 0;
    height: 26px;
    padding: 0 10px;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--text-secondary);
    font-size: var(--text-sm);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out, ease),
      color var(--dur-fast) var(--ease-out, ease),
      box-shadow var(--dur-fast) var(--ease-out, ease);
  }

  .ui-tabs.fill .ui-tab {
    flex: 1;
  }

  .ui-tabs-xs .ui-tab {
    height: 22px;
    padding: 0 8px;
    gap: 4px;
    border-radius: 5px;
    font-size: var(--text-xs);
  }

  .ui-tabs-md .ui-tab {
    height: 30px;
    padding: 0 12px;
    gap: 6px;
    border-radius: 8px;
    font-size: var(--text-base);
  }

  .ui-tab:hover {
    color: var(--text-primary);
  }

  .ui-tab.selected {
    color: var(--text-strong);
  }

  .ui-tab:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .ui-tabs-segmented .ui-tab.selected {
    background: var(--bg-track-active);
    box-shadow: var(--shadow-track-active);
  }

  .ui-tabs-pill .ui-tab:hover:not(.selected) {
    background: var(--bg-surface-hover);
  }

  .ui-tabs-pill .ui-tab.selected {
    background: var(--bg-track-active);
    box-shadow: var(--shadow-track-active);
  }

  .ui-tabs-underline .ui-tab {
    height: 30px;
    padding: 0 4px;
    border-radius: 0;
    margin-bottom: -1px;
    font-size: var(--text-base);
  }

  .ui-tabs-underline .ui-tab::after {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    bottom: -1px;
    height: 2px;
    border-radius: 999px;
    background: transparent;
    transition: background-color var(--dur-fast) ease;
  }

  .ui-tabs-underline .ui-tab.selected::after {
    background: var(--accent-color);
  }

  .ui-tab-icon {
    display: inline-flex;
    flex: none;
  }

  .ui-tab-label {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .ui-tab-dot {
    width: 5px;
    height: 5px;
    flex: none;
    border-radius: 50%;
    background: var(--unread-dot);
  }

  .ui-tab-dot[data-tone='warning'] {
    background: var(--warning);
  }

  .ui-tab-dot[data-tone='danger'] {
    background: var(--danger);
  }

  @media (prefers-reduced-motion: reduce) {
    .ui-tab,
    .ui-tab::after {
      transition: none;
    }
  }
</style>
