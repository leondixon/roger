<script lang="ts">
  import { ArrowUp } from 'lucide-svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import { Spinner } from '../ui';

  interface Props extends Omit<HTMLButtonAttributes, 'class' | 'children' | 'aria-label' | 'aria-busy'> {
    label: string;
    loading?: boolean;
  }

  let { label, loading = false, disabled = false, type = 'submit', title = label, ...rest }: Props =
    $props();
</script>

<button
  {...rest}
  {type}
  class="composer-send"
  {disabled}
  {title}
  aria-label={label}
  aria-busy={loading ? 'true' : undefined}
>
  {#if loading}
    <Spinner size={14} />
  {:else}
    <ArrowUp size={16} aria-hidden="true" />
  {/if}
</button>

<style>
  .composer-send {
    width: var(--composer-send-size, 30px);
    height: var(--composer-send-size, 30px);
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: none;
    border-radius: 50%;
    background: var(--composer-send-bg, var(--accent-color));
    color: var(--composer-send-ink, var(--text-on-accent));
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out),
      opacity var(--dur-fast) var(--ease-out);
  }

  .composer-send:hover:not(:disabled) {
    background: var(--composer-send-hover, var(--accent-hover));
  }

  .composer-send:disabled {
    background: var(--bg-surface-active);
    color: var(--text-secondary);
    cursor: default;
    opacity: 0.7;
  }

  .composer-send:focus-visible {
    outline: 2px solid var(--composer-send-focus, var(--focus-ring));
    outline-offset: 2px;
  }

  @media (prefers-reduced-motion: reduce) {
    .composer-send {
      transition: none;
    }
  }
</style>
