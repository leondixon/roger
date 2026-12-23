<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';

  interface Props extends HTMLAttributes<HTMLElement> {
    size?: 'xs' | 'sm';
    children: Snippet;
  }

  let { size = 'sm', children, class: className, ...rest }: Props = $props();
</script>

<kbd class={['ui-kbd', `ui-kbd-${size}`, className]} {...rest}>{@render children()}</kbd>

<style>
  .ui-kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    border: none;
    border-radius: 4px;
    background: var(--bg-surface-active);
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-weight: 500;
    text-align: center;
    white-space: nowrap;
  }

  .ui-kbd-xs {
    min-width: 14px;
    height: 14px;
    padding: 0 3px;
    font-size: var(--text-2xs);
    line-height: 12px;
  }

  .ui-kbd-sm {
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    font-size: 10.5px;
    line-height: 14px;
  }
</style>
