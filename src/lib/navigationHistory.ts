import { isEditableElement } from './clipboardPaste';
import { fileTargetsEqual, type OrchestratorFileTarget } from './fileTarget';

export type NavDirection = 'back' | 'forward';

export type OrchestratorModalTarget =
  | { kind: 'artifact'; artifactId: string }
  | { kind: 'diff'; taskId: string }
  | { kind: 'guide'; taskId: string }
  | { kind: 'impact'; taskId: string }
  | { kind: 'activity'; taskId: string }
  | { kind: 'run'; taskId: string }
  | OrchestratorFileTarget;

export type AppNavEntry =
  | {
      overlay: 'none';
      cardKey: string | null;
    }
  | {
      overlay: 'drawer';
      cardKey: string | null;
    }
  | {
      overlay: 'modal';
      cardKey: string | null;
      modalTarget: OrchestratorModalTarget;
      artifactsListOpen: boolean;
    };

export interface NavHistoryState {
  entries: AppNavEntry[];
  index: number;
}

export interface RecordNavOptions {
  /** Current deck card keys, used to replace stale/hydrating card entries in place. */
  deckCardKeys?: readonly string[];
  maxEntries?: number;
}

export interface NavRuntimeContext {
  current: AppNavEntry;
  deckCardKeys: readonly string[];
  /** Whether a stored entry can still be navigated to. */
  isEntryValid: (entry: AppNavEntry) => boolean;
}

export type NavStepResult =
  | { kind: 'noop'; state: NavHistoryState }
  | { kind: 'navigate'; state: NavHistoryState; target: AppNavEntry };

export const MAX_HISTORY_ENTRIES = 100;
export const NAV_DEDUP_MS = 120;

export function createNavHistoryState(): NavHistoryState {
  return { entries: [], index: -1 };
}

export function modalTargetsEqual(
  a: OrchestratorModalTarget | null | undefined,
  b: OrchestratorModalTarget | null | undefined
): boolean {
  if (!a || !b) return a === b;
  if (a.kind !== b.kind) return false;
  if (a.kind === 'artifact' && b.kind === 'artifact') {
    return a.artifactId === b.artifactId;
  }
  if (a.kind === 'file' && b.kind === 'file') {
    return fileTargetsEqual(a, b);
  }
  if (a.kind !== 'artifact' && b.kind !== 'artifact') {
    return a.taskId === b.taskId;
  }
  return false;
}

export function navEntriesEqual(
  a: AppNavEntry | null | undefined,
  b: AppNavEntry | null | undefined
): boolean {
  if (!a || !b) return a === b;
  if (a.overlay === 'modal' && b.overlay === 'modal') {
    return (
      a.artifactsListOpen === b.artifactsListOpen &&
      modalTargetsEqual(a.modalTarget, b.modalTarget)
    );
  }
  if (a.overlay === 'none' && b.overlay === 'none') return a.cardKey === b.cardKey;
  return a.overlay === b.overlay;
}

function isOverlay(entry: AppNavEntry | undefined): boolean {
  return Boolean(entry && entry.overlay !== 'none');
}

function trimEntries(entries: AppNavEntry[], index: number, maxEntries: number): NavHistoryState {
  if (entries.length <= maxEntries) return { entries, index };
  const drop = entries.length - maxEntries;
  return {
    entries: entries.slice(drop),
    index: Math.max(0, index - drop)
  };
}

/**
 * Records a new observed UI state into the navigation history stack.
 * Handles overlay dismissal cleanly (so closing a modal or drawer never leaves it behind Back,
 * while preserving it ahead for Forward) and replaces transient/hydrating states in place.
 */
