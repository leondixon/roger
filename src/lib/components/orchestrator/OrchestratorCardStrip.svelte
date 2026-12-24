<script lang="ts">
  import {
    DECK_TONE_COLORS,
    deckCardLabel,
    deckCardTabText,
    deckCardThread,
    deckCardTitle,
    deckCardTone,
    deckCardTooltip
  } from '../../orchestratorDeckCards';
  import type { OrchDeckCard } from '../../stores/orchestrator.svelte';

  interface Props {
    cards: OrchDeckCard[];
    isQuiet?: boolean;
    onOpenCard: (key: string) => void;
    onHoverThread?: (taskId: string | null) => void;
  }

  let { cards, isQuiet = false, onOpenCard, onHoverThread }: Props = $props();
</script>

<nav class="card-strip" aria-label="Cards waiting for you">
  {#if isQuiet}
    <button
      type="button"
      class="strip-pill"
      title="Open the first card"
      onclick={() => onOpenCard(cards[0].key)}
    >
      <span class="strip-dot" style:background="var(--warning)" aria-hidden="true"></span>
      <span>{cards.length} {cards.length === 1 ? 'needs' : 'need'} you</span>
    </button>
  {:else}
    {#each cards as card (card.key)}
      <button
        type="button"
        class="strip-pill"
        title={deckCardTooltip(card)}
        aria-label={deckCardThread(card)
          ? `Open ${deckCardTooltip(card)}`
          : `Open ${deckCardLabel(card)}: ${deckCardTitle(card)}`}
        onclick={() => onOpenCard(card.key)}
        onpointerenter={() => onHoverThread?.(card.task?.id ?? null)}
        onpointerleave={() => onHoverThread?.(null)}
      >
        <span
          class="strip-dot"
          style:background={DECK_TONE_COLORS[deckCardTone(card)]}
          aria-hidden="true"
        ></span>
        <span>{deckCardTabText(card)}</span>
      </button>
    {/each}
  {/if}
</nav>

<style>
  .card-strip {
    display: flex;
    align-items: center;
    gap: 2px;
    max-width: 100%;
    padding: 2px;
    overflow-x: auto;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--glass-pill-bg);
    scrollbar-width: none;
  }

  .card-strip::-webkit-scrollbar {
    display: none;
  }

  .strip-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: 0 0 auto;
    height: 24px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
  }

  .strip-pill:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .strip-pill:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .strip-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
  }
</style>
