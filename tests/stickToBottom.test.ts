import { afterEach, beforeEach, describe, expect, test } from 'bun:test';
import {
  createStickToBottomController,
  getSavedScrollPosition,
  prefersReducedMotion,
  saveScrollPosition,
  scrollBehavior,
  type StickToBottomState
} from '../src/lib/stickToBottom';

class FakeScrollContainer {
  scrollTop = 500;
  scrollHeight = 1000;
  clientHeight = 500;
  clientWidth = 400;
  offsetWidth = 416; // 16px vertical scrollbar
  scrollToCalls: Array<ScrollToOptions> = [];
  private listeners = new Map<string, Set<EventListener>>();

  addEventListener(type: string, listener: EventListener) {
    let set = this.listeners.get(type);
    if (!set) {
      set = new Set();
      this.listeners.set(type, set);
    }
    set.add(listener);
  }

  removeEventListener(type: string, listener: EventListener) {
    this.listeners.get(type)?.delete(listener);
  }

  dispatch(type: string, event: Record<string, unknown> = {}) {
    const set = this.listeners.get(type);
    if (!set) return;
    for (const listener of [...set]) {
      listener({ target: this, ...event } as unknown as Event);
    }
  }

  scrollTo(opts: ScrollToOptions) {
    this.scrollToCalls.push(opts);
    if (opts.behavior !== 'smooth' && typeof opts.top === 'number') {
      this.scrollTop = Math.min(opts.top, Math.max(0, this.scrollHeight - this.clientHeight));
    }
  }

  getBoundingClientRect() {
    return { left: 0, top: 0, right: this.offsetWidth, bottom: this.clientHeight };
  }
}

class FakeResizeObserver {
  static instances: FakeResizeObserver[] = [];
  observed = new Set<Element>();
  callback: ResizeObserverCallback;

  constructor(callback: ResizeObserverCallback) {
    this.callback = callback;
    FakeResizeObserver.instances.push(this);
  }

  observe(el: Element) {
    this.observed.add(el);
  }

  unobserve(el: Element) {
    this.observed.delete(el);
  }

  disconnect() {
    this.observed.clear();
  }

  trigger() {
    this.callback([], this as unknown as ResizeObserver);
  }
}

const originalWindow = (globalThis as { window?: unknown }).window;
const originalResizeObserver = (globalThis as { ResizeObserver?: unknown }).ResizeObserver;

function setReducedMotion(reduce: boolean) {
  Object.defineProperty(globalThis, 'window', {
    configurable: true,
    value: {
      matchMedia: (query: string) => ({
        matches: reduce && query.includes('reduce')
      })
    }
  });
}

beforeEach(() => {
  FakeResizeObserver.instances = [];
  setReducedMotion(false);
  Object.defineProperty(globalThis, 'ResizeObserver', {
    configurable: true,
    value: FakeResizeObserver
  });
});

afterEach(() => {
  if (originalWindow === undefined) {
    delete (globalThis as { window?: unknown }).window;
  } else {
    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      value: originalWindow
    });
  }
  if (originalResizeObserver === undefined) {
    delete (globalThis as { ResizeObserver?: unknown }).ResizeObserver;
  } else {
    Object.defineProperty(globalThis, 'ResizeObserver', {
      configurable: true,
      value: originalResizeObserver
    });
  }
});

describe('prefersReducedMotion & scrollBehavior', () => {
  test('returns auto when reduced motion is preferred and smooth otherwise', () => {
    setReducedMotion(false);
    expect(prefersReducedMotion()).toBe(false);
    expect(scrollBehavior(true)).toBe('smooth');
    expect(scrollBehavior(false)).toBe('auto');

    setReducedMotion(true);
    expect(prefersReducedMotion()).toBe(true);
    expect(scrollBehavior(true)).toBe('auto');
    expect(scrollBehavior(false)).toBe('auto');
  });
});

