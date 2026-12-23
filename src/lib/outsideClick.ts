/**
 * Shared outside-click helper for popovers, menus, and floating toolbars.
 *
 * Uses capture-phase `pointerdown` and `click` listeners on `window` so that
 * clicking ANY element outside the popup closes it — even when the clicked
 * element (e.g. a textarea, action button, or markdown control) calls
 * `event.stopPropagation()` in the bubble phase.
 *
 * Hardening:
 * - Ignores non-primary mouse buttons (`event.button !== 0`).
 * - Tracks whether `pointerdown` started inside any boundary container so
 *   drag-selecting text inside a popover and releasing outside does NOT dismiss it.
 * - Avoids firing `onOutside` twice for a single primary click (`pointerdown` + `click`).
 */

export type ContainableElement = {
  contains: (node: Node | null) => boolean;
};

export function isTargetInsideAny(
  target: EventTarget | null,
  elements: ReadonlyArray<ContainableElement | null | undefined>
): boolean {
  if (!target || typeof Node === 'undefined' || !(target instanceof Node)) {
    return false;
  }
  for (const el of elements) {
    if (el && el.contains(target)) {
      return true;
    }
  }
  return false;
}

export interface OutsideClickTarget {
  addEventListener: (
    type: string,
    listener: EventListener,
    options?: boolean | AddEventListenerOptions
  ) => void;
  removeEventListener: (
    type: string,
    listener: EventListener,
    options?: boolean | AddEventListenerOptions
  ) => void;
}

function isNonPrimaryButton(event: Event): boolean {
  const button = (event as { button?: unknown }).button;
  return typeof button === 'number' && button !== 0;
}

/**
 * Subscribe to capture-phase outside pointer/click events.
 * Returns a cleanup function suitable for returning from a Svelte `$effect`.
 */
export function listenOutsideClick(
  getInsideElements: () => ReadonlyArray<ContainableElement | null | undefined>,
  onOutside: (event: Event) => void,
  eventTarget: OutsideClickTarget | null = typeof window !== 'undefined' ? window : null
): () => void {
  if (!eventTarget) return () => {};

  let startedInside = false;
  let handledOnPointerDown = false;
  let resetTimer: ReturnType<typeof setTimeout> | null = null;

  const cancelResetTimer = () => {
    if (resetTimer !== null) {
      clearTimeout(resetTimer);
      resetTimer = null;
    }
  };

  const resetGestureState = () => {
    cancelResetTimer();
    startedInside = false;
    handledOnPointerDown = false;
  };

  const scheduleGestureReset = () => {
    cancelResetTimer();
    resetTimer = setTimeout(() => {
      resetTimer = null;
      startedInside = false;
      handledOnPointerDown = false;
    }, 0);
  };

  const onPointerDown: EventListener = (event) => {
    resetGestureState();
    if (isNonPrimaryButton(event)) {
      return;
    }
    const target = event.target;
    // Ignore detached targets (e.g. an inner element removed on pointerdown).
    if (target instanceof Node && !target.isConnected) {
      return;
    }
    if (isTargetInsideAny(target, getInsideElements())) {
      startedInside = true;
      return;
    }
    handledOnPointerDown = true;
    onOutside(event);
  };

  const onPointerEnd: EventListener = () => {
    if (startedInside || handledOnPointerDown) {
      scheduleGestureReset();
    }
  };

  const onClick: EventListener = (event) => {
    if (isNonPrimaryButton(event)) {
      return;
    }
    if (startedInside) {
      resetGestureState();
      return;
    }
    if (handledOnPointerDown) {
      resetGestureState();
      return;
    }
    const target = event.target;
    if (target instanceof Node && !target.isConnected) {
      return;
    }
    if (isTargetInsideAny(target, getInsideElements())) {
      return;
    }
    onOutside(event);
  };

  eventTarget.addEventListener('pointerdown', onPointerDown, true);
  eventTarget.addEventListener('pointerup', onPointerEnd, true);
  eventTarget.addEventListener('pointercancel', onPointerEnd, true);
  eventTarget.addEventListener('click', onClick, true);

  return () => {
    cancelResetTimer();
    eventTarget.removeEventListener('pointerdown', onPointerDown, true);
    eventTarget.removeEventListener('pointerup', onPointerEnd, true);
    eventTarget.removeEventListener('pointercancel', onPointerEnd, true);
    eventTarget.removeEventListener('click', onClick, true);
  };
}
