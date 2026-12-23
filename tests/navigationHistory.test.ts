import { describe, expect, test } from 'bun:test';
import {
  attachNavListeners,
  createNavHistoryState,
  getMouseNavDirection,
  recordNavEntry,
  stepNavHistory,
  type AppNavEntry,
  type NavHistoryState,
  type NavRuntimeContext
} from '../src/lib/navigationHistory';

const deck = (cardKey: string | null): AppNavEntry => ({
  overlay: 'none',
  cardKey
});

const drawer = (cardKey: string | null = null): AppNavEntry => ({
  overlay: 'drawer',
  cardKey
});

const modalArt = (artifactId: string, cardKey: string | null = null): AppNavEntry => ({
  overlay: 'modal',
  cardKey,
  modalTarget: { kind: 'artifact', artifactId },
  artifactsListOpen: false
});

const modalDiff = (taskId: string, cardKey: string | null = null): AppNavEntry => ({
  overlay: 'modal',
  cardKey,
  modalTarget: { kind: 'diff', taskId },
  artifactsListOpen: false
});

function makeCtx(
  current: AppNavEntry,
  deckCardKeys: string[],
  opts?: { validArtifacts?: Set<string>; validTasks?: Set<string> }
): NavRuntimeContext {
  return {
    current,
    deckCardKeys,
    isEntryValid: (entry) => {
      if (entry.overlay === 'modal') {
        if (entry.modalTarget.kind === 'artifact') {
          return opts?.validArtifacts ? opts.validArtifacts.has(entry.modalTarget.artifactId) : true;
        }
        return opts?.validTasks ? opts.validTasks.has(entry.modalTarget.taskId) : true;
      }
      if (entry.overlay === 'drawer') return true;
      if (entry.cardKey === null) return deckCardKeys.length === 0;
      return deckCardKeys.includes(entry.cardKey);
    }
  };
}