describe('createStickToBottomController', () => {
  test('unpins immediately on upward wheel, touch, key, and scrollbar pointerdown, and re-pins only within 8px', () => {
    const node = new FakeScrollContainer();
    const states: StickToBottomState[] = [];
    const ctrl = createStickToBottomController(node as unknown as HTMLElement, {
      onStateChange: (s) => states.push(s)
    });

    expect(ctrl.pinned).toBe(true);
    expect(ctrl.showJumpPill).toBe(false);

    // Upward wheel unpins immediately even when distance < 120px
    node.scrollTop = 460; // dist = 40px
    node.dispatch('wheel', { deltaY: -20 });
    expect(ctrl.pinned).toBe(false);
    expect(ctrl.showJumpPill).toBe(false); // 40px <= 120px pill threshold

    // Scrolling further up past 120px shows jump pill
    node.scrollTop = 300; // dist = 200px
    node.dispatch('scroll');
    expect(ctrl.pinned).toBe(false);
    expect(ctrl.showJumpPill).toBe(true);

    // Scrolling to 20px from bottom does NOT re-pin (> 8px)
    node.scrollTop = 480; // dist = 20px
    node.dispatch('scroll');
    expect(ctrl.pinned).toBe(false);
    expect(ctrl.showJumpPill).toBe(false);

    // Scrolling within 8px re-pins
    node.scrollTop = 493; // dist = 7px
    node.dispatch('scroll');
    expect(ctrl.pinned).toBe(true);
    expect(ctrl.showJumpPill).toBe(false);

    // PageUp unpins immediately
    node.dispatch('keydown', { key: 'PageUp' });
    expect(ctrl.pinned).toBe(false);

    // Re-pin then test touchmove downward (scroll up)
    ctrl.pin({ smooth: false });
    expect(ctrl.pinned).toBe(true);
    node.dispatch('touchstart', { touches: [{ clientY: 100 }] });
    node.dispatch('touchmove', { touches: [{ clientY: 130 }] });
    expect(ctrl.pinned).toBe(false);

    // Re-pin then test scrollbar pointerdown
    ctrl.pin({ smooth: false });
    expect(ctrl.pinned).toBe(true);
    node.dispatch('pointerdown', { clientX: 408 }); // inside 16px scrollbar gutter
    expect(ctrl.pinned).toBe(false);

    expect(states.length).toBeGreaterThan(0);
    ctrl.destroy();
  });

  test('ResizeObserver on contentEl and dockEl re-pins only while pinned', () => {
    const node = new FakeScrollContainer();
    const contentEl = {} as HTMLElement;
    const dockEl = {} as HTMLElement;

    const ctrl = createStickToBottomController(node as unknown as HTMLElement, {
      contentEl,
      dockEl
    });

    const ro = FakeResizeObserver.instances[0];
    expect(ro.observed.has(node as unknown as Element)).toBe(true);
    expect(ro.observed.has(contentEl)).toBe(true);
    expect(ro.observed.has(dockEl)).toBe(true);

    // When content grows while pinned, scrollTop advances to new bottom
    node.scrollHeight = 1400;
    ro.trigger();
    expect(node.scrollTop).toBe(1400);

    // When unpinned, content growth does NOT yank user back to bottom
    node.scrollTop = 200;
    ctrl.unpin();
    node.scrollHeight = 1800;
    ro.trigger();
    expect(node.scrollTop).toBe(200);
    expect(ctrl.pinned).toBe(false);

    ctrl.destroy();
  });

  test('scrollToBottom guards programmatic smooth scroll until scrollend and re-targets live scrollHeight', () => {
    const node = new FakeScrollContainer();
    const states: StickToBottomState[] = [];
    const ctrl = createStickToBottomController(node as unknown as HTMLElement, {
      onStateChange: (s) => states.push(s)
    });

    node.scrollTop = 100; // dist = 400
    ctrl.unpin();
    expect(ctrl.showJumpPill).toBe(true);

    states.length = 0;
    ctrl.scrollToBottom({ smooth: true, forcePin: true });
    expect(ctrl.pinned).toBe(true);
    expect(ctrl.showJumpPill).toBe(false);
    expect(node.scrollToCalls.at(-1)).toEqual({ top: 1000, behavior: 'smooth' });

    // Intermediate scroll events during smooth animation must NOT flicker jump pill
    node.scrollTop = 250;
    node.dispatch('scroll');
    expect(ctrl.pinned).toBe(true);
    expect(ctrl.showJumpPill).toBe(false);
    expect(states).toEqual([{ pinned: true, showJumpPill: false }]);

    // Content grows mid-flight; scrollend re-targets live scrollHeight
    node.scrollHeight = 1350;
    node.scrollTop = 500;
    node.dispatch('scrollend');
    expect(node.scrollTop).toBe(1350);
    expect(ctrl.pinned).toBe(true);
    expect(ctrl.showJumpPill).toBe(false);

    ctrl.destroy();
  });

  test('saves and restores per-key scroll positions', () => {
    saveScrollPosition('chat-a', 240, false);
    expect(getSavedScrollPosition('chat-a')).toEqual({ scrollTop: 240, pinned: false });

    const node = new FakeScrollContainer();
    const ctrl = createStickToBottomController(node as unknown as HTMLElement, { key: 'chat-b' });

    ctrl.restoreOrPin('chat-a');
    expect(node.scrollTop).toBe(240);
    expect(ctrl.pinned).toBe(false);

    ctrl.restoreOrPin('chat-a', { forcePin: true });
    expect(ctrl.pinned).toBe(true);

    node.scrollTop = 180;
    ctrl.unpin();
    ctrl.saveScrollPosition('chat-b');
    expect(getSavedScrollPosition('chat-b')).toEqual({ scrollTop: 180, pinned: false });

    ctrl.destroy();
  });

  test('update({ key }) does not overwrite previous key saved scrollTop after DOM swap clamps scrollTop', () => {
    const node = new FakeScrollContainer();
    node.scrollHeight = 1500;
    const ctrl = createStickToBottomController(node as unknown as HTMLElement, { key: 'A' });

    // Scroll up in chat A and unpin at scrollTop = 500
    node.scrollTop = 500;
    ctrl.unpin();
    node.dispatch('scroll');
    expect(getSavedScrollPosition('A')).toEqual({ scrollTop: 500, pinned: false });

    // Simulate Svelte swapping DOM to chat B (clamping scrollTop to 0) before action update() fires
    node.scrollTop = 0;
    ctrl.update({ key: 'B' });

    expect(getSavedScrollPosition('A')?.scrollTop).toBe(500);
    expect(getSavedScrollPosition('A')?.pinned).toBe(false);

    ctrl.destroy();
  });

  test('does not re-pin on upward scroll within pinThreshold and ignores content growth while unpinned', () => {
    const node = new FakeScrollContainer();
    const ctrl = createStickToBottomController(node as unknown as HTMLElement);

    node.dispatch('wheel', { deltaY: -4 });
    expect(ctrl.pinned).toBe(false);

    node.scrollTop = 496;
    node.dispatch('scroll');
    expect(ctrl.pinned).toBe(false);

    node.scrollHeight = 1400;
    ctrl.notifyContentChanged();
    expect(node.scrollTop).toBe(496);
    expect(ctrl.pinned).toBe(false);

    node.scrollTop = 895;
    node.dispatch('scroll');
    expect(ctrl.pinned).toBe(true);

    node.scrollHeight = 1600;
    ctrl.notifyContentChanged();
    expect(node.scrollTop).toBe(1600);

    ctrl.destroy();
  });

  test('unpins on upward scroll during continuous auto-scroll tokens (overlay scrollbar drag)', () => {
    const node = new FakeScrollContainer();
    const ctrl = createStickToBottomController(node as unknown as HTMLElement);

    node.scrollHeight = 1200;
    ctrl.notifyContentChanged();
    expect(ctrl.pinned).toBe(true);
    expect(node.scrollTop).toBe(1200);

    node.scrollTop = 620;
    node.dispatch('scroll');
    expect(ctrl.pinned).toBe(false);

    node.scrollHeight = 1500;
    ctrl.notifyContentChanged();
    expect(node.scrollTop).toBe(620);
    expect(ctrl.pinned).toBe(false);

    ctrl.destroy();
  });
});
