/**
 * Shared intent-aware auto-scroll controller & Svelte action for streaming
 * transcripts.
 *
 * - Starts pinned to the bottom.
 * - Unpins immediately on user upward intent (wheel up, touch drag up,
 *   PageUp/Home/ArrowUp, scrollbar drag, or non-programmatic upward scroll).
 * - Re-pins only when the user scrolls back within `pinThreshold` (default 8px).
 * - Exposes a separate `pillThreshold` (default 120px) for the "Jump to bottom"
 *   pill so minor upward scrolls don't flash the pill.
 * - Observes content + optional bottom dock resize so composer/queue/image/diff
 *   growth keeps pinned transcripts anchored at the bottom.
 * - Guards programmatic smooth scrolls with `isProgrammaticScroll` until
 *   `scrollend` (with timeout fallback) and re-targets live `scrollHeight`.
 * - Respects `prefers-reduced-motion: reduce`.
 * - Persists per-key scroll positions in memory.
 */

export interface StickToBottomState {
  pinned: boolean;
  showJumpPill: boolean;
}

export interface ScrollToBottomOptions {
  smooth?: boolean;
  forcePin?: boolean;
}

export interface SavedScrollPosition {
  scrollTop: number;
  pinned: boolean;
}

export interface StickToBottomParams {
  /** Inner content wrapper whose height changes should keep scroll pinned when `pinned === true`. */
  contentEl?: HTMLElement | null;
  /** Optional bottom dock (e.g. sticky composer) whose height changes should keep scroll pinned. */
  dockEl?: HTMLElement | null;
  /** Distance from bottom (px) at or below which scrolling re-pins. Default: 8. */
  pinThreshold?: number;
  /** Distance from bottom (px) beyond which `showJumpPill` is true while unpinned. Default: 120. */
  pillThreshold?: number;
  /** Optional key (e.g. chatId) for automatic per-key scroll position saving. */
  key?: string | null;
  /** Called whenever `{ pinned, showJumpPill }` changes. */
  onStateChange?: (state: StickToBottomState) => void;
  /** Called once with the controller handle when created via `use:stickToBottom`. */
  onReady?: (controller: StickToBottomController) => void;
  /** Whether auto-pinning on resize is active. Default: true. */
  enabled?: boolean;
}

export interface StickToBottomController {
  readonly pinned: boolean;
  readonly showJumpPill: boolean;
  isPinned(): boolean;
  unpin(): void;
  pin(opts?: { smooth?: boolean }): void;
  scrollToBottom(opts?: ScrollToBottomOptions): void;
  notifyContentChanged(): void;
  saveScrollPosition(key?: string | null): void;
  getSavedScrollPosition(key: string): SavedScrollPosition | null;
  restoreOrPin(key: string | null | undefined, opts?: { forcePin?: boolean }): void;
  update(params: StickToBottomParams): void;
  destroy(): void;
}

const DEFAULT_PIN_THRESHOLD = 8;
const DEFAULT_PILL_THRESHOLD = 120;
const PROGRAMMATIC_AUTO_CLEAR_MS = 60;
const PROGRAMMATIC_SMOOTH_FALLBACK_MS = 650;
const MAX_SAVED_POSITIONS = 200;

const savedScrollPositions = new Map<string, SavedScrollPosition>();

export function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return false;
  }
  try {
    return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  } catch {
    return false;
  }
}

export function scrollBehavior(smooth = true): ScrollBehavior {
  if (!smooth) return 'auto';
  return prefersReducedMotion() ? 'auto' : 'smooth';
}

export function saveScrollPosition(
  key: string,
  position: number | SavedScrollPosition,
  pinned = false
): void {
  if (!key) return;
  const normalized: SavedScrollPosition =
    typeof position === 'number'
      ? { scrollTop: Math.max(0, position), pinned }
      : { scrollTop: Math.max(0, position.scrollTop), pinned: Boolean(position.pinned) };
  // Refresh LRU order
  savedScrollPositions.delete(key);
  savedScrollPositions.set(key, normalized);
  if (savedScrollPositions.size > MAX_SAVED_POSITIONS) {
    const oldest = savedScrollPositions.keys().next().value;
    if (oldest !== undefined) savedScrollPositions.delete(oldest);
  }
}