export function recordNavEntry(
  state: NavHistoryState,
  entry: AppNavEntry,
  opts?: RecordNavOptions
): NavHistoryState {
  const maxEntries = opts?.maxEntries ?? MAX_HISTORY_ENTRIES;
  const current = state.index >= 0 ? state.entries[state.index] : undefined;
  if (navEntriesEqual(current, entry)) return state;

  // Closing an Orchestrator overlay (modal or drawer) back to the deck/ambient view.
  if (current && isOverlay(current) && entry.overlay === 'none') {
    let baseIdx = state.index - 1;
    while (baseIdx >= 0 && isOverlay(state.entries[baseIdx])) {
      baseIdx -= 1;
    }
    const baseEntry = baseIdx >= 0 ? state.entries[baseIdx] : undefined;

    // Closing back to the same deck/ambient entry that opened the overlay:
    // rewind to baseIdx and keep the closed overlay ahead so Forward can re-open it.
    if (baseEntry && navEntriesEqual(baseEntry, entry)) {
      const nextEntries = [...state.entries.slice(0, baseIdx + 1), current];
      return trimEntries(nextEntries, baseIdx, maxEntries);
    }

    // Navigating out of the Threads drawer directly onto a different card replaces the transient drawer.
    if (current.overlay === 'drawer') {
      const nextEntries = [...state.entries.slice(0, state.index), entry];
      return trimEntries(nextEntries, nextEntries.length - 1, maxEntries);
    }

    // Closing a modal after the underlying card changed (e.g. resolved while inspecting):
    // place the new deck entry after baseIdx and keep the closed modal ahead for Forward.
    const prefix = baseIdx >= 0 ? state.entries.slice(0, baseIdx + 1) : [];
    const nextEntries = [...prefix, entry, current];
    return trimEntries(nextEntries, prefix.length, maxEntries);
  }

  // Clicking a thread in the Threads drawer that opens a full-screen modal replaces the transient drawer
  // so pressing Back from the modal returns cleanly to the Card Deck.
  if (current?.overlay === 'drawer' && entry.overlay === 'modal') {
    const nextEntries = [...state.entries.slice(0, state.index), entry];
    return trimEntries(nextEntries, nextEntries.length - 1, maxEntries);
  }

  // Hydrating Orchestrator deck (empty placeholder -> first loaded card) or card disappeared/clamped.
  if (current?.overlay === 'none' && entry.overlay === 'none') {
    const deckKeys = opts?.deckCardKeys;
    const currentCardGone =
      current.cardKey !== null &&
      deckKeys !== undefined &&
      !deckKeys.includes(current.cardKey);
    if (current.cardKey === null || currentCardGone) {
      const nextEntries = state.entries.slice(0, state.index + 1);
      nextEntries[state.index] = entry;
      return trimEntries(nextEntries, state.index, maxEntries);
    }
  }

  // Normal push: truncate forward stack and append.
  const nextEntries = state.entries.slice(0, state.index + 1);
  nextEntries.push(entry);
  return trimEntries(nextEntries, nextEntries.length - 1, maxEntries);
}

function navigateThroughHistory(
  state: NavHistoryState,
  direction: NavDirection,
  ctx: NavRuntimeContext
): NavStepResult | null {
  const step = direction === 'back' ? -1 : 1;
  for (let i = state.index + step; i >= 0 && i < state.entries.length; i += step) {
    const candidate = state.entries[i];
    if (navEntriesEqual(candidate, ctx.current) || !ctx.isEntryValid(candidate)) continue;
    return { kind: 'navigate', state: { entries: state.entries, index: i }, target: candidate };
  }
  return null;
}

function ensureCurrentSynced(state: NavHistoryState, current: AppNavEntry): NavHistoryState {
  if (state.index >= 0 && state.index < state.entries.length) {
    return state;
  }
  return { entries: [current], index: 0 };
}

function insertBeforeIndex(
  state: NavHistoryState,
  entry: AppNavEntry,
  maxEntries = MAX_HISTORY_ENTRIES
): NavHistoryState {
  const idx = Math.max(0, state.index);
  const nextEntries = [...state.entries.slice(0, idx), entry, ...state.entries.slice(idx)];
  return trimEntries(nextEntries, idx, maxEntries);
}

/**
 * Computes the next navigation action for a Back or Forward trigger.
 * Pure function — callers apply the returned target/action to app state.
 */
export function stepNavHistory(
  rawState: NavHistoryState,
  direction: NavDirection,
  ctx: NavRuntimeContext
): NavStepResult {
  const state = ensureCurrentSynced(rawState, ctx.current);
  const { current, deckCardKeys } = ctx;

  const fromHistory = navigateThroughHistory(state, direction, ctx);
  if (fromHistory) return fromHistory;

  if (current.overlay !== 'none') {
    if (direction === 'forward') return { kind: 'noop', state };
    // Always close the overlay back to the Card Deck / ambient view even if no prior entry sits
    // directly behind it; keep the overlay ahead for Forward.
    const closedEntry: AppNavEntry = {
      overlay: 'none',
      cardKey:
        current.cardKey && deckCardKeys.includes(current.cardKey)
          ? current.cardKey
          : (deckCardKeys[0] ?? null)
    };
    return { kind: 'navigate', state: insertBeforeIndex(state, closedEntry), target: closedEntry };
  }

  const cardIdx = current.cardKey ? deckCardKeys.indexOf(current.cardKey) : 0;

  // At the tip of forward history: step forward sequentially through the Card Deck.
  if (direction === 'forward' && cardIdx >= 0 && cardIdx < deckCardKeys.length - 1) {
    const nextCard: AppNavEntry = { overlay: 'none', cardKey: deckCardKeys[cardIdx + 1] };
    return {
      kind: 'navigate',
      state: recordNavEntry(state, nextCard, { deckCardKeys }),
      target: nextCard
    };
  }

  // If earlier cards exist in the deck (e.g. arrived in front of the current card), step back to them.
  if (direction === 'back' && cardIdx > 0) {
    const prevCard: AppNavEntry = { overlay: 'none', cardKey: deckCardKeys[cardIdx - 1] };
    return { kind: 'navigate', state: insertBeforeIndex(state, prevCard), target: prevCard };
  }

  return { kind: 'noop', state };
}

