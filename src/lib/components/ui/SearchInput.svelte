<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  import { untrack } from 'svelte';
  import { Search, X } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import Kbd from './Kbd.svelte';

  interface Props extends Omit<HTMLInputAttributes, 'value' | 'size' | 'type' | 'aria-label'> {
    value: string;
    placeholder?: string;
    ariaLabel: string;
    size?: 'sm' | 'md';
    clearable?: boolean;
    autofocus?: boolean;
    /** Hint shown while the field is empty, e.g. `⌘K`. Purely visual. */
    shortcut?: string;
    inputEl?: HTMLInputElement | null;
    onClear?: () => void;
  }

  let {
    value = $bindable(''),
    placeholder = 'Search',
    ariaLabel,
    size = 'md',
    clearable = true,
    autofocus = false,
    shortcut,
    inputEl = $bindable(null),
    onClear,
    class: className,
    disabled,
    onfocus,
    onblur,
    ...rest
  }: Props = $props();

  const uid = $props.id();
  let focused = $state(false);

  const iconSize = $derived(size === 'sm' ? 12 : 14);
  const hasText = $derived(value.length > 0);

  $effect(() => {
    if (autofocus) inputEl?.focus();
  });

  function clear() {
    value = '';
    onClear?.();
    inputEl?.focus();
  }

  // The escape stack listens in the capture phase, so a plain keydown handler here would lose to an
  // enclosing modal/popover. Registering a layer while there is text makes Escape clear first.
  $effect(() => {
    if (!focused || !clearable || !hasText || disabled) return;
    return untrack(() =>
      registerEscapeLayer(`ui-search-${uid}`, () => {
        clear();
        return true;
      })
    );
  });
</script>

<div class={['ui-search', `ui-search-${size}`, className]}>
  <Search class="ui-search-icon" size={iconSize} aria-hidden="true" />
  <input
    bind:this={inputEl}
    bind:value
    type="search"
    class="ui-search-input"
    {placeholder}
    aria-label={ariaLabel}
    autocomplete="off"
    spellcheck="false"
    {disabled}
    onfocus={(e) => {
      focused = true;
      onfocus?.(e);
    }}
    onblur={(e) => {
      focused = false;
      onblur?.(e);
    }}
    {...rest}
  />
  {#if clearable && value && !disabled}
    <button type="button" class="ui-search-clear" aria-label="Clear search" title="Clear search" onclick={clear}>
      <X size={iconSize} aria-hidden="true" />
    </button>
  {:else if shortcut}
    <span class="ui-search-shortcut" aria-hidden="true"><Kbd size="xs">{shortcut}</Kbd></span>
  {/if}
</div>

<style>
  .ui-search {
    position: relative;
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    padding: 0 6px 0 8px;
    border: none;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    color: var(--text-muted);
    transition: background-color var(--dur-fast) ease;
  }

  .ui-search:hover {
    background: var(--bg-surface-hover);
  }

  .ui-search:focus-within {
    background: var(--bg-surface-hover);
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .ui-search-sm {
    height: 26px;
    border-radius: var(--radius-sm);
  }

  .ui-search-md {
    height: 32px;
  }

  .ui-search :global(.ui-search-icon) {
    flex: none;
  }

  .ui-search-input {
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0;
    border: none;
    outline: none;
    background: transparent;
    color: var(--text-primary);
    font-size: var(--text-base);
    user-select: text;
  }

  .ui-search-sm .ui-search-input {
    font-size: var(--text-sm);
  }

  .ui-search-input:focus-visible {
    outline: none;
  }

  .ui-search-input::placeholder {
    color: var(--text-muted);
  }

  .ui-search-input::-webkit-search-cancel-button,
  .ui-search-input::-webkit-search-decoration {
    -webkit-appearance: none;
    appearance: none;
  }

  .ui-search-clear {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 20px;
    height: 20px;
    border-radius: 4px;
    color: var(--text-muted);
  }

  .ui-search-clear:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .ui-search-clear:focus-visible {
    outline-offset: 0;
  }

  .ui-search-shortcut {
    display: inline-flex;
    flex: none;
  }

  @media (prefers-reduced-motion: reduce) {
    .ui-search {
      transition: none;
    }
  }
</style>
