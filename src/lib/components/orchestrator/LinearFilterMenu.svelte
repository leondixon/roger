<script lang="ts">
  import { onMount } from 'svelte';
  import { Check } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import { LINEAR_NONE_ID, type LinearFacet, type LinearFilterOption } from '../../linearPane';
  import { listenOutsideClick } from '../../outsideClick';
  import type { LinearAssigneeScope } from '../../types';

  let {
    assignee,
    options,
    activeCount,
    anchorEl,
    paneEl,
    onAssignee,
    onToggle,
    onClear,
    onClose
  }: {
    assignee: LinearAssigneeScope;
    options: Record<LinearFacet, LinearFilterOption[]>;
    activeCount: number;
    anchorEl: HTMLElement;
    paneEl: HTMLElement;
    onAssignee: (assignee: LinearAssigneeScope) => void;
    onToggle: (facet: LinearFacet, option: LinearFilterOption) => void;
    onClear: () => void;
    onClose: (restoreFocus: boolean) => void;
  } = $props();

  const VIEWPORT_PADDING = 8;
  const FACETS: readonly { facet: LinearFacet; label: string }[] = [
    { facet: 'initiatives', label: 'Initiative' },
    { facet: 'projects', label: 'Project' }
  ];
  const ASSIGNEES: readonly { scope: LinearAssigneeScope; label: string }[] = [
    { scope: 'me', label: 'Assigned to me' },
    { scope: 'all', label: 'All issues' }
  ];
  // Rows are numbered through the menu: "Clear filters", then the assignees, then the facets.
  const FIRST_FACET_INDEX = 1 + ASSIGNEES.length;
  const uid = $props.id();

  let panelEl = $state<HTMLDivElement | null>(null);
  let left = $state(0);
  let top = $state(0);
  // Index 0 is "Clear filters", which is only worth landing on when it can do something.
  let cursor = $state(0);

  const sections = $derived.by(() => {
    let next = FIRST_FACET_INDEX;
    return FACETS.flatMap(({ facet, label }) => {
      const rows = options[facet];
      if (!rows.some((o) => o.id !== LINEAR_NONE_ID || o.selected)) return [];
      const start = next;
      next += rows.length;
      return [{ facet, label, rows, start }];
    });
  });
  const items = $derived(
    sections.flatMap(({ facet, rows }) => rows.map((option) => ({ facet, option })))
  );
  const lastIndex = $derived(FIRST_FACET_INDEX + items.length - 1);
  const activeIndex = $derived(Math.min(cursor, lastIndex));

  const itemId = (index: number) => `${uid}-item-${index}`;

  onMount(() => {
    cursor = activeCount > 0 ? 0 : 1 + ASSIGNEES.findIndex((a) => a.scope === assignee);
    updatePosition();
    panelEl?.focus({ preventScroll: true });
  });

  // Positioned on open and window resize only. The pane is anchored at the bottom, so filtering
  // moves its header, and following the button would pull the menu from under the cursor.
  function updatePosition() {
    if (!panelEl || !anchorEl.isConnected) return;
    const paneRect = paneEl.getBoundingClientRect();
    const buttonRect = anchorEl.getBoundingClientRect();
    const maxLeft = window.innerWidth - panelEl.offsetWidth - VIEWPORT_PADDING;
    const maxTop = window.innerHeight - panelEl.offsetHeight - VIEWPORT_PADDING;
    left = Math.max(VIEWPORT_PADDING, Math.min(paneRect.right + VIEWPORT_PADDING, maxLeft));
    top = Math.max(VIEWPORT_PADDING, Math.min(buttonRect.top, maxTop));
  }

  function choose(index: number) {
    if (index === 0) {
      if (activeCount > 0) onClear();
      return;
    }
    if (index < FIRST_FACET_INDEX) {
      onAssignee(ASSIGNEES[index - 1].scope);
      // The list reloads and its facets change, so the menu has nothing stable to stay on.
      onClose(true);
      return;
    }
    const item = items[index - FIRST_FACET_INDEX];
    if (item) onToggle(item.facet, item.option);
  }

  function moveTo(index: number) {
    cursor = Math.max(0, Math.min(index, lastIndex));
    document.getElementById(itemId(cursor))?.scrollIntoView({ block: 'nearest' });
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === 'Tab') {
      // Focus returns to the button first, so the browser's Tab carries on from there.
      onClose(true);
      return;
    }
    if (e.key === 'ArrowDown') moveTo(activeIndex + 1);
    else if (e.key === 'ArrowUp') moveTo(activeIndex - 1);
    else if (e.key === 'Home') moveTo(0);
    else if (e.key === 'End') moveTo(lastIndex);
    else if (e.key === 'Enter' || e.key === ' ') choose(activeIndex);
    else return;
    e.preventDefault();
  }

  function handleFocusOut(e: FocusEvent) {
    const next = e.relatedTarget;
    if (!(next instanceof Node) || panelEl?.contains(next) || anchorEl.contains(next)) return;
    onClose(false);
  }

  $effect(() => registerEscapeLayer(`orch-linear-filter-${uid}`, () => onClose(true)));

  $effect(() =>
    listenOutsideClick(
      () => [panelEl, anchorEl],
      () => onClose(false)
    )
  );
