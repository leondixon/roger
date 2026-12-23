export interface DeckCardIdentity {
  readonly key: string;
}

export interface DeckSelection {
  /** Stable key of the active card, or `null` when the deck is empty. */
  activeCardId: string | null;
  /** Index of the active card in `cards`, or `0` when the deck is empty. */
  activeIndex: number;
}

/**
 * Reconcile the active card selection against an updated card list.
 *
 * - If the currently viewed card (`currentCardId`) still exists in `cards`,
 *   keep it pinned regardless of where new cards were inserted or removed.
 * - If `cards` is empty, return `{ activeCardId: null, activeIndex: 0 }`.
 * - If `currentCardId` is `null` (initial mount or transitioning from an empty deck),
 *   select the first card (`cards[0]`).
 * - If `currentCardId` is no longer in `cards` (resolved, dismissed, or approved),
 *   select the card at the clamped `lastKnownIndex`.
 */
export function resolveDeckSelection(
  cards: readonly DeckCardIdentity[],
  currentCardId: string | null,
  lastKnownIndex = 0
): DeckSelection {
  if (cards.length === 0) {
    return { activeCardId: null, activeIndex: 0 };
  }

  if (currentCardId !== null) {
    const existingIndex = cards.findIndex((card) => card.key === currentCardId);
    if (existingIndex >= 0) {
      return { activeCardId: currentCardId, activeIndex: existingIndex };
    }

    const normalizedIndex = Number.isFinite(lastKnownIndex) ? Math.trunc(lastKnownIndex) : 0;
    const clampedIndex = Math.max(0, Math.min(normalizedIndex, cards.length - 1));
    return { activeCardId: cards[clampedIndex].key, activeIndex: clampedIndex };
  }

  return { activeCardId: cards[0].key, activeIndex: 0 };
}

/**
 * Convenience wrapper returning only the reconciled stable card ID (or `null` when empty).
 */
export function resolveActiveCardId(
  cards: readonly DeckCardIdentity[],
  currentCardId: string | null,
  lastKnownIndex = 0
): string | null {
  return resolveDeckSelection(cards, currentCardId, lastKnownIndex).activeCardId;
}

/**
 * Normalize card title text so superficial differences in casing, spacing,
 * or trailing punctuation do not cause the header bar to repeat the body heading.
 */
export function normalizeCardTitle(value: string | null | undefined): string {
  if (!value) return '';
  return value
    .trim()
    .replace(/\s+/g, ' ')
    .replace(/[.?!:…]+$/g, '')
    .trim()
    .toLowerCase();
}

/**
 * Return true when the thread title should appear in a card's top metadata bar
 * because it provides distinct context from the heading already rendered in the body.
 */
export function shouldShowCardHeaderTitle(
  threadTitle: string | null | undefined,
  bodyHeading: string | null | undefined
): boolean {
  const trimmedThread = threadTitle?.trim() ?? '';
  if (!trimmedThread) return false;
  const normalizedThread = normalizeCardTitle(trimmedThread);
  const normalizedBody = normalizeCardTitle(bodyHeading);
  if (!normalizedThread || !normalizedBody) {
    return trimmedThread.toLowerCase() !== (bodyHeading?.trim().toLowerCase() ?? '');
  }
  return normalizedThread !== normalizedBody;
}
