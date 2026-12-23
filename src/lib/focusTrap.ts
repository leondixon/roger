const FOCUSABLE_SELECTOR = [
  'a[href]',
  'button:not([disabled])',
  'input:not([disabled]):not([type="hidden"])',
  'select:not([disabled])',
  'textarea:not([disabled])',
  'summary',
  '[tabindex]:not([tabindex="-1"])'
].join(', ');

export interface FocusTrapOptions {
  /**
   * Explicit element (or getter returning an element) to restore focus to when
   * the trap unmounts. Useful when a modal is launched from a menu item that
   * unmounts immediately after opening the modal.
   */
  returnFocusTo?: HTMLElement | (() => HTMLElement | null) | null;
}

interface TrapEntry {
  node: HTMLElement;
  previouslyFocused: HTMLElement | null;
  options: FocusTrapOptions;
}

const trapStack: TrapEntry[] = [];
let listenersBound = false;
let boundDocument: Document | null = null;

function isElementFocusable(el: HTMLElement): boolean {
  if (typeof el.closest === 'function' && el.closest('[inert], fieldset:disabled')) {
    return false;
  }
  if (typeof getComputedStyle === 'function') {
    const style = getComputedStyle(el);
    if (
      style.visibility === 'hidden' ||
      style.visibility === 'collapse' ||
      style.display === 'none'
    ) {
      return false;
    }
  }
  return el.offsetParent !== null || el.getClientRects().length > 0;
}

function getFocusableElements(container: HTMLElement): HTMLElement[] {
  return Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
    isElementFocusable
  );
}

function topActiveTrap(): TrapEntry | null {
  for (let i = trapStack.length - 1; i >= 0; i--) {
    if (trapStack[i].node.isConnected) return trapStack[i];
  }
  return null;
}

function handleDocumentKeydown(e: KeyboardEvent): void {
  if (e.key !== 'Tab') return;
  const top = topActiveTrap();
  if (!top) return;

  const { node } = top;
  const focusables = getFocusableElements(node);
  if (focusables.length === 0) {
    e.preventDefault();
    node.focus();
    return;
  }

  const first = focusables[0];
  const last = focusables[focusables.length - 1];
  const active = document.activeElement as HTMLElement | null;

  if (e.shiftKey) {
    if (!active || active === first || !node.contains(active)) {
      e.preventDefault();
      last.focus();
    }
  } else if (!active || active === last || !node.contains(active)) {
    e.preventDefault();
    first.focus();
  }
}

function handleDocumentFocusIn(e: FocusEvent): void {
  const top = topActiveTrap();
  if (!top) return;
  const target = e.target as Node | null;
  if (target && top.node.contains(target)) return;

  const focusables = getFocusableElements(top.node);
  const redirectTarget = focusables[0] ?? top.node;
  redirectTarget.focus();
}

function syncDocumentListeners(): void {
  if (trapStack.length > 0) {
    if (!listenersBound && typeof document !== 'undefined') {
      document.addEventListener('keydown', handleDocumentKeydown, true);
      document.addEventListener('focusin', handleDocumentFocusIn, true);
      boundDocument = document;
      listenersBound = true;
    }
  } else if (listenersBound) {
    const doc = boundDocument ?? (typeof document !== 'undefined' ? document : null);
    doc?.removeEventListener('keydown', handleDocumentKeydown, true);
    doc?.removeEventListener('focusin', handleDocumentFocusIn, true);
    boundDocument = null;
    listenersBound = false;
  }
}

function resolveReturnTarget(entry: TrapEntry): HTMLElement | null {
  const { returnFocusTo } = entry.options;
  if (returnFocusTo) {
    const candidate = typeof returnFocusTo === 'function' ? returnFocusTo() : returnFocusTo;
    if (candidate && candidate.isConnected) return candidate;
  }
  if (entry.previouslyFocused && entry.previouslyFocused.isConnected) {
    return entry.previouslyFocused;
  }
  const fallbackTrap = topActiveTrap();
  if (fallbackTrap) {
    const focusables = getFocusableElements(fallbackTrap.node);
    return focusables[0] ?? fallbackTrap.node;
  }
  return null;
}

/**
 * Svelte action for accessible modal dialogs:
 * - Moves focus into the dialog on mount (unless already inside)
 * - Traps Tab / Shift+Tab and escaped focus within the topmost active trap via a
 *   capture-phase document listener + LIFO trap stack
 * - Filters out `visibility: hidden`, `[inert]`, and `fieldset:disabled` elements
 * - Restores focus to `returnFocusTo` or the previously focused element on destroy
 */
export function focusTrap(node: HTMLElement, options: FocusTrapOptions = {}) {
  const previouslyFocused =
    typeof document !== 'undefined' ? (document.activeElement as HTMLElement | null) : null;

  const entry: TrapEntry = {
    node,
    previouslyFocused,
    options: { ...options }
  };

  trapStack.push(entry);
  syncDocumentListeners();

  const focusInitial = () => {
    if (!node.isConnected) return;
    if (topActiveTrap() !== entry) return;
    if (node.contains(document.activeElement)) return;
    const focusables = getFocusableElements(node);
    const target = focusables[0] ?? node;
    target.focus();
  };

  if (typeof requestAnimationFrame === 'function') {
    requestAnimationFrame(focusInitial);
  } else {
    focusInitial();
  }

  return {
    update(nextOptions: FocusTrapOptions = {}) {
      entry.options = { ...nextOptions };
    },
    destroy() {
      const idx = trapStack.lastIndexOf(entry);
      if (idx !== -1) {
        trapStack.splice(idx, 1);
      }
      syncDocumentListeners();

      const restore = () => {
        const target = resolveReturnTarget(entry);
        if (target && target.isConnected) {
          target.focus();
        }
      };

      if (typeof requestAnimationFrame === 'function') {
        requestAnimationFrame(restore);
      } else {
        restore();
      }
    }
  };
}
