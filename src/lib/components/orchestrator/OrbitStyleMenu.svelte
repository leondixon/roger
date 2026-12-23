<script lang="ts">
  import { Check, Settings } from 'lucide-svelte';
  import { ORBIT_STYLES, type OrbitViewMode } from '../../repoDomainNetwork';
  import Popover from '../ui/Popover.svelte';

  interface Props {
    value: OrbitViewMode;
    onChange: (mode: OrbitViewMode) => void;
  }

  let { value, onChange }: Props = $props();

  let open = $state(false);
  let buttonEl = $state<HTMLButtonElement | null>(null);
  let panelEl = $state<HTMLDivElement | null>(null);

  $effect(() => {
    panelEl?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus({ preventScroll: true });
  });

  function close(restoreFocus = false) {
    open = false;
    if (restoreFocus) buttonEl?.focus();
  }

  function choose(mode: OrbitViewMode) {
    onChange(mode);
    close(true);
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Tab') {
      close(true);
      return;
    }
    const items = [...(panelEl?.querySelectorAll<HTMLElement>('[role="menuitemradio"]') ?? [])];
    const current = items.findIndex((item) => item === document.activeElement);
    const targets: Record<string, number> = {
      ArrowDown: (current + 1) % items.length,
      ArrowUp: (Math.max(current, 0) - 1 + items.length) % items.length,
      Home: 0,
      End: items.length - 1
    };
    if (!(e.key in targets)) return;
    e.preventDefault();
    items[targets[e.key]]?.focus();
  }
</script>

<button
  bind:this={buttonEl}
  type="button"
  class="style-btn"
  class:open
  aria-label="Orbit style"
  aria-haspopup="menu"
  aria-expanded={open}
  title="Orbit style"
  onclick={() => (open = !open)}
>
  <Settings size={13} aria-hidden="true" />
</button>

<Popover
  {open}
  anchorEl={buttonEl}
  onClose={close}
  role="menu"
  ariaLabel="Orbit style"
  align="end"
  minWidth="248px"
  autofocus={false}
  bind:panelEl
  onkeydown={handleKeydown}
>
  {#each ORBIT_STYLES as style (style.mode)}
    <button
      type="button"
      role="menuitemradio"
      aria-checked={value === style.mode}
      tabindex="-1"
      class="style-item"
      onclick={() => choose(style.mode)}
    >
      <span class="style-check" aria-hidden="true">
        {#if value === style.mode}<Check size={12} />{/if}
      </span>
      <span class="style-text">
        <span class="style-name">{style.label}</span>
        <span class="style-hint">{style.hint}</span>
      </span>
    </button>
  {/each}
</Popover>

<style>
  .style-btn {
    display: inline-grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 1px solid var(--border-subtle);
    border-radius: 50%;
    background: var(--glass-pill-bg);
    color: var(--text-secondary);
    cursor: pointer;
  }

  .style-btn:hover,
  .style-btn.open {
    background: var(--glass-pill-hover);
    color: var(--text-primary);
  }

  .style-btn:focus-visible,
  .style-item:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -1px;
  }

  .style-item {
    display: flex;
    gap: 6px;
    width: 100%;
    padding: 6px 8px 6px 4px;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    text-align: left;
    cursor: pointer;
  }

  .style-item:hover,
  .style-item:focus {
    background: color-mix(in srgb, var(--text-primary) 8%, var(--bg-elevated));
  }

  .style-check {
    display: inline-flex;
    justify-content: center;
    flex: none;
    width: 16px;
    padding-top: 2px;
    color: var(--accent-text);
  }

  .style-text {
    display: grid;
  }

  .style-name {
    font-weight: 550;
  }

  .style-hint {
    color: var(--text-secondary);
  }
</style>
