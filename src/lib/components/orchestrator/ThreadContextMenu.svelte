<script lang="ts" module>
  export type ThreadContextAction =
    | 'flag'
    | 'toggle_autonomy'
    | 'stop_loop_graceful'
    | 'stop_loop_now'
    | 'open_activity'
    | 'attach'
    | 'block'
    | 'cancel'
    | 'delete';
</script>

<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { Activity, Flag, Hourglass, Paperclip, Repeat, Square, Trash2, X, Zap } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import { clampContextMenuPosition } from '../../orchestratorRoutingFeedback';
  import { describeTaskLoopBadge } from '../../orchestratorThreadsHud';
  import { listenOutsideClick } from '../../outsideClick';
  import type { OrchTask } from '../../types';

  interface Props {
    task: OrchTask;
    /** Requested viewport position; clamped on mount so the menu stays on screen. */
    x: number;
    y: number;
    active: boolean;
    canBlock: boolean;
    onAction: (action: ThreadContextAction) => void;
    onClose: (restoreFocus: boolean) => void;
  }

  let { task, x, y, active, canBlock, onAction, onClose }: Props = $props();

  const canToggleAutonomy = $derived(
    !task.merged_at &&
      !task.acknowledged_at &&
      task.status !== 'cancelled' &&
      task.status !== 'completed'
  );
  const autonomyEnabled = $derived(task.autonomy_mode === 'full');
  const loopBadge = $derived(describeTaskLoopBadge(task));
  const loopActive = $derived(Boolean(loopBadge?.active));
  const stopAfterCurrent = $derived(Boolean(task.loop_state?.stop_after_current));

  let menuEl = $state<HTMLDivElement | null>(null);
  let left = $state(untrack(() => x));
  let top = $state(untrack(() => y));

  function menuItems(): HTMLButtonElement[] {
    return [
      ...(menuEl?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)') ?? [])
    ];
  }

  onMount(() => {
    if (menuEl) {
      const rect = menuEl.getBoundingClientRect();
      const clamped = clampContextMenuPosition({
        x,
        y,
        menuWidth: rect.width,
        menuHeight: rect.height,
        viewportWidth: window.innerWidth,
        viewportHeight: window.innerHeight,
        pad: 8
      });
      left = clamped.left;
      top = clamped.top;
    }
    menuItems()[0]?.focus();

    const unregisterEscape = registerEscapeLayer('orch-thread-context-menu', () => onClose(true));
    const unlistenOutside = listenOutsideClick(
      () => [menuEl],
      () => onClose(false)
    );
    return () => {
      unregisterEscape();
      unlistenOutside();
    };
  });

  function handleKeydown(e: KeyboardEvent) {
    const items = menuItems();
    if (items.length === 0) return;
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);
    let next = -1;
    if (e.key === 'ArrowDown') next = (idx + 1) % items.length;
    else if (e.key === 'ArrowUp') next = (idx - 1 + items.length) % items.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = items.length - 1;
    else if (e.key === 'Tab') {
      e.preventDefault();
      onClose(true);
      return;
    } else return;
    e.preventDefault();
    items[next]?.focus();
  }
</script>

<div
  bind:this={menuEl}
  class="ctx-menu"
  role="menu"
  tabindex="-1"
  aria-label={`Actions for ${task.title}`}
  style:left={`${left}px`}
  style:top={`${top}px`}
  onkeydown={handleKeydown}
>
  <button
    type="button"
    role="menuitem"
    class="ctx-item flag-item"
    onclick={() => onAction('flag')}
  >
    <Flag size={13} class="flag-icon" aria-hidden="true" />
    <span>Flag wrong model…</span>
  </button>
  <div class="ctx-sep" role="separator"></div>
  <button type="button" role="menuitem" class="ctx-item" onclick={() => onAction('open_activity')}>
    <Activity size={13} aria-hidden="true" />
    <span>Open activity</span>
  </button>
  {#if canToggleAutonomy}
    <button
      type="button"
      role="menuitem"
      class="ctx-item"
      onclick={() => onAction('toggle_autonomy')}
    >
      <Zap size={12} aria-hidden="true" />
      <span>{autonomyEnabled ? 'Disable Autonomous mode' : 'Enable Autonomous mode'}</span>
    </button>
  {/if}
  {#if loopActive}
    <button
      type="button"
      role="menuitem"
      class="ctx-item"
      disabled={stopAfterCurrent}
      onclick={() => onAction('stop_loop_graceful')}
    >
      <Repeat size={12} aria-hidden="true" />
      <span>Stop loop after pass</span>
    </button>
    <button
      type="button"
      role="menuitem"
      class="ctx-item"
      onclick={() => onAction('stop_loop_now')}
    >
      <Square size={12} aria-hidden="true" />
      <span>Stop loop now</span>
    </button>
  {/if}
  <button type="button" role="menuitem" class="ctx-item" onclick={() => onAction('attach')}>
    <Paperclip size={13} aria-hidden="true" />
    <span>Attach to launcher</span>
    <span class="ctx-hint">⇧Click</span>
  </button>
  {#if canBlock}
    <button type="button" role="menuitem" class="ctx-item" onclick={() => onAction('block')}>
      <Hourglass size={13} aria-hidden="true" />
      <span>Blocked by…</span>
    </button>
  {/if}
  <div class="ctx-sep" role="separator"></div>
  {#if active}
    <button
      type="button"
      role="menuitem"
      class="ctx-item danger"
      onclick={() => onAction('cancel')}
    >
      <X size={13} aria-hidden="true" />
      <span>Cancel thread</span>
    </button>
  {:else}
    <button
      type="button"
      role="menuitem"
      class="ctx-item danger"
      onclick={() => onAction('delete')}
    >
      <Trash2 size={13} aria-hidden="true" />
      <span>Remove thread</span>
    </button>
  {/if}
</div>

<style>
  .ctx-menu {
    position: fixed;
    z-index: var(--z-dropdown);
    min-width: 196px;
    padding: 4px;
    display: flex;
    flex-direction: column;
    gap: 1px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow-pop);
    animation: ctx-in var(--motion-fast) var(--ease-out);
  }

  .ctx-menu:focus {
    outline: none;
  }

  .ctx-item {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 8px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-sm);
    text-align: left;
    cursor: pointer;
  }

  .ctx-item:hover,
  .ctx-item:focus-visible {
    background: var(--bg-surface-hover);
    outline: none;
  }

  .ctx-item:focus-visible {
    box-shadow: inset 0 0 0 2px var(--focus-ring);
  }

  .ctx-item :global(.flag-icon) {
    color: var(--roger-amber);
    flex: 0 0 auto;
  }

  .ctx-item.danger {
    color: var(--danger);
  }

  .ctx-item:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .ctx-hint {
    margin-left: auto;
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
  }

  .ctx-sep {
    height: 1px;
    margin: 3px 4px;
    background: var(--border-subtle);
  }

  @keyframes ctx-in {
    from {
      opacity: 0;
      transform: scale(0.98);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .ctx-menu {
      animation: none;
    }
  }
</style>