export function getMouseNavDirection(button: number): NavDirection | null {
  if (button === 3) return 'back';
  if (button === 4) return 'forward';
  return null;
}

export interface AttachNavListenersOptions {
  dedupMs?: number;
  now?: () => number;
}

/**
 * Attaches capture-phase mouse Back/Forward listeners (buttons 3 & 4),
 * keyboard browser-nav bindings (BrowserBack/BrowserForward, Cmd+[/], Alt+Left/Right),
 * and Electron's native `onNavCommand` (app-command / trackpad swipe).
 * Always prevents default browser history jumps for mouse buttons 3 & 4.
 */
export function attachNavListeners(
  onDirection: (dir: NavDirection) => void,
  opts?: AttachNavListenersOptions
): () => void {
  const dedupMs = opts?.dedupMs ?? NAV_DEDUP_MS;
  const now = opts?.now ?? (() => Date.now());
  const lastTriggered: Record<NavDirection, number> = { back: 0, forward: 0 };

  const trigger = (dir: NavDirection) => {
    const ts = now();
    if (ts - lastTriggered[dir] < dedupMs) return;
    lastTriggered[dir] = ts;
    onDirection(dir);
  };

  const handleMouseDown = (e: MouseEvent) => {
    if (getMouseNavDirection(e.button)) {
      e.preventDefault();
      e.stopPropagation();
    }
  };

  const handleMouseUp = (e: MouseEvent) => {
    const dir = getMouseNavDirection(e.button);
    if (dir) {
      e.preventDefault();
      e.stopPropagation();
      trigger(dir);
    }
  };

  const handleAuxClick = (e: MouseEvent) => {
    if (getMouseNavDirection(e.button)) {
      e.preventDefault();
      e.stopPropagation();
    }
  };

  const handleKeyDown = (e: KeyboardEvent) => {
    if (e.defaultPrevented) return;

    if (e.key === 'BrowserBack') {
      e.preventDefault();
      trigger('back');
      return;
    }
    if (e.key === 'BrowserForward') {
      e.preventDefault();
      trigger('forward');
      return;
    }

    // macOS standard Back/Forward shortcut (also synthesized by Logitech Options+ etc.).
    if (e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) {
      if (e.key === '[') {
        e.preventDefault();
        trigger('back');
        return;
      }
      if (e.key === ']') {
        e.preventDefault();
        trigger('forward');
        return;
      }
    }

    // Windows/Linux standard Back/Forward shortcut (outside text inputs).
    if (e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey) {
      if (isEditableElement(e.target) || isEditableElement(document.activeElement)) {
        return;
      }
      if (e.key === 'ArrowLeft') {
        e.preventDefault();
        trigger('back');
      } else if (e.key === 'ArrowRight') {
        e.preventDefault();
        trigger('forward');
      }
    }
  };

  window.addEventListener('mousedown', handleMouseDown, true);
  window.addEventListener('mouseup', handleMouseUp, true);
  window.addEventListener('auxclick', handleAuxClick, true);
  window.addEventListener('keydown', handleKeyDown);

  const unsubNavCommand = window.rogerDesktop?.onNavCommand?.((dir) => {
    if (dir === 'back' || dir === 'forward') {
      trigger(dir);
    }
  });

  return () => {
    window.removeEventListener('mousedown', handleMouseDown, true);
    window.removeEventListener('mouseup', handleMouseUp, true);
    window.removeEventListener('auxclick', handleAuxClick, true);
    window.removeEventListener('keydown', handleKeyDown);
    unsubNavCommand?.();
  };
}
