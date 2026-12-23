<script lang="ts">
  import { onDestroy, type Snippet } from 'svelte';
  import { computeFloatingPosition } from '../floating';
  import { registerEscapeLayer } from '../escapeStack';
  import { listenOutsideClick } from '../outsideClick';
  import type { LinearIssuePreviewData } from '../linearMentions';
  import LinearIssuePreviewCard from './LinearIssuePreviewCard.svelte';

  interface Props {
    preview: LinearIssuePreviewData;
    /** Inline trigger snippet receiving handlers to wire hover/focus/click previewing. */
    trigger: Snippet<
      [
        {
          open: boolean;
          onmouseenter: () => void;
          onmouseleave: () => void;
          onfocus: () => void;
          onblur: (e: FocusEvent) => void;
          onclick: (e: MouseEvent) => void;
        }
      ]
    >;
  }

  let { preview, trigger }: Props = $props();

  const MAX_PANEL_HEIGHT = 480;
  const uid = $props.id();
  const layerKey = `linear-preview-${uid}`;

  let anchorEl = $state<HTMLSpanElement | null>(null);
  let panelEl = $state<HTMLDivElement | null>(null);
  let open = $state(false);
  let left = $state(0);
  let top = $state<number | null>(null);
  let bottom = $state<number | null>(null);
  let maxHeight = $state<number | null>(null);

  let openTimer: ReturnType<typeof setTimeout> | null = null;
  let closeTimer: ReturnType<typeof setTimeout> | null = null;

  function clearTimers() {
    if (openTimer) {
      clearTimeout(openTimer);
      openTimer = null;
    }
    if (closeTimer) {
      clearTimeout(closeTimer);
      closeTimer = null;
    }
  }

  function scheduleOpen() {
    if (closeTimer) {
      clearTimeout(closeTimer);
      closeTimer = null;
    }
    if (open || openTimer) return;
    openTimer = setTimeout(() => {
      openTimer = null;
      open = true;
    }, 130);
  }

  function scheduleClose() {
    if (openTimer) {
      clearTimeout(openTimer);
      openTimer = null;
    }
    if (!open || closeTimer) return;
    closeTimer = setTimeout(() => {
      closeTimer = null;
      open = false;
    }, 140);
  }

  function openNow() {
    clearTimers();
    open = true;
  }

  function closeNow() {
    clearTimers();
    open = false;
  }

  function handleFocusOut(e: FocusEvent) {
    const next = e.relatedTarget as Node | null;
    if (next && (anchorEl?.contains(next) || panelEl?.contains(next))) return;
    scheduleClose();
  }

  function handleClick(e: MouseEvent) {
    e.stopPropagation();
    if (open) closeNow();
    else openNow();
  }

  function updatePosition() {
    if (!anchorEl || !panelEl) return;
    const rect = anchorEl.getBoundingClientRect();
    const pos = computeFloatingPosition(
      rect,
      { width: panelEl.offsetWidth || 320, height: panelEl.scrollHeight || 160 },
      { placement: 'top', align: 'start', offset: 8, padding: 8 }
    );
    left = pos.left;
    maxHeight = Math.min(pos.maxHeight, MAX_PANEL_HEIGHT);
    if (pos.placement === 'top') {
      top = null;
      bottom = Math.max(8, Math.round(window.innerHeight - rect.top + 8));
    } else {
      top = pos.top;
      bottom = null;
    }
  }

  $effect(() => {
    if (!open) return;
    return registerEscapeLayer(layerKey, () => {
      closeNow();
      return true;
    });
  });

  $effect(() => {
    if (!open) return;
    return listenOutsideClick(
      () => [panelEl, anchorEl],
      () => closeNow()
    );
  });

  $effect(() => {
    if (!open || !anchorEl || !panelEl) return;
    updatePosition();
    const onRelayout = () => updatePosition();
    window.addEventListener('resize', onRelayout);
    window.addEventListener('scroll', onRelayout, true);
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(onRelayout) : null;
    ro?.observe(panelEl);
    ro?.observe(anchorEl);
    return () => {
      window.removeEventListener('resize', onRelayout);
      window.removeEventListener('scroll', onRelayout, true);
      ro?.disconnect();
    };
  });

  onDestroy(clearTimers);
</script>

<span bind:this={anchorEl} class="lip-anchor">
  {@render trigger({
    open,
    onmouseenter: scheduleOpen,
    onmouseleave: scheduleClose,
    onfocus: openNow,
    onblur: handleFocusOut,
    onclick: handleClick
  })}
<!-- No whitespace before the block: it would end up in the text around the trigger. -->
</span>{#if open}
  <div
    bind:this={panelEl}
    class="lip-popover"
    role="dialog"
    aria-label={`Linear issue ${preview.code} preview`}
    tabindex="-1"
    style:left="{left}px"
    style:top={top === null ? undefined : `${top}px`}
    style:bottom={bottom === null ? undefined : `${bottom}px`}
    style:max-height={maxHeight === null ? undefined : `${maxHeight}px`}
    onmouseenter={openNow}
    onmouseleave={scheduleClose}
    onfocusout={handleFocusOut}
  >
    <LinearIssuePreviewCard {preview} showOpenLink full />
  </div>
{/if}

<style>
  .lip-anchor {
    display: inline-flex;
    align-items: center;
    min-width: 0;
    max-width: 100%;
  }

  .lip-popover {
    position: fixed;
    z-index: var(--z-popover);
    display: flex;
    flex-direction: column;
    width: 320px;
    max-width: calc(100vw - 16px);
    padding: 10px 12px;
    overflow-y: auto;
    overscroll-behavior: contain;
    border: none;
    border-radius: var(--radius-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-pop);
    color: var(--text-primary);
    outline: none;
    animation: lip-pop-in var(--dur-fast) var(--ease-out);
  }

  @keyframes lip-pop-in {
    from {
      opacity: 0;
      transform: translateY(2px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .lip-popover {
      animation: none;
    }
  }
</style>
