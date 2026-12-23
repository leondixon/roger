<script lang="ts" module>
  export interface MenuOption {
    id: string;
    name: string;
    description?: string;
  }
</script>

<script lang="ts">
  import { Check, ChevronDown } from 'lucide-svelte';
  import Popover from '../ui/Popover.svelte';

  interface Props {
    /** Prefix for the trigger (`-trigger`), listbox (`-list`), and option (`-opt-N`) ids. */
    id: string;
    /** Id of the visible row label; names both the trigger and the listbox. */
    labelId: string;
    options: MenuOption[];
    value: string;
    onSelect: (id: string) => void;
    disabled?: boolean;
  }

  let { id, labelId, options, value, onSelect, disabled = false }: Props = $props();

  let open = $state(false);
  let activeIndex = $state(0);
  let triggerEl = $state<HTMLButtonElement | null>(null);
  let panelEl = $state<HTMLDivElement | null>(null);
  let minWidth = $state('260px');

  const current = $derived(options.find((o) => o.id.toLowerCase() === (value || '').toLowerCase()));
  const selectedIndex = $derived(options.findIndex((o) => o.id === current?.id));

  // Popover doesn't forward arbitrary attributes, so set the active descendant on its panel directly.
  $effect(() => {
    panelEl?.setAttribute('aria-activedescendant', `${id}-opt-${activeIndex}`);
  });

  function openMenu(startIndex: number) {
    minWidth = `${Math.max(260, triggerEl?.offsetWidth ?? 0)}px`;
    activeIndex = startIndex;
    open = true;
  }

  function close(restoreFocus = false) {
    if (!open) return;
    open = false;
    if (restoreFocus) triggerEl?.focus();
  }

  function choose(index: number) {
    const opt = options[index];
    close(true);
    if (opt) onSelect(opt.id);
  }

  function handleTriggerKeydown(e: KeyboardEvent) {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const selected = Math.max(0, selectedIndex);
    openMenu(e.key === 'ArrowDown' ? Math.min(selected + 1, options.length - 1) : Math.max(selected - 1, 0));
  }

  function handleListKeydown(e: KeyboardEvent) {
    const last = options.length - 1;
    if (e.key === 'ArrowDown') activeIndex = Math.min(activeIndex + 1, last);
    else if (e.key === 'ArrowUp') activeIndex = Math.max(activeIndex - 1, 0);
    else if (e.key === 'Home') activeIndex = 0;
    else if (e.key === 'End') activeIndex = last;
    else if (e.key === 'Enter' || e.key === ' ') choose(activeIndex);
    else if (e.key === 'Tab') {
      close();
      return;
    } else return;
    e.preventDefault();
  }
</script>

<button
  bind:this={triggerEl}
  type="button"
  id={`${id}-trigger`}
  class="menu-trigger"
  {disabled}
  aria-haspopup="listbox"
  aria-expanded={open}
  aria-controls={open ? `${id}-list` : undefined}
  aria-labelledby={`${labelId} ${id}-trigger`}
  onclick={() => (open ? close() : openMenu(Math.max(0, selectedIndex)))}
  onkeydown={handleTriggerKeydown}
>
  <span class="menu-trigger-text">{current?.name ?? (value || 'Default')}</span>
  {#if !disabled}<ChevronDown size={13} aria-hidden="true" />{/if}
</button>

<Popover
  {open}
  anchorEl={triggerEl}
  onClose={close}
  id={`${id}-list`}
  role="listbox"
  ariaLabelledBy={labelId}
  align="end"
  offset={4}
  {minWidth}
  bind:panelEl
  onkeydown={handleListKeydown}
>
  {#each options as opt, i (opt.id)}
    {@const selected = opt.id === current?.id}
    <!-- Focus stays on the listbox (aria-activedescendant), which owns keyboard handling. -->
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_interactive_supports_focus -->
    <div
      id={`${id}-opt-${i}`}
      role="option"
      aria-selected={selected}
      class="menu-option"
      class:active={i === activeIndex}
      onpointermove={() => (activeIndex = i)}
      onclick={() => choose(i)}
    >
      <span class="menu-check" aria-hidden="true">
        {#if selected}<Check size={13} />{/if}
      </span>
      <span class="menu-option-text">
        <span class="menu-option-name">{opt.name}</span>
        {#if opt.description}
          <span class="menu-option-desc">{opt.description}</span>
        {/if}
      </span>
    </div>
  {/each}
</Popover>

<style>
  .menu-trigger {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    width: 240px;
    max-width: 100%;
    height: 30px;
    padding: 0 8px 0 10px;
    border-radius: 7px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: 12.5px;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) ease,
      border-color var(--dur-fast) ease;
  }

  .menu-trigger:disabled {
    color: var(--text-muted);
    cursor: default;
  }

  .menu-trigger:hover:not(:disabled),
  .menu-trigger[aria-expanded='true'] {
    background: color-mix(in srgb, var(--text-primary) 5%, var(--bg-elevated));
    border-color: var(--border-medium);
  }

  .menu-trigger:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .menu-trigger :global(svg) {
    color: var(--text-muted);
  }

  .menu-trigger-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .menu-option {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    padding: 6px 8px 6px 4px;
    border-radius: var(--radius-md);
    cursor: pointer;
    user-select: none;
  }

  .menu-option.active {
    background: var(--bg-surface-hover);
  }

  :global(.ui-popover:focus-visible) .menu-option.active {
    box-shadow: inset 0 0 0 1px var(--focus-ring);
  }

  .menu-check {
    flex: none;
    width: 16px;
    height: 18px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--accent-text);
  }

  .menu-option-text {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .menu-option-name {
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text-primary);
    line-height: 18px;
  }

  .menu-option-desc {
    font-size: 11.5px;
    line-height: 1.35;
    color: var(--text-secondary);
  }

  @media (prefers-reduced-motion: reduce) {
    .menu-trigger {
      transition: none;
    }
  }
</style>
