<script lang="ts">
  import type { Snippet } from 'svelte';
  import { untrack } from 'svelte';
  import { computeFloatingPosition, type FloatingAlign, type FloatingPlacement } from '../../floating';
  import { listenOutsideClick } from '../../outsideClick';
  import { registerEscapeLayer } from '../../escapeStack';

  interface Props {
    open: boolean;
    anchorEl: HTMLElement | null;
    /** `restoreFocus` is true for Escape, false for outside clicks and sibling popovers opening. */
    onClose: (restoreFocus?: boolean) => void;
    id?: string;
    /** why: opening a popover closes every other one, told apart by this key on the app-wide `roger:close-popovers` event. */
    popoverKey?: string;
    placement?: FloatingPlacement;
    align?: FloatingAlign;
    offset?: number;
    role?: 'menu' | 'listbox' | 'dialog';
    ariaLabel?: string;
    ariaLabelledBy?: string;
    minWidth?: string;
    maxWidth?: string;
    /** Focus the panel on open unless focus already moved inside it. Disable for comboboxes that keep focus in an input. */
    autofocus?: boolean;
    panelEl?: HTMLDivElement | null;
    onkeydown?: (e: KeyboardEvent) => void;
    children: Snippet;
  }

  let {
    open,
    anchorEl,
    onClose,
    id,
    popoverKey,
    placement = 'bottom',
    align = 'start',
    offset = 6,
    role = 'dialog',
    ariaLabel,
    ariaLabelledBy,
    minWidth,
    maxWidth = 'min(360px, calc(100vw - 16px))',
    autofocus = true,
    panelEl = $bindable(null),
    onkeydown,
    children
  }: Props = $props();

  const uid = $props.id();
  const key = $derived(popoverKey ?? `ui-popover-${uid}`);
  const EDGE_PADDING = 8;

  let left = $state(0);
  let top = $state<number | null>(null);
  let bottom = $state<number | null>(null);
  let maxHeight = $state<number | null>(null);

  function updatePosition() {
    if (!anchorEl || !panelEl) return;
    const rect = anchorEl.getBoundingClientRect();
    const pos = computeFloatingPosition(
      rect,
      { width: panelEl.offsetWidth, height: panelEl.scrollHeight },
      { placement, align, offset, padding: EDGE_PADDING }
    );
    left = pos.left;
    maxHeight = pos.maxHeight;
    // Anchor upward panels by `bottom` so content that grows while open expands away from the trigger.
    if (pos.placement === 'top') {
      top = null;
      bottom = Math.max(EDGE_PADDING, Math.round(window.innerHeight - rect.top + offset));
    } else {
      top = pos.top;
      bottom = null;
    }
  }

  $effect(() => {
    if (!open) return;
    untrack(() => {
      window.dispatchEvent(new CustomEvent('roger:close-popovers', { detail: key }));
    });
  });

  $effect(() => {
    if (!open) return;
    const ownKey = key;
    const onClosePopovers = (e: Event) => {
      if ((e as CustomEvent<unknown>).detail !== ownKey) onClose(false);
    };
    window.addEventListener('roger:close-popovers', onClosePopovers);
    return () => window.removeEventListener('roger:close-popovers', onClosePopovers);
  });

  $effect(() => {
    if (!open) return;
    const layerKey = key;
    return untrack(() =>
      registerEscapeLayer(layerKey, () => {
        onClose(true);
        return true;
      })
    );
  });

  $effect(() => {
    if (!open) return;
    return listenOutsideClick(
      () => [panelEl, anchorEl],
      () => onClose(false)
    );
  });

  $effect(() => {
    if (!open || !anchorEl || !panelEl) return;
    const panel = panelEl;
    const anchor = anchorEl;
    updatePosition();
    const onResize = () => updatePosition();
    const onScroll = (e: Event) => {
      if (e.target instanceof Node && panel.contains(e.target)) return;
      updatePosition();
    };
    window.addEventListener('resize', onResize);
    window.addEventListener('scroll', onScroll, true);
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(onResize) : null;
    ro?.observe(panel);
    ro?.observe(anchor);
    return () => {
      window.removeEventListener('resize', onResize);
      window.removeEventListener('scroll', onScroll, true);
      ro?.disconnect();
    };
  });

  $effect(() => {
    if (!open || !autofocus || !panelEl) return;
    const panel = panelEl;
    const frame = requestAnimationFrame(() => {
      if (!panel.contains(document.activeElement)) panel.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  });
</script>

{#if open}
  <div
    bind:this={panelEl}
    {id}
    class="ui-popover"
    {role}
    aria-label={ariaLabelledBy ? undefined : ariaLabel}
    aria-labelledby={ariaLabelledBy}
    tabindex="-1"
    style:left="{left}px"
    style:top={top === null ? undefined : `${top}px`}
    style:bottom={bottom === null ? undefined : `${bottom}px`}
    style:max-height={maxHeight === null ? undefined : `${maxHeight}px`}
    style:min-width={minWidth}
    style:max-width={maxWidth}
    {onkeydown}
  >
    {@render children()}
  </div>
{/if}

<style>
  .ui-popover {
    position: fixed;
    z-index: var(--z-popover);
    display: flex;
    flex-direction: column;
    padding: 4px;
    overflow-y: auto;
    overscroll-behavior: contain;
    border: none;
    border-radius: var(--radius-lg);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-pop);
    color: var(--text-primary);
    outline: none;
    animation: ui-popover-in var(--dur-fast) var(--ease-out);
  }

  @keyframes ui-popover-in {
    from { opacity: 0; transform: translateY(-2px); }
    to { opacity: 1; transform: translateY(0); }
  }

  @media (prefers-reduced-motion: reduce) {
    .ui-popover {
      animation: none;
    }
  }
</style>
