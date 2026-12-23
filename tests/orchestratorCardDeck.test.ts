import { describe, expect, test } from 'bun:test';
import {
  normalizeCardTitle,
  resolveActiveCardId,
  resolveDeckSelection,
  shouldShowCardHeaderTitle,
  type DeckCardIdentity
} from '../src/lib/orchestratorCardDeck';

function makeCards(...keys: string[]): DeckCardIdentity[] {
  return keys.map((key) => ({ key }));
}

describe('resolveDeckSelection', () => {
  test('keeps the viewed card selected when a new card is prepended', () => {
    const updated = makeCards('decision:new', 'review:1', 'review:2');
    const selection = resolveDeckSelection(updated, 'review:1', 0);

    expect(selection).toEqual({ activeCardId: 'review:1', activeIndex: 1 });
    expect(resolveActiveCardId(updated, 'review:1', 0)).toBe('review:1');
  });

  test('keeps the viewed card selected when multiple cards are inserted ahead of it', () => {
    const updated = makeCards('decision:new', 'permission:p1', 'approval:a1', 'review:1');
    const selection = resolveDeckSelection(updated, 'review:1', 0);

    expect(selection).toEqual({ activeCardId: 'review:1', activeIndex: 3 });
  });

  test('keeps the viewed card selected when a new card is appended', () => {
    const updated = makeCards('decision:1', 'review:1', 'review:new');
    const selection = resolveDeckSelection(updated, 'decision:1', 0);

    expect(selection).toEqual({ activeCardId: 'decision:1', activeIndex: 0 });
  });

  test('keeps a non-first viewed card selected when another card is appended', () => {
    const updated = makeCards('decision:1', 'review:1', 'review:new');
    const selection = resolveDeckSelection(updated, 'review:1', 1);

    expect(selection).toEqual({ activeCardId: 'review:1', activeIndex: 1 });
  });

  test('moves smoothly to the next card when the viewed card is resolved/removed', () => {
    // Deck was [decision:1, review:1, review:2], viewing review:1 at index 1.
    const afterResolve = makeCards('decision:1', 'review:2');
    const selection = resolveDeckSelection(afterResolve, 'review:1', 1);

    expect(selection).toEqual({ activeCardId: 'review:2', activeIndex: 1 });
  });

  test('moves to the first remaining card when the first viewed card is resolved', () => {
    const afterResolve = makeCards('review:1', 'review:2');
    const selection = resolveDeckSelection(afterResolve, 'decision:1', 0);

    expect(selection).toEqual({ activeCardId: 'review:1', activeIndex: 0 });
  });

  test('clamps to the new last card when the final viewed card is resolved', () => {
    // Deck was [decision:1, review:1, review:2], viewing review:2 at index 2.
    const afterResolve = makeCards('decision:1', 'review:1');
    const selection = resolveDeckSelection(afterResolve, 'review:2', 2);

    expect(selection).toEqual({ activeCardId: 'review:1', activeIndex: 1 });
  });

  test('keeps the viewed card pinned when a different card before it is removed', () => {
    // Deck was [decision:1, review:1, review:2], viewing review:1 at index 1.
    const afterOtherRemoved = makeCards('review:1', 'review:2');
    const selection = resolveDeckSelection(afterOtherRemoved, 'review:1', 1);

    expect(selection).toEqual({ activeCardId: 'review:1', activeIndex: 0 });
  });

  test('selects the newly arrived card when transitioning from an empty deck', () => {
    const emptySelection = resolveDeckSelection([], 'decision:1', 0);
    expect(emptySelection).toEqual({ activeCardId: null, activeIndex: 0 });

    const arrived = makeCards('decision:fresh');
    const nextSelection = resolveDeckSelection(
      arrived,
      emptySelection.activeCardId,
      emptySelection.activeIndex
    );
    expect(nextSelection).toEqual({ activeCardId: 'decision:fresh', activeIndex: 0 });
  });

  test('stays on the viewed card even if deck order changes on refresh', () => {
    const reordered = makeCards('review:2', 'decision:1', 'review:1');
    const selection = resolveDeckSelection(reordered, 'review:1', 0);

    expect(selection).toEqual({ activeCardId: 'review:1', activeIndex: 2 });
  });

  test('handles negative, NaN, or out-of-range lastKnownIndex safely', () => {
    const cards = makeCards('a', 'b');
    expect(resolveDeckSelection(cards, 'gone', -5)).toEqual({ activeCardId: 'a', activeIndex: 0 });
    expect(resolveDeckSelection(cards, 'gone', Number.NaN)).toEqual({
      activeCardId: 'a',
      activeIndex: 0
    });
    expect(resolveDeckSelection(cards, 'gone', 99)).toEqual({ activeCardId: 'b', activeIndex: 1 });
  });
});

describe('shouldShowCardHeaderTitle', () => {
  test('suppresses header title when it matches the body heading', () => {
    expect(
      shouldShowCardHeaderTitle(
        'Add dev backend reload / building indicator to Orchestrator view',
        'Add dev backend reload / building indicator to Orchestrator view'
      )
    ).toBe(false);
  });

  test('suppresses header title across whitespace, casing, and trailing punctuation differences', () => {
    expect(shouldShowCardHeaderTitle('  Fix   login bug ', 'fix login bug')).toBe(false);
    expect(shouldShowCardHeaderTitle('Choose auth provider', 'Choose auth provider?')).toBe(false);
    expect(shouldShowCardHeaderTitle('Deploy staging build...', 'Deploy staging build')).toBe(
      false
    );
    expect(normalizeCardTitle('  Plan:   API v2... ')).toBe('plan: api v2');
  });

  test('shows header title when the body heading is genuinely different', () => {
    expect(
      shouldShowCardHeaderTitle(
        'Add dev backend reload indicator',
        'Where should the reload pill appear on narrow viewports?'
      )
    ).toBe(true);
    expect(
      shouldShowCardHeaderTitle('Fix flaky tests', 'Run git push --force origin main')
    ).toBe(true);
  });

  test('shows header title when body heading is missing and hides when thread title is blank', () => {
    expect(shouldShowCardHeaderTitle('Refactor billing service', '')).toBe(true);
    expect(shouldShowCardHeaderTitle('Refactor billing service', null)).toBe(true);
    expect(shouldShowCardHeaderTitle('', 'Confirm deployment')).toBe(false);
    expect(shouldShowCardHeaderTitle('   ', 'Confirm deployment')).toBe(false);
    expect(shouldShowCardHeaderTitle(null, 'Confirm deployment')).toBe(false);
  });
});