describe('navigationHistory pure engine', () => {
  test('maps mouse button 3 to back, button 4 to forward, and ignores other buttons', () => {
    expect(getMouseNavDirection(3)).toBe('back');
    expect(getMouseNavDirection(4)).toBe('forward');
    expect(getMouseNavDirection(0)).toBeNull();
    expect(getMouseNavDirection(1)).toBeNull();
    expect(getMouseNavDirection(2)).toBeNull();
  });

  test('closes full-screen modal on Back and re-opens it on Forward', () => {
    const cards = ['card-a', 'card-b'];
    let state: NavHistoryState = createNavHistoryState();
    state = recordNavEntry(state, deck('card-a'), { deckCardKeys: cards });
    state = recordNavEntry(state, modalArt('art-1', 'card-a'), { deckCardKeys: cards });

    const back1 = stepNavHistory(state, 'back', makeCtx(modalArt('art-1', 'card-a'), cards));
    expect(back1.kind).toBe('navigate');
    if (back1.kind === 'navigate') {
      expect(back1.target).toEqual(deck('card-a'));
      state = back1.state;
    }

    const fwd1 = stepNavHistory(state, 'forward', makeCtx(deck('card-a'), cards));
    expect(fwd1.kind).toBe('navigate');
    if (fwd1.kind === 'navigate') {
      expect(fwd1.target).toEqual(modalArt('art-1', 'card-a'));
    }
  });

  test('steps back through multiple modal targets, then closes modal to deck', () => {
    const cards = ['card-a'];
    let state = createNavHistoryState();
    state = recordNavEntry(state, deck('card-a'), { deckCardKeys: cards });
    state = recordNavEntry(state, modalArt('art-1', 'card-a'), { deckCardKeys: cards });
    state = recordNavEntry(state, modalDiff('task-1', 'card-a'), { deckCardKeys: cards });

    const back1 = stepNavHistory(state, 'back', makeCtx(modalDiff('task-1', 'card-a'), cards));
    expect(back1.kind).toBe('navigate');
    if (back1.kind === 'navigate') {
      expect(back1.target).toEqual(modalArt('art-1', 'card-a'));
      state = back1.state;
    }

    const back2 = stepNavHistory(state, 'back', makeCtx(modalArt('art-1', 'card-a'), cards));
    expect(back2.kind).toBe('navigate');
    if (back2.kind === 'navigate') {
      expect(back2.target).toEqual(deck('card-a'));
      state = back2.state;
    }

    const fwd1 = stepNavHistory(state, 'forward', makeCtx(deck('card-a'), cards));
    expect(fwd1.kind).toBe('navigate');
    if (fwd1.kind === 'navigate') {
      expect(fwd1.target).toEqual(modalArt('art-1', 'card-a'));
    }
  });

  test('manually closing a modal (X / Esc) does not leave it behind Back, but keeps it for Forward', () => {
    const cards = ['card-a'];
    let state = createNavHistoryState();
    state = recordNavEntry(state, deck('card-a'), { deckCardKeys: cards });
    state = recordNavEntry(state, modalArt('art-1', 'card-a'), { deckCardKeys: cards });
    state = recordNavEntry(state, modalDiff('task-1', 'card-a'), { deckCardKeys: cards });
    // User presses X / Esc to close modal back to deck('card-a')
    state = recordNavEntry(state, deck('card-a'), { deckCardKeys: cards });

    // Pressing Back from deck('card-a') must NOT re-open the closed modal.
    const back = stepNavHistory(state, 'back', makeCtx(deck('card-a'), cards));
    expect(back.kind).toBe('noop');

    // Pressing Forward from deck('card-a') re-opens the last closed modal.
    const fwd = stepNavHistory(state, 'forward', makeCtx(deck('card-a'), cards));
    expect(fwd.kind).toBe('navigate');
    if (fwd.kind === 'navigate') {
      expect(fwd.target).toEqual(modalDiff('task-1', 'card-a'));
    }
  });

  test('closes Threads drawer on Back, and replaces transient drawer when clicking a thread', () => {
    const cards = ['card-a', 'card-b', 'card-c'];
    let state = createNavHistoryState();
    state = recordNavEntry(state, deck('card-a'), { deckCardKeys: cards });
    state = recordNavEntry(state, drawer('card-a'), { deckCardKeys: cards });

    // Back closes drawer
    const closeBack = stepNavHistory(state, 'back', makeCtx(drawer('card-a'), cards));
    expect(closeBack.kind).toBe('navigate');
    if (closeBack.kind === 'navigate') {
      expect(closeBack.target).toEqual(deck('card-a'));
      state = closeBack.state;
    }

    // Forward re-opens drawer
    const reopenFwd = stepNavHistory(state, 'forward', makeCtx(deck('card-a'), cards));
    expect(reopenFwd.kind).toBe('navigate');
    if (reopenFwd.kind === 'navigate') {
      expect(reopenFwd.target).toEqual(drawer('card-a'));
      state = reopenFwd.state;
    }

    // Clicking a completed thread inside drawer opens modal directly -> replaces drawer entry
    state = recordNavEntry(state, modalArt('art-9', 'card-a'), { deckCardKeys: cards });
    const backFromModal = stepNavHistory(
      state,
      'back',
      makeCtx(modalArt('art-9', 'card-a'), cards)
    );
    expect(backFromModal.kind).toBe('navigate');
    if (backFromModal.kind === 'navigate') {
      expect(backFromModal.target).toEqual(deck('card-a'));
    }

    // Clicking a pending card thread inside drawer jumps to card-c -> Back returns to card-a (not drawer)
    let state2 = createNavHistoryState();
    state2 = recordNavEntry(state2, deck('card-a'), { deckCardKeys: cards });
    state2 = recordNavEntry(state2, drawer('card-a'), { deckCardKeys: cards });
    state2 = recordNavEntry(state2, deck('card-c'), { deckCardKeys: cards });
    const backFromCardC = stepNavHistory(state2, 'back', makeCtx(deck('card-c'), cards));
    expect(backFromCardC.kind).toBe('navigate');
    if (backFromCardC.kind === 'navigate') {
      expect(backFromCardC.target).toEqual(deck('card-a'));
    }
  });

  test('steps sequentially through Card Deck on Forward and Back, and stops at the start', () => {
    const cards = ['card-a', 'card-b', 'card-c'];
    let state = createNavHistoryState();
    state = recordNavEntry(state, deck('card-a'), { deckCardKeys: cards });

    // Forward: card-a -> card-b -> card-c -> noop
    const f1 = stepNavHistory(state, 'forward', makeCtx(deck('card-a'), cards));
    expect(f1.kind).toBe('navigate');
    if (f1.kind !== 'navigate') throw new Error('expected navigate');
    expect(f1.target).toEqual(deck('card-b'));
    state = f1.state;

    const f2 = stepNavHistory(state, 'forward', makeCtx(deck('card-b'), cards));
    expect(f2.kind).toBe('navigate');
    if (f2.kind !== 'navigate') throw new Error('expected navigate');
    expect(f2.target).toEqual(deck('card-c'));
    state = f2.state;

    const f3 = stepNavHistory(state, 'forward', makeCtx(deck('card-c'), cards));
    expect(f3.kind).toBe('noop');

    // Back: card-c -> card-b -> card-a -> noop
    const b1 = stepNavHistory(state, 'back', makeCtx(deck('card-c'), cards));
    expect(b1.kind).toBe('navigate');
    if (b1.kind !== 'navigate') throw new Error('expected navigate');
    expect(b1.target).toEqual(deck('card-b'));
    state = b1.state;

    const b2 = stepNavHistory(state, 'back', makeCtx(deck('card-b'), cards));
    expect(b2.kind).toBe('navigate');
    if (b2.kind !== 'navigate') throw new Error('expected navigate');
    expect(b2.target).toEqual(deck('card-a'));
    state = b2.state;

    const b3 = stepNavHistory(state, 'back', makeCtx(deck('card-a'), cards));
    expect(b3.kind).toBe('noop');
  });

  test('follows pill jump history on Back and Forward', () => {
    const cards = ['card-a', 'card-b', 'card-c', 'card-d'];
    let state = createNavHistoryState();
    state = recordNavEntry(state, deck('card-a'), { deckCardKeys: cards });
    state = recordNavEntry(state, deck('card-d'), { deckCardKeys: cards });

    const back = stepNavHistory(state, 'back', makeCtx(deck('card-d'), cards));
    expect(back.kind).toBe('navigate');
    if (back.kind !== 'navigate') throw new Error('expected navigate');
    expect(back.target).toEqual(deck('card-a'));
    state = back.state;

    const fwd = stepNavHistory(state, 'forward', makeCtx(deck('card-a'), cards));
    expect(fwd.kind).toBe('navigate');
    if (fwd.kind !== 'navigate') throw new Error('expected navigate');
    expect(fwd.target).toEqual(deck('card-d'));
  });

  test('steps cleanly to newly arrived earlier cards without looping', () => {
    let state = createNavHistoryState();
    state = recordNavEntry(state, deck('card-b'), { deckCardKeys: ['card-b'] });

    // card-a arrives in front of card-b
    const updatedCards = ['card-a', 'card-b'];
    const b1 = stepNavHistory(state, 'back', makeCtx(deck('card-b'), updatedCards));
    expect(b1.kind).toBe('navigate');
    if (b1.kind !== 'navigate') throw new Error('expected navigate');
    expect(b1.target).toEqual(deck('card-a'));
    state = b1.state;

    // Next Back stays put instead of looping back to card-b
    const b2 = stepNavHistory(state, 'back', makeCtx(deck('card-a'), updatedCards));
    expect(b2.kind).toBe('noop');

    // Forward from card-a goes to card-b
    const f1 = stepNavHistory(state, 'forward', makeCtx(deck('card-a'), updatedCards));
    expect(f1.kind).toBe('navigate');
    if (f1.kind !== 'navigate') throw new Error('expected navigate');
    expect(f1.target).toEqual(deck('card-b'));
  });

  test('skips resolved cards and deleted modal artifacts during history traversal', () => {
    let state = createNavHistoryState();
    state = recordNavEntry(state, deck('card-a'), { deckCardKeys: ['card-a', 'card-b', 'card-c'] });
    state = recordNavEntry(state, deck('card-b'), { deckCardKeys: ['card-a', 'card-b', 'card-c'] });
    state = recordNavEntry(state, deck('card-c'), { deckCardKeys: ['card-a', 'card-b', 'card-c'] });

    // card-b was resolved and disappeared
    const remaining = ['card-a', 'card-c'];
    const back = stepNavHistory(state, 'back', makeCtx(deck('card-c'), remaining));
    expect(back.kind).toBe('navigate');
    if (back.kind !== 'navigate') throw new Error('expected navigate');
    expect(back.target).toEqual(deck('card-a'));
  });

  test('replaces hydrating empty placeholder with first loaded card in place', () => {
    let state = createNavHistoryState();
    state = recordNavEntry(state, deck(null), { deckCardKeys: [] });
    // Cards finish loading
    state = recordNavEntry(state, deck('card-a'), { deckCardKeys: ['card-a', 'card-b'] });

    expect(state.entries).toEqual([deck('card-a')]);
    expect(state.index).toBe(0);
  });

  test('Back from the first ambient view does nothing', () => {
    const state = recordNavEntry(createNavHistoryState(), deck(null), { deckCardKeys: [] });
    expect(stepNavHistory(state, 'back', makeCtx(deck(null), [])).kind).toBe('noop');
  });
});

