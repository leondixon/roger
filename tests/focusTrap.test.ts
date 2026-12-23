import { afterEach, beforeEach, describe, expect, test } from 'bun:test';
import { focusTrap } from '../src/lib/focusTrap';

class FakeElement {
  id: string;
  isConnected = true;
  offsetParent: object | null = {};
  visibility = 'visible';
  display = 'block';
  inertOrDisabled = false;
  children: FakeElement[] = [];
  focusCalls = 0;

  constructor(id: string) {
    this.id = id;
  }

  append(child: FakeElement) {
    this.children.push(child);
    return child;
  }

  contains(target: unknown): boolean {
    if (!target) return false;
    if (target === this) return true;
    return this.children.some((c) => c.contains(target));
  }

  querySelectorAll(_selector: string): FakeElement[] {
    const out: FakeElement[] = [];
    const walk = (el: FakeElement) => {
      for (const child of el.children) {
        out.push(child);
        walk(child);
      }
    };
    walk(this);
    return out;
  }

  closest(selector: string): FakeElement | null {
    if (this.inertOrDisabled && (selector.includes('[inert]') || selector.includes('fieldset:disabled'))) {
      return this;
    }
    return null;
  }

  getClientRects() {
    return this.offsetParent ? [{}] : [];
  }

  focus() {
    this.focusCalls += 1;
    fakeDocument.activeElement = this;
  }
}

class FakeDocument {
  activeElement: FakeElement | null = null;
  listeners: Array<{ type: string; listener: EventListener; capture: boolean }> = [];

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

  dispatchKeydown(key: string, shiftKey = false) {
    let prevented = false;
    const event = {
      key,
      shiftKey,
      preventDefault() {
        prevented = true;
      }
    } as unknown as KeyboardEvent;
    for (const entry of [...this.listeners]) {
      if (entry.type === 'keydown') {
        entry.listener(event);
      }
    }
    return prevented;
  }

  dispatchFocusIn(target: FakeElement) {
    this.activeElement = target;
    const event = { target } as unknown as FocusEvent;
    for (const entry of [...this.listeners]) {
      if (entry.type === 'focusin') {
        entry.listener(event);
      }
    }
  }
}

const originalDocument = (globalThis as { document?: unknown }).document;
const originalRaf = (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame;
const originalGetComputedStyle = (globalThis as { getComputedStyle?: unknown }).getComputedStyle;
let fakeDocument: FakeDocument;

beforeEach(() => {
  fakeDocument = new FakeDocument();
  Object.defineProperty(globalThis, 'document', {
    configurable: true,
    value: fakeDocument
  });
  Object.defineProperty(globalThis, 'requestAnimationFrame', {
    configurable: true,
    value: (cb: FrameRequestCallback) => {
      cb(0);
      return 1;
    }
  });
  Object.defineProperty(globalThis, 'getComputedStyle', {
    configurable: true,
    value: (el: FakeElement) => ({
      visibility: el.visibility,
      display: el.display
    })
  });
});

afterEach(() => {
  if (originalDocument === undefined) {
    delete (globalThis as { document?: unknown }).document;
  } else {
    Object.defineProperty(globalThis, 'document', { configurable: true, value: originalDocument });
  }
  if (originalRaf === undefined) {
    delete (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame;
  } else {
    Object.defineProperty(globalThis, 'requestAnimationFrame', {
      configurable: true,
      value: originalRaf
    });
  }
  if (originalGetComputedStyle === undefined) {
    delete (globalThis as { getComputedStyle?: unknown }).getComputedStyle;
  } else {
    Object.defineProperty(globalThis, 'getComputedStyle', {
      configurable: true,
      value: originalGetComputedStyle
    });
  }
});

describe('focusTrap', () => {
  test('filters out visibility:hidden and inert/disabled-fieldset elements and traps Tab in capture phase', () => {
    const dialog = new FakeElement('dialog');
    const hiddenBtn = dialog.append(new FakeElement('hidden-btn'));
    hiddenBtn.visibility = 'hidden';
    const inertBtn = dialog.append(new FakeElement('inert-btn'));
    inertBtn.inertOrDisabled = true;
    const firstBtn = dialog.append(new FakeElement('first-btn'));
    const lastBtn = dialog.append(new FakeElement('last-btn'));

    const action = focusTrap(dialog as unknown as HTMLElement);
    expect(fakeDocument.listeners.every((l) => l.capture)).toBe(true);
    expect(fakeDocument.activeElement).toBe(firstBtn);

    // Tab from last wraps to first
    fakeDocument.activeElement = lastBtn;
    expect(fakeDocument.dispatchKeydown('Tab', false)).toBe(true);
    expect(fakeDocument.activeElement).toBe(firstBtn);

    // Shift+Tab from first wraps to last
    expect(fakeDocument.dispatchKeydown('Tab', true)).toBe(true);
    expect(fakeDocument.activeElement).toBe(lastBtn);

    // Escaped focusin outside dialog is redirected back into dialog
    const outsideBtn = new FakeElement('outside');
    fakeDocument.dispatchFocusIn(outsideBtn);
    expect(fakeDocument.activeElement).toBe(firstBtn);

    action.destroy();
    expect(fakeDocument.listeners.length).toBe(0);
  });

  test('supports nested focus traps without fighting and restores focus cleanly', () => {
    const outerTrigger = new FakeElement('outer-trigger');
    fakeDocument.activeElement = outerTrigger;

    const outerDialog = new FakeElement('outer-dialog');
    const outerBtn = outerDialog.append(new FakeElement('outer-btn'));
    const outerTrap = focusTrap(outerDialog as unknown as HTMLElement);
    expect(fakeDocument.activeElement).toBe(outerBtn);

    const innerDialog = new FakeElement('inner-dialog');
    const innerBtn1 = innerDialog.append(new FakeElement('inner-btn-1'));
    const innerBtn2 = innerDialog.append(new FakeElement('inner-btn-2'));
    const innerTrap = focusTrap(innerDialog as unknown as HTMLElement);
    expect(fakeDocument.activeElement).toBe(innerBtn1);

    // Only one set of document listeners is active
    expect(fakeDocument.listeners.length).toBe(2);

    // Tab cycles inside inner dialog only
    fakeDocument.activeElement = innerBtn2;
    fakeDocument.dispatchKeydown('Tab', false);
    expect(fakeDocument.activeElement).toBe(innerBtn1);

    // Closing inner trap returns focus to outer dialog button and keeps outer trap active
    innerTrap.destroy();
    expect(fakeDocument.activeElement).toBe(outerBtn);
    expect(fakeDocument.listeners.length).toBe(2);

    // Closing outer trap restores focus to outerTrigger and removes listeners
    outerTrap.destroy();
    expect(fakeDocument.activeElement).toBe(outerTrigger);
    expect(fakeDocument.listeners.length).toBe(0);
  });

  test('restores focus to returnFocusTo when previously focused menu item unmounted', () => {
    const triggerButton = new FakeElement('repo-trigger');
    const unmountedMenuItem = new FakeElement('menu-item');
    fakeDocument.activeElement = unmountedMenuItem;

    const dialog = new FakeElement('project-modal');
    dialog.append(new FakeElement('modal-input'));

    const trap = focusTrap(dialog as unknown as HTMLElement, {
      returnFocusTo: () => triggerButton as unknown as HTMLElement
    });

    // Simulate menu closing and unmounting the menu item
    unmountedMenuItem.isConnected = false;

    trap.destroy();
    expect(fakeDocument.activeElement).toBe(triggerButton);
  });
});
