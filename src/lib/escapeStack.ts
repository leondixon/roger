/**
 * Global LIFO Escape-key overlay stack.
 *
 * Maintains a single capture-phase `keydown` listener on `window` while at least
 * one overlay layer is registered. Pressing `Escape` invokes ONLY the topmost
 * layer. If `onClose()` returns `false`, handling stops without popping the layer
 * (e.g. when a dirty modal shows an inline discard confirmation bar instead of
 * closing immediately).
 */

export type EscapeLayerCloseHandler = () => void | boolean;

interface EscapeLayerEntry {
  id: string;
  onClose: EscapeLayerCloseHandler;
}

const stack: EscapeLayerEntry[] = [];
let listening = false;
let boundWindow: Window | null = null;

function handleKeydown(event: KeyboardEvent): void {
  if (event.key !== 'Escape' || event.isComposing) return;
  if (stack.length === 0) return;

  const top = stack[stack.length - 1];
  event.preventDefault();
  event.stopPropagation();

  const result = top.onClose();
  if (result !== false) {
    const idx = stack.lastIndexOf(top);
    if (idx !== -1) {
      stack.splice(idx, 1);
    }
    syncListener();
  }
}

function syncListener(): void {
  if (stack.length > 0) {
    if (!listening && typeof window !== 'undefined') {
      window.addEventListener('keydown', handleKeydown, true);
      boundWindow = window;
      listening = true;
    }
  } else if (listening) {
    const target = boundWindow ?? (typeof window !== 'undefined' ? window : null);
    target?.removeEventListener('keydown', handleKeydown, true);
    boundWindow = null;
    listening = false;
  }
}

/**
 * Register a dismissible overlay on the LIFO Escape stack.
 * Re-registering an existing `id` moves it to the top with the new handler.
 * Returns an idempotent unregister function suitable for Svelte `$effect` cleanup.
 */
export function registerEscapeLayer(id: string, onClose: EscapeLayerCloseHandler): () => void {
  // Remove any prior registration with the same id so re-registering moves it to top.
  for (let i = stack.length - 1; i >= 0; i--) {
    if (stack[i].id === id) {
      stack.splice(i, 1);
    }
  }

  const entry: EscapeLayerEntry = { id, onClose };
  stack.push(entry);
  syncListener();

  let active = true;
  return () => {
    if (!active) return;
    active = false;
    const idx = stack.lastIndexOf(entry);
    if (idx !== -1) {
      stack.splice(idx, 1);
    }
    syncListener();
  };
}

/** Returns true when at least one Escape-dismissible overlay layer is currently active. */
export function hasEscapeLayers(): boolean {
  return stack.length > 0;
}
