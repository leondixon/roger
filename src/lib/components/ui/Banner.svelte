<script lang="ts">
  import type { Snippet } from 'svelte';
  import { CircleAlert, CircleCheck, Info, TriangleAlert, X } from 'lucide-svelte';

  interface Props {
    tone?: 'error' | 'warning' | 'info' | 'success';
    compact?: boolean;
    title?: string;
    /** Defaults to `alert` for errors, `status` otherwise. */
    role?: 'alert' | 'status';
    /** An expected failure (form, setup, outage), not an app error for auto-fix. */
    noAutoFix?: boolean;
    onDismiss?: () => void;
    dismissLabel?: string;
    icon?: Snippet;
    actions?: Snippet;
    children: Snippet;
  }

  let {
    tone = 'info',
    compact = false,
    title,
    role,
    noAutoFix = false,
    onDismiss,
    dismissLabel = 'Dismiss',
    icon,
    actions,
    children
  }: Props = $props();

  const resolvedRole = $derived(role ?? (tone === 'error' ? 'alert' : 'status'));
  const iconSize = $derived(compact ? 14 : 16);
</script>

<div class={['ui-banner', `ui-banner-${tone}`, { compact }]} role={resolvedRole} data-no-autofix={noAutoFix ? '' : undefined}>
  <span class="ui-banner-icon" aria-hidden="true">
    {#if icon}
      {@render icon()}
    {:else if tone === 'error'}
      <CircleAlert size={iconSize} />
    {:else if tone === 'warning'}
      <TriangleAlert size={iconSize} />
    {:else if tone === 'success'}
      <CircleCheck size={iconSize} />
    {:else}
      <Info size={iconSize} />
    {/if}
  </span>
  <div class="ui-banner-body">
    {#if title}
      <p class="ui-banner-title">{title}</p>
    {/if}
    <div class="ui-banner-content">{@render children()}</div>
  </div>
  {#if actions}
    <div class="ui-banner-actions">{@render actions()}</div>
  {/if}
  {#if onDismiss}
    <button type="button" class="ui-banner-dismiss" aria-label={dismissLabel} title={dismissLabel} onclick={onDismiss}>
      <X size={14} aria-hidden="true" />
    </button>
  {/if}
</div>

<style>
  .ui-banner {
    --banner-fg: var(--accent-text);
    --banner-soft: var(--accent-soft);
    --banner-border: var(--accent-border);

    display: flex;
    align-items: flex-start;
    gap: 10px;
    min-width: 0;
    padding: 10px 12px;
    border: none;
    border-radius: var(--radius-md);
    background: var(--banner-soft);
    color: var(--text-primary);
    font-size: var(--text-base);
    line-height: 1.45;
  }

  .ui-banner.compact {
    gap: 8px;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    font-size: var(--text-sm);
  }

  .ui-banner-error {
    --banner-fg: var(--danger);
    --banner-soft: var(--danger-soft);
    --banner-border: var(--danger-border);
  }

  .ui-banner-warning {
    --banner-fg: var(--warning);
    --banner-soft: var(--warning-soft);
    --banner-border: var(--warning-border);
  }

  .ui-banner-success {
    --banner-fg: var(--success);
    --banner-soft: var(--success-soft);
    --banner-border: var(--success-border);
  }

  .ui-banner-icon {
    display: inline-flex;
    flex: none;
    padding-top: 1px;
    color: var(--banner-fg);
  }

  .ui-banner.compact .ui-banner-icon {
    padding-top: 2px;
  }

  .ui-banner-body {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .ui-banner-title {
    margin: 0 0 2px;
    font-weight: 600;
    color: var(--text-strong);
  }

  .ui-banner-content {
    color: var(--text-primary);
  }

  .ui-banner-content :global(p) {
    margin: 0;
  }

  .ui-banner-actions {
    display: flex;
    align-items: center;
    flex: none;
    gap: 6px;
    align-self: center;
  }

  .ui-banner-dismiss {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 22px;
    height: 22px;
    margin: -2px -4px -2px 0;
    border-radius: 5px;
    color: var(--text-secondary);
  }

  .ui-banner-dismiss:hover {
    background: var(--bg-selected);
    color: var(--text-primary);
  }
</style>
