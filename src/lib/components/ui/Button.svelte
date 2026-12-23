<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import Spinner from './Spinner.svelte';

  interface Props extends Omit<HTMLButtonAttributes, 'type'> {
    variant?: 'primary' | 'secondary' | 'danger' | 'ghost' | 'subtle';
    size?: 'xs' | 'sm' | 'md';
    active?: boolean;
    /** Shows a spinner and blocks clicks without dropping focus (uses aria-disabled, not disabled). */
    loading?: boolean;
    type?: 'button' | 'submit' | 'reset';
    el?: HTMLButtonElement | null;
    children: Snippet;
  }

  let {
    variant = 'secondary',
    size = 'md',
    active = false,
    loading = false,
    type = 'button',
    el = $bindable(null),
    children,
    class: className,
    disabled,
    onclick,
    'aria-disabled': ariaDisabled,
    'aria-busy': ariaBusy,
    ...rest
  }: Props = $props();

  const spinnerSize = $derived(size === 'xs' ? 10 : 12);

  function handleClick(e: MouseEvent & { currentTarget: EventTarget & HTMLButtonElement }) {
    if (loading) {
      e.preventDefault();
      return;
    }
    onclick?.(e);
  }
</script>

<button
  bind:this={el}
  {type}
  class={['ui-btn', `ui-btn-${variant}`, `ui-btn-${size}`, { active, loading }, className]}
  {disabled}
  aria-disabled={loading ? true : ariaDisabled}
  aria-busy={loading ? true : ariaBusy}
  onclick={handleClick}
  {...rest}
>
  {#if loading}
    <Spinner size={spinnerSize} />
  {/if}
  {@render children()}
</button>

<style>
  .ui-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    flex: none;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) ease,
      border-color var(--dur-fast) ease,
      color var(--dur-fast) ease;
  }

  .ui-btn-xs {
    height: 22px;
    padding: 0 8px;
    gap: 4px;
    border-radius: var(--radius-sm);
    font-size: var(--text-xs);
    line-height: 14px;
  }

  .ui-btn-sm {
    height: 26px;
    padding: 0 10px;
    border-radius: 7px;
    font-size: var(--text-sm);
    line-height: 16px;
  }

  .ui-btn-md {
    height: 30px;
    padding: 0 12px;
    font-size: 12.5px;
    line-height: 16px;
  }

  .ui-btn:disabled,
  .ui-btn[aria-disabled='true'] {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .ui-btn.loading {
    cursor: progress;
  }

  .ui-btn-primary {
    background: var(--accent-color);
    color: var(--text-on-accent);
  }

  .ui-btn-primary:hover:not(:disabled, [aria-disabled='true']),
  .ui-btn-primary.active {
    background: var(--accent-hover);
  }

  .ui-btn-secondary {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-primary);
  }

  .ui-btn-secondary:hover:not(:disabled, [aria-disabled='true']) {
    background: var(--bg-surface-active);
    border-color: var(--border-strong);
    color: var(--text-strong);
  }

  .ui-btn-secondary.active {
    background: var(--bg-surface-active);
    border-color: var(--border-strong);
    color: var(--text-strong);
  }

  .ui-btn-danger {
    background: var(--danger-fill);
    color: var(--text-on-danger);
  }

  .ui-btn-danger:hover:not(:disabled, [aria-disabled='true']),
  .ui-btn-danger.active {
    background: var(--danger-fill-hover);
  }

  .ui-btn-ghost {
    background: transparent;
    color: var(--text-secondary);
  }

  .ui-btn-ghost:hover:not(:disabled, [aria-disabled='true']) {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .ui-btn-ghost.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .ui-btn-subtle {
    background: var(--bg-track);
    border-color: transparent;
    color: var(--text-primary);
  }

  .ui-btn-subtle:hover:not(:disabled, [aria-disabled='true']) {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .ui-btn-subtle.active {
    background: var(--bg-track-active);
    color: var(--text-strong);
    box-shadow: var(--shadow-track-active);
  }

  @media (prefers-reduced-motion: reduce) {
    .ui-btn {
      transition: none;
    }
  }
</style>
