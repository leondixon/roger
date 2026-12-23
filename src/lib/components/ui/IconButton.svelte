<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';

  interface Props extends Omit<HTMLButtonAttributes, 'type' | 'aria-label' | 'title'> {
    ariaLabel: string;
    variant?: 'ghost' | 'surface' | 'subtle' | 'danger';
    size?: 'xs' | 'sm' | 'md';
    active?: boolean;
    /** Defaults to `ariaLabel` so mouse users get the same name as screen readers. Pass '' to suppress. */
    title?: string;
    type?: 'button' | 'submit' | 'reset';
    el?: HTMLButtonElement | null;
    children: Snippet;
  }

  let {
    ariaLabel,
    variant = 'ghost',
    size = 'sm',
    active = false,
    title,
    type = 'button',
    el = $bindable(null),
    children,
    class: className,
    ...rest
  }: Props = $props();

  const resolvedTitle = $derived(title === '' ? undefined : (title ?? ariaLabel));
</script>

<button
  bind:this={el}
  {type}
  class={['ui-icon-btn', `ui-icon-btn-${variant}`, `ui-icon-btn-${size}`, { active }, className]}
  aria-label={ariaLabel}
  title={resolvedTitle}
  {...rest}
>
  {@render children()}
</button>

<style>
  .ui-icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    padding: 0;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    color: var(--text-secondary);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) ease,
      border-color var(--dur-fast) ease,
      color var(--dur-fast) ease;
  }

  .ui-icon-btn :global(svg) {
    flex: none;
  }

  .ui-icon-btn-xs {
    width: 22px;
    height: 22px;
    border-radius: var(--radius-sm);
  }

  .ui-icon-btn-sm {
    width: 28px;
    height: 28px;
    border-radius: 7px;
  }

  .ui-icon-btn-md {
    width: 32px;
    height: 32px;
    border-radius: var(--radius-md);
  }

  .ui-icon-btn:disabled,
  .ui-icon-btn[aria-disabled='true'] {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .ui-icon-btn-ghost {
    background: transparent;
  }

  .ui-icon-btn-ghost:hover:not(:disabled, [aria-disabled='true']) {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .ui-icon-btn-ghost.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .ui-icon-btn-surface {
    background: var(--bg-surface);
    color: var(--text-primary);
  }

  .ui-icon-btn-surface:hover:not(:disabled, [aria-disabled='true']) {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .ui-icon-btn-surface.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .ui-icon-btn-subtle {
    background: var(--bg-track);
    border-color: transparent;
  }

  .ui-icon-btn-subtle:hover:not(:disabled, [aria-disabled='true']) {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .ui-icon-btn-subtle.active {
    background: var(--bg-track-active);
    color: var(--text-strong);
    box-shadow: var(--shadow-track-active);
  }

  .ui-icon-btn-danger {
    background: transparent;
  }

  .ui-icon-btn-danger:hover:not(:disabled, [aria-disabled='true']),
  .ui-icon-btn-danger.active {
    background: var(--danger-soft);
    color: var(--danger);
  }

  @media (prefers-reduced-motion: reduce) {
    .ui-icon-btn {
      transition: none;
    }
  }
</style>