</script>

<svelte:window onresize={updatePosition} />

<div
  bind:this={panelEl}
  class="linear-filter-menu"
  role="menu"
  aria-label="Filter Linear issues"
  aria-activedescendant={itemId(activeIndex)}
  tabindex="-1"
  style:left="{left}px"
  style:top="{top}px"
  onkeydown={handleKeydown}
  onfocusout={handleFocusOut}
>
  <!-- Focus stays on the menu (aria-activedescendant), which owns keyboard handling. -->
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_interactive_supports_focus -->
  <div
    id={itemId(0)}
    role="menuitem"
    aria-disabled={activeCount === 0}
    class="filter-item filter-clear"
    class:active={activeIndex === 0}
    onpointermove={() => (cursor = 0)}
    onclick={() => choose(0)}
  >
    <span class="filter-check" aria-hidden="true"></span>
    <span class="filter-name">Clear filters</span>
  </div>

  <div class="filter-group" role="group" aria-labelledby={`${uid}-assignee`}>
    <div class="filter-heading" id={`${uid}-assignee`}>Assignee</div>
    {#each ASSIGNEES as row, i (row.scope)}
      {@const index = 1 + i}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_interactive_supports_focus -->
      <div
        id={itemId(index)}
        role="menuitemradio"
        aria-checked={assignee === row.scope}
        class="filter-item"
        class:active={activeIndex === index}
        onpointermove={() => (cursor = index)}
        onclick={() => choose(index)}
      >
        <span class="filter-check" aria-hidden="true">
          {#if assignee === row.scope}<Check size={12} />{/if}
        </span>
        <span class="filter-name">{row.label}</span>
      </div>
    {/each}
  </div>

  {#each sections as section (section.facet)}
    <div class="filter-group" role="group" aria-labelledby={`${uid}-${section.facet}`}>
      <div class="filter-heading" id={`${uid}-${section.facet}`}>{section.label}</div>
      {#each section.rows as option, i (option.id)}
        {@const index = section.start + i}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_interactive_supports_focus -->
        <div
          id={itemId(index)}
          role="menuitemcheckbox"
          aria-checked={option.selected}
          class="filter-item"
          class:active={activeIndex === index}
          class:empty={option.count === 0}
          onpointermove={() => (cursor = index)}
          onclick={() => choose(index)}
        >
          <span class="filter-check" aria-hidden="true">
            {#if option.selected}<Check size={12} />{/if}
          </span>
          <span class="filter-name" title={option.name}>{option.name}</span>
          <span class="filter-count">{option.count}</span>
        </div>
      {/each}
    </div>
  {/each}
</div>

<style>
  /* No scrollbar-width or scrollbar-color here: either one brings back the native white bar. */
  .linear-filter-menu {
    position: fixed;
    z-index: var(--z-popover);
    width: 232px;
    max-width: calc(100vw - 16px);
    max-height: min(440px, calc(100vh - 16px));
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 4px;
    overflow-y: auto;
    overscroll-behavior: contain;
    /* Keeps keyboard moves clear of the pinned "Clear filters" row. */
    scroll-padding-top: 30px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-pop);
    color: var(--text-primary);
    outline: none;
    animation: linear-filter-in var(--dur-fast) var(--ease-out);
  }

  .linear-filter-menu:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .filter-group {
    display: flex;
    flex-direction: column;
    flex: 0 0 auto;
    gap: 1px;
  }

  .filter-heading {
    padding: 2px 7px;
    color: var(--text-muted);
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }

  .filter-item {
    display: flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 6px;
    min-height: 26px;
    padding: 0 7px 0 4px;
    border-radius: var(--radius-sm);
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    user-select: none;
  }

  .filter-clear {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--bg-elevated);
  }

  .filter-item.active {
    background: color-mix(in srgb, var(--text-primary) 8%, var(--bg-elevated));
  }

  .linear-filter-menu:focus-visible .filter-item.active {
    box-shadow: inset 0 0 0 1px var(--focus-ring);
  }

  .filter-item.empty {
    color: var(--text-muted);
  }

  .filter-item[aria-disabled='true'] {
    color: color-mix(in srgb, var(--text-muted) 60%, var(--bg-elevated));
    cursor: default;
  }

  .filter-check {
    flex: none;
    width: 16px;
    display: inline-flex;
    justify-content: center;
    color: var(--accent-text);
  }

  .filter-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .filter-count {
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
  }

  @keyframes linear-filter-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .linear-filter-menu {
      animation: none;
    }
  }
</style>
