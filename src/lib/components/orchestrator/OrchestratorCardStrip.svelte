<script lang="ts">
  import { computeFloatingPosition } from '../../floating';
  import {
    DECK_TONE_COLORS,
    deckCardLabel,
    deckCardPopup,
    deckCardTabText,
    deckCardThread,
    deckCardTitle,
    deckCardTone,
    deckCardTooltip
  } from '../../orchestratorDeckCards';
  import { store } from '../../stores/app.svelte';
  import type { OrchDeckCard } from '../../stores/orchestrator.svelte';

  interface Props {
    cards: OrchDeckCard[];
    isQuiet?: boolean;
    onOpenCard: (key: string) => void;
    onHoverThread?: (taskId: string | null) => void;
  }

  let { cards, isQuiet = false, onOpenCard, onHoverThread }: Props = $props();

  const tipId = $props.id();

  let wrapEl = $state<HTMLDivElement | null>(null);
  let stripEl = $state<HTMLElement | null>(null);
  let tipEl = $state<HTMLDivElement | null>(null);
  let hoveredCardKey = $state<string | null>(null);
  let hoveredEl = $state<HTMLButtonElement | null>(null);
  let tipLeft = $state(0);
  let tipTop = $state(0);
  let tipReady = $state(false);

  const hoveredCard = $derived(
    hoveredCardKey ? (cards.find((c) => c.key === hoveredCardKey) ?? null) : null
  );
  const hoveredPopup = $derived(hoveredCard ? deckCardPopup(hoveredCard, store.projectPrefixById) : null);

  function showTip(card: OrchDeckCard, el: HTMLButtonElement) {
    hoveredCardKey = card.key;
    hoveredEl = el;
    tipReady = false;
    onHoverThread?.(card.task?.id ?? null);
  }

  function clearTip(cardKey: string) {
    if (hoveredCardKey !== cardKey) return;
    hoveredCardKey = null;
    hoveredEl = null;
    tipReady = false;
    onHoverThread?.(null);
  }

  function handleOpenCard(key: string) {
    hoveredCardKey = null;
    hoveredEl = null;
    tipReady = false;
    onOpenCard(key);
  }

  function updateTipPosition() {
    if (!hoveredEl || !tipEl || !stripEl || !wrapEl) return;
    const wrapRect = wrapEl.getBoundingClientRect();
    const stripRect = stripEl.getBoundingClientRect();
    const tabRect = hoveredEl.getBoundingClientRect();
    const visibleLeft = Math.max(stripRect.left, tabRect.left);
    const visibleRight = Math.min(stripRect.right, tabRect.right);
    const anchorLeft = visibleRight > visibleLeft ? visibleLeft : tabRect.left;
    const anchorRight = visibleRight > visibleLeft ? visibleRight : tabRect.right;
    const pos = computeFloatingPosition(
      {
        top: stripRect.top,
        bottom: stripRect.bottom,
        left: anchorLeft,
        right: anchorRight
      },
      {
        width: tipEl.offsetWidth || 260,
        height: tipEl.offsetHeight || 52
      },
      { placement: 'bottom', align: 'center', offset: 8, padding: 8 }
    );
    tipLeft = Math.round(pos.left - wrapRect.left);
    tipTop = Math.round(pos.top - wrapRect.top);
    tipReady = true;
  }

  $effect(() => {
    if (!hoveredCard || !hoveredEl || !tipEl || !stripEl || !wrapEl) {
      tipReady = false;
      return;
    }
    updateTipPosition();
    const onRelayout = () => updateTipPosition();
    window.addEventListener('resize', onRelayout);
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(onRelayout) : null;
    ro?.observe(tipEl);
    ro?.observe(stripEl);
    return () => {
      window.removeEventListener('resize', onRelayout);
      ro?.disconnect();
    };
  });
</script>

<div bind:this={wrapEl} class="card-strip-wrap">
  <nav
    bind:this={stripEl}
    class="card-strip"
    aria-label="Cards waiting for you"
    onscroll={updateTipPosition}
  >
    {#if isQuiet}
      <button
        type="button"
        class="strip-pill"
        title="Open the first card"
        onclick={() => handleOpenCard(cards[0].key)}
      >
        <span class="strip-dot" style:background="var(--warning)" aria-hidden="true"></span>
        <span>{cards.length} {cards.length === 1 ? 'needs' : 'need'} you</span>
      </button>
    {:else}
      {#each cards as card (card.key)}
        <button
          type="button"
          class="strip-pill"
          aria-describedby={hoveredCardKey === card.key ? tipId : undefined}
          aria-label={deckCardThread(card)
            ? `Open ${deckCardTooltip(card, store.projectPrefixById)}`
            : `Open ${deckCardLabel(card)}: ${deckCardTitle(card)}`}
          onclick={() => handleOpenCard(card.key)}
          onpointerenter={(e) => showTip(card, e.currentTarget)}
          onpointerleave={() => clearTip(card.key)}
          onfocus={(e) => showTip(card, e.currentTarget)}
          onblur={() => clearTip(card.key)}
        >
          <span
            class="strip-dot"
            style:background={DECK_TONE_COLORS[deckCardTone(card)]}
            aria-hidden="true"
          ></span>
          <span>{deckCardTabText(card, store.projectPrefixById)}</span>
        </button>
      {/each}
    {/if}
  </nav>

  {#if hoveredCard && hoveredPopup}
    <div
      bind:this={tipEl}
      id={tipId}
      class="strip-tip"
      class:ready={tipReady}
      role="tooltip"
      style:left="{tipLeft}px"
      style:top="{tipTop}px"
    >
      <strong>{hoveredPopup.title}</strong>
      <span>{hoveredPopup.meta}</span>
    </div>
  {/if}
</div>

<style>
  .card-strip-wrap {
    position: relative;
    max-width: 100%;
  }

  .card-strip {
    display: flex;
    align-items: center;
    gap: 4px;
    max-width: 100%;
    padding: 4px;
    overflow-x: auto;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--glass-pill-bg);
    box-shadow: var(--shadow-pop);
    scrollbar-width: none;
  }

  .card-strip::-webkit-scrollbar {
    display: none;
  }

  .strip-pill {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex: 0 0 auto;
    height: 34px;
    padding: 0 13px;
    border: 0;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-base);
    font-weight: 500;
    cursor: pointer;
  }

  .strip-pill:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .strip-pill:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .strip-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }

  .strip-tip {
    position: absolute;
    z-index: 2;
    display: grid;
    gap: 2px;
    width: max-content;
    max-width: min(300px, calc(100vw - 16px));
    padding: 7px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--glass-pill-bg);
    box-shadow: var(--shadow-pop);
    color: var(--text-secondary);
    font-size: var(--text-xs);
    line-height: 1.35;
    text-align: left;
    pointer-events: none;
    opacity: 0;
  }

  .strip-tip.ready {
    opacity: 1;
  }

  .strip-tip strong {
    color: var(--text-primary);
    font-weight: 600;
  }
</style>
