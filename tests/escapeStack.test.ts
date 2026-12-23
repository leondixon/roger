import { afterEach, beforeEach, describe, expect, test } from 'bun:test';
import { hasEscapeLayers, registerEscapeLayer } from '../src/lib/escapeStack';

interface ListenerEntry {
  type: string;
  listener: EventListener;
  capture: boolean;
}

class FakeWindow {
  listeners: ListenerEntry[] = [];

  addEventListener(
    type: string,
    listener: EventListener,
    options?: boolean | AddEventListenerOptions
  ) {
    const capture = typeof options === 'boolean' ? options : Boolean(options?.capture);
    this.listeners.push({ type, listener, capture });
  }

  removeEventListener(
    type: string,
    listener: EventListener,
    options?: boolean | AddEventListenerOptions
  ) {
    const capture = typeof options === 'boolean' ? options : Boolean(options?.capture);
    this.listeners = this.listeners.filter(
      (entry) => !(entry.type === type && entry.listener === listener && entry.capture === capture)
    );
  }

  dispatchKeydown(key: string, extra: Partial<KeyboardEvent> = {}) {
    let prevented = false;
    let stopped = false;
    const event = {
      key,
      isComposing: false,
      preventDefault() {
        prevented = true;
      },
      stopPropagation() {
        stopped = true;
      },
      ...extra
    } as unknown as KeyboardEvent;

    for (const entry of [...this.listeners]) {
      if (entry.type === 'keydown') {
        entry.listener(event);
      }
    }
    return { prevented, stopped };
  }
}

const originalWindow = (globalThis as { window?: unknown }).window;
let fakeWindow: FakeWindow;
const cleanups: Array<() => void> = [];

beforeEach(() => {
  fakeWindow = new FakeWindow();
  Object.defineProperty(globalThis, 'window', {
    configurable: true,
    value: fakeWindow
  });
});

afterEach(() => {
  while (cleanups.length > 0) {
    cleanups.pop()?.();
  }
  if (originalWindow === undefined) {
    delete (globalThis as { window?: unknown }).window;
  } else {
    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      value: originalWindow
    });
  }
});

describe('escapeStack', () => {
  test('invokes only the topmost layer in LIFO order and cleans up listener when empty', () => {
    expect(hasEscapeLayers()).toBe(false);
    expect(fakeWindow.listeners.length).toBe(0);

    const calls: string[] = [];
    cleanups.push(registerEscapeLayer('settings-modal', () => { calls.push('settings'); }));
    cleanups.push(registerEscapeLayer('search-modal', () => { calls.push('search'); }));

    expect(hasEscapeLayers()).toBe(true);
    expect(fakeWindow.listeners.length).toBe(1);
    expect(fakeWindow.listeners[0].capture).toBe(true);

    // First Escape closes only search-modal
    const r1 = fakeWindow.dispatchKeydown('Escape');
    expect(r1).toEqual({ prevented: true, stopped: true });
    expect(calls).toEqual(['search']);
    expect(hasEscapeLayers()).toBe(true);
    expect(fakeWindow.listeners.length).toBe(1);

    // Second Escape closes settings-modal and removes the window listener
    const r2 = fakeWindow.dispatchKeydown('Escape');
    expect(r2).toEqual({ prevented: true, stopped: true });
    expect(calls).toEqual(['search', 'settings']);
    expect(hasEscapeLayers()).toBe(false);
    expect(fakeWindow.listeners.length).toBe(0);
  });

  test('does not pop layer when onClose returns false', () => {
    let attempts = 0;
    const unregister = registerEscapeLayer('dirty-modal', () => {
      attempts += 1;
      return attempts === 1 ? false : true;
    });
    cleanups.push(unregister);

    // First press shows discard bar (returns false) -> layer stays on stack
    const first = fakeWindow.dispatchKeydown('Escape');
    expect(first).toEqual({ prevented: true, stopped: true });
    expect(attempts).toBe(1);
    expect(hasEscapeLayers()).toBe(true);

    // Second press confirms close (returns true) -> layer pops
    const second = fakeWindow.dispatchKeydown('Escape');
    expect(second).toEqual({ prevented: true, stopped: true });
    expect(attempts).toBe(2);
    expect(hasEscapeLayers()).toBe(false);
    expect(fakeWindow.listeners.length).toBe(0);
  });

  test('ignores non-Escape keys and IME composing events', () => {
    let called = false;
    cleanups.push(registerEscapeLayer('popover', () => { called = true; }));

    expect(fakeWindow.dispatchKeydown('Enter')).toEqual({ prevented: false, stopped: false });
    expect(fakeWindow.dispatchKeydown('Escape', { isComposing: true })).toEqual({
      prevented: false,
      stopped: false
    });
    expect(called).toBe(false);
    expect(hasEscapeLayers()).toBe(true);
  });

  test('handles self-unregister inside onClose without popping underlying layers', () => {
    const calls: string[] = [];
    cleanups.push(registerEscapeLayer('base', () => { calls.push('base'); }));
    let unregisterTop: (() => void) | null = null;
    unregisterTop = registerEscapeLayer('top', () => {
      calls.push('top');
      unregisterTop?.();
    });
    cleanups.push(unregisterTop);

    fakeWindow.dispatchKeydown('Escape');
    expect(calls).toEqual(['top']);
    expect(hasEscapeLayers()).toBe(true);

    fakeWindow.dispatchKeydown('Escape');
    expect(calls).toEqual(['top', 'base']);
    expect(hasEscapeLayers()).toBe(false);
  });

  test('re-registering an id moves it to the top of the stack', () => {
    const calls: string[] = [];
    cleanups.push(registerEscapeLayer('first', () => { calls.push('first-old'); }));
    cleanups.push(registerEscapeLayer('second', () => { calls.push('second'); }));
    cleanups.push(registerEscapeLayer('first', () => { calls.push('first-new'); }));

    fakeWindow.dispatchKeydown('Escape');
    expect(calls).toEqual(['first-new']);
    fakeWindow.dispatchKeydown('Escape');
    expect(calls).toEqual(['first-new', 'second']);
    expect(hasEscapeLayers()).toBe(false);
  });
});
