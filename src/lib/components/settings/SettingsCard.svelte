<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';

  interface Props extends HTMLAttributes<HTMLElement> {
    as?: 'div' | 'section' | 'form' | 'li';
    icon?: Snippet;
    heading: Snippet;
    actions?: Snippet;
    footer?: Snippet;
    children?: Snippet;
  }

  let { as = 'div', icon, heading, actions, footer, children, ...rest }: Props = $props();
</script>

<svelte:element this={as} class="settings-card" {...rest}>
  <div class="card-hdr">
    <div class="card-title">
      {@render icon?.()}
      {@render heading()}
    </div>
    {#if actions}
      <div class="card-actions">{@render actions()}</div>
    {/if}
  </div>
  {@render children?.()}
  {#if footer}
    <div class="card-footer">{@render footer()}</div>
  {/if}
</svelte:element>

<style>
  .settings-card {
    padding: 12px 14px;
    border-radius: 10px;
    background: var(--bg-surface);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .card-hdr {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .card-title {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 13.5px;
    color: var(--text-strong);
    flex-wrap: wrap;
    min-width: 0;
  }

  .card-title > :global(.setting-text) {
    flex: 1 1 auto;
  }

  .card-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .card-footer {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
  }

  /* Secondary copy inside a card; sections render it as `<p class="card-detail">`. */
  .settings-card :global(.card-detail) {
    margin: 0;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .settings-card :global(.card-detail code) {
    font-family: var(--font-mono);
    font-size: 11px;
  }

  /* Controls inside a card sit on --bg-surface, so lift secondary/surface buttons to --bg-elevated. */
  .settings-card :global(.ui-btn-secondary),
  .settings-card :global(.ui-icon-btn-surface) {
    background: var(--bg-elevated);
    border-color: var(--border-subtle);
  }

  .settings-card :global(.ui-btn-secondary:hover:not(:disabled, [aria-disabled='true'])),
  .settings-card :global(.ui-icon-btn-surface:hover:not(:disabled, [aria-disabled='true'])) {
    background: color-mix(in srgb, var(--text-primary) 5%, var(--bg-elevated));
    border-color: var(--border-medium);
  }

  .settings-card :global(.ui-btn-secondary.active),
  .settings-card :global(.ui-icon-btn-surface.active) {
    background: color-mix(in srgb, var(--text-primary) 9%, var(--bg-elevated));
    border-color: var(--border-medium);
  }
</style>
