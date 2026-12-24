<script lang="ts">
  import { untrack } from 'svelte';
  import { ArrowDownToLine, MessageSquare, Quote } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import { listenOutsideClick } from '../../outsideClick';
  import { isMac } from '../shell/platform';

  interface Props {
    top: number;
    left: number;
    primaryLabel?: string;
    sideChatLabel?: string | null;
    secondaryLabel?: string | null;
    onPrimary: () => void;
    onSideChat?: () => void;
    onSecondary?: () => void;
    onDismiss?: () => void;
  }

  let {
    top,
    left,
    primaryLabel = 'Quote',
    sideChatLabel = null,
    secondaryLabel = null,
    onPrimary,
    onSideChat,
    onSecondary,
    onDismiss
  }: Props = $props();

  let toolbarEl = $state<HTMLDivElement | null>(null);
  const uid = $props.id();
  const modLabel = isMac ? '⌘⇧' : 'Ctrl+Shift+';

  $effect(() =>
    untrack(() => registerEscapeLayer(`orch-selection-toolbar-${uid}`, () => onDismiss?.()))
  );

  $effect(() => {
    if (!onDismiss) return;
    return listenOutsideClick(
      () => [toolbarEl],
      () => onDismiss()
    );
  });

  function toolbarButtons(): HTMLButtonElement[] {
    return toolbarEl ? Array.from(toolbarEl.querySelectorAll<HTMLButtonElement>('button')) : [];
  }

  $effect(() => {
    const onWindowKeydown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.shiftKey && !e.altKey) {
        if (e.code === 'KeyQ') {
          e.preventDefault();
          onPrimary();
        } else if (e.code === 'KeyS' && sideChatLabel && onSideChat) {
          e.preventDefault();
          onSideChat();
        } else if (e.code === 'KeyL' && secondaryLabel && onSecondary) {
          e.preventDefault();
          onSecondary();
        }
        return;
      }
      if (e.altKey && e.key === 'ArrowDown' && !e.metaKey && !e.ctrlKey) {
        e.preventDefault();
        toolbarButtons()[0]?.focus();
      }
    };
    window.addEventListener('keydown', onWindowKeydown);
    return () => window.removeEventListener('keydown', onWindowKeydown);
  });

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight' || e.key === 'Home' || e.key === 'End') {
      const buttons = toolbarButtons();
      if (buttons.length === 0) return;
      e.preventDefault();
      const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
      let next: number;
      if (e.key === 'Home') next = 0;
      else if (e.key === 'End') next = buttons.length - 1;
      else {
        const delta = e.key === 'ArrowRight' ? 1 : -1;
        next = current < 0 ? 0 : (current + delta + buttons.length) % buttons.length;
      }
      buttons[next].focus();
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  bind:this={toolbarEl}
  class="selection-toolbar"
  role="toolbar"
  tabindex="-1"
  aria-label="Selection actions (Alt+Down to focus)"
  aria-orientation="horizontal"
  style:transform={`translate3d(${Math.round(left)}px, ${Math.round(top)}px, 0)`}
  onmousedown={(e) => e.preventDefault()}
  onkeydown={handleKeydown}
>
  <button
    type="button"
    class="sel-btn"
    onclick={onPrimary}
    aria-label={primaryLabel}
    aria-keyshortcuts="Meta+Shift+Q Control+Shift+Q"
    title={`${primaryLabel} (${modLabel}Q)`}
  >
    <Quote size={13} aria-hidden="true" />
    <span>{primaryLabel}</span>
  </button>
  {#if sideChatLabel && onSideChat}
    <span class="sel-sep" aria-hidden="true"></span>
    <button
      type="button"
      class="sel-btn accent"
      tabindex="-1"
      onclick={onSideChat}
      aria-label={sideChatLabel}
      aria-keyshortcuts="Meta+Shift+S Control+Shift+S"
      title={`${sideChatLabel} (${modLabel}S)`}
    >
      <MessageSquare size={13} aria-hidden="true" />
      <span>{sideChatLabel}</span>
    </button>
  {/if}
  {#if secondaryLabel && onSecondary}
    <span class="sel-sep" aria-hidden="true"></span>
    <button
      type="button"
      class="sel-btn accent"
      tabindex="-1"
      onclick={onSecondary}
      aria-label={secondaryLabel}
      aria-keyshortcuts="Meta+Shift+L Control+Shift+L"
      title={`${secondaryLabel} (${modLabel}L)`}
    >
      <ArrowDownToLine size={13} aria-hidden="true" />
      <span>{secondaryLabel}</span>
    </button>
  {/if}
</div>

<style>
  .selection-toolbar {
    position: absolute;
    top: 0;
    left: 0;
    z-index: 60;
    will-change: transform;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 4px;
    border: 1px solid var(--border-medium);
    border-radius: 10px;
    background: var(--bg-elevated);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.44);
    user-select: none;
    animation: sel-pop-in var(--motion-fast, 120ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
  }

  @keyframes sel-pop-in {
    from {
      opacity: 0;
      translate: 0 3px;
      scale: 0.97;
    }
    to {
      opacity: 1;
      translate: 0 0;
      scale: 1;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .selection-toolbar {
      animation: none;
    }
  }

  .sel-sep {
    width: 1px;
    height: 16px;
    background: var(--border-subtle);
    margin: 0 2px;
  }

  .sel-btn {
    height: 26px;
    padding: 0 9px;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: 12px;
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
    white-space: nowrap;
    transition:
      background-color var(--motion-fast, 120ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1)),
      color var(--motion-fast, 120ms) var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1));
  }

  .sel-btn:hover {
    background: var(--sidebar-row-hover);
    color: var(--text-strong);
  }

  .sel-btn.accent:hover {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .sel-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }
</style>