export function getSavedScrollPosition(key: string): SavedScrollPosition | null {
  if (!key) return null;
  const entry = savedScrollPositions.get(key);
  return entry ? { ...entry } : null;
}

function isEditableElement(target: EventTarget | null): boolean {
  if (!target || typeof HTMLElement === 'undefined' || !(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
  return Boolean(target.isContentEditable);
}

export function createStickToBottomController(
  node: HTMLElement,
  initialParams: StickToBottomParams = {}
): StickToBottomController {
  let params: StickToBottomParams = { ...initialParams };
  let pinned = true;
  let showJumpPill = false;
  let isProgrammaticScroll = false;
  let programmaticTimer: ReturnType<typeof setTimeout> | null = null;
  let programmaticMode: 'auto' | 'smooth' | 'restore' = 'auto';
  let lastScrollTop = node.scrollTop ?? 0;
  let lastTouchY: number | null = null;
  let destroyed = false;

  let resizeObserver: ResizeObserver | null = null;
  let observedElements = new Set<Element>();

  function pinThreshold(): number {
    return params.pinThreshold ?? DEFAULT_PIN_THRESHOLD;
  }

  function pillThreshold(): number {
    return params.pillThreshold ?? DEFAULT_PILL_THRESHOLD;
  }

  function distanceFromBottom(): number {
    return Math.max(0, node.scrollHeight - node.scrollTop - node.clientHeight);
  }

  function emitState(nextPinned: boolean, nextShowJumpPill: boolean): void {
    const changed = nextPinned !== pinned || nextShowJumpPill !== showJumpPill;
    pinned = nextPinned;
    showJumpPill = nextShowJumpPill;
    if (changed) {
      params.onStateChange?.({ pinned, showJumpPill });
    }
  }

  function clearProgrammaticTimer(): void {
    if (programmaticTimer !== null) {
      clearTimeout(programmaticTimer);
      programmaticTimer = null;
    }
  }

  function cancelProgrammaticScroll(): void {
    clearProgrammaticTimer();
    isProgrammaticScroll = false;
  }

  function persistCurrentPosition(overrideKey?: string | null): void {
    const k = overrideKey !== undefined ? overrideKey : params.key;
    if (!k) return;
    saveScrollPosition(k, { scrollTop: node.scrollTop, pinned });
  }

  function unpin(): void {
    cancelProgrammaticScroll();
    const dist = distanceFromBottom();
    const nextPill = dist > pillThreshold();
    emitState(false, nextPill);
    persistCurrentPosition();
  }

  function finishProgrammaticScroll(): void {
    if (!isProgrammaticScroll) return;
    clearProgrammaticTimer();
    isProgrammaticScroll = false;

    if (pinned && !destroyed) {
      // Content may have grown while smooth-scrolling; snap cleanly to live scrollHeight.
      const dist = distanceFromBottom();
      if (dist > pinThreshold()) {
        node.scrollTop = node.scrollHeight;
      }
      lastScrollTop = node.scrollTop;
      emitState(true, false);
    } else {
      lastScrollTop = node.scrollTop;
      const dist = distanceFromBottom();
      emitState(false, dist > pillThreshold());
    }
    persistCurrentPosition();
  }

  function scheduleProgrammaticFallback(delayMs: number): void {
    clearProgrammaticTimer();
    programmaticTimer = setTimeout(() => {
      programmaticTimer = null;
      finishProgrammaticScroll();
    }, delayMs);
  }

  function scrollToBottom(opts: ScrollToBottomOptions = {}): void {
    if (destroyed) return;
    const forcePin = opts.forcePin ?? true;
    const smooth = opts.smooth ?? true;
    const behavior = scrollBehavior(smooth);

    if (forcePin) {
      emitState(true, false);
    }

    isProgrammaticScroll = true;
    programmaticMode = behavior === 'smooth' ? 'smooth' : 'auto';
    const targetTop = node.scrollHeight;

    if (typeof node.scrollTo === 'function') {
      node.scrollTo({ top: targetTop, behavior });
    }
    if (behavior === 'auto') {
      node.scrollTop = targetTop;
      lastScrollTop = node.scrollTop;
      scheduleProgrammaticFallback(PROGRAMMATIC_AUTO_CLEAR_MS);
    } else {
      scheduleProgrammaticFallback(PROGRAMMATIC_SMOOTH_FALLBACK_MS);
    }
    persistCurrentPosition();
  }

  function pin(opts?: { smooth?: boolean }): void {
    scrollToBottom({ smooth: opts?.smooth ?? false, forcePin: true });
  }

  function notifyContentChanged(): void {
    if (destroyed || params.enabled === false) return;
    if (pinned) {
      scrollToBottom({ smooth: false, forcePin: true });
    } else {
      const dist = distanceFromBottom();
      emitState(false, dist > pillThreshold());
    }
  }

  function handleWheel(e: WheelEvent): void {
    if (e.deltaY < 0) {
      unpin();
    }
  }

  function handleTouchStart(e: TouchEvent): void {
    if (e.touches && e.touches.length > 0) {
      lastTouchY = e.touches[0].clientY;
    }
  }

  function handleTouchMove(e: TouchEvent): void {
    if (!e.touches || e.touches.length === 0) return;
    const currentY = e.touches[0].clientY;
    // Finger moving downward (increasing clientY) scrolls viewport upward toward older messages.
    if (lastTouchY !== null && currentY - lastTouchY > 2) {
      unpin();
    }
    lastTouchY = currentY;
  }

  function handleTouchEnd(): void {
    lastTouchY = null;
  }

  function handleKeydown(e: KeyboardEvent): void {
    if (isEditableElement(e.target)) return;
    if (e.key === 'PageUp' || e.key === 'Home' || e.key === 'ArrowUp') {
      unpin();
    }
  }

  function handlePointerDown(e: PointerEvent): void {
    // Detect clicking/dragging the vertical scrollbar track/thumb on the scroll container itself.
    if (e.target !== node) return;
    const hasClassicScrollbar = node.offsetWidth > node.clientWidth;
    if (!hasClassicScrollbar) return;
    const rect = typeof node.getBoundingClientRect === 'function' ? node.getBoundingClientRect() : null;
    if (!rect) return;
    const localX = e.clientX - rect.left;
    if (localX >= node.clientWidth || localX < 0) {
      unpin();
    }
  }

  function handleScroll(): void {
    const currentTop = node.scrollTop;
    const dist = distanceFromBottom();
    if (isProgrammaticScroll) {
      if (pinned && programmaticMode === 'auto' && currentTop < lastScrollTop - 1 && dist > pinThreshold()) {
        cancelProgrammaticScroll();
        lastScrollTop = currentTop;
        emitState(false, dist > pillThreshold());
        persistCurrentPosition();
        return;
      }
      lastScrollTop = currentTop;
      if (programmaticMode === 'smooth') {
        scheduleProgrammaticFallback(PROGRAMMATIC_SMOOTH_FALLBACK_MS);
      }
      return;
    }

    const scrolledUp = currentTop < lastScrollTop - 1;
    lastScrollTop = currentTop;

    if (scrolledUp && pinned) {
      emitState(false, dist > pillThreshold());
      persistCurrentPosition();
      return;
    }

    if (!pinned && !scrolledUp && dist <= pinThreshold()) {
      emitState(true, false);
      persistCurrentPosition();
      return;
    }

    emitState(pinned, !pinned && dist > pillThreshold());
    persistCurrentPosition();
  }

  function handleScrollEnd(): void {
    if (isProgrammaticScroll) {
      finishProgrammaticScroll();
    }
  }

  function syncResizeObservers(): void {
    if (typeof ResizeObserver === 'undefined') return;
    if (!resizeObserver) {
      resizeObserver = new ResizeObserver(() => {
        if (destroyed || params.enabled === false) return;
        if (pinned && !isProgrammaticScroll) {
          scrollToBottom({ smooth: false, forcePin: true });
        } else if (!pinned && !isProgrammaticScroll) {
          const dist = distanceFromBottom();
          emitState(false, dist > pillThreshold());
        }
      });
    }

    const desired = new Set<Element>();
    desired.add(node);
    if (params.contentEl) desired.add(params.contentEl);
    if (params.dockEl) desired.add(params.dockEl);

    for (const el of observedElements) {
      if (!desired.has(el)) {
        resizeObserver.unobserve(el);
      }
    }
    for (const el of desired) {
      if (!observedElements.has(el)) {
        resizeObserver.observe(el);
      }
    }
    observedElements = desired;
  }

  function restoreOrPin(key: string | null | undefined, opts?: { forcePin?: boolean }): void {
    if (destroyed) return;
    if (opts?.forcePin || !key) {
      scrollToBottom({ smooth: false, forcePin: true });
      return;
    }
    const saved = getSavedScrollPosition(key);
    if (!saved || saved.pinned) {
      scrollToBottom({ smooth: false, forcePin: true });
      return;
    }
    cancelProgrammaticScroll();
    isProgrammaticScroll = true;
    programmaticMode = 'restore';
    node.scrollTop = saved.scrollTop;
    lastScrollTop = node.scrollTop;
    const dist = distanceFromBottom();
    if (dist <= pinThreshold()) {
      emitState(true, false);
    } else {
      emitState(false, dist > pillThreshold());
    }
    scheduleProgrammaticFallback(PROGRAMMATIC_AUTO_CLEAR_MS);
  }

  node.addEventListener('wheel', handleWheel, { passive: true });
  node.addEventListener('touchstart', handleTouchStart, { passive: true });
  node.addEventListener('touchmove', handleTouchMove, { passive: true });
  node.addEventListener('touchend', handleTouchEnd, { passive: true });
  node.addEventListener('keydown', handleKeydown);
  node.addEventListener('pointerdown', handlePointerDown);
  node.addEventListener('scroll', handleScroll, { passive: true });
  node.addEventListener('scrollend', handleScrollEnd);

  syncResizeObservers();

  const controller: StickToBottomController = {
    get pinned() {
      return pinned;
    },
    get showJumpPill() {
      return showJumpPill;
    },
    isPinned: () => pinned,
    unpin,
    pin,
    scrollToBottom,
    notifyContentChanged,
    saveScrollPosition: (key?: string | null) => persistCurrentPosition(key),
    getSavedScrollPosition,
    restoreOrPin,
    update(nextParams: StickToBottomParams) {
      params = { ...nextParams };
      syncResizeObservers();
    },
    destroy() {
      if (destroyed) return;
      persistCurrentPosition();
      destroyed = true;
      cancelProgrammaticScroll();
      node.removeEventListener('wheel', handleWheel);
      node.removeEventListener('touchstart', handleTouchStart);
      node.removeEventListener('touchmove', handleTouchMove);
      node.removeEventListener('touchend', handleTouchEnd);
      node.removeEventListener('keydown', handleKeydown);
      node.removeEventListener('pointerdown', handlePointerDown);
      node.removeEventListener('scroll', handleScroll);
      node.removeEventListener('scrollend', handleScrollEnd);
      if (resizeObserver) {
        resizeObserver.disconnect();
        resizeObserver = null;
      }
      observedElements.clear();
    }
  };

  params.onReady?.(controller);
  return controller;
}

/**
 * Svelte action wrapper around `createStickToBottomController`.
 */
export function stickToBottom(node: HTMLElement, params: StickToBottomParams = {}) {
  const controller = createStickToBottomController(node, params);
  return {
    update(nextParams: StickToBottomParams = {}) {
      controller.update(nextParams);
    },
    destroy() {
      controller.destroy();
    }
  };
}
