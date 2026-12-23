<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    title: string;
    description?: string;
    compact?: boolean;
    icon?: Snippet;
    children?: Snippet;
    actions?: Snippet;
  }

  let { title, description, compact = false, icon, children, actions }: Props = $props();
</script>

<div class="ui-empty" class:compact>
  {#if icon}
    <div class="ui-empty-icon" aria-hidden="true">{@render icon()}</div>
  {/if}
  <p class="ui-empty-title">{title}</p>
  {#if description}
    <p class="ui-empty-description">{description}</p>
  {/if}
  {#if children}
    <div class="ui-empty-content">{@render children()}</div>
  {/if}
  {#if actions}
    <div class="ui-empty-actions">{@render actions()}</div>
  {/if}
</div>

<style>
  .ui-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-width: 0;
    padding: var(--space-6) var(--space-4);
    text-align: center;
    color: var(--text-secondary);
  }

  .ui-empty.compact {
    gap: 4px;
    padding: var(--space-3) var(--space-2);
  }

  .ui-empty-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 36px;
    height: 36px;
    margin-bottom: 4px;
    border: none;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    color: var(--text-muted);
  }

  .ui-empty.compact .ui-empty-icon {
    width: 28px;
    height: 28px;
    margin-bottom: 2px;
    border-radius: var(--radius-sm);
  }

  .ui-empty-title {
    margin: 0;
    font-size: var(--text-md);
    font-weight: 600;
    color: var(--text-primary);
  }

  .ui-empty.compact .ui-empty-title {
    font-size: var(--text-base);
  }

  .ui-empty-description {
    max-width: 36ch;
    margin: 0;
    font-size: var(--text-base);
    line-height: 1.5;
    color: var(--text-secondary);
  }

  .ui-empty.compact .ui-empty-description {
    font-size: var(--text-sm);
  }

  .ui-empty-content {
    max-width: 100%;
  }

  .ui-empty-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 8px;
  }
</style>
