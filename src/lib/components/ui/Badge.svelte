<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  import type { BadgeTone } from './types';

  interface Props extends HTMLAttributes<HTMLSpanElement> {
    tone?: BadgeTone;
    variant?: 'soft' | 'solid' | 'outline';
    size?: 'xs' | 'sm';
    pill?: boolean;
    dot?: boolean;
    pulse?: boolean;
    mono?: boolean;
    children: Snippet;
  }

  let {
    tone = 'neutral',
    variant = 'soft',
    size = 'sm',
    pill = false,
    dot = false,
    pulse = false,
    mono = false,
    children,
    class: className,
    ...rest
  }: Props = $props();
</script>

<span
  class={[
    'ui-badge',
    `ui-badge-${tone}`,
    `ui-badge-${variant}`,
    `ui-badge-${size}`,
    { pill, mono },
    className
  ]}
  {...rest}
>
  {#if dot}
    <span class="ui-badge-dot" class:pulse aria-hidden="true"></span>
  {/if}
  {@render children()}
</span>

<style>
  .ui-badge {
    --badge-fg: var(--text-secondary);
    --badge-soft: var(--bg-selected);
    --badge-border: var(--border-subtle);
    --badge-fill: var(--text-secondary);
    --badge-on-fill: var(--bg-elevated);

    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: none;
    max-width: 100%;
    border: 1px solid transparent;
    border-radius: 4px;
    font-weight: 500;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .ui-badge-xs {
    height: 16px;
    padding: 0 5px;
    font-size: var(--text-2xs);
    line-height: 14px;
  }

  .ui-badge-sm {
    height: 18px;
    padding: 0 6px;
    font-size: var(--text-xs);
    line-height: 16px;
  }

  .ui-badge.pill {
    border-radius: 999px;
  }

  .ui-badge.mono {
    font-family: var(--font-mono);
    letter-spacing: 0;
  }

  .ui-badge-accent {
    --badge-fg: var(--accent-text);
    --badge-soft: var(--accent-soft);
    --badge-border: var(--accent-border);
    --badge-fill: var(--accent-color);
    --badge-on-fill: var(--text-on-accent);
  }

  .ui-badge-success {
    --badge-fg: var(--success);
    --badge-soft: var(--success-soft);
    --badge-border: var(--success-border);
    --badge-fill: var(--success);
    --badge-on-fill: var(--bg-elevated);
  }

  .ui-badge-warning {
    --badge-fg: var(--warning);
    --badge-soft: var(--warning-soft);
    --badge-border: var(--warning-border);
    --badge-fill: var(--warning);
    --badge-on-fill: var(--bg-elevated);
  }

  .ui-badge-danger {
    --badge-fg: var(--danger);
    --badge-soft: var(--danger-soft);
    --badge-border: var(--danger-border);
    --badge-fill: var(--danger-fill);
    --badge-on-fill: var(--text-on-danger);
  }

  .ui-badge-muted {
    --badge-fg: var(--text-muted);
    --badge-soft: transparent;
    --badge-border: var(--border-subtle);
    --badge-fill: var(--bg-surface-active);
    --badge-on-fill: var(--text-secondary);
  }

  .ui-badge-soft {
    background: var(--badge-soft);
    color: var(--badge-fg);
  }

  .ui-badge-solid {
    background: var(--badge-fill);
    color: var(--badge-on-fill);
  }

  .ui-badge-outline {
    background: var(--badge-soft);
    color: var(--badge-fg);
  }

  .ui-badge-muted.ui-badge-outline {
    background: var(--bg-selected);
  }

  .ui-badge-dot {
    width: 6px;
    height: 6px;
    flex: none;
    border-radius: 50%;
    background: currentColor;
  }

  .ui-badge-dot.pulse {
    animation: ui-badge-pulse 1.6s var(--ease-in-out) infinite;
  }

  @keyframes ui-badge-pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.35; }
  }

  @media (prefers-reduced-motion: reduce) {
    .ui-badge-dot.pulse {
      animation: none;
    }
  }
</style>