describe('attachNavListeners', () => {
  test('intercepts mouse buttons 3/4, prevents default, and deduplicates with Electron onNavCommand', () => {
    const listeners = new Map<string, Set<(e: unknown) => void>>();
    let navCmdCb: ((dir: 'back' | 'forward') => void) | null = null;
    const prevWindow = globalThis.window;
    const prevDocument = globalThis.document;

    (globalThis as unknown as { window: unknown }).window = {
      addEventListener: (type: string, fn: (e: unknown) => void) => {
        if (!listeners.has(type)) listeners.set(type, new Set());
        listeners.get(type)!.add(fn);
      },
      removeEventListener: (type: string, fn: (e: unknown) => void) => {
        listeners.get(type)?.delete(fn);
      },
      rogerDesktop: {
        onNavCommand: (cb: (dir: 'back' | 'forward') => void) => {
          navCmdCb = cb;
          return () => {
            navCmdCb = null;
          };
        }
      }
    };
    (globalThis as unknown as { document: unknown }).document = { activeElement: null };

    try {
      let clock = 1000;
      const fired: string[] = [];
      const detach = attachNavListeners((dir) => fired.push(dir), {
        dedupMs: 120,
        now: () => clock
      });

      const dispatch = (type: string, event: Record<string, unknown>) => {
        for (const fn of listeners.get(type) ?? []) fn(event);
      };

      const makeMouse = (button: number) => {
        let prevented = false;
        let stopped = false;
        return {
          button,
          preventDefault: () => {
            prevented = true;
          },
          stopPropagation: () => {
            stopped = true;
          },
          get prevented() {
            return prevented;
          },
          get stopped() {
            return stopped;
          }
        };
      };

      // Button 3 mousedown/mouseup/auxclick all prevent default; mouseup triggers 'back'
      const down3 = makeMouse(3);
      dispatch('mousedown', down3);
      expect(down3.prevented).toBe(true);
      expect(down3.stopped).toBe(true);
      expect(fired).toEqual([]);

      const up3 = makeMouse(3);
      dispatch('mouseup', up3);
      expect(up3.prevented).toBe(true);
      expect(fired).toEqual(['back']);

      // Simultaneous Electron app-command within 120ms is deduplicated
      clock += 20;
      navCmdCb?.('back');
      expect(fired).toEqual(['back']);

      // auxclick prevents default without firing again
      const aux3 = makeMouse(3);
      dispatch('auxclick', aux3);
      expect(aux3.prevented).toBe(true);
      expect(fired).toEqual(['back']);

      // Button 4 triggers 'forward' immediately (different direction)
      const up4 = makeMouse(4);
      dispatch('mouseup', up4);
      expect(up4.prevented).toBe(true);
      expect(fired).toEqual(['back', 'forward']);

      // After dedup window, Electron swipe / app-command fires normally
      clock += 200;
      navCmdCb?.('back');
      expect(fired).toEqual(['back', 'forward', 'back']);

      // Regular left-click (button 0) is not intercepted
      const leftClick = makeMouse(0);
      dispatch('mousedown', leftClick);
      dispatch('mouseup', leftClick);
      expect(leftClick.prevented).toBe(false);
      expect(fired).toEqual(['back', 'forward', 'back']);

      detach();
      expect(navCmdCb).toBeNull();
    } finally {
      (globalThis as unknown as { window: unknown }).window = prevWindow;
      (globalThis as unknown as { document: unknown }).document = prevDocument;
    }
  });
});
